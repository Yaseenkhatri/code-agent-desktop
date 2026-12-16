# AGENTS.md — Code Agent Desktop

## 1. Project Vision & Core Architecture
Code Agent Desktop is an open-source, local-first, cross-platform AI coding assistant (similar to Claude Code) built as a native desktop app with **zero cloud hosting costs**.

- **Desktop Shell & Backend:** Tauri v2 (`src-tauri/`) written in **Rust** (`edition = "2024"`).
- **Frontend UI:** **React + TypeScript + Vite + Tailwind CSS** (`src/`).
- **Local Persistence:** **SQLite** (`agent.db` stored in the OS app-data directory via **`sqlx`** runtime queries, no compile-time `query!` macros) for chat sessions, message history, workspace bookmarks, and MCP server configs.
- **AI Inference:** Bring-Your-Own-Key (BYOK) supporting OpenAI-compatible streaming endpoints (**OpenRouter `:free` models**, **Groq**, **OpenAI**, and local **Ollama**). One generic client (`base_url` + key + model); **Groq** is the default preset. API keys go in the OS keychain, never in SQLite.
- **Extensibility:** Model Context Protocol (**MCP**) client support via Rust (`rmcp` or stdio/SSE JSON-RPC).

---

## 2. Repository Layout
```text
code-agent-desktop/
├── AGENTS.md                        # AI coding agent instructions & architecture spec
├── CONTRIBUTING.md                  # Human contributor workflow & PR rules
├── package.json                     # Frontend dependencies & Tauri CLI scripts
├── src/                             # React + TypeScript UI
│   ├── components/                  # Chat stream, diff approval cards, file tree, settings modal
│   ├── hooks/                       # Tauri event listeners (agent:token, agent:approval_required)
│   └── App.tsx                      # Main workspace layout
└── src-tauri/                       # Rust backend
    ├── Cargo.toml                   # Rust dependencies
    ├── tauri.conf.json              # Tauri window & plugin configuration
    └── src/
        ├── main.rs                  # Desktop entry point
        ├── lib.rs                   # Tauri builder, state registration, invoke_handler
        ├── agent.rs                 # Agent loop, LLM streaming, human-in-the-loop approval gates
        ├── db.rs                    # SQLite initialization & CRUD queries
        ├── mcp.rs                   # MCP server lifecycle & tool routing
        └── tools/                   # Workspace-scoped file & shell tools
            ├── mod.rs
            ├── fs_tools.rs          # .gitignore-aware file search, read, and unified diff generator
            └── shell_tool.rs        # Approval-gated command execution (workspace cwd + timeout; not an OS sandbox)
```

---

## 3. Commands
Run Rust commands from `src-tauri/`.

| Task | Command |
|---|---|
| Run the app (dev) | `npm run tauri dev` |
| Type-check Rust | `cargo check` (low RAM: `cargo check -j 2`) |
| Lint (CI uses `-D warnings`) | `cargo clippy -- -D warnings` |
| Format check | `cargo fmt --check` |
| Rust tests | `cargo test` |
| Frontend build | `npm run build` |

---

## 4. Rules for Agents
- Every file path a tool touches goes through `tools::fs_tools::resolve_in_workspace`. Never open a path the model supplied without it.
- File edits and shell commands require user approval via the `agent:approval_required` event before running.
- CI fails on any clippy warning: keep new modules `pub` from `lib.rs` or wire them in, so stubs don't trip `dead_code`.
- Don't add `sqlx::query!` macros: they need `DATABASE_URL` at build time.
