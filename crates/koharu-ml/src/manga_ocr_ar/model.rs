//! Inference-only manga-ocr-ar network.
//!
//! Upstream architecture and decoding:
//! https://huggingface.co/muscgab/manga-ocr-ar-experimental/blob/7873d8492307a021d6087b2c2b5f576a30b4acae/infer.py
//! Upstream decodes through `_GraphStep`, a CUDA graph of `Model.step`, where
//! it can; this port follows `greedy_cached`, which upstream says matches it
//! up to floating-point noise.
//!
//! Upstream runs F32 weights under `torch.autocast`, so linears and attention
//! compute in BF16 while residuals, norms, and RoPE stay F32. This port has no
//! autocast: `dense`, `attention`, and the depth fusion's product cast their
//! inputs to the kind of their weights, and every weight used outside them is
//! kept F32, which is the same arithmetic.
//!
//! Ported from koharu-rs/koharu `95e54810` (`crates/koharu-ml/src/manga_ocr_ar/model.rs`), which
//! is written on upstream's fallible torch API; this is the same code on the fork's
//! `koharu-torch`. Fork: upstream declares the F32 weights in its one store with
//! `var_with_kind`, which the fork's `VarStore` lacks, and its `load` sets each variable to the
//! checkpoint's kind; so they live in a second store, `exact`, loaded from the same checkpoint
//! and never cast, beside the store the backend's precision applies to.

use std::path::Path as FilePath;

use anyhow::Result;
use koharu_torch::{
    Device, Kind, Tensor,
    nn::{self, Module},
};

use super::{
    config::{Config, DecoderConfig, EncoderConfig},
    processor::{Batch, Crop, PATCH},
};

/// Upstream `RMSNorm`'s default.
const RMS_EPS: f64 = 1e-6;
const ROPE_THETA: f32 = 10_000.0;
/// Upstream `Memory.fourier`'s octaves over both axes, sine and cosine.
const FOURIER_OCTAVES: i32 = 8;
const FOURIER_DIM: i64 = 4 * FOURIER_OCTAVES as i64;
const BRIDGE_DIM: i64 = 1024;

#[derive(Debug)]
pub(super) struct Model {
    vs: nn::VarStore,
    exact: nn::VarStore,
    encoder: Encoder,
    memory: Memory,
    blocks: Vec<ArBlock>,
    tok: Tensor,
    final_norm: RmsNorm,
    /// Outputs are the characters and the end token; the start token is input
    /// only.
    eos: i64,
    bos: i64,
    slots: i64,
    cos: Tensor,
    sin: Tensor,
    pos: Tensor,
    device: Device,
}

impl Model {
    pub(super) fn new(config: &Config, n_chars: i64, device: Device) -> Self {
        let decoder = &config.decoder;
        let mut vs = nn::VarStore::new(device);
        crate::backend::set_precision(&mut vs);
        let exact = nn::VarStore::new(device);
        let root = Path {
            dense: vs.root(),
            exact: exact.root(),
        };
        let slots = config.max_length + 1;
        let head_dim = decoder.dim / decoder.heads;
        let angles = Tensor::arange(slots, (Kind::Float, device))
            .outer(&inverse_frequencies(head_dim, device));
        let (cos, sin) = (angles.cos(), angles.sin());

        Self {
            encoder: Encoder::new(&(&root / "encoder"), &config.encoder),
            memory: Memory::new(&(&root / "memory"), &config.encoder, decoder),
            blocks: (0..decoder.layers)
                .map(|index| ArBlock::new(&(&(&root / "blocks") / index), decoder))
                .collect(),
            tok: (&root / "tok").exact("weight", &[n_chars + 2, decoder.dim]),
            final_norm: RmsNorm::new(&(&root / "final_norm"), decoder.dim),
            eos: n_chars,
            bos: n_chars + 1,
            slots,
            cos: Tensor::cat(&[&cos, &cos], -1).unsqueeze(0).unsqueeze(2),
            sin: Tensor::cat(&[&sin, &sin], -1).unsqueeze(0).unsqueeze(2),
            pos: Tensor::arange(slots, (Kind::Int64, device)),
            device,
            vs,
            exact,
        }
    }

    pub(super) fn load(&mut self, path: impl AsRef<FilePath>) -> Result<()> {
        let path = path.as_ref();
        self.vs.load(path)?;
        crate::backend::set_precision(&mut self.vs);
        self.exact.load(path)?;
        self.vs.freeze();
        self.exact.freeze();
        Ok(())
    }

    /// Greedy decoding of a batch, each row ending at its first end token or
    /// running to the last slot. Upstream `greedy_cached`.
    pub(super) fn generate(&self, crops: &[Crop]) -> Result<Vec<Vec<i64>>> {
        let batch = Batch::new(crops, self.device);
        let rows = crops.len() as i64;
        let states = self.encoder.forward(&batch);
        let (memories, key_mask) = self.memory.forward(&states, &batch);
        let mut contexts = self
            .blocks
            .iter()
            .zip(&memories)
            .map(|(block, memory)| block.context(memory, rows, self.slots, self.vs.kind()))
            .collect::<Vec<_>>();
        let output = self.tok.narrow(0, 0, self.eos + 1).to_kind(self.vs.kind());

        let mut token = Tensor::full([rows], self.bos, (Kind::Int64, self.device));
        let mut done = Tensor::zeros([rows], (Kind::Bool, self.device));
        let mut steps = Vec::new();
        for t in 0..self.slots {
            let next = self.step(&token, t, &mut contexts, &key_mask, &output);
            let next = Tensor::where_scalarself(&done, self.eos, &next);
            done = done.logical_or(&next.eq(self.eos));
            steps.push(next.shallow_clone());
            // Upstream checks every 8 steps, for fewer syncs from the device.
            if t % 8 == 7 && bool::try_from(done.all())? {
                break;
            }
            token = next;
        }

        let ids = Vec::<i64>::try_from(Tensor::stack(&steps, 1).reshape([-1]))?;
        Ok(ids.chunks(steps.len()).map(<[i64]>::to_vec).collect())
    }

    /// The next token of each row from the one before it.
    fn step(
        &self,
        token: &Tensor,
        t: i64,
        contexts: &mut [Context],
        key_mask: &Tensor,
        output: &Tensor,
    ) -> Tensor {
        let t = self.pos.narrow(0, t, 1);
        let position = Position {
            cos: self.cos.index_select(1, &t),
            sin: self.sin.index_select(1, &t),
            mask: self.pos.le_tensor(&t).view([1, 1, 1, -1]),
            t,
        };
        let mut x = Tensor::embedding(&self.tok, token, -1, false, false).unsqueeze(1);
        for (block, context) in self.blocks.iter().zip(contexts) {
            x = block.step(&x, context, key_mask, &position);
        }
        let x = self.final_norm.forward(&x.squeeze_dim(1));
        x.to_kind(output.kind())
            .linear(output, None::<&Tensor>)
            .argmax(-1, false)
    }
}

/// A parameter path in both stores: `dense` for the weights autocast casts
/// (the linears and the patch projection), `exact` for those it keeps F32,
/// upstream's `var_with_kind(.., Kind::Float)`.
struct Path<'a> {
    dense: nn::Path<'a>,
    exact: nn::Path<'a>,
}

impl<'a, T: ToString> std::ops::Div<T> for &Path<'a> {
    type Output = Path<'a>;

    fn div(self, name: T) -> Path<'a> {
        let name = name.to_string();
        Path {
            dense: &self.dense / &name,
            exact: &self.exact / &name,
        }
    }
}

impl Path<'_> {
    fn linear(&self, in_dim: i64, out_dim: i64) -> nn::Linear {
        let config = nn::LinearConfig {
            bias: false,
            ..Default::default()
        };
        nn::linear(&self.dense, in_dim, out_dim, config)
    }

    fn dense(&self, name: &str, dims: &[i64]) -> Tensor {
        self.dense.var(name, dims, nn::Init::Const(0.0))
    }

    fn exact(&self, name: &str, dims: &[i64]) -> Tensor {
        self.exact.var(name, dims, nn::Init::Const(0.0))
    }

    fn device(&self) -> Device {
        self.dense.device()
    }
}

/// A linear layer as autocast runs it: on an input of its weights' kind.
fn dense(layer: &nn::Linear, xs: &Tensor) -> Tensor {
    layer.forward(&xs.to_kind(layer.ws.kind()))
}

/// Attention as autocast runs it, where values are already in the store's
/// kind and rotated queries and keys aren't. `mask` marks what to attend to.
fn attention(query: &Tensor, key: &Tensor, value: &Tensor, mask: &Tensor) -> Tensor {
    Tensor::scaled_dot_product_attention(
        &query.to_kind(value.kind()),
        &key.to_kind(value.kind()),
        value,
        Some(mask),
        0.0,
        false,
        None::<f64>,
        false,
    )
}

/// Upstream's `1.0 / (10000.0 ** (arange(0, dim, 2).float() / dim))`.
fn inverse_frequencies(dim: i64, device: Device) -> Tensor {
    let frequencies = (0..dim)
        .step_by(2)
        .map(|index| ROPE_THETA.powf(index as f32 / dim as f32).recip())
        .collect::<Vec<_>>();
    Tensor::from_slice(&frequencies).to_device(device)
}

/// Upstream's `(x * cos + rotate_half(x) * sin)`, in F32 as upstream's is.
fn rotate(x: &Tensor, cos: &Tensor, sin: &Tensor) -> Tensor {
    let x = x.to_kind(Kind::Float);
    let half = x.chunk(2, -1);
    let rotated = Tensor::cat(&[-&half[1], half[0].shallow_clone()], -1);
    &x * cos + rotated * sin
}

/// Upstream `RMSNorm`. Its weight is F32 and its output keeps the input's kind.
#[derive(Debug)]
struct RmsNorm {
    weight: Tensor,
    dim: i64,
}

impl RmsNorm {
    fn new(path: &Path<'_>, dim: i64) -> Self {
        Self {
            weight: path.exact("weight", &[dim]),
            dim,
        }
    }

    fn forward(&self, x: &Tensor) -> Tensor {
        x.to_kind(Kind::Float)
            .rms_norm([self.dim], Some(&self.weight), RMS_EPS)
            .to_kind(x.kind())
    }
}

/// Upstream `VitRMSNorm`: it normalizes in F32, casts back, and then scales by
/// its F32 weight, so its output is F32 whatever the input's kind.
#[derive(Debug)]
struct VitRmsNorm {
    weight: Tensor,
    eps: f64,
}

impl VitRmsNorm {
    fn new(path: &Path<'_>, dim: i64, eps: f64) -> Self {
        Self {
            weight: path.exact("weight", &[dim]),
            eps,
        }
    }

    fn forward(&self, x: &Tensor) -> Tensor {
        let y = x.to_kind(Kind::Float);
        let scale = (y
            .pow_tensor_scalar(2.0)
            .mean_dim(&[-1i64][..], true, None::<Kind>)
            + self.eps)
            .rsqrt();
        (y * scale).to_kind(x.kind()) * &self.weight
    }
}

/// Upstream `Encoder` and the `_Vit` it holds, its nesting kept in the
/// parameter paths alone.
#[derive(Debug)]
struct Encoder {
    /// `(dim, 3, PATCH, PATCH)`, a convolution's, applied to flattened patches.
    proj_weight: Tensor,
    proj_bias: Tensor,
    norm: VitRmsNorm,
    blocks: Vec<VitBlock>,
    post_trunk_norm: VitRmsNorm,
    inv_freq: Tensor,
}

impl Encoder {
    fn new(path: &Path<'_>, config: &EncoderConfig) -> Self {
        let vit = path / "vit";
        let patchifier = &(&vit / "patch_embed") / "patchifier";
        let proj = &patchifier / "proj";
        Self {
            proj_weight: proj.dense("weight", &[config.dim, 3, PATCH, PATCH]),
            proj_bias: proj.dense("bias", &[config.dim]),
            norm: VitRmsNorm::new(&(&patchifier / "norm"), config.dim, config.rms_eps),
            blocks: (0..config.layers)
                .map(|index| VitBlock::new(&(&(&vit / "blocks") / index), config))
                .collect(),
            post_trunk_norm: VitRmsNorm::new(
                &(&vit / "post_trunk_norm"),
                config.dim,
                config.rms_eps,
            ),
            inv_freq: inverse_frequencies(config.dim / config.heads / 2, path.device()),
        }
    }

    /// RoPE for each patch, `(batch, patches, 1, head_dim)`, its row and column
    /// frequencies interleaved.
    fn rope(&self, batch: &Batch) -> (Tensor, Tensor) {
        let size = batch.rows.size();
        let table =
            Tensor::arange(batch.side, (Kind::Float, self.inv_freq.device())).outer(&self.inv_freq);
        let frequencies = |positions: &Tensor| {
            table
                .index_select(0, &positions.reshape([-1]))
                .reshape([size[0], size[1], -1])
        };
        let emb = Tensor::stack(&[frequencies(&batch.rows), frequencies(&batch.cols)], -1)
            .flatten(-2, -1);
        let (cos, sin) = (emb.cos(), emb.sin());
        (
            Tensor::cat(&[&cos, &cos], -1).unsqueeze(2),
            Tensor::cat(&[&sin, &sin], -1).unsqueeze(2),
        )
    }

    /// The state before each block, then the normalized final state.
    fn forward(&self, batch: &Batch) -> Vec<Tensor> {
        let weight = self.proj_weight.flatten(1, -1);
        let mut x = self.norm.forward(
            &batch
                .patches
                .to_kind(weight.kind())
                .linear(&weight, Some(&self.proj_bias)),
        );
        let (cos, sin) = self.rope(batch);
        let mask = batch.valid.unsqueeze(1).unsqueeze(1);
        let mut states = vec![x.shallow_clone()];
        for block in &self.blocks {
            x = block.forward(&x, &mask, &cos, &sin);
            states.push(x.shallow_clone());
        }
        states.pop();
        states.push(self.post_trunk_norm.forward(&x));
        states
    }
}

/// Upstream `_VitBlock`, with its `_Attn` and `_MLP` kept in the parameter
/// paths alone.
#[derive(Debug)]
struct VitBlock {
    qkv: nn::Linear,
    proj: nn::Linear,
    fc1: nn::Linear,
    fc2: nn::Linear,
    fc3: nn::Linear,
    norm1: VitRmsNorm,
    norm2: VitRmsNorm,
    heads: i64,
    head_dim: i64,
}

impl VitBlock {
    fn new(path: &Path<'_>, config: &EncoderConfig) -> Self {
        let (dim, ffn) = (config.dim, config.ffn);
        let (attn, mlp) = (path / "attn", path / "mlp");
        Self {
            qkv: (&attn / "qkv").linear(dim, 3 * dim),
            proj: (&attn / "proj").linear(dim, dim),
            fc1: (&mlp / "fc1").linear(dim, ffn),
            fc2: (&mlp / "fc2").linear(ffn, dim),
            fc3: (&mlp / "fc3").linear(dim, ffn),
            norm1: VitRmsNorm::new(&(path / "norm1"), dim, config.rms_eps),
            norm2: VitRmsNorm::new(&(path / "norm2"), dim, config.rms_eps),
            heads: config.heads,
            head_dim: dim / config.heads,
        }
    }

    fn forward(&self, x: &Tensor, mask: &Tensor, cos: &Tensor, sin: &Tensor) -> Tensor {
        let size = x.size();
        let qkv = dense(&self.qkv, &self.norm1.forward(x))
            .view([size[0], size[1], 3, self.heads, self.head_dim])
            .unbind(2);
        let q = rotate(&qkv[0], cos, sin).transpose(1, 2);
        let k = rotate(&qkv[1], cos, sin).transpose(1, 2);
        let attended = attention(&q, &k, &qkv[2].transpose(1, 2), mask)
            .transpose(1, 2)
            .reshape(&size[..]);
        let x = x + dense(&self.proj, &attended);
        let y = self.norm2.forward(&x);
        let gated = dense(&self.fc1, &y).silu() * dense(&self.fc3, &y);
        x + dense(&self.fc2, &gated)
    }
}

/// Upstream `Memory`, its static depth fusion.
#[derive(Debug)]
struct Memory {
    layers: i64,
    bridge_norm: RmsNorm,
    bridge_up: nn::Linear,
    bridge_down: nn::Linear,
    bridge_out_norm: RmsNorm,
    pos: nn::Linear,
    null: Tensor,
    norms: Vec<RmsNorm>,
    wo: nn::Linear,
    gamma: Tensor,
    depth_logits: Tensor,
}

impl Memory {
    fn new(path: &Path<'_>, encoder: &EncoderConfig, decoder: &DecoderConfig) -> Self {
        let (enc_dim, dim) = (encoder.dim, decoder.dim);
        let bridge = path / "bridge";
        Self {
            layers: decoder.layers,
            bridge_norm: RmsNorm::new(&(&bridge / 0), enc_dim),
            bridge_up: (&bridge / 1).linear(enc_dim, BRIDGE_DIM),
            bridge_down: (&bridge / 3).linear(BRIDGE_DIM, dim),
            bridge_out_norm: RmsNorm::new(&(&bridge / 4), dim),
            pos: (path / "pos").linear(FOURIER_DIM, dim),
            null: path.exact("null", &[2, dim]),
            norms: (0..encoder.layers)
                .map(|index| RmsNorm::new(&(&(path / "norms") / index), enc_dim))
                .collect(),
            wo: (path / "wo").linear(enc_dim, dim),
            gamma: path.exact("gamma", &[decoder.layers, dim]),
            depth_logits: path.exact("depth_logits", &[decoder.layers, encoder.layers]),
        }
    }

    /// One memory for each decoder block, `(batch, 2 + patches, dim)`, and
    /// which of its entries to attend to.
    fn forward(&self, states: &[Tensor], batch: &Batch) -> (Vec<Tensor>, Tensor) {
        let (last, depths) = states.split_last().expect("the encoder has states");
        let rows = last.size()[0];

        let bridged = dense(&self.bridge_up, &self.bridge_norm.forward(last)).gelu("none");
        let bridged = self
            .bridge_out_norm
            .forward(&dense(&self.bridge_down, &bridged));
        let base = bridged + dense(&self.pos, &fourier(batch));

        let normed = self
            .norms
            .iter()
            .zip(depths)
            .map(|(norm, state)| norm.forward(state))
            .collect::<Vec<_>>();
        // Autocast runs this product in the store's kind, as it does a linear.
        let kind = self.wo.ws.kind();
        let alpha = self.depth_logits.softmax(-1, Kind::Float);
        let fused = Tensor::einsum(
            "jl,lbnd->jbnd",
            &[alpha.to_kind(kind), Tensor::stack(&normed, 0).to_kind(kind)],
            None::<&[i64]>,
        );
        let memories =
            base.unsqueeze(0) + self.gamma.unsqueeze(1).unsqueeze(1) * dense(&self.wo, &fused);
        let null = self.null.expand([self.layers, rows, -1, -1], false);
        let memories = Tensor::cat(&[&null, &memories], 2);
        let key_mask = Tensor::cat(
            &[
                &Tensor::ones([rows, 2], (Kind::Bool, batch.valid.device())),
                &batch.valid,
            ],
            1,
        );
        (memories.unbind(0), key_mask)
    }
}

/// Upstream `Memory.fourier`: each patch's position in its own grid, `(batch,
/// patches, FOURIER_DIM)`.
fn fourier(batch: &Batch) -> Tensor {
    let device = batch.rows.device();
    let unit = |positions: &Tensor, sizes: &Tensor| {
        ((positions.to_kind(Kind::Float) + 0.5) / sizes.unsqueeze(1).to_kind(Kind::Float))
            .unsqueeze(-1)
    };
    let frequencies = Tensor::from_slice(
        &(0..FOURIER_OCTAVES)
            .map(|octave| std::f32::consts::PI * 2f32.powi(octave))
            .collect::<Vec<_>>(),
    )
    .to_device(device);
    let rows = unit(&batch.rows, &batch.heights) * &frequencies;
    let cols = unit(&batch.cols, &batch.widths) * &frequencies;
    Tensor::cat(&[rows.sin(), rows.cos(), cols.sin(), cols.cos()], -1)
}

/// Upstream `ARBlock`.
#[derive(Debug)]
struct ArBlock {
    self_norm: RmsNorm,
    qkv: nn::Linear,
    self_proj: nn::Linear,
    cross_norm: RmsNorm,
    q: nn::Linear,
    kv: nn::Linear,
    cross_proj: nn::Linear,
    ffn_norm: RmsNorm,
    gate_up: nn::Linear,
    down: nn::Linear,
    heads: i64,
    head_dim: i64,
}

/// What a block holds for a batch while decoding it: the memory's keys and
/// values, `(batch, heads, entries, head_dim)`, and upstream `new_cache`'s
/// self-attention cache, written at each position.
#[derive(Debug)]
struct Context {
    memory_keys: Tensor,
    memory_values: Tensor,
    keys: Tensor,
    values: Tensor,
}

/// One position of the decoder, `t` holding its index.
#[derive(Debug)]
struct Position {
    t: Tensor,
    cos: Tensor,
    sin: Tensor,
    mask: Tensor,
}

impl ArBlock {
    fn new(path: &Path<'_>, config: &DecoderConfig) -> Self {
        let (dim, ffn) = (config.dim, config.ffn);
        Self {
            self_norm: RmsNorm::new(&(path / "self_norm"), dim),
            qkv: (path / "qkv").linear(dim, 3 * dim),
            self_proj: (path / "self_proj").linear(dim, dim),
            cross_norm: RmsNorm::new(&(path / "cross_norm"), dim),
            q: (path / "q").linear(dim, dim),
            kv: (path / "kv").linear(dim, 2 * dim),
            cross_proj: (path / "cross_proj").linear(dim, dim),
            ffn_norm: RmsNorm::new(&(path / "ffn_norm"), dim),
            gate_up: (path / "gate_up").linear(dim, 2 * ffn),
            down: (path / "down").linear(ffn, dim),
            heads: config.heads,
            head_dim: dim / config.heads,
        }
    }

    fn context(&self, memory: &Tensor, rows: i64, slots: i64, kind: Kind) -> Context {
        let size = memory.size();
        let memory_kv = dense(&self.kv, memory)
            .view([size[0], size[1], 2, self.heads, self.head_dim])
            .unbind(2);
        let cache = || {
            Tensor::zeros(
                [rows, self.heads, slots, self.head_dim],
                (kind, memory.device()),
            )
        };
        Context {
            memory_keys: memory_kv[0].transpose(1, 2),
            memory_values: memory_kv[1].transpose(1, 2),
            keys: cache(),
            values: cache(),
        }
    }

    /// One new token per row. Upstream `ARBlock.step`.
    fn step(
        &self,
        x: &Tensor,
        context: &mut Context,
        key_mask: &Tensor,
        position: &Position,
    ) -> Tensor {
        let size = x.size();
        let (rows, dim) = (size[0], size[2]);
        let qkv = dense(&self.qkv, &self.self_norm.forward(x))
            .view([rows, 1, 3, self.heads, self.head_dim])
            .unbind(2);
        let q = rotate(&qkv[0], &position.cos, &position.sin).transpose(1, 2);
        let k = rotate(&qkv[1], &position.cos, &position.sin).transpose(1, 2);
        let kind = context.keys.kind();
        // In place; the returned alias isn't needed.
        let _ = context.keys.index_copy_(2, &position.t, &k.to_kind(kind));
        let _ = context
            .values
            .index_copy_(2, &position.t, &qkv[2].transpose(1, 2));
        let attended = attention(&q, &context.keys, &context.values, &position.mask)
            .transpose(1, 2)
            .reshape([rows, 1, dim]);
        let x = x + dense(&self.self_proj, &attended);

        let query = dense(&self.q, &self.cross_norm.forward(&x))
            .view([rows, 1, self.heads, self.head_dim])
            .transpose(1, 2);
        let attended = attention(
            &query,
            &context.memory_keys,
            &context.memory_values,
            &key_mask.unsqueeze(1).unsqueeze(1),
        )
        .transpose(1, 2)
        .reshape([rows, 1, dim]);
        let x = x + dense(&self.cross_proj, &attended);

        let gate_up = dense(&self.gate_up, &self.ffn_norm.forward(&x)).chunk(2, -1);
        let gated = gate_up[0].silu() * &gate_up[1];
        x + dense(&self.down, &gated)
    }
}
