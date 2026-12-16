//! MCP (Model Context Protocol) client: server lifecycle and tool routing.
//!
//! Not implemented yet. Server configs are stored in the `mcp_servers` table
//! (see `db.rs`). Planned: spawn stdio servers / connect SSE servers, list
//! their tools, and route the agent's tool calls to them.

/// Runtime registry of connected MCP servers. Empty until MCP is implemented.
#[derive(Default)]
pub struct McpRegistry {}
