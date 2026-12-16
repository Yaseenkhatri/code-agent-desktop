# Code Agent Desktop

A free, open-source AI coding agent for your desktop, **built to work well on free models**.

Bring a free [Groq](https://console.groq.com/keys) or [OpenRouter](https://openrouter.ai/keys) key, or run [Ollama](https://ollama.com) locally. When one free model hits its rate limit, the agent switches to the next one automatically and keeps working.

<!-- Screenshot: add docs/screenshot.png once the UI settles -->

## Features
- **Automatic free-model switching:** tracks each model's usage and rate limits, and moves to the next free model when one runs out. Cooldowns are remembered across restarts.
- **Usage panel:** requests and tokens per model today, requests left, and a countdown until a rate-limited model is back.
- **You stay in control:** every file edit is shown as a diff to approve, and every command asks first.
- **One-click Undo:** each change is checkpointed in a separate git history; your own repository is never touched.
- **Small-model friendly:** search/replace edits, repaired tool calls, and trimmed context so free-tier limits go further.
- **Private by default:** runs locally; API keys stay in your OS keychain.

## Status
Early development (v0.1). Expect rough edges. Installers will be published on the [Releases](https://github.com/Yaseenkhatri/code-agent-desktop/releases) page; until then, build from source.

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
