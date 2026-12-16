//! Shell command execution for the agent.
//!
//! Not a real OS sandbox. Safety comes from:
//! 1. user approval before every command (enforced in `agent.rs`),
//! 2. the working directory pinned to the workspace,
//! 3. a hard timeout, with the child killed when it expires.

use std::path::Path;
use std::time::Duration;

use tokio::process::Command;

use super::ToolError;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, serde::Serialize)]
pub struct ShellOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `command` through the platform shell inside `workspace`.
/// Call only after the user has approved this exact command.
pub async fn run_approved_command(
    workspace: &Path,
    command: &str,
    timeout: Duration,
) -> Result<ShellOutput, ToolError> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(workspace).kill_on_drop(true);

    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| ToolError::Timeout(timeout.as_secs()))?
        .map_err(|e| ToolError::Io(e.to_string()))?;

    Ok(ShellOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}
