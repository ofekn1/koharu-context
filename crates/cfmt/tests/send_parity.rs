//! Send against the prototype, on a made-up chapter: `fixtures/send_parity.json` is what the
//! prototype's own `send` variant made of it (`fixtures/send_parity.py` writes it), and what each
//! of the other three variants the two switches pick sends. The prompts have to match character
//! for character, and the output contract has to parse, validate and retry the same way.

use std::collections::BTreeMap;

use cfmt::{
    contract::Prompt,
    contract::{
        Chat, ChatRequest, ChatResult, Line, REASONING_ROOM, describe_problems,
        expected_output_tokens, max_tokens_for, parse_reply_for, render_lines, translate_lines,
        validate,
    },
    llm::estimate_message_tokens,
    runs::{CallLog, RunLog},
    send::{self, Chapter, ChapterBlock},
    series::Series,
    tags::Tags,
};
use koharu_scene::EntityId;
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/send_parity.json")).unwrap()
}

/// Send's own prompt, with both switches as they start: `send`.
fn prompt() -> &'static Prompt {
    &send::PROMPTS[0]
}

fn chapter(fixture: &Value) -> (Series, Chapter) {
    chapter_with(fixture, true)
}

fn chapter_with(fixture: &Value, whos_who: bool) -> (Series, Chapter) {
    let series = Series::from_json(&fixture["series"].to_string()).unwrap();
    let blocks = fixture["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| ChapterBlock {
            layer: EntityId::new(),
            content: serde_json::from_value(block["id"].clone()).unwrap(),
            page: block["page"].as_u64().unwrap() as u32,
            source: block["source"].as_str().unwrap().to_owned(),
            held: None,
            tags: serde_json::from_value::<Tags>(block["tags"].clone()).unwrap(),
        })
        .collect::<Vec<_>>();
    let glossary = series.ids().cloned().collect();
    let chapter = Chapter::new(
        &series,
        &glossary,
        fixture["chapter"].as_str().unwrap(),
        &blocks,
        whos_who,
    );
    (series, chapter)
}

fn line_json(line: &Line) -> Value {
    json!({"id": line.id, "block_id": line.block_id, "page": line.page, "text": line.text, "tag": line.tag})
}

#[test]
fn each_of_the_switches_four_combinations_matches_its_variant() {
    for (whos_who, series_text) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut fixture = fixture();
        fixture["series"]["send_series_text"] = json!(series_text);
        let (_, chapter) = chapter_with(&fixture, whos_who);
        let key = format!(
            "{},{}",
            if whos_who { "on" } else { "off" },
            if series_text { "on" } else { "off" }
        );
        let expected = &fixture["switches"][&key];
        let prompt = chapter.prompt;
        assert_eq!(chapter.kind, expected["variant"], "{key}");
        assert_eq!(prompt.id, expected["prompt"]["id"], "{key}");
        assert_eq!(prompt.version, expected["prompt"]["version"], "{key}");
        assert_eq!(prompt.system, expected["prompt"]["system"], "{key}");
        assert_eq!(prompt.repair, expected["prompt"]["repair"], "{key}");
        assert_eq!(prompt.sha(), expected["prompt"]["sha"], "{key}");
        assert_eq!(
            chapter.lines.iter().map(line_json).collect::<Vec<_>>(),
            expected["lines"].as_array().unwrap().clone(),
            "{key}"
        );
        assert_eq!(chapter.user, expected["user"], "{key}");
        assert_eq!(
            json!(prompt.opening(&chapter.user)),
            expected["messages"],
            "{key}"
        );
    }
}

#[test]
fn the_prompt_matches_the_prototype_character_for_character() {
    let fixture = fixture();
    let (series, chapter) = chapter(&fixture);
    let expected = &fixture["prompt"];
    assert_eq!(prompt().id, expected["id"]);
    assert_eq!(prompt().version, expected["version"]);
    assert_eq!(prompt().system, expected["system"]);
    assert_eq!(prompt().repair, expected["repair"]);
    assert_eq!(prompt().sha(), expected["sha"]);

    assert_eq!(json!(send::english_names(&series)), fixture["names"]);
    assert_eq!(send::series_notes(&series), fixture["series_notes"]);
    assert_eq!(
        chapter.lines.iter().map(line_json).collect::<Vec<_>>(),
        fixture["lines"].as_array().unwrap().clone()
    );
    assert_eq!(chapter.user, fixture["user"]);
    assert_eq!(json!(prompt().opening(&chapter.user)), fixture["messages"]);
    assert_eq!(json!({"pages": chapter.pages}), fixture["inputs"]);

    let estimate = &fixture["estimate"];
    assert_eq!(
        estimate_message_tokens(&prompt().opening(&chapter.user)),
        estimate["input_tokens"]
    );
    assert_eq!(
        expected_output_tokens(&chapter.lines),
        estimate["expected_output_tokens"]
    );
    assert_eq!(
        max_tokens_for(&chapter.lines) + REASONING_ROOM,
        estimate["max_tokens"]
    );
}

#[test]
fn the_contract_reads_replies_as_the_prototype_does() {
    let fixture = fixture();
    let (_, chapter) = chapter(&fixture);
    let by_id = chapter
        .lines
        .iter()
        .map(|line| (line.id.as_str(), line))
        .collect::<BTreeMap<_, _>>();
    for case in fixture["replies"].as_array().unwrap() {
        let asked = case["asked"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| by_id[id.as_str().unwrap()].clone())
            .collect::<Vec<_>>();
        let text = case["text"].as_str();
        let (parse, pairs) = parse_reply_for(&asked, text);
        assert_eq!(json!(parse), case["parse"], "{text:?}");
        let pairs_json = pairs
            .iter()
            .map(|(key, value)| json!([key, value]))
            .collect::<Vec<_>>();
        assert_eq!(json!(pairs_json), case["pairs"], "{text:?}");
        let (accepted, held, validation) = validate(&asked, parse, &pairs);
        assert_eq!(json!(accepted), case["accepted"], "{text:?}");
        // The prototype accepts English that still holds Japanese, where the fork asks for it
        // again. No reply here has any, so the fork's own list is the one thing it adds.
        assert!(held.is_empty(), "{text:?}");
        let mut expected = case["validation"].clone();
        expected["japanese"] = json!([]);
        assert_eq!(json!(validation), expected, "{text:?}");
        let problems = describe_problems(&validation);
        assert_eq!(problems, case["problems"], "{text:?}");
        let pending = asked
            .into_iter()
            .filter(|line| !accepted.contains_key(&line.id))
            .collect::<Vec<_>>();
        assert_eq!(
            prompt().repair(&problems, &render_lines(&pending)),
            case["repair"],
            "{text:?}"
        );
    }
}

/// Gives back the replies in turn, and records what each call asked for, as the fixture's does.
struct FakeChat {
    replies: Vec<Option<String>>,
    calls: Vec<Value>,
}

impl Chat for FakeChat {
    async fn chat(&mut self, request: ChatRequest<'_>) -> anyhow::Result<ChatResult> {
        let text = self.replies.remove(0);
        self.calls.push(json!({
            "messages": request.messages,
            "expected_output_tokens": request.expected_output_tokens,
            "max_tokens": request.max_tokens,
            "inputs": request.inputs,
            "attempt": request.attempt,
            "stage": request.stage,
        }));
        Ok(ChatResult {
            log: call_log(&request, text.clone()),
            text,
        })
    }
}

fn call_log(request: &ChatRequest<'_>, text: Option<String>) -> CallLog {
    let mut log = CallLog::new(request, json!({}));
    log.error = text.is_none().then(|| "OpenRouter 503".to_owned());
    log.output = text;
    log
}

#[tokio::test]
async fn a_pass_retries_as_the_prototype_does() {
    let fixture = fixture();
    let (_, chapter) = chapter(&fixture);
    let pass = &fixture["pass"];
    let mut fake = FakeChat {
        replies: serde_json::from_value(pass["replies"].clone()).unwrap(),
        calls: Vec::new(),
    };
    let mut run_log = RunLog::new(|_| Ok(()));
    let out = translate_lines(
        &mut fake,
        (send::MODEL, None),
        prompt(),
        &chapter.lines,
        &chapter.user,
        (&chapter.series, &chapter.chapter, &chapter.pages),
        &mut run_log,
    )
    .await
    .unwrap();
    assert_eq!(json!(fake.calls), pass["calls"]);
    assert_eq!(json!(out), pass["out"]);
    assert_eq!(json!(run_log.records), pass["records"]);
}
