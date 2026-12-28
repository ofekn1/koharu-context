//! Send's runs and their run log, in the prototype's formats (`cfmt.schema`'s `ChapterTranslation`,
//! `CallRecord` and `CallLog`, `cfmt.runlog`, and `cfmt.storage`'s run folders), so the Python
//! harness reads them as its own.
//!
//! ```text
//! Series/<series>/runs/<variant>/<run id>/<series>-<chapter>.json                 the translation
//! Series/<series>/runs/<variant>/<run id>/calls/<series>-<chapter>/NNNN-<stage>.json  every call in full
//! ```
//!
//! That's the prototype's `data/eval/runs/` inside the series folder. A run here has no
//! `report.json`: scoring needs the labels, and the harness scores it.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    contract::{CallInputs, ChatRequest, Message, Validation},
    llm::{InputCorrection, estimate_message_tokens},
    series::Move,
};

pub const RUNS: &str = "runs";

/// How many of the latest runs on a model the estimate's correction is the mean of: enough to
/// smooth one odd chapter, few enough to follow a prompt change.
const CORRECTED_FROM: usize = 3;

/// Timestamps as pydantic writes them: RFC 3339 in UTC, to the microsecond.
mod timestamp {
    use chrono::{DateTime, SecondsFormat, Utc};
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(at: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&at.to_rfc3339_opts(SecondsFormat::Micros, true))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<DateTime<Utc>, D::Error> {
        let text = String::deserialize(deserializer)?;
        DateTime::parse_from_rfc3339(&text)
            .map(|at| at.with_timezone(&Utc))
            .map_err(serde::de::Error::custom)
    }
}

/// Now, to the microsecond: what a run file keeps of a time.
pub fn now() -> DateTime<Utc> {
    use chrono::SubsecRound as _;
    Utc::now().trunc_subsecs(6)
}

/// The run log's full record of one model call: exactly what was sent and received, and what it
/// cost. Saved the moment the call ends, so a crash or a budget stop still leaves a record.
#[derive(Clone, Debug, Serialize)]
pub struct CallLog {
    /// Set by the [`RunLog`]: `0003-translate`.
    pub id: Option<String>,
    pub stage: String,
    pub attempt: u32,
    #[serde(with = "timestamp")]
    pub started_at: DateTime<Utc>,
    pub prompt_id: String,
    pub prompt_version: String,
    /// A hash of the prompt's text, so an edit without a version bump still shows.
    pub prompt_sha: String,
    /// As requested.
    pub model: String,
    /// As OpenRouter reported it.
    pub served_model: Option<String>,
    pub provider: Option<String>,
    pub generation_id: Option<String>,
    /// Everything in the request but the messages.
    pub params: serde_json::Value,
    pub inputs: CallInputs,
    pub messages: Vec<Message>,
    /// The raw reply.
    pub output: Option<String>,
    pub finish_reason: Option<String>,
    pub validation: Option<Validation>,
    pub error: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    /// OpenRouter didn't report the cost, so it was worked out from the list price.
    pub cost_from_list_price: bool,
    pub seconds: Option<f64>,
}

impl CallLog {
    /// The log of a call about to be made: what's sent, and nothing back yet.
    pub fn new(request: &ChatRequest<'_>, params: serde_json::Value) -> Self {
        Self {
            id: None,
            stage: request.stage.to_owned(),
            attempt: request.attempt,
            started_at: now(),
            prompt_id: request.prompt.id.to_owned(),
            prompt_version: request.prompt.version.to_owned(),
            prompt_sha: request.prompt.sha(),
            model: request.model.to_owned(),
            served_model: None,
            provider: None,
            generation_id: None,
            params,
            inputs: request.inputs.clone(),
            messages: request.messages.to_vec(),
            output: None,
            finish_reason: None,
            validation: None,
            error: None,
            input_tokens: None,
            output_tokens: None,
            reasoning_tokens: None,
            cached_tokens: None,
            cost_usd: None,
            cost_from_list_price: false,
            seconds: None,
        }
    }
}

/// A call's summary, in the translation's `calls`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct CallRecord {
    pub stage: String,
    pub model: Option<String>,
    #[specta(type = Option<f64>)]
    pub input_tokens: Option<u64>,
    #[specta(type = Option<f64>)]
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub seconds: Option<f64>,
    /// The full [`CallLog`], in the run's `calls` folder.
    pub call_id: Option<String>,
    /// `<prompt id>@<version>`.
    pub prompt_version: Option<String>,
    /// 2 and up are retries under the output contract.
    #[serde(default = "first")]
    pub attempt: u32,
    /// Line IDs this call got no valid output for.
    pub failed_ids: Option<u32>,
}

fn first() -> u32 {
    1
}

/// Writes a call's [`CallLog`] where its run keeps it.
type SaveCall<'a> = Box<dyn FnMut(&CallLog) -> Result<()> + Send + 'a>;

/// The most characters of a provider's error the user is shown.
const LONGEST_ERROR: usize = 600;

pub struct RunLog<'a> {
    save: SaveCall<'a>,
    pub records: Vec<CallRecord>,
    /// Why the last call got no reply, for the user; None when it got one. A long message is cut
    /// here and whole in the call's log.
    pub error: Option<String>,
}

impl<'a> RunLog<'a> {
    pub fn new(save: impl FnMut(&CallLog) -> Result<()> + Send + 'a) -> Self {
        Self {
            save: Box::new(save),
            records: Vec::new(),
            error: None,
        }
    }

    pub fn add(&mut self, mut log: CallLog) -> Result<&CallRecord> {
        let id = format!("{:04}-{}", self.records.len() + 1, log.stage);
        log.id = Some(id.clone());
        (self.save)(&log)?;
        self.error = log
            .error
            .map(|error| match error.char_indices().nth(LONGEST_ERROR) {
                Some((end, _)) => format!("{}…", &error[..end]),
                None => error,
            });
        self.records.push(CallRecord {
            stage: log.stage,
            model: Some(log.model),
            input_tokens: log.input_tokens,
            output_tokens: log.output_tokens,
            cost_usd: log.cost_usd,
            seconds: log.seconds,
            call_id: Some(id),
            prompt_version: Some(format!("{}@{}", log.prompt_id, log.prompt_version)),
            attempt: log.attempt,
            failed_ids: log.validation.map(|validation| validation.failed() as u32),
        });
        Ok(self.records.last().expect("just pushed"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct BlockTranslation {
    /// The block's text content entity, where Koharu keeps its source and translation.
    pub id: String,
    pub translation: Option<String>,
    /// The line's Japanese as the run sent it, so a check can tell its English was made for Japanese
    /// that has changed since. None for a run that sent no Japanese of its own (stage 1's kept
    /// draft) and for every run made before Send recorded it: those can't be checked.
    pub source: Option<String>,
    // The prototype's fields for its other variants, kept so the file is the same model.
    pub speaker: Option<String>,
    pub speaker_confidence: Option<f64>,
    pub draft: Option<String>,
    pub review_error: Option<String>,
}

impl BlockTranslation {
    pub fn new(id: String, source: Option<String>, translation: Option<String>) -> Self {
        Self {
            id,
            translation,
            source,
            speaker: None,
            speaker_confidence: None,
            draft: None,
            review_error: None,
        }
    }
}

/// One chapter's translation by one run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct ChapterTranslation {
    pub variant: String,
    pub series: String,
    pub chapter: String,
    #[serde(with = "timestamp")]
    #[specta(type = String)]
    pub created_at: DateTime<Utc>,
    /// A list, not a map, so duplicate IDs stay visible.
    pub blocks: Vec<BlockTranslation>,
    #[serde(default)]
    pub calls: Vec<CallRecord>,
    pub wall_seconds: Option<f64>,
    #[serde(default)]
    pub uses_labels: Vec<String>,
    /// The IDs of the characters and terms the run sent, in the series' order. None for a run
    /// that sent all of them, as every run did before the Chapter tab could pick them.
    pub glossary: Option<Vec<String>>,
}

impl ChapterTranslation {
    pub fn cost_usd(&self) -> Option<f64> {
        let costs = self
            .calls
            .iter()
            .filter_map(|call| call.cost_usd)
            .collect::<Vec<_>>();
        (!costs.is_empty()).then(|| (costs.iter().sum::<f64>() * 1e6).round() / 1e6)
    }

    pub fn translated(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| block.translation.is_some())
            .count()
    }
}

/// The prototype's `storage.slug`, for a variant's folder.
fn slug(name: &str) -> String {
    let (mut out, mut replacing) = (String::new(), false);
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || "._-".contains(character) {
            out.push(character);
            replacing = false;
        } else if !replacing {
            out.push('-');
            replacing = true;
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        "variant".to_owned()
    } else {
        out.to_owned()
    }
}

/// A run's translation of a chapter with the run named `<variant>/<run id>`.
pub type NamedTranslation = (String, ChapterTranslation);

/// A series' runs folder.
#[derive(Clone, Debug)]
pub struct Runs {
    root: PathBuf,
}

impl Runs {
    pub fn new(series_dir: &Path) -> Self {
        Self {
            root: series_dir.join(RUNS),
        }
    }

    fn dir(&self, variant: &str) -> PathBuf {
        self.root.join(slug(variant))
    }

    /// A new run's ID, its folder made: the UTC time, with `-2`, `-3` and on for runs in the same
    /// second.
    pub fn new_run(&self, variant: &str) -> Result<String> {
        let base = Utc::now().format("%Y%m%d-%H%M%S").to_string();
        let (mut run_id, mut n) = (base.clone(), 1);
        while self.dir(variant).join(&run_id).exists() {
            n += 1;
            run_id = format!("{base}-{n}");
        }
        let dir = self.dir(variant).join(&run_id);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
        Ok(run_id)
    }

    /// Removes a run's folder if nothing was written to it, so a run that failed at once never
    /// becomes the newest.
    pub fn discard_if_empty(&self, variant: &str, run_id: &str) {
        let _ = std::fs::remove_dir(self.dir(variant).join(run_id));
    }

    /// The variant's run IDs, oldest first.
    pub fn list(&self, variant: &str) -> Result<Vec<String>> {
        let dir = self.dir(variant);
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut runs = std::fs::read_dir(&dir)
            .with_context(|| format!("failed to read {}", dir.display()))?
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect::<Vec<_>>();
        runs.sort();
        Ok(runs)
    }

    fn translation_path(
        &self,
        variant: &str,
        run_id: &str,
        series: &str,
        chapter: &str,
    ) -> PathBuf {
        self.dir(variant)
            .join(run_id)
            .join(format!("{series}-{chapter}.json"))
    }

    pub fn calls_dir(&self, variant: &str, run_id: &str, series: &str, chapter: &str) -> PathBuf {
        self.dir(variant)
            .join(run_id)
            .join("calls")
            .join(format!("{series}-{chapter}"))
    }

    pub fn has_translation(
        &self,
        variant: &str,
        run_id: &str,
        series: &str,
        chapter: &str,
    ) -> bool {
        self.translation_path(variant, run_id, series, chapter)
            .is_file()
    }

    /// Every run that translated the chapter, of any variant, each as `<variant>/<run id>` with its
    /// translation, newest first. A folder is named by its variant's slug, which a slug never
    /// changes, so the variant itself is read from the run's own file. A run whose file doesn't
    /// load is left out and named, with why, in the second list, so it hides no other run.
    pub fn all_of_chapter(
        &self,
        series: &str,
        chapter: &str,
    ) -> Result<(Vec<NamedTranslation>, Vec<String>)> {
        let (mut out, mut unreadable) = (Vec::new(), Vec::new());
        for (slugged, run_id) in self.chapter_runs(series, chapter)? {
            match self.load(&slugged, &run_id, series, chapter) {
                Ok(translation) => {
                    out.push((format!("{}/{run_id}", translation.variant), translation));
                }
                Err(error) => unreadable.push(format!("{slugged}/{run_id}: {error:#}")),
            }
        }
        out.sort_by_key(|(_, translation)| std::cmp::Reverse(translation.created_at));
        Ok((out, unreadable))
    }

    /// Every run, of any variant, as its folder's slug and its ID. A run may hold several chapters.
    pub fn all(&self) -> Result<Vec<(String, String)>> {
        if !self.root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let folders = std::fs::read_dir(&self.root)
            .with_context(|| format!("failed to read {}", self.root.display()))?;
        for folder in folders.filter_map(|entry| entry.ok()) {
            let Ok(slugged) = folder.file_name().into_string() else {
                continue;
            };
            for run_id in self.list(&slugged)? {
                out.push((slugged.clone(), run_id));
            }
        }
        Ok(out)
    }

    /// The runs that translated the chapter, of any variant, as [`Runs::all`] names them.
    pub fn chapter_runs(&self, series: &str, chapter: &str) -> Result<Vec<(String, String)>> {
        let mut runs = self.all()?;
        runs.retain(|(slugged, run_id)| self.has_translation(slugged, run_id, series, chapter));
        Ok(runs)
    }

    /// Moves the chapter's translations and call logs to the Recycle Bin, and removes a run folder
    /// they leave empty. A run's other chapters stay.
    pub fn trash_chapter(&self, series: &str, chapter: &str) -> Result<()> {
        for (slugged, run_id) in self.chapter_runs(series, chapter)? {
            let calls = self.calls_dir(&slugged, &run_id, series, chapter);
            let mut files = vec![self.translation_path(&slugged, &run_id, series, chapter)];
            if calls.is_dir() {
                files.push(calls);
            }
            trash::delete_all(&files).with_context(|| {
                format!("failed to move {chapter}'s run {run_id} to the Recycle Bin")
            })?;
            let run = self.dir(&slugged).join(&run_id);
            std::fs::remove_dir(run.join("calls")).ok();
            std::fs::remove_dir(&run).ok();
        }
        Ok(())
    }

    /// Each run's translation of the chapter and its call logs, as a rename from `from` to `to`
    /// moves them. A run's other chapters stay.
    pub fn renames(&self, series: &str, from: &str, to: &str) -> Result<Vec<Move>> {
        let mut moves = Vec::new();
        for (slugged, run_id) in self.chapter_runs(series, from)? {
            moves.push(Move {
                from: self.translation_path(&slugged, &run_id, series, from),
                to: self.translation_path(&slugged, &run_id, series, to),
                names_chapter: true,
            });
            // The harness's judge writes its scores for the chapter beside the call logs.
            let judge = self.dir(&slugged).join(&run_id).join("judge");
            for (from_dir, to_dir) in [
                (
                    self.calls_dir(&slugged, &run_id, series, from),
                    self.calls_dir(&slugged, &run_id, series, to),
                ),
                (
                    judge.join(format!("{series}-{from}")),
                    judge.join(format!("{series}-{to}")),
                ),
            ] {
                if from_dir.is_dir() {
                    moves.push(Move {
                        from: from_dir,
                        to: to_dir,
                        names_chapter: false,
                    });
                }
            }
        }
        Ok(moves)
    }

    /// Every run of `variant` that translated the chapter, newest first.
    pub fn of_chapter(&self, variant: &str, series: &str, chapter: &str) -> Result<Vec<String>> {
        let mut runs = self.list(variant)?;
        runs.retain(|run_id| self.has_translation(variant, run_id, series, chapter));
        runs.reverse();
        Ok(runs)
    }

    pub fn load(
        &self,
        variant: &str,
        run_id: &str,
        series: &str,
        chapter: &str,
    ) -> Result<ChapterTranslation> {
        let path = self.translation_path(variant, run_id, series, chapter);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("{} is invalid", path.display()))
    }

    pub fn save(&self, run_id: &str, translation: &ChapterTranslation) -> Result<PathBuf> {
        let path = self.translation_path(
            &translation.variant,
            run_id,
            &translation.series,
            &translation.chapter,
        );
        write_json(&path, translation)?;
        Ok(path)
    }

    /// How far the rough input count was off on the last [`CORRECTED_FROM`] runs on `model`: each
    /// run's first translate call per chapter, its real input tokens over the count of the prompt it
    /// saved. Only first calls, since the estimate is for one call before retries. A call file that
    /// doesn't load is left out rather than failing the estimate.
    pub fn input_correction(&self, model: &str) -> Result<Option<InputCorrection>> {
        #[derive(Deserialize)]
        struct FirstCall {
            stage: String,
            model: String,
            messages: Vec<Message>,
            input_tokens: Option<u64>,
        }
        let mut ratios = Vec::new();
        for (slugged, run_id) in self.all()? {
            let calls = self.dir(&slugged).join(&run_id).join("calls");
            let Ok(chapters) = std::fs::read_dir(&calls) else {
                continue;
            };
            for chapter in chapters.filter_map(|entry| entry.ok()) {
                let Some(call) = std::fs::read_dir(chapter.path())
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry.ok())
                    .find(|entry| entry.file_name().to_string_lossy().starts_with("0001-"))
                else {
                    continue;
                };
                let Some(call) = std::fs::read_to_string(call.path())
                    .ok()
                    .and_then(|text| serde_json::from_str::<FirstCall>(&text).ok())
                else {
                    continue;
                };
                if call.stage == "translate"
                    && call.model == model
                    && let Some(real) = call.input_tokens
                {
                    let counted = estimate_message_tokens(&call.messages);
                    ratios.push((run_id.clone(), real as f64 / counted as f64));
                }
            }
        }
        ratios.sort_by(|a, b| a.0.cmp(&b.0));
        let last = &ratios[ratios.len().saturating_sub(CORRECTED_FROM)..];
        Ok((!last.is_empty()).then(|| InputCorrection {
            factor: last.iter().map(|(_, ratio)| ratio).sum::<f64>() / last.len() as f64,
            runs: last.len() as u64,
        }))
    }

    pub fn save_call_log(
        &self,
        variant: &str,
        run_id: &str,
        series: &str,
        chapter: &str,
        log: &CallLog,
    ) -> Result<()> {
        let Some(id) = &log.id else {
            bail!("a call log needs an id before it's saved");
        };
        write_json(
            &self
                .calls_dir(variant, run_id, series, chapter)
                .join(format!("{id}.json")),
            log,
        )
    }
}

/// `<variant>/<run id>`, as the prototype names runs, split back.
pub fn split_ref(reference: &str) -> Result<(&str, &str)> {
    let (variant, run_id) = reference
        .rsplit_once('/')
        .with_context(|| format!("{reference:?} isn't <variant>/<run id>"))?;
    let digits =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = run_id.splitn(3, '-');
    let valid = parts.next().is_some_and(|date| digits(date, 8))
        && parts.next().is_some_and(|time| digits(time, 6))
        && parts
            .next()
            .is_none_or(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if variant.is_empty() || !valid {
        bail!("{reference:?} isn't <variant>/<run id>");
    }
    Ok((variant, run_id))
}

/// Writes atomically, with pydantic's indent of 2 and a final newline.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let dir = path.parent().context("a run file has a folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let text = serde_json::to_string_pretty(value)? + "\n";
    let mut file = tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("failed to write in {}", dir.display()))?;
    file.write_all(text.as_bytes())?;
    file.persist(path)
        .with_context(|| format!("failed to save {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A first call whose prompt counts as 101 tokens: 336 ASCII characters are 96, plus 1, plus 4
    /// for the message.
    fn call(runs: &Runs, run_id: &str, chapter: &str, stage: &str, model: &str, real: u64) {
        let messages = [json!({"role": "user", "content": "a".repeat(336)})];
        let log =
            json!({"stage": stage, "model": model, "messages": messages, "input_tokens": real});
        let dir = runs.calls_dir("send", run_id, "example", chapter);
        write_json(&dir.join(format!("0001-{stage}.json")), &log).unwrap();
    }

    #[test]
    fn the_correction_is_the_mean_of_the_last_runs_on_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let runs = Runs::new(dir.path());
        assert_eq!(runs.input_correction("sonnet").unwrap(), None);

        call(
            &runs,
            "20261022-080855",
            "ch03",
            "translate",
            "sonnet",
            1010,
        );
        call(&runs, "20261024-131311", "ch04", "translate", "sonnet", 202);
        call(&runs, "20261025-100000", "ch05", "translate", "gemma", 101);
        call(&runs, "20261026-100000", "ch05", "judge", "sonnet", 101);
        call(&runs, "20261108-165933", "ch04", "translate", "sonnet", 303);
        call(&runs, "20261109-100000", "ch06", "translate", "sonnet", 404);

        // The oldest Sonnet run (10x) is past the last three, and Gemma's and the judge's don't count.
        let correction = runs.input_correction("sonnet").unwrap().unwrap();
        assert_eq!(correction.runs, 3);
        assert!((correction.factor - 3.0).abs() < 1e-9);
        assert_eq!(correction.apply(1000), 3000);
        assert_eq!(runs.input_correction("gemma").unwrap().unwrap().factor, 1.0);
    }
}
