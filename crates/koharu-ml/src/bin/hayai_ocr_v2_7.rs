use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use koharu_ml::hayai_ocr_v2_7::HayaiOcrV2_7;

#[derive(Debug, Parser)]
#[command(about = "Run Hayai OCR v2.7 text recognition, one line of output per input")]
struct Cli {
    #[arg(short, long, value_name = "FILE", num_args = 1.., required = true)]
    input: Vec<PathBuf>,

    #[arg(long, default_value_t = false)]
    cpu: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    koharu_ml::init().await?;
    let model = HayaiOcrV2_7::load(koharu_ml::device(cli.cpu)).await?;
    for input in cli.input {
        println!("{}", model.inference(&image::open(input)?)?);
    }
    Ok(())
}
