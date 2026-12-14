//! The MCP server: Koharu's tools for any agent harness on the PC (Claude Code, LM
//! Studio), inside the running app, so a change shows on the canvas at once and can be undone.
//!
//! It's off until the user turns it on in Settings, listens on `127.0.0.1` only, refuses any request
//! without its token or with an `Origin` (a web page), and stops at once when turned off, a
//! pipeline run included. The tools are upstream's Agent tab tools, called through
//! [`KoharuHost`] so a release that changes them brings the change in, plus the fork's chapter
//! tools. Each group file owns its tools: `editing` (the pages and blocks), `chapters`, `pipeline`,
//! `checks` (suspect lines, a second OCR engine's reading, and flags for the user), `tags` (stage 2's
//! tags).
//! Every change is recorded in the chapter's history as the agent's, with the tool, its arguments
//! and the agent's reason, and a call that committed ends with a note of how it ended.

mod chapters;
mod checks;
mod editing;
mod pipeline;
mod tags;

use std::{net::Ipv4Addr, sync::Arc};

use anyhow::{Context as _, Result};
use axum::{
    extract::Request,
    http::{StatusCode, header},
    middleware::Next,
    response::Response,
};
use koharu_agent::{Control, Invocation};
use koharu_secrets::ExposeSecret as _;
use parking_lot::Mutex;
use rmcp::{
    ErrorData as McpError, Peer, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        Tool, ToolAnnotations,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use specta::Type;
use tauri::{AppHandle, Manager as _, State};
use tauri_runtime_cef::CefRuntime;
use tokio_util::sync::CancellationToken;

use super::{
    ChannelExt as _, Error,
    agent::host::KoharuHost,
    lifecycle::ProjectChannel,
    processing,
    project::{CurrentProject, Project},
};
use koharu_scene::{Actor, Cause, EntityId, Outcome as HistoryOutcome, RunId, Snapshot};

/// The Credential Manager entry for the token, beside the API keys.
const TOKEN: &str = "mcp-token";
/// Never the debug endpoint's 4000.
const DEFAULT_PORT: u16 = 4100;

/// What the server tells every agent when it connects: the basics only. How to do a job lives in
/// the harness, as a skill or a system prompt (the user's call).
const INSTRUCTIONS: &str = "\
Koharu is a manga translation editor; you work in the window the user is looking at. \
One chapter is open at a time: open_chapter changes what the user sees. \
Pages and text blocks (elements) have IDs; use them exactly as given. \
read_chapter lists the open chapter's blocks in reading order, the order Send translates them in, \
compactly: start there rather than inspect_project, which is the whole project with its typography. \
read_chapter and read_send_warnings read another chapter too, given its series and chapter, without opening it; \
find_text searches a series' chapters for a word. \
Each block's number is its place on its page, as view_page draws it with boxes=true; \
find_order_guesses lists the pages where Detect's order was a guess, the only ones to view when \
checking reading order; set_reading_order changes a page's order. \
read_send_warnings lists what the Send panel warns the user about before a Send. \
A block's tags are its type (dialogue, narration, sfx, not_text and so on), and optionally its speaker, \
who it is spoken to and who it talks about; set_tags sets them. 'japanese_by' and 'english_by' say who wrote a text: \
user, ocr, koharu (stage 1's rough translate), send, or agent (you). \
Every change is one undo step, which the user can undo with Ctrl+Z. \
A block's 'flags' are Koharu's own doubts; 'flagged' lists the flags raised for the user, flag_lines' among them. \
Give every change a short reason: it goes in the chapter's history for the user. \
A whole chapter's read_chapter can be larger than a tool result: read a few pages at a time. \
Each chapter keeps its history, the user's changes and agents' alike: chapter_history lists it. \
Before you edit a chapter you worked on before, call changes_since with the revision your last visit \
ended at (read_chapter's 'revision', or changes_since's 'head'), to see what the user changed since, \
and keep his fixes. Remember the revision you end at for the next visit.";

/// The most lines one call reads, writes, flags or tags.
pub(super) const MOST_LINES: usize = 200;

/// The lines of `layers`, each as read_chapter shows it with its page: what a call that changes
/// lines answers with.
pub(super) fn read_lines(snapshot: &Snapshot, layers: &[EntityId]) -> Result<Vec<Value>> {
    Ok(cfmt::agent::read(snapshot, &[])?
        .into_iter()
        .flat_map(|page| {
            let label = page.label;
            page.lines
                .into_iter()
                .filter(|line| layers.contains(&line.id))
                .map(move |line| json!({ "page_label": label, "line": line }))
        })
        .collect())
}

/// The tool groups the user can turn off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Group {
    PageEditing,
    Chapters,
    Pipeline,
    Checks,
    Tags,
}

/// What a tool does, for its MCP annotations, read-only mode and the log.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Read,
    /// Opens a chapter: it changes what the user sees, not a chapter, so read-only allows it.
    Opens,
    /// Frees memory: it changes no chapter, so read-only allows it and it takes no reason for a
    /// chapter's history, but it isn't marked read-only, since it unloads the user's model in LM
    /// Studio or Ollama too.
    Frees,
    Change,
    /// A change that deletes (the user's call: kept, marked so a harness asks first).
    Destroys,
}

impl Kind {
    fn changes(self) -> bool {
        matches!(self, Self::Change | Self::Destroys)
    }
}

/// A tool as the server lists it.
pub(super) struct Definition {
    pub name: &'static str,
    pub group: Group,
    pub kind: Kind,
    pub description: String,
    pub schema: Value,
}

/// What a tool did.
pub(super) struct Outcome {
    pub invocation: Invocation,
    /// A pipeline run stopped before the end, by the harness, the user's Stop or the server stopping.
    pub stopped: bool,
}

impl From<Invocation> for Outcome {
    fn from(invocation: Invocation) -> Self {
        Self {
            invocation,
            stopped: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(default)]
pub struct McpSettings {
    pub enabled: bool,
    pub port: u16,
    /// Lists only the tools that change nothing.
    pub read_only: bool,
    pub page_editing: bool,
    pub chapters: bool,
    pub pipeline: bool,
    pub checks: bool,
    pub tags: bool,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            read_only: false,
            page_editing: true,
            chapters: true,
            pipeline: true,
            checks: true,
            tags: true,
        }
    }
}

impl McpSettings {
    fn config() -> Result<koharu_config::Config<Self>> {
        koharu_config::load("mcp")
    }

    fn load() -> Result<Self> {
        Ok(Self::config()?.read()?.clone())
    }

    fn allows(&self, definition: &Definition) -> bool {
        let group = match definition.group {
            Group::PageEditing => self.page_editing,
            Group::Chapters => self.chapters,
            Group::Pipeline => self.pipeline,
            Group::Checks => self.checks,
            Group::Tags => self.tags,
        };
        group && !(self.read_only && definition.kind.changes())
    }
}

/// Settings' MCP section: the settings, whether the server runs, and what to paste into a harness.
#[derive(Clone, Debug, Serialize, Type)]
pub struct McpStatus {
    pub settings: McpSettings,
    pub running: bool,
    /// Why it isn't running though it's on, such as the port being taken.
    pub error: Option<String>,
    /// The command that adds Koharu to Claude Code, token included. None until a token exists.
    pub claude_code: Option<String>,
    /// The entry for LM Studio's `mcp.json`.
    pub lm_studio: Option<String>,
}

struct Running {
    stop: CancellationToken,
    port: u16,
}

/// The server's state, managed by the app.
pub(crate) struct McpServer {
    shared: Arc<Shared>,
    running: tokio::sync::Mutex<Option<Running>>,
    error: Mutex<Option<String>>,
}

struct Shared {
    handle: AppHandle<CefRuntime>,
    host: KoharuHost,
    /// Every harness that listed the tools, told when the list changes.
    peers: Mutex<Vec<Peer<RoleServer>>>,
}

impl McpServer {
    pub(crate) fn new(handle: AppHandle<CefRuntime>) -> Self {
        Self {
            shared: Arc::new(Shared {
                host: KoharuHost::new(handle.clone()),
                handle,
                peers: Mutex::new(Vec::new()),
            }),
            running: tokio::sync::Mutex::new(None),
            error: Mutex::new(None),
        }
    }

    /// Starts the server if it's on and not running, or stops it if it's off, or restarts it on a
    /// new port. A start that fails (the port taken) is kept for Settings to show.
    pub(crate) async fn apply(&self) -> Result<()> {
        let settings = McpSettings::load()?;
        let mut running = self.running.lock().await;
        if running
            .as_ref()
            .is_some_and(|running| !settings.enabled || running.port != settings.port)
        {
            stop(&mut running, &self.shared);
        }
        *self.error.lock() = None;
        if settings.enabled && running.is_none() {
            match self.start(settings.port).await {
                Ok(started) => *running = Some(started),
                Err(error) => {
                    tracing::warn!("the MCP server didn't start: {error:#}");
                    *self.error.lock() = Some(format!("{error:#}"));
                }
            }
        }
        Ok(())
    }

    /// Stops the server, closing every connection and stopping a run the agent started.
    pub(crate) fn shutdown(&self) {
        if let Ok(mut running) = self.running.try_lock() {
            stop(&mut running, &self.shared);
        }
    }

    async fn start(&self, port: u16) -> Result<Running> {
        let token = token(true)?.context("the MCP server has no token")?;
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .with_context(|| format!("port {port} is taken: pick another in Settings"))?;
        let stop = CancellationToken::new();
        // rmcp checks the `Host` against the loopback names, so a page can't reach the server
        // through a renamed address, and refuses any request with an `Origin`, which every web
        // page sends and a harness doesn't.
        let config = StreamableHttpServerConfig::default()
            .enforce_origin_validation()
            .with_cancellation_token(stop.child_token());
        let shared = self.shared.clone();
        let service: StreamableHttpService<Koharu, LocalSessionManager> =
            StreamableHttpService::new(
                {
                    let stop = stop.clone();
                    move || {
                        Ok(Koharu {
                            shared: shared.clone(),
                            stop: stop.clone(),
                        })
                    }
                },
                Arc::new(LocalSessionManager::default()),
                config,
            );
        let router =
            axum::Router::new()
                .nest_service("/mcp", service)
                .layer(axum::middleware::from_fn(move |request, next| {
                    authorize(token.clone(), request, next)
                }));
        let serving = stop.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = axum::serve(listener, router)
                .with_graceful_shutdown(async move { serving.cancelled_owned().await })
                .await
            {
                tracing::warn!("the MCP server stopped: {error}");
            }
        });
        tracing::info!("the MCP server listens on 127.0.0.1:{port}");
        Ok(Running { stop, port })
    }

    fn status(&self, running: bool) -> Result<McpStatus> {
        let settings = McpSettings::load()?;
        let token = token(false)?;
        let url = format!("http://127.0.0.1:{}/mcp", settings.port);
        Ok(McpStatus {
            running,
            error: self.error.lock().clone(),
            claude_code: token.as_ref().map(|token| {
                format!(
                    "claude mcp add --transport http koharu {url} --header \"Authorization: Bearer {token}\""
                )
            }),
            lm_studio: token.as_ref().map(|token| {
                serde_json::to_string_pretty(&json!({
                    "koharu": { "url": url, "headers": { "Authorization": format!("Bearer {token}") } }
                }))
                .expect("the LM Studio entry serializes")
            }),
            settings,
        })
    }

    /// Tells every harness the tool list changed, after read-only or a group was switched.
    async fn tools_changed(&self) {
        let peers = self.shared.peers.lock().clone();
        let mut kept = Vec::new();
        for peer in peers {
            if peer.notify_tool_list_changed().await.is_ok() {
                kept.push(peer);
            }
        }
        *self.shared.peers.lock() = kept;
    }
}

fn stop(running: &mut Option<Running>, shared: &Shared) {
    if let Some(running) = running.take() {
        running.stop.cancel();
        shared.peers.lock().clear();
        tracing::info!("the MCP server stopped");
    }
}

/// The token, made at random the first time with `create`.
fn token(create: bool) -> Result<Option<String>> {
    if let Some(token) = koharu_secrets::get(TOKEN)?
        && !token.expose_secret().is_empty()
    {
        return Ok(Some(token.expose_secret().to_owned()));
    }
    if !create {
        return Ok(None);
    }
    let token = new_token();
    koharu_secrets::set(TOKEN, &token.as_str().into())?;
    Ok(Some(token))
}

fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

async fn authorize(token: String, request: Request, next: Next) -> Response {
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if presented != Some(token.as_str()) {
        return Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .body(
                "Koharu's MCP server needs its token: copy the command from Koharu's Settings"
                    .into(),
            )
            .expect("the refusal is a valid response");
    }
    next.run(request).await
}

/// One harness connection's handler.
#[derive(Clone)]
struct Koharu {
    shared: Arc<Shared>,
    stop: CancellationToken,
}

impl Koharu {
    fn definitions(&self) -> Vec<Definition> {
        let mut definitions = editing::definitions(&self.shared.host);
        definitions.extend(chapters::definitions());
        definitions.extend(pipeline::definitions());
        definitions.extend(checks::definitions());
        definitions.extend(tags::definitions());
        definitions
    }

    async fn call(
        &self,
        name: &str,
        mut arguments: JsonObject,
        context: &RequestContext<RoleServer>,
    ) -> Result<CallToolResult> {
        let definitions = self.definitions();
        let definition = definitions
            .iter()
            .find(|definition| definition.name == name)
            .with_context(|| format!("Koharu has no tool {name}"))?;
        anyhow::ensure!(
            McpSettings::load()?.allows(definition),
            "{name} is turned off in Koharu's settings"
        );
        let handle = &self.shared.handle;
        anyhow::ensure!(
            handle.try_state::<koharu_pipeline::Pipeline>().is_some(),
            "Koharu is still starting: try again in a moment"
        );
        let reason = match arguments.remove("reason") {
            Some(Value::String(reason)) => Some(reason),
            _ => None,
        };
        let client = context.peer.peer_info().map_or_else(
            || "an MCP client".to_owned(),
            |info| info.client_info.name.clone(),
        );
        let run = RunId::new();
        let cause = Cause::new(Actor::Agent { client }, name)
            .with_reason(reason)
            .with_detail(Some(Value::Object(arguments.clone()).to_string()))
            .in_run(run);
        // A call stops when the harness cancels it, or the server is turned off.
        let control = Control::default();
        let watcher = tauri::async_runtime::spawn({
            let control = control.clone();
            let cancelled = context.ct.clone();
            let stop = self.stop.clone();
            async move {
                tokio::select! {
                    () = cancelled.cancelled() => {}
                    () = stop.cancelled() => {}
                }
                control.cancel();
            }
        });
        let before = revision(handle).await;
        let outcome = match definition.group {
            Group::Chapters => chapters::call(handle, &self.shared.host, name, arguments).await,
            Group::Pipeline => {
                pipeline::call(handle, name, arguments, &control, context, &cause).await
            }
            Group::Checks => checks::call(handle, name, arguments, &control, &cause).await,
            Group::Tags => tags::call(handle, name, arguments, &cause).await,
            Group::PageEditing => {
                editing::call(handle, &self.shared.host, name, arguments, &control, &cause).await
            }
        };
        watcher.abort();
        let after = revision(handle).await;
        // The window refreshes its pages and canvas when the project channel speaks, as it does
        // after its own edits; a change from here would otherwise stay unseen until a page turn.
        // A stopped or failed run may have committed some pages, so this follows the revision.
        if definition.kind != Kind::Opens && after != before {
            publish_project(handle).await;
        }
        // A call that committed ends with a note of how it ended, so a stopped or failed run's
        // finished pages are on record as such.
        if definition.kind.changes() && after != before {
            let (outcome, error) = match &outcome {
                Ok(outcome) if outcome.stopped => (HistoryOutcome::Stopped, None),
                Ok(_) => (HistoryOutcome::Finished, None),
                Err(error) => (HistoryOutcome::Failed, Some(format!("{error:#}"))),
            };
            processing::note_run_end(handle, run, outcome, error).await;
        }
        let outcome = outcome?;
        Ok(result(outcome.invocation))
    }
}

async fn publish_project(handle: &AppHandle<CefRuntime>) {
    let info = {
        let current = handle.state::<CurrentProject>();
        let current = current.project.lock().await;
        current.as_ref().map(Project::info)
    };
    handle.state::<ProjectChannel>().channel.publish(info);
}

async fn revision(handle: &AppHandle<CefRuntime>) -> Option<u64> {
    let current = handle.state::<CurrentProject>();
    let current = current.project.lock().await;
    current
        .as_ref()
        .map(|project| project.info().revision.get())
}

/// An invocation as MCP content: its value as JSON, then its images.
fn result(invocation: Invocation) -> CallToolResult {
    let mut content = vec![ContentBlock::text(invocation.value.to_string())];
    for image in invocation.images {
        if let Some((mime, data)) = image
            .data_url
            .strip_prefix("data:")
            .and_then(|rest| rest.split_once(";base64,"))
        {
            content.push(ContentBlock::text(image.label));
            content.push(ContentBlock::image(data, mime));
        }
    }
    CallToolResult::success(content)
}

impl ServerHandler for Koharu {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
        .with_server_info(Implementation::new("koharu", env!("CARGO_PKG_VERSION")))
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        self.shared.peers.lock().push(context.peer.clone());
        let settings = McpSettings::load().map_err(internal)?;
        let tools = self
            .definitions()
            .into_iter()
            .filter(|definition| settings.allows(definition))
            .map(tool)
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let arguments = request.arguments.unwrap_or_default();
        Ok(match self.call(&request.name, arguments, &context).await {
            Ok(result) => result,
            // A tool's failure goes to the model, which can act on it, not to the harness.
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))]),
        }
        .into())
    }
}

fn internal(error: anyhow::Error) -> McpError {
    McpError::internal_error(format!("{error:#}"), None)
}

/// A definition as MCP lists it. A change tool takes an optional reason for the chapter's history,
/// added here so upstream's schemas aren't edited.
fn tool(definition: Definition) -> Tool {
    let mut schema = match definition.schema {
        Value::Object(schema) => schema,
        _ => JsonObject::new(),
    };
    schema.remove("$schema");
    schema.remove("title");
    schema.entry("type").or_insert_with(|| json!("object"));
    // schemars leaves `properties` out of a struct with no fields, and LM Studio refuses a whole
    // request when one of its tools has none. Upstream 432fbb98 adds it to its agent's `NoArgs`;
    // here every tool's schema passes through this function, so it's added once for all of them.
    let properties = schema.entry("properties").or_insert_with(|| json!({}));
    if definition.kind.changes()
        && let Value::Object(properties) = properties
    {
        properties.insert(
            "reason".to_owned(),
            json!({ "type": "string", "description": "Why, in a few words, for the chapter's history" }),
        );
    }
    let annotations = ToolAnnotations::new()
        .read_only(definition.kind == Kind::Read)
        .destructive(definition.kind == Kind::Destroys);
    Tool::new(definition.name, definition.description, schema).annotate(annotations)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_mcp_status(
    server: State<'_, McpServer>,
) -> std::result::Result<McpStatus, Error> {
    let running = server.running.lock().await.is_some();
    Ok(server.status(running)?)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn save_mcp_settings(
    settings: McpSettings,
    server: State<'_, McpServer>,
) -> std::result::Result<McpStatus, Error> {
    let before = McpSettings::load()?;
    if settings.enabled {
        token(true)?;
    }
    {
        let config = McpSettings::config()?;
        let mut write = config.write()?;
        *write = settings.clone();
        write.save()?;
    }
    server.apply().await?;
    let tools = |settings: &McpSettings| {
        (
            settings.read_only,
            settings.page_editing,
            settings.chapters,
            settings.pipeline,
            settings.checks,
        )
    };
    if tools(&before) != tools(&settings) {
        server.tools_changed().await;
    }
    get_mcp_status(server).await
}

/// A new token, which disconnects every harness: each needs the command copied again.
#[tauri::command]
#[specta::specta]
pub(crate) async fn new_mcp_token(
    server: State<'_, McpServer>,
) -> std::result::Result<McpStatus, Error> {
    koharu_secrets::set(TOKEN, &new_token().as_str().into())?;
    {
        let mut running = server.running.lock().await;
        stop(&mut running, &server.shared);
    }
    server.apply().await?;
    get_mcp_status(server).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{McpSettings, chapters, checks, pipeline, tags, tool};

    #[test]
    fn every_tool_lists_properties() {
        let tools: Vec<_> = chapters::definitions()
            .into_iter()
            .chain(pipeline::definitions())
            .chain(checks::definitions())
            .chain(tags::definitions())
            .map(tool)
            .collect();
        for tool in &tools {
            assert!(
                tool.input_schema
                    .get("properties")
                    .is_some_and(|properties| properties.is_object()),
                "{}: {:?}",
                tool.name,
                tool.input_schema
            );
        }
        for name in ["list_series", "inspect_project", "unload_engine", "unload"] {
            let tool = tools
                .iter()
                .find(|tool| tool.name == name)
                .expect("the tool is listed");
            assert_eq!(
                tool.input_schema.get("properties"),
                Some(&json!({})),
                "{name}"
            );
        }
    }

    #[test]
    fn read_only_allows_unload_without_calling_it_read_only() {
        let settings = McpSettings {
            read_only: true,
            ..McpSettings::default()
        };
        let unload = pipeline::definitions()
            .into_iter()
            .find(|definition| definition.name == "unload")
            .expect("the tool is defined");
        assert!(settings.allows(&unload));
        let annotations = tool(unload).annotations.expect("annotated");
        assert_eq!(annotations.read_only_hint, Some(false));
    }

    #[test]
    fn read_only_allows_read_page_text_and_calls_it_read_only() {
        let settings = McpSettings {
            read_only: true,
            ..McpSettings::default()
        };
        let read = pipeline::definitions()
            .into_iter()
            .find(|definition| definition.name == "read_page_text")
            .expect("the tool is defined");
        assert!(settings.allows(&read));
        let annotations = tool(read).annotations.expect("annotated");
        assert_eq!(annotations.read_only_hint, Some(true));
    }
}
