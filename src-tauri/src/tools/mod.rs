//! Tools the agent can call. Every tool is scoped to the active workspace.

pub mod checkpoint;
pub mod edit;
pub mod fs_tools;
pub mod shell_tool;

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("path is outside the workspace: {0}")]
    OutsideWorkspace(String),
    #[error("file not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("command timed out after {0}s")]
    Timeout(u64),
}
