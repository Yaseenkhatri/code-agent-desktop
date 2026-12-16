<!-- PR title must follow Conventional Commits, e.g. "feat(router): reorder model chain". Target branch: staging. -->

## What
<!-- What does this change do? One or two sentences. -->

## Why
<!-- The problem it solves. Link the issue: "Closes #123". -->

## How I tested it
<!-- Unit tests added? What did you try manually in `npm run tauri dev`? Which provider/model? -->

## Screenshots
<!-- For UI changes. Delete this section otherwise. -->

## Checklist
- [ ] PR targets `staging` (or `main` only for a hotfix/release)
- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` and `npm run build` pass locally
- [ ] New logic has unit tests; bug fixes have a test that fails without the fix
- [ ] No approval, checkpoint, path-check or API-key handling was bypassed
- [ ] Docs updated if behaviour or setup changed (`docs/DEVELOPMENT.md`, `AGENTS.md`)
