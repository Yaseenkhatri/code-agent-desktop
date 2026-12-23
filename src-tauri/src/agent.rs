//! Agent loop: sends the conversation to the model router, runs the tools the
//! model asks for, and gates edits and commands behind user approval.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{Notify, oneshot};

use crate::db;
use crate::llm::json_repair::repair_json;
use crate::llm::router::{ModelRouter, RouterEvent};
use crate::llm::{Message, ToolCall, estimate_tokens, now_ms};
use crate::tools::checkpoint::{Checkpoints, RestoreReport};
use crate::tools::{edit, fs_tools, shell_tool};

const MAX_STEPS: usize = 30;
/// Most files one `read_file` call may read.
const MAX_FILES_PER_READ: usize = 5;
/// Sent after an unreadable text-mode tool call. Chat history hides these.
const RETRY_TOOL_CALL: &str = "Write the tool call again as one <tool_call> block holding {\"name\": ..., \"arguments\": {...}}.";
/// Most chats the history list returns.
const MAX_HISTORY: i64 = 200;
const MAX_TOOL_OUTPUT: usize = 12_000;
/// Old tool outputs are trimmed once the conversation passes this size,
/// so it keeps fitting free-tier per-minute token limits.
const COMPACT_TARGET_TOKENS: u64 = 16_000;
const KEEP_RECENT_MESSAGES: usize = 8;
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Serialize)]
pub struct ApprovalRequest {
    pub approval_id: String,
    /// "edit" | "command"
    pub kind: String,
    /// File path or the command line.
    pub title: String,
    /// Unified diff for edits, the command for commands.
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct ToolEvent {
    name: String,
    summary: String,
    ok: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ModelEvent {
    key: String,
    reason: Option<String>,
}

#[derive(Default)]
struct Conversation {
    workspace: Option<PathBuf>,
    session_id: String,
    messages: Vec<Message>,
    /// Checkpoint commits, newest last.
    checkpoints: Vec<String>,
}

/// Shared agent state managed by Tauri.
#[derive(Default)]
pub struct AgentState {
    pending_approvals: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    conversation: Mutex<Conversation>,
    busy: AtomicBool,
    cancel_flag: AtomicBool,
    cancel_notify: Notify,
    pub auto_approve_edits: AtomicBool,
}

impl AgentState {
    fn new_session(&self, workspace: Option<PathBuf>) {
        let mut c = self.conversation.lock().expect("conversation lock");
        *c = Conversation {
            workspace,
            session_id: format!("s{}", now_ms()),
            ..Conversation::default()
        };
    }
}

/// Clears `busy` when a turn ends, even on error.
struct BusyGuard<'a>(&'a AtomicBool);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[tauri::command]
pub async fn resolve_tool_approval(
    approval_id: String,
    approved: bool,
    state: State<'_, AgentState>,
) -> Result<(), String> {
    let sender = state
        .pending_approvals
        .lock()
        .expect("approvals lock")
        .remove(&approval_id);
    match sender {
        Some(s) => {
            let _ = s.send(approved);
            Ok(())
        }
        None => Err("Approval request expired or not found".into()),
    }
}

#[tauri::command]
pub fn cancel_agent_turn(state: State<'_, AgentState>) {
    state.cancel_flag.store(true, Ordering::SeqCst);
    state.cancel_notify.notify_waiters();
    // Dropping the senders rejects any pending approvals.
    state
        .pending_approvals
        .lock()
        .expect("approvals lock")
        .clear();
}

#[tauri::command]
pub fn new_session(state: State<'_, AgentState>) {
    state.new_session(None);
}

#[tauri::command]
pub fn set_auto_approve_edits(enabled: bool, state: State<'_, AgentState>) {
    state.auto_approve_edits.store(enabled, Ordering::SeqCst);
}

/// Reverts the workspace to the state before the agent's most recent change.
#[tauri::command]
pub async fn undo_last_change(
    app: AppHandle,
    state: State<'_, AgentState>,
) -> Result<RestoreReport, String> {
    let (workspace, commit) = {
        let mut c = state.conversation.lock().expect("conversation lock");
        let workspace = c.workspace.clone().ok_or("Nothing to undo")?;
        let commit = c.checkpoints.pop().ok_or("Nothing to undo")?;
        (workspace, commit)
    };
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let report = tauri::async_runtime::spawn_blocking(move || {
        Checkpoints::open(&data_dir, &workspace)?.restore(&commit)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    emit_checkpoints(&app, &state);
    Ok(report)
}

fn emit_checkpoints(app: &AppHandle, state: &AgentState) {
    let count = state
        .conversation
        .lock()
        .expect("conversation lock")
        .checkpoints
        .len();
    let _ = app.emit("agent:checkpoints", count);
}

/// One entry of a reopened chat, as the chat view shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum HistoryItem {
    User {
        text: String,
    },
    Assistant {
        text: String,
    },
    Tool {
        name: String,
        summary: String,
        ok: bool,
    },
}

#[derive(Debug, Serialize)]
pub struct OpenedSession {
    id: String,
    workspace_dir: String,
    items: Vec<HistoryItem>,
}

/// Past chats, most recently used first; `workspace_dir` limits them to
/// one project folder.
#[tauri::command]
pub async fn list_sessions(
    pool: State<'_, SqlitePool>,
    workspace_dir: Option<String>,
) -> Result<Vec<db::SessionSummary>, String> {
    db::list_sessions(&pool, workspace_dir.as_deref(), MAX_HISTORY)
        .await
        .map_err(|e| e.to_string())
}

/// Reopens a past chat: the agent continues with its full conversation.
/// Undo history is not restored; it starts empty.
#[tauri::command]
pub async fn open_session(
    app: AppHandle,
    state: State<'_, AgentState>,
    pool: State<'_, SqlitePool>,
    session_id: String,
) -> Result<OpenedSession, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("The agent is working. Wait or press Stop first.".into());
    }
    let workspace_dir = db::session_workspace(&pool, &session_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("That chat no longer exists.")?;
    let workspace = PathBuf::from(&workspace_dir)
        .canonicalize()
        .map_err(|_| format!("The project folder of this chat is gone: {workspace_dir}"))?;

    let saved: Option<Vec<Message>> = db::load_session_state(&pool, &session_id)
        .await
        .map_err(|e| e.to_string())?
        .and_then(|json| serde_json::from_str(&json).ok());
    let mut messages = match saved {
        Some(m) => m,
        // Chats from before full conversations were saved: prompts and
        // replies only.
        None => db::load_session_messages(&pool, &session_id)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter_map(|(role, text)| match role.as_str() {
                "user" => Some(Message::user(text)),
                "assistant" => Some(Message::assistant(text)),
                _ => None,
            })
            .collect(),
    };
    // Always use the current system prompt.
    messages.retain(|m| m.role != "system");
    messages.insert(0, Message::system(system_prompt(&workspace)));

    let items = history_items(&messages);
    *state.conversation.lock().expect("conversation lock") = Conversation {
        workspace: Some(workspace),
        session_id: session_id.clone(),
        messages,
        checkpoints: Vec::new(),
    };
    emit_checkpoints(&app, &state);
    Ok(OpenedSession {
        id: session_id,
        workspace_dir,
        items,
    })
}

/// Deletes a past chat. Deleting the open chat starts a new one.
#[tauri::command]
pub async fn delete_session(
    state: State<'_, AgentState>,
    pool: State<'_, SqlitePool>,
    session_id: String,
) -> Result<(), String> {
    let is_open = state
        .conversation
        .lock()
        .expect("conversation lock")
        .session_id
        == session_id;
    if is_open {
        if state.busy.load(Ordering::SeqCst) {
            return Err("The agent is working in this chat. Wait or press Stop first.".into());
        }
        state.new_session(None);
    }
    db::delete_session(&pool, &session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Turns a stored conversation into what the chat view shows: prompts,
/// replies, and one line per tool call. System prompts, tool output and
/// the agent's own retry prompts are left out.
fn history_items(messages: &[Message]) -> Vec<HistoryItem> {
    let failed: std::collections::HashSet<&str> = messages
        .iter()
        .filter(|m| {
            m.role == "tool"
                && m.content
                    .as_deref()
                    .is_some_and(|c| c.starts_with("Error:"))
        })
        .filter_map(|m| m.tool_call_id.as_deref())
        .collect();
    let mut items = Vec::new();
    for m in messages {
        let text = m.content.as_deref().unwrap_or_default().trim();
        match m.role.as_str() {
            "user" if !text.is_empty() && !text.ends_with(RETRY_TOOL_CALL) => {
                items.push(HistoryItem::User { text: text.into() })
            }
            "assistant" => {
                if !text.is_empty() && text != "(tool call)" {
                    items.push(HistoryItem::Assistant { text: text.into() });
                }
                for call in m.tool_calls.iter().flatten() {
                    items.push(HistoryItem::Tool {
                        name: call.function.name.clone(),
                        summary: summarize_call(call),
                        ok: !failed.contains(call.id.as_str()),
                    });
                }
            }
            _ => {}
        }
    }
    items
}

/// Main entry point called by React when the user sends a prompt.
#[tauri::command]
pub async fn run_agent_turn(
    app: AppHandle,
    state: State<'_, AgentState>,
    router: State<'_, ModelRouter>,
    pool: State<'_, SqlitePool>,
    prompt: String,
    workspace_dir: String,
) -> Result<String, String> {
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("The agent is already working. Wait or press Stop.".into());
    }
    let _busy = BusyGuard(&state.busy);
    state.cancel_flag.store(false, Ordering::SeqCst);

    let workspace = PathBuf::from(&workspace_dir)
        .canonicalize()
        .map_err(|_| format!("Workspace folder not found: {workspace_dir}"))?;

    // A different folder starts a fresh conversation.
    let (mut messages, session_id) = {
        let same = state
            .conversation
            .lock()
            .expect("conversation lock")
            .workspace
            .as_deref()
            == Some(&workspace);
        if !same {
            state.new_session(Some(workspace.clone()));
        }
        let mut c = state.conversation.lock().expect("conversation lock");
        if c.messages.is_empty() {
            c.messages.push(Message::system(system_prompt(&workspace)));
        }
        c.messages.push(Message::user(&prompt));
        (c.messages.clone(), c.session_id.clone())
    };
    // Lets the UI highlight this chat in the history list.
    let _ = app.emit("agent:session", &session_id);
    let _ = db::save_message(
        &pool,
        &session_id,
        &workspace_dir,
        "user",
        &prompt,
        now_ms(),
    )
    .await;

    let result = agent_loop(&app, &state, &router, &workspace, &mut messages).await;

    // Saved even when the turn failed, so a reopened chat has everything
    // the agent had read and done.
    if let Ok(json) = serde_json::to_string(&messages) {
        let _ = db::save_session_state(&pool, &session_id, &json, now_ms()).await;
    }

    state
        .conversation
        .lock()
        .expect("conversation lock")
        .messages = messages;
    let _ = app.emit("usage:updated", ());
    let reply = result?;
    let _ = db::save_message(
        &pool,
        &session_id,
        &workspace_dir,
        "assistant",
        &reply,
        now_ms(),
    )
    .await;
    Ok(reply)
}

async fn agent_loop(
    app: &AppHandle,
    state: &AgentState,
    router: &ModelRouter,
    workspace: &Path,
    messages: &mut Vec<Message>,
) -> Result<String, String> {
    let tools = tool_definitions();

    for _ in 0..MAX_STEPS {
        if state.cancel_flag.load(Ordering::SeqCst) {
            return Err("Stopped.".into());
        }
        compact(messages);
        let _ = app.emit("agent:status", "Thinking…");

        let emitter = app.clone();
        let mut on_event = move |ev: RouterEvent| match ev {
            RouterEvent::Token(t) => {
                let _ = emitter.emit("agent:token", t);
            }
            RouterEvent::DiscardPartial => {
                let _ = emitter.emit("agent:discard", ());
            }
            RouterEvent::ModelSelected { key, reason } => {
                let _ = emitter.emit("agent:model", ModelEvent { key, reason });
            }
        };

        let completion = tokio::select! {
            r = router.chat(messages, Some(&tools), &mut on_event) => r?,
            _ = state.cancel_notify.notified() => return Err("Stopped.".into()),
        };
        let _ = app.emit("usage:updated", ());

        let content = (!completion.content.trim().is_empty()).then(|| completion.content.clone());
        let calls = completion.tool_calls;
        messages.push(Message {
            role: "assistant".into(),
            content: content.clone(),
            tool_calls: (!calls.is_empty()).then(|| calls.clone()),
            tool_call_id: None,
        });
        if calls.is_empty() && !completion.tool_errors.is_empty() {
            // A text-mode model tried to call a tool but wrote it badly:
            // tell it what went wrong instead of ending the turn.
            let _ = app.emit("agent:turn_break", ());
            if let Some(last) = messages.last_mut()
                && last.content.is_none()
            {
                // Some APIs reject empty assistant messages.
                last.content = Some("(tool call)".into());
            }
            messages.push(Message::user(format!(
                "{}\n{RETRY_TOOL_CALL}",
                completion.tool_errors.join("\n")
            )));
            continue;
        }
        if calls.is_empty() {
            return Ok(content.unwrap_or_default());
        }
        // Text before tool calls ends that bubble in the UI.
        let _ = app.emit("agent:turn_break", ());

        for call in &calls {
            if state.cancel_flag.load(Ordering::SeqCst) {
                return Err("Stopped.".into());
            }
            let (ok, output) = match execute_tool(app, state, workspace, call).await {
                Ok(out) => (true, out),
                Err(e) => (false, format!("Error: {e}")),
            };
            let _ = app.emit(
                "agent:tool",
                ToolEvent {
                    name: call.function.name.clone(),
                    summary: summarize_call(call),
                    ok,
                },
            );
            let output = truncate(&output, MAX_TOOL_OUTPUT);
            let output = if ok && call.function.name == "read_file" {
                dedupe_read(messages, &summarize_call(call), output)
            } else {
                output
            };
            messages.push(Message::tool_result(&call.id, output));
        }
    }
    Err(format!(
        "Stopped after {MAX_STEPS} steps. Click Continue (or send a message) to keep going."
    ))
}

async fn execute_tool(
    app: &AppHandle,
    state: &AgentState,
    workspace: &Path,
    call: &ToolCall,
) -> Result<String, String> {
    let args = repair_json(&call.function.arguments)?;
    let str_arg = |name: &str| args.get(name).and_then(Value::as_str);
    let required = |name: &str| str_arg(name).ok_or(format!("missing required argument `{name}`"));
    let resolve =
        |rel: &str| fs_tools::resolve_in_workspace(workspace, rel).map_err(|e| e.to_string());

    match call.function.name.as_str() {
        "list_files" => {
            let dir = resolve(str_arg("path").unwrap_or("."))?;
            let files = fs_tools::list_files(workspace, &dir, 300);
            Ok(if files.is_empty() {
                "No files.".into()
            } else {
                files.join("\n")
            })
        }
        "search" => {
            let dir = resolve(str_arg("path").unwrap_or("."))?;
            let literal = args
                .get("literal")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            fs_tools::search(workspace, &dir, required("pattern")?, literal, 50)
                .map_err(|e| e.to_string())
        }
        "read_file" => {
            let paths = read_file_paths(&args);
            if paths.len() <= 1 {
                let rel = paths
                    .first()
                    .map(String::as_str)
                    .ok_or("missing required argument `path`")?;
                let line = |name: &str| args.get(name).and_then(Value::as_u64).map(|n| n as usize);
                return fs_tools::read_file(
                    &resolve(rel)?,
                    rel,
                    line("start_line"),
                    line("end_line"),
                )
                .map_err(|e| e.to_string());
            }
            // Several files in one step: each still goes through the path guard.
            let mut out = String::new();
            for rel in paths.iter().take(MAX_FILES_PER_READ) {
                let text = resolve(rel).and_then(|p| {
                    fs_tools::read_file(&p, rel, None, None).map_err(|e| e.to_string())
                });
                let body = text.unwrap_or_else(|e| format!("Error: {e}"));
                out.push_str(&format!(
                    "=== {rel} ===
{body}

"
                ));
            }
            if paths.len() > MAX_FILES_PER_READ {
                out.push_str(&format!(
                    "Only the first {MAX_FILES_PER_READ} files were read. Ask for the rest in another call."
                ));
            }
            Ok(out)
        }
        "edit_file" => {
            let rel = required("path")?;
            let search = str_arg("search").unwrap_or("");
            let replace = str_arg("replace").ok_or("missing required argument `replace`")?;
            let plan =
                edit::plan_edit(&resolve(rel)?, rel, search, replace).map_err(|e| e.to_string())?;
            let diff = fs_tools::unified_diff(rel, &plan.old_content, &plan.new_content);

            if !state.auto_approve_edits.load(Ordering::SeqCst)
                && !request_approval(app, state, "edit", rel, &diff).await
            {
                return Ok("The user rejected this edit. Ask what they want instead, or try another approach.".into());
            }
            checkpoint(app, state, workspace, &format!("before edit {rel}")).await;
            plan.apply().map_err(|e| e.to_string())?;
            let (added, removed) = count_changes(&diff);
            Ok(format!(
                "{} {rel} (+{added} -{removed} lines).",
                if plan.creates_file {
                    "Created"
                } else {
                    "Edited"
                }
            ))
        }
        "run_command" => {
            let command = required("command")?;
            if !request_approval(app, state, "command", command, command).await {
                return Ok("The user declined to run this command.".into());
            }
            checkpoint(app, state, workspace, &format!("before command {command}")).await;
            let _ = app.emit("agent:status", format!("Running: {command}"));
            let out =
                shell_tool::run_approved_command(workspace, command, shell_tool::DEFAULT_TIMEOUT)
                    .await
                    .map_err(|e| e.to_string())?;
            Ok(format!(
                "exit code: {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
                out.exit_code.map_or("killed".into(), |c| c.to_string()),
                tail(&out.stdout, MAX_TOOL_OUTPUT / 2),
                tail(&out.stderr, MAX_TOOL_OUTPUT / 4),
            ))
        }
        other => Err(format!(
            "unknown tool `{other}`. Available: list_files, search, read_file, edit_file, run_command"
        )),
    }
}

async fn request_approval(
    app: &AppHandle,
    state: &AgentState,
    kind: &str,
    title: &str,
    detail: &str,
) -> bool {
    let approval_id = format!("req_{}", now_ms());
    let (tx, rx) = oneshot::channel();
    state
        .pending_approvals
        .lock()
        .expect("approvals lock")
        .insert(approval_id.clone(), tx);
    let _ = app.emit(
        "agent:approval_required",
        ApprovalRequest {
            approval_id: approval_id.clone(),
            kind: kind.into(),
            title: title.into(),
            detail: detail.into(),
        },
    );
    let approved = matches!(
        tokio::time::timeout(APPROVAL_TIMEOUT, rx).await,
        Ok(Ok(true))
    );
    state
        .pending_approvals
        .lock()
        .expect("approvals lock")
        .remove(&approval_id);
    approved
}

/// Snapshots the workspace before a change. Failure (e.g. git missing) only
/// disables Undo for this change; it never blocks the edit.
async fn checkpoint(app: &AppHandle, state: &AgentState, workspace: &Path, label: &str) {
    let Ok(data_dir) = app.path().app_data_dir() else {
        return;
    };
    let (ws, label) = (workspace.to_path_buf(), label.to_string());
    let result = tauri::async_runtime::spawn_blocking(move || {
        Checkpoints::open(&data_dir, &ws)?.snapshot(&label)
    })
    .await;
    match result {
        Ok(Ok(commit)) => {
            state
                .conversation
                .lock()
                .expect("conversation lock")
                .checkpoints
                .push(commit);
            emit_checkpoints(app, state);
        }
        Ok(Err(e)) => {
            let _ = app.emit("agent:status", format!("Undo unavailable: {e}"));
        }
        Err(_) => {}
    }
}

/// Keeps the conversation small: once over budget, old tool outputs are
/// replaced with a short note (newest messages are always kept whole).
fn compact(messages: &mut [Message]) {
    let size = |ms: &[Message]| {
        ms.iter()
            .map(|m| estimate_tokens(m.content.as_deref().unwrap_or("")))
            .sum::<u64>()
    };
    if size(messages) <= COMPACT_TARGET_TOKENS {
        return;
    }
    let cutoff = messages.len().saturating_sub(KEEP_RECENT_MESSAGES);
    for m in messages[..cutoff].iter_mut().filter(|m| m.role == "tool") {
        if m.content.as_deref().is_some_and(|c| c.len() > 200) {
            m.content =
                Some("[old tool output removed to save context; re-run the tool if needed]".into());
        }
    }
}

/// Small models often re-read a file they already have, especially after
/// a model switch. If the exact same output is still in the conversation
/// (not trimmed by compaction), send a short note instead. A file that
/// changed produces different output, so it is always sent again.
fn dedupe_read(messages: &[Message], files: &str, output: String) -> String {
    let seen = messages
        .iter()
        .any(|m| m.role == "tool" && m.content.as_deref() == Some(output.as_str()));
    if seen {
        format!(
            "Already read {files} earlier in this conversation, and it has not changed since. Use that copy instead of reading it again."
        )
    } else {
        output
    }
}

/// Files a `read_file` call asks for: `path` if given, then `paths`.
fn read_file_paths(args: &Value) -> Vec<String> {
    let mut paths: Vec<String> = args
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
        .map(String::from)
        .into_iter()
        .collect();
    for p in args
        .get("paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !p.trim().is_empty() && !paths.iter().any(|q| q == p) {
            paths.push(p.to_string());
        }
    }
    paths
}

fn summarize_call(call: &ToolCall) -> String {
    let args = repair_json(&call.function.arguments).unwrap_or_default();
    let pick = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match call.function.name.as_str() {
        "search" => format!("\"{}\"", pick("pattern")),
        "read_file" => read_file_paths(&args).join(", "),
        "run_command" => pick("command"),
        "list_files" => {
            let p = pick("path");
            if p.is_empty() { ".".into() } else { p }
        }
        _ => pick("path"),
    }
}

fn count_changes(diff: &str) -> (usize, usize) {
    diff.lines().fold((0, 0), |(a, r), l| {
        if l.starts_with('+') && !l.starts_with("+++") {
            (a + 1, r)
        } else if l.starts_with('-') && !l.starts_with("---") {
            (a, r + 1)
        } else {
            (a, r)
        }
    })
}

fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let cut = text.floor_char_boundary(max);
    format!(
        "{}\n[output truncated: {} more bytes]",
        &text[..cut],
        text.len() - cut
    )
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let start = text.ceil_char_boundary(text.len() - max);
    format!("[{} earlier bytes omitted]\n{}", start, &text[start..])
}

fn system_prompt(workspace: &Path) -> String {
    format!(
        "You are a coding agent working in the user's project at {ws} on {os}.\n\
         \n\
         Tools: list_files, search, read_file, edit_file, run_command.\n\
         Rules:\n\
         - Find code with search, then read_file the part you will change before editing it.\n\
         - To read several related files, pass them together in one read_file call (`paths`).\n\
         - edit_file replaces one exact block. `search` must be copied exactly from the file, \
         including indentation, and must match only one place. Keep it short: the lines that \
         change plus one or two lines of context. To create a file, use an empty `search`.\n\
         - Make one focused change per edit_file call.\n\
         - Use run_command for builds and tests. The user approves every command.\n\
         - Paths are relative to the project root.\n\
         - When finished, reply with a short summary of what you changed. Do not paste whole files.",
        ws = workspace.display(),
        os = std::env::consts::OS,
    )
}

fn tool_definitions() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": { "type": "object", "properties": properties, "required": required },
            }
        })
    };
    json!([
        tool(
            "list_files",
            "List project files (respects .gitignore).",
            json!({ "path": { "type": "string", "description": "Folder to list. Default: project root." } }),
            &[],
        ),
        tool(
            "search",
            "Search file contents. Returns path:line: text for each match.",
            json!({
                "pattern": { "type": "string", "description": "Regex, or plain text with literal=true." },
                "path": { "type": "string", "description": "Folder to search. Default: project root." },
                "literal": { "type": "boolean", "description": "Treat pattern as plain text." }
            }),
            &["pattern"],
        ),
        tool(
            "read_file",
            "Read files with line numbers (max 400 lines each). Use `path` for one file,              or `paths` to read up to 5 related files in one call.",
            json!({
                "path": { "type": "string", "description": "One file to read." },
                "paths": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Up to 5 files to read at once (whole files)."
                },
                "start_line": { "type": "integer", "description": "With `path` only." },
                "end_line": { "type": "integer", "description": "With `path` only." }
            }),
            &[],
        ),
        tool(
            "edit_file",
            "Replace one exact block of text in a file, or create a file when search is empty.",
            json!({
                "path": { "type": "string" },
                "search": { "type": "string", "description": "Exact text currently in the file. Empty to create a new file." },
                "replace": { "type": "string", "description": "Text to put in its place." }
            }),
            &["path", "search", "replace"],
        ),
        tool(
            "run_command",
            "Run a shell command in the project root (needs user approval).",
            json!({ "command": { "type": "string" } }),
            &["command"],
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_shows_prompts_replies_and_tool_lines() {
        let call = |id: &str, args: &str| ToolCall {
            id: id.into(),
            kind: "function".into(),
            function: crate::llm::FunctionCall {
                name: "read_file".into(),
                arguments: args.into(),
            },
        };
        let messages = vec![
            Message::system("prompt"),
            Message::user("Fix main"),
            Message {
                role: "assistant".into(),
                content: Some("(tool call)".into()),
                tool_calls: Some(vec![
                    call("c1", r#"{"path":"a.rs"}"#),
                    call("c2", r#"{"path":"b.rs"}"#),
                ]),
                tool_call_id: None,
            },
            Message::tool_result("c1", "1: fn main() {}"),
            Message::tool_result("c2", "Error: file not found"),
            Message::user(format!("Could not read this tool call.\n{RETRY_TOOL_CALL}")),
            Message::assistant("Fixed it."),
        ];
        assert_eq!(
            history_items(&messages),
            [
                HistoryItem::User {
                    text: "Fix main".into()
                },
                HistoryItem::Tool {
                    name: "read_file".into(),
                    summary: "a.rs".into(),
                    ok: true
                },
                HistoryItem::Tool {
                    name: "read_file".into(),
                    summary: "b.rs".into(),
                    ok: false
                },
                HistoryItem::Assistant {
                    text: "Fixed it.".into()
                },
            ]
        );
    }

    #[test]
    fn repeated_identical_read_becomes_a_note() {
        let history = vec![Message::tool_result("c1", "1: fn main() {}")];
        let again = dedupe_read(&history, "main.rs", "1: fn main() {}".into());
        assert!(again.starts_with("Already read main.rs"), "{again}");
        let changed = dedupe_read(&history, "main.rs", "1: fn main() { run(); }".into());
        assert_eq!(changed, "1: fn main() { run(); }");
    }

    #[test]
    fn read_file_paths_merges_path_and_paths() {
        assert_eq!(read_file_paths(&json!({"path": "a.rs"})), ["a.rs"]);
        assert_eq!(
            read_file_paths(&json!({"path": "a.rs", "paths": ["b.rs", "a.rs", " ", "c.rs"]})),
            ["a.rs", "b.rs", "c.rs"]
        );
        assert!(read_file_paths(&json!({})).is_empty());
    }

    #[test]
    fn compacts_old_tool_output_only() {
        let big = "x".repeat(80_000);
        let mut messages = vec![
            Message::system("sys"),
            Message::tool_result("1", big.clone()),
        ];
        for i in 0..KEEP_RECENT_MESSAGES {
            messages.push(Message::user(format!("m{i}")));
        }
        compact(&mut messages);
        assert!(
            messages[1]
                .content
                .as_deref()
                .unwrap()
                .starts_with("[old tool output removed")
        );
        assert_eq!(messages[0].content.as_deref(), Some("sys"));
    }

    #[test]
    fn truncates_on_char_boundaries() {
        let s = "é".repeat(10);
        assert!(truncate(&s, 5).starts_with("éé"));
        assert!(tail(&s, 5).ends_with("éé"));
    }
}
