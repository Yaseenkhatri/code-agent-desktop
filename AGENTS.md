# AGENTS.md — Code Agent Desktop

## 1. Project Vision & Core Architecture
Code Agent Desktop is an open-source (MIT), local-first, cross-platform AI coding assistant built as a native desktop app with **zero cloud hosting costs**.

**Positioning: the coding agent that works well on free and small models.** Judge every feature by whether it helps on weak, rate-limited free models.

- **Desktop Shell & Backend:** Tauri v2 (`src-tauri/`) written in **Rust** (`edition = "2024"`).
- **Frontend UI:** **React + TypeScript + Vite + Tailwind CSS v4** (`src/`).
- **Local Persistence:** **SQLite** (`agent.db` in the OS app-data directory) via **`sqlx`** runtime queries: sessions, messages, settings, per-model daily usage, and rate-limit cooldowns.
- **AI Inference:** Bring-Your-Own-Key, OpenAI-compatible streaming (**Groq**, **OpenRouter** free models, local **Ollama**, up to 3 user-added OpenAI-compatible providers; **OpenAI** is paid and used only when the user turns on *Allow paid models*). API keys live in the OS keychain (`keyring`), never in SQLite.
- **Free-model router:** an ordered chain of free models built from each provider's live `/models` list. Each request goes to the first model that has a key, is not cooling down, and fits the request size. Rate limits (429 / quota headers), oversized requests, bad keys, and server errors switch to the next model automatically. Cooldowns persist across restarts.
- **Edits:** the model sends search/replace blocks (`edit_file`); the app builds the diff for the approval card. Matching falls back to whitespace- and indentation-insensitive matching.
- **Undo:** every edit or command is preceded by a checkpoint in a *shadow* git repo (app-data dir), so the user's own `.git` is never touched.
- **Extensibility:** MCP client support is **deferred to v2** (`mcp.rs` is a stub).

---

## 2. Repository Layout
```text
code-agent-desktop/
├── AGENTS.md / CLAUDE.md            # Agent instructions (CLAUDE.md imports this file)
├── src/                             # React + TypeScript UI
│   ├── App.tsx                      # Layout: header, chat, model panel
│   ├── lib/api.ts                   # Typed wrappers for every Tauri command
│   ├── hooks/useAgent.ts            # Chat state from agent:* events
│   └── components/                  # ChatView + Markdown (formatted replies), ApprovalCard (diff), HistoryPanel (past chats), ModelPanel (usage, model order), SettingsModal (keys) + CustomProviders, SidebarRail (collapsed panels)
└── src-tauri/src/
    ├── lib.rs                       # Tauri builder, state, invoke_handler
    ├── agent.rs                     # Agent loop, tools schema, approvals, context compaction
    ├── commands.rs                  # Settings commands: keys, model chain, usage status
    ├── db.rs                        # SQLite schema & queries
    ├── secrets.rs                   # OS keychain key store
    ├── mcp.rs                       # MCP stub (v2)
    ├── llm/
    │   ├── client.rs                # OpenAI-compatible SSE streaming client
    │   ├── json_repair.rs           # Tolerant parsing of almost-JSON tool arguments
    │   ├── providers.rs             # Provider presets, free-model discovery, chain order
    │   ├── ratelimit.rs             # Rate-limit header parsing, failure classification
    │   ├── router.rs                # Free-model router: pick, switch, cooldowns, usage
    │   └── text_tools.rs            # Parses tool calls written as plain text (models without native tools)
    └── tools/
        ├── fs_tools.rs              # Path guard, list, read, search, unified diff
        ├── edit.rs                  # Search/replace edit engine
        ├── checkpoint.rs            # Shadow-git checkpoints & restore
        └── shell_tool.rs            # Approval-gated command execution (cwd + timeout; not an OS sandbox)
```

### Events (Rust → UI)
`agent:session` (id of the chat a turn runs in), `agent:token`, `agent:discard` (drop partial text after a model switch), `agent:turn_break`, `agent:model`, `agent:tool`, `agent:approval_required`, `agent:status`, `agent:checkpoints`, `usage:updated`.

---

## 3. Commands
Run Rust commands from `src-tauri/`.

| Task | Command |
|---|---|
| Run the app (dev) | `npm run tauri dev` |
| Type-check Rust | `cargo check` (low RAM: `cargo check -j 1`) |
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
- Never let a model-supplied path or command skip the approval or checkpoint step in `agent.rs::execute_tool`.
- Don't hardcode free model names: they change often. Discovery in `llm/providers.rs` is the source of truth.
- Pure logic (parsing, matching, routing) gets unit tests; the router tests use Ollama candidates so they never touch the keychain.
- Git workflow: branch from `staging` (`feat/…`, `fix/…`), open PRs into `staging`, Conventional Commit PR titles. Never commit to `main` or `staging` directly. Full rules: `CONTRIBUTING.md`; developer guide: `docs/DEVELOPMENT.md`.
