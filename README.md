# Code Agent Desktop

A free, open-source AI coding agent for your desktop, **built to work well on free models**.

Bring a free [Groq](https://console.groq.com/keys) or [OpenRouter](https://openrouter.ai/keys) key, run [Ollama](https://ollama.com) locally, or add any OpenAI-compatible provider. When one free model hits its rate limit, the agent switches to the next one automatically and keeps working.

<!-- Screenshot: add docs/screenshot.png once the UI settles -->

## Features
- **Automatic free-model switching:** tracks each model's usage and rate limits, and moves to the next free model when one runs out. Cooldowns are remembered across restarts.
- **Model panel:** models grouped by provider. Turn providers on or off, reorder them, pin a favourite model, and see requests, tokens and cooldowns for each model today.
- **Any provider:** paste any API key and the app detects the provider. Add up to 3 OpenAI-compatible providers by URL. Paid models (OpenAI) are used only if you turn them on.
- **You stay in control:** every file edit is shown as a diff to approve, and every command asks first.
- **One-click Undo:** each change is checkpointed in a separate git history; your own repository is never touched.
- **Small-model friendly:** search/replace edits, repaired tool calls, tool calls written as plain text for models without native tool support, and trimmed context so free-tier limits go further.
- **Chat history:** past chats are saved per project; reopen one and keep going.
- **Clean layout:** formatted replies (headings, tables, code blocks) and collapsible side panels.
- **Private by default:** runs locally; API keys stay in your OS keychain.

## Download
Get the installer for Windows, macOS (Apple Silicon and Intel) or Linux from the [latest release](https://github.com/Yaseenkhatri/code-agent-desktop/releases/latest).

The installers are not code-signed yet, so your system will warn you the first time:
- **Windows:** on "Windows protected your PC", click **More info** → **Run anyway**.
- **macOS:** right-click the app → **Open**, then **Open** again. If macOS says the app is damaged, run `xattr -cr "/Applications/code-agent-desktop.app"` in Terminal.

**Also install [Git](https://git-scm.com/downloads):** Undo needs it.

## Quick start
1. Get a free key from [Groq](https://console.groq.com/keys) or [OpenRouter](https://openrouter.ai/keys), or start [Ollama](https://ollama.com) (no key needed).
2. Open the app → **Settings** → paste the key → **Add key**.
3. Click **Open folder…** and pick your project.
4. Ask for a change, e.g. *"Add input validation to the signup form"*, and press Enter.
5. Review each edit or command and click **Apply** / **Run** or **Reject**. **Undo** reverts the last change.

Full instructions, privacy details and troubleshooting: **[User Guide](docs/USER_GUIDE.md)**.

## Status
Actively developed (v0.4). Expect rough edges and report them in [Issues](https://github.com/Yaseenkhatri/code-agent-desktop/issues).

## Build from source
Requires Node.js 20+, Rust (stable) and Git. See [platform prerequisites](docs/DEVELOPMENT.md#2-set-up-your-machine).
```bash
git clone https://github.com/Yaseenkhatri/code-agent-desktop.git
cd code-agent-desktop
npm install
npm run tauri dev
```
Then open **Settings**, add a free API key, open a project folder, and ask for a change.

## Contributing
Contributions are welcome. Start with the [Developer Guide](docs/DEVELOPMENT.md), then read [CONTRIBUTING.md](CONTRIBUTING.md) for the branch and pull-request workflow (all PRs target the `staging` branch).

## License
[MIT](LICENSE)
