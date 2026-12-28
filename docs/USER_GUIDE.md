# User Guide

How to install, set up and use Code Agent Desktop. If you want to change the app's code, read the [Developer Guide](DEVELOPMENT.md) instead.

## Contents
1. [Install](#1-install)
2. [Get a free API key](#2-get-a-free-api-key)
3. [Your first change](#3-your-first-change)
4. [Approvals and Undo](#4-approvals-and-undo)
5. [The Models panel](#5-the-models-panel)
6. [Past chats](#6-past-chats)
7. [Settings](#7-settings)
8. [Privacy: what is stored and what is sent](#8-privacy-what-is-stored-and-what-is-sent)
9. [Troubleshooting](#9-troubleshooting)
10. [Update or uninstall](#10-update-or-uninstall)

---

## 1. Install

1. Download the installer for your system from the [latest release](https://github.com/Yaseenkhatri/code-agent-desktop/releases/latest):

   | System | File |
   |---|---|
   | Windows 10/11 | `..._x64-setup.exe` (or `.msi`) |
   | macOS (Apple Silicon and Intel) | `..._universal.dmg` |
   | Linux | `.AppImage` (any distro), `.deb` (Debian, Ubuntu) or `.rpm` (Fedora, openSUSE) |

2. Run it. The installers aren't code-signed yet, so your system warns you the first time:
   - **Windows:** on "Windows protected your PC", click **More info** → **Run anyway**.
   - **macOS:** open the `.dmg`, drag the app to Applications, then right-click it → **Open** → **Open**. If macOS says the app is damaged, run `xattr -cr /Applications/code-agent-desktop.app` in Terminal.
   - **Linux AppImage:** `chmod +x code-agent-desktop_*.AppImage`, then run it.

3. **Install [Git](https://git-scm.com/downloads)** if you don't have it. Undo needs it. The app never touches your project's own Git history; it keeps its own copy elsewhere.

## 2. Get a free API key

The agent needs at least one model provider. Add more than one: when a free model hits its limit, the agent switches to the next one.

| Provider | Cost | How to get a key |
|---|---|---|
| **Groq** | Free tier | Sign in at [console.groq.com/keys](https://console.groq.com/keys) → **Create API Key** → copy it (it's shown only once). Fast, but only a few models. |
| **OpenRouter** | Free models | Sign in at [openrouter.ai/keys](https://openrouter.ai/keys) → **Create Key** → copy it. Many free models; each has a daily request limit. |
| **Ollama** | Free, runs on your computer | No key. Install [Ollama](https://ollama.com), download a model (`ollama pull <model>`), and keep Ollama running. The app finds its models automatically. Needs a reasonably strong computer. |
| **Any OpenAI-compatible service** | Depends | Add it under **Settings → Custom providers** (see [Settings](#7-settings)). |
| **OpenAI** | Paid | Used only if you turn on **Allow paid models**. |

To add a key:
1. Click **Settings** (top right).
2. Paste the key into **Paste an API key** and click **Add key**. The app checks the key and detects the provider.
3. The Models panel on the right fills with that provider's models.

## 3. Your first change

1. Click **Open folder…** in the top bar and pick your project folder.
2. Type a request in the box at the bottom, for example *"Explain what this project does"* or *"Add input validation to the signup form"*.
3. Press **Enter** to send (**Shift+Enter** adds a new line).
4. The agent reads your files (you see lines like `✓ Read src/app.ts`), then proposes changes.
5. Approve or reject each change (see next section).

Tips for free models:
- Ask for one clear change at a time.
- Name the file or function if you know it.
- If a reply stops with **"Stopped after 30 steps"**, click **Continue**.
- Click **New chat** when you switch to an unrelated task: a shorter chat fits more free models.

## 4. Approvals and Undo

- **File edits** show as a diff (red = removed, green = added). Click **Apply** or **Reject**.
- **Commands** (tests, installs, builds) show the exact command. Click **Run** or **Reject**. Commands run in your project folder and always ask first.
- **Undo** (top bar) reverts the agent's last change. The number next to it is how many steps you can undo. Click it again to go further back.
- Want fewer clicks? **Settings → Approvals → Apply file edits without asking.** Edits are still saved for Undo; commands still ask.

The agent can only read and change files inside the folder you opened.

## 5. The Models panel

The right-hand panel lists every model the agent can use, grouped by provider. The agent tries them **top to bottom** and moves on when one is busy, out of quota or too small for the request.

| You see | Meaning |
|---|---|
| Green dot, **Ready** | Can be used now |
| Amber dot, **Limit hit** + countdown | Rate limit reached; it comes back when the countdown ends |
| **No key** | Add a key for that provider in Settings |
| **Key rejected** | The key is wrong or revoked; add a new one |
| **Off** | You turned it off |
| **text mode** | The model has no built-in tool support; the app teaches it tools in plain text. It works, but less reliably |

What you can do:
- **Checkbox** next to a provider: use it or not.
- **↑ ↓** next to a provider: change which provider is tried first.
- Click a provider's name (▶) to open it, then for each model: **↑ ↓** to reorder, **Pin** to always try it first, **Turn off** to skip it.
- **Reset** undoes all your choices. **Refresh** fetches the latest free-model lists (this also happens at every app start).
- The top line shows today's totals: requests and tokens used.

Click **Collapse »** at the bottom to hide the panel; click the thin strip to bring it back.

## 6. Past chats

Every chat is saved automatically.
- Click **☰ History** (top left) or the **Chats** strip to open the list.
- Click a chat to reopen it and keep going. Its project folder opens with it.
- Tick **All folders** to see chats from every project.
- Click **« Collapse** at the bottom to hide the list.

## 7. Settings

| Section | What it does |
|---|---|
| **API keys** | Add or remove keys. You can add several; each shows its provider. |
| **Custom providers** | Up to 3 OpenAI-compatible services (for example LM Studio, vLLM, Together, Mistral). Enter a name, the base address (usually ending in `/v1`, e.g. `http://localhost:1234/v1`) and a key if the service needs one. The app checks the address before saving. |
| **Paid models** | **Allow paid models** lets the agent use OpenAI. They're tried only after every free model. Set a spending limit in your OpenAI account to be safe. |
| **Approvals** | **Apply file edits without asking** (commands always ask). |

## 8. Privacy: what is stored and what is sent

**On your computer:**
- **API keys:** in your system keychain (Windows Credential Manager, macOS Keychain, Linux Secret Service). Never in a plain file.
- **Chats, usage counts, settings and Undo history:** in the app's data folder:
  - Windows: `%APPDATA%\com.yaseenkhatri.codeagentdesktop\`
  - macOS: `~/Library/Application Support/com.yaseenkhatri.codeagentdesktop/`
  - Linux: `~/.local/share/com.yaseenkhatri.codeagentdesktop/`

**Sent to the model provider you use:** your messages, the files the agent reads, and the output of commands you approve. That's how the model sees your code. Nothing is sent anywhere else: no accounts, no tracking, no server of ours. With Ollama, everything stays on your computer.

Don't open folders containing secrets you wouldn't share with the provider (for example `.env` files with production passwords).

## 9. Troubleshooting

| Problem | Fix |
|---|---|
| "Add an API key in Settings first" | Add at least one key (see [section 2](#2-get-a-free-api-key)), or start Ollama |
| Models panel is empty after adding a key | Click **Refresh** in the Models panel |
| Every model shows **Limit hit** | Today's free quotas are used up. The countdowns show when each returns. Adding another provider's key helps most |
| "Switched to …" messages | Normal: a model hit its limit and the agent moved to the next one |
| Ollama models don't appear | Make sure Ollama is running (`ollama list` works) and you've pulled at least one model, then click **Refresh** |
| An error says "git is required for checkpoints and Undo" | Install [Git](https://git-scm.com/downloads), then restart the app |
| The agent edits the wrong thing or loops | Click **Stop**, then **Undo** if needed. Start a **New chat** with a more specific request, or pin a stronger model |
| A custom provider won't save | The base address must answer `<address>/models`. Check the address (usually ends in `/v1`) and the key |

Still stuck? [Open an issue](https://github.com/Yaseenkhatri/code-agent-desktop/issues/new/choose) with your system, app version and what you saw. Never paste your API keys.

## 10. Update or uninstall

- **Update:** download the new installer from the [latest release](https://github.com/Yaseenkhatri/code-agent-desktop/releases/latest) and install it over the old one. Your keys, chats and settings stay.
- **Uninstall:** remove the app the usual way for your system. To remove everything, also:
  1. Delete the data folder listed in [section 8](#8-privacy-what-is-stored-and-what-is-sent).
  2. Remove the `code-agent-desktop` entries from your system keychain (or remove each key in **Settings** before uninstalling).
