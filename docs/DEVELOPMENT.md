# Developer Guide

Everything you need to work on Code Agent Desktop. For the branch and pull-request rules, see [CONTRIBUTING.md](../CONTRIBUTING.md). Using the app rather than changing it? See the [User Guide](USER_GUIDE.md).

## Contents
1. [What we're building](#1-what-were-building)
2. [Set up your machine](#2-set-up-your-machine)
3. [Daily commands](#3-daily-commands)
4. [Architecture](#4-architecture)
5. [How the free-model router works](#5-how-the-free-model-router-works)
6. [Where data lives](#6-where-data-lives)
7. [Common tasks](#7-common-tasks)
8. [Testing](#8-testing)
9. [Troubleshooting](#9-troubleshooting)
10. [Status and roadmap](#10-status-and-roadmap)

---

## 1. What we're building

A desktop AI coding agent (like Claude Code or Cline) that **works well on free and small models**. Users bring their own free API keys (Groq, OpenRouter) or run Ollama locally, so nobody pays for hosting or inference.

Free models are weaker, have small context windows and strict rate limits. Most of our design choices follow from that:

| Problem with free models | Our answer |
|---|---|
| Hit rate limits often | Router switches to the next free model automatically, tracks usage, remembers cooldowns |
| Get diff line numbers wrong | Model sends search/replace blocks; the app builds the diff |
| Produce broken tool-call JSON | `llm/json_repair.rs` fixes single quotes, unquoted keys, `True`/`None`, raw line breaks and stray quotes in strings, trailing commas, and cut-off JSON; what it can't fix goes back to the model to retry |
| Small context / per-minute token caps | Old tool output is trimmed; oversized requests route to bigger models |
| Make mistakes | Every change is approved by the user and checkpointed; one-click Undo |

**The test for any new feature:** does it help on a weak, rate-limited free model?

## 2. Set up your machine

### Prerequisites
| Tool | Version | Notes |
|---|---|---|
| Node.js | 20 or newer | `node --version` |
| Rust | stable (1.88+) | Install with [rustup](https://rustup.rs) |
| Git | any recent | Also required at runtime for Undo checkpoints |

Platform extras:
- **Windows:** [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++". WebView2 ships with Windows 10/11.
- **macOS:** `xcode-select --install`
- **Linux (Debian/Ubuntu):**
  ```bash
  sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
  ```

### First run
```bash
git clone https://github.com/Yaseenkhatri/code-agent-desktop.git
cd code-agent-desktop
git checkout staging
npm install
npm run tauri dev
```
The first Rust build compiles about 400 crates and takes 5–15 minutes. Later builds take seconds.

Then in the app:
1. **Settings** → paste a free key from [Groq](https://console.groq.com/keys) and/or [OpenRouter](https://openrouter.ai/keys) → **Add key**. The app detects the provider from the key. Add both so the router has somewhere to switch to.
2. **Open folder…** → pick a small test project (not this repo while you're changing it).
3. Ask for a change and approve the diff.

## 3. Daily commands

Run Rust commands from `src-tauri/`; everything else from the repo root.

| Task | Command |
|---|---|
| Run the app with hot reload | `npm run tauri dev` |
| Type-check Rust (fast) | `cargo check` |
| Run Rust tests | `cargo test` |
| Lint (CI fails on any warning) | `cargo clippy --all-targets -- -D warnings` |
| Format Rust | `cargo fmt` |
| Type-check and build the frontend | `npm run build` |
| Build an installer | `npm run tauri build` |

**Before every push**, run what CI runs:
```bash
cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cd .. && npm run build
```

## 4. Architecture

```text
┌──────────────── React UI (src/) ───────────────┐
│ ChatView · ApprovalCard · ModelPanel · Settings │
│        hooks/useAgent.ts   lib/api.ts           │
└───────▲──────────── events ────────┬─── invoke ─┘
        │                            ▼
┌──────────────── Rust backend (src-tauri/src/) ──────────────────┐
│ agent.rs ── loop: model → tool calls → approval → checkpoint    │
│    │                                                             │
│    ├── llm/router.rs ── picks a free model, switches on failure │
│    │      ├── llm/client.rs     OpenAI-compatible SSE streaming  │
│    │      ├── llm/providers.rs  provider presets, model discovery│
│    │      └── llm/ratelimit.rs  rate-limit headers → cooldowns   │
│    ├── tools/  fs_tools (list/read/search) · edit · shell        │
│    │           checkpoint (shadow git for Undo)                  │
│    ├── db.rs       SQLite: sessions, usage, cooldowns, settings  │
│    └── secrets.rs  API keys in the OS keychain                   │
└──────────────────────────────────────────────────────────────────┘
```

### One agent turn
1. UI calls `run_agent_turn(prompt, workspaceDir)`.
2. `agent.rs` appends the prompt to the conversation and calls `router.chat(...)` with the tool definitions.
3. The router picks a model and streams the reply. Text arrives in the UI as `agent:token` events.
4. If the model asks for tools, each one runs:
   - `list_files`, `search`, `read_file` run immediately (read-only, scoped to the workspace).
   - `edit_file` builds a diff and emits `agent:approval_required`. After approval, a checkpoint is taken and the edit is applied.
   - `run_command` always asks for approval, takes a checkpoint, then runs with a 2-minute timeout.
5. Tool results go back to the model, and steps 3–5 repeat (up to 30 steps) until the model answers without tools.

### Events (Rust → UI)
| Event | Payload | Meaning |
|---|---|---|
| `agent:token` | string | Streamed text |
| `agent:discard` | – | A model failed mid-answer; drop its partial text |
| `agent:turn_break` | – | Text before tool calls is complete |
| `agent:model` | `{key, reason}` | Model chosen; `reason` is set when switching |
| `agent:tool` | `{name, summary, ok}` | A tool ran |
| `agent:approval_required` | `{approval_id, kind, title, detail}` | Waiting for Apply/Reject |
| `agent:status` | string | Status line ("Thinking…", "Running: …") |
| `agent:checkpoints` | number | How many Undo steps exist |
| `usage:updated` | – | Refresh the model panel |

### Security rules (do not break these)
- Every path from the model goes through `tools::fs_tools::resolve_in_workspace`, which blocks `..`, absolute paths and symlinks that leave the workspace.
- Edits and commands never skip approval (auto-approve exists only for edits, is off by default, and edits are still checkpointed).
- API keys only live in the OS keychain. Never log them, store them in SQLite or send them anywhere except the provider.
- The shell tool is **not** a sandbox. Its safety is approval + workspace cwd + timeout. Don't describe it as sandboxed.

## 5. How the free-model router works

`llm/router.rs` holds an ordered **chain** of free models.

**Building the chain** (`refresh_models`, runs when a key is saved or Refresh is clicked):
- Groq: every chat model from `GET /models` (speech, embedding and guard models are filtered out).
- OpenRouter: models that are free: **every** listed price is zero (tokens, per-request, image and other fees), or, with no price list, the id ends in `:free`. Those with native tool support come first, largest context first; then those without it (16k context or more), which run in **text mode**.
- Ollama: local models from `http://localhost:11434/api/tags`, if Ollama is running. Tool support is checked per model with `/api/show` (`capabilities`); models without it, or on older Ollama versions, run in text mode.
- Custom providers (**Settings → Custom providers**, up to 3 slots `custom1`–`custom3`): any OpenAI-compatible service. Name and address are in the `custom_providers` setting, the optional key in the keychain. Saving fetches `<address>/models` first and refuses to save if that fails. Context size is read from `context_length`, `context_window`, `max_context_length` or `max_model_len` (default 32k); tools are assumed unless `supported_parameters` says otherwise. They go after Ollama by default.
- OpenAI is paid: its chat models are listed only when **Settings → Allow paid models** is on (`allow_paid_models` setting, off by default), and go after every free model. With it off, `pick` never uses a paid model, even from an old saved list.
- Order: Groq → OpenRouter → Ollama by default. **Every** free model is listed (safety limit 100 per provider); the model panel groups them by provider. The list is rebuilt in the background at every app start. Model names are never hardcoded; they change too often.

**Your choices** (model panel: a checkbox and ↑ ↓ per provider; open a provider for ↑ ↓, Pin and Turn off per model; **Reset** undoes them all. `ModelPrefs`, saved in the `model_prefs` setting): a **pinned** model is tried first, then providers in **your provider order**, and inside each provider its models in **your order**, then the rest in default order (newly discovered models land there). Models and providers you turn **off** are never picked.

**Picking a model** for each request: the first model in that order that
1. is not turned off,
2. has a key (or is Ollama),
3. is not cooling down,
4. has a context window big enough for the estimated request size (characters ÷ 4, plus 2048 for the reply).

**Text mode** (`llm/text_tools.rs`): a model without native tool support gets the tools as instructions in the system prompt and writes `<tool_call>` blocks, which the router parses back into tool calls. Tool-call text is hidden from the chat while streaming, and unreadable calls are sent back to the model to retry. The model panel labels these models "text mode".

**When a request fails** (`llm/ratelimit.rs` classifies it):
| Failure | Example | What happens |
|---|---|---|
| Rate limited | HTTP 429, or headers show 0 requests left | Cool down until the reset time the provider reports (default 60 s), try the next model |
| Out of credits | HTTP 402 | Cool down 1 hour |
| Too large | Context-length error, Groq TPM 413 | Skip this model for this request. If the error states a limit (Groq: "Limit 8000, Requested 9234"), remember it and skip the model for every later request that is still that big. Output-token limits are not remembered: replies are capped at 4096 tokens (`max_tokens`) instead. |
| Bad key | HTTP 401/403 | Skip the whole provider until the key changes |
| Model gone | HTTP 404 | Cool down 24 hours |
| Server/network | 5xx, timeout, idle stream (90 s) | Cool down 30 s |

**Repeat failures back off:** a model that fails again before it succeeds waits at least 5 minutes, then 15, then 30 (rate limits and server errors only). A longer reset reported by the provider always wins, and one success resets the count. Free OpenRouter models often return a bare 429 ("Provider returned error") with no reset time; without this they would be retried every minute.
| Our bug | Other 4xx | Stop and show the error; switching won't help |

If a model fails after streaming some text, the UI receives `agent:discard` and the next model starts the answer fresh.

**Usage tracking:** every request adds to `model_usage` (per model, per UTC day): requests, prompt/completion tokens, failures. Cooldowns are stored in `model_cooldowns`, so a daily quota hit is remembered after a restart. The Model panel polls `get_model_status`.

## 6. Where data lives

| Data | Location |
|---|---|
| Database (`agent.db`) | Windows: `%APPDATA%\com.yaseenkhatri.codeagentdesktop\`<br>macOS: `~/Library/Application Support/com.yaseenkhatri.codeagentdesktop/`<br>Linux: `~/.local/share/com.yaseenkhatri.codeagentdesktop/` |
| Undo checkpoints | `checkpoints/<hash>/` in the same folder: one shadow git repo per workspace |
| API keys | OS keychain, service `code-agent-desktop`, one entry per provider |

To reset the app, close it and delete that folder. Keys stay in the keychain until removed in Settings.

## 7. Common tasks

### Add a tool the agent can call
1. Implement it in `src-tauri/src/tools/` with unit tests. Resolve every path with `resolve_in_workspace`.
2. Add its JSON schema to `tool_definitions()` in `agent.rs`. Keep the description short: small models read every word.
3. Add a match arm in `execute_tool()`. If it changes files or runs anything, require approval and call `checkpoint()` first.
4. Add a label in `TOOL_LABELS` in `src/components/ChatView.tsx`.
5. Mention it in the system prompt in `agent.rs`.

Keep the tool count small: every extra tool lowers small-model accuracy.

### Add a provider
1. Add a variant to `Provider` in `llm/providers.rs` (id, label, base URL, `needs_key`), plus its key prefix in `detect_from_prefix()` and its key-check URL in `check_key()`.
2. Handle its model list in `discover()` / `parse_models()`, with a test using a sample response.
3. If its rate-limit headers differ, extend `parse_headers()` in `llm/ratelimit.rs`, with a test.
4. Add its label and key URL in `src/lib/api.ts`.

### Add a Tauri command
1. Write it with `#[tauri::command]` in `agent.rs` or `commands.rs`.
2. Register it in `generate_handler![...]` in `lib.rs`.
3. Add a typed wrapper in `src/lib/api.ts`. Rust `snake_case` arguments become `camelCase` in JS.

### Change the database
Add `CREATE TABLE IF NOT EXISTS` / `CREATE INDEX IF NOT EXISTS` statements to `SCHEMA` in `db.rs`. The schema runs on every start, so statements must be idempotent. Use runtime `sqlx::query`, not the `query!` macros (they need `DATABASE_URL` at build time). A change to an existing table needs a migration step; discuss it in the PR first.

## 8. Testing

- Pure logic (parsing, matching, routing, path checks) must have unit tests next to the code (`#[cfg(test)] mod tests`).
- Router tests use Ollama candidates and an in-memory database (`db::init_in_memory()`), so they never touch the keychain or the network.
- Tests that need git skip themselves when git is missing.
- There are no frontend tests yet; `npm run build` type-checks the UI.
- For changes to the agent loop or the UI, test manually with `npm run tauri dev` against a small project, and say in your PR what you tried.

## 9. Troubleshooting

| Symptom | Fix |
|---|---|
| Rust build crashes with "memory allocation failed" | Close other apps, build with fewer jobs: `cargo build -j 1` |
| "There is not enough space on the disk" | `cargo clean` in `src-tauri/` (deletes only build output, about 2 GB). Dev builds already skip dependency debug info to save space |
| `cargo` not found in Git Bash on Windows | Use `~/.cargo/bin/cargo` or add `~/.cargo/bin` to `PATH` |
| Model panel is empty | Save a Groq or OpenRouter key in Settings, then click Refresh |
| Every model shows "Limit hit" | Free daily quotas are used up; the panel shows when each one returns. Adding another provider's key helps |
| "Undo unavailable: git is required" | Install Git and make sure it's on `PATH` |
| Port 1420 already in use | Another `npm run tauri dev` is still running; close it |

## 10. Status and roadmap

**v0.1 (done):** free-model router with usage tracking and automatic switching, search/replace edits, approval cards, shadow-git Undo, file search/read/list, approved shell commands, keychain storage, chat saved to SQLite.

**v0.2 (done):** text-mode tool calls for models without native tools, JSON repair, Ollama tool detection, back-off cooldowns, learned size limits, multi-file reads, chat history (☰ History sidebar: reopen, delete, all folders; the full conversation is saved in `session_state`).

**v0.3 (done):** model panel grouped by provider (provider on/off and order, per-model order, pin, turn off), all free models listed, models refreshed at startup, optional paid models (OpenAI), up to 3 custom OpenAI-compatible providers, universal macOS build.

**v0.4 (done):** markdown rendering of replies, collapsible chats and models panels, dependency updates (reqwest 0.13, TypeScript 7).

**Next:**
- Auto-updater (signed update manifests from GitHub Releases)
- Show token and rate-limit warnings before a request is sent
- Code signing for Windows and macOS installers

**Later (v2):** MCP client support (`mcp.rs` is a placeholder).
