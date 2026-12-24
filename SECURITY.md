# Security policy

Code Agent Desktop lets an AI model read your files, propose edits and run shell commands, and it stores your API keys. We take reports about any of that seriously.

## Supported versions

Only the [latest release](https://github.com/Yaseenkhatri/code-agent-desktop/releases/latest) gets security fixes. Please update before reporting.

## Reporting a vulnerability

**Do not open a public issue.** Report it privately instead:

1. Go to the repository's **Security** tab.
2. Click **Report a vulnerability**.
3. Describe the problem, the steps to reproduce it, and the version and OS you used.

Never include real API keys. If a key appears in your report, revoke it at the provider first.

We aim to reply within 7 days and to fix confirmed issues in the next release. You'll be credited in the release notes unless you'd rather not be.

## What counts

Examples of what we want to hear about:

- The agent reading or writing a file **outside the project folder** (escaping `resolve_in_workspace`).
- A file edit or shell command running **without your approval**, or without a checkpoint for Undo.
- API keys leaking: written to the database, logs, chat history or anywhere other than the OS keychain, or sent to the wrong provider.
- A paid model (OpenAI) being used while *Allow paid models* is off.
- Model output that makes the app do something you didn't approve (prompt injection that bypasses the approval card).

Not in scope:

- A model giving bad advice, or proposing a harmful command that **you** then approve. The approval card exists so that you decide.
- Commands you approved doing what they say. Approved commands run with your permissions; the app is not an OS sandbox.
- Problems in the AI providers themselves (Groq, OpenRouter, OpenAI, Ollama): report those to the provider.
- Unsigned installers showing operating system warnings. Code signing is planned.
