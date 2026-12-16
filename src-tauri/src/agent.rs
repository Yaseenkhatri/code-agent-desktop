use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::{Mutex, oneshot};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String, // "system" | "user" | "assistant" | "tool"
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApprovalRequest {
    pub approval_id: String,
    pub tool_name: String,
    pub file_path: String,
    pub unified_diff: String,
}

/// Shared application state managed by Tauri
#[derive(Default)]
pub struct AgentState {
    pub pending_approvals: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
}

/// Frontend calls this when the user clicks "Approve" or "Reject" on a diff card
#[tauri::command]
pub async fn resolve_tool_approval(
    approval_id: String,
    approved: bool,
    state: State<'_, AgentState>,
) -> Result<(), String> {
    let mut map = state.pending_approvals.lock().await;
    if let Some(sender) = map.remove(&approval_id) {
        let _ = sender.send(approved);
        Ok(())
    } else {
        Err("Approval request expired or not found".into())
    }
}

/// Main entry point called by React when the user sends a prompt
#[tauri::command]
pub async fn run_agent_turn(
    app: AppHandle,
    state: State<'_, AgentState>,
    prompt: String,
    workspace_dir: String,
) -> Result<String, String> {
    let _ = app.emit("agent:status", "Analyzing workspace...");

    if prompt.to_lowercase().contains("edit") {
        let approval_id = format!("req_{}", chrono_timestamp());
        let (tx, rx) = oneshot::channel::<bool>();

        state
            .pending_approvals
            .lock()
            .await
            .insert(approval_id.clone(), tx);

        let _ = app.emit(
            "agent:approval_required",
            ApprovalRequest {
                approval_id,
                tool_name: "propose_edit".into(),
                file_path: format!("{}/README.md", workspace_dir),
                unified_diff: "--- a/README.md\n+++ b/README.md\n@@ -1 +1,2 @@\n # Project\n+Added via Rust Agent".into(),
            },
        );

        let user_approved = rx.await.unwrap_or(false);
        if !user_approved {
            let msg = "Edit rejected by user.".to_string();
            let _ = app.emit("agent:token", &msg);
            return Ok(msg);
        }
    }

    let reply = format!("Completed task in workspace: {}", workspace_dir);
    for word in reply.split_inclusive(' ') {
        let _ = app.emit("agent:token", word);
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }

    Ok(reply)
}

fn chrono_timestamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
