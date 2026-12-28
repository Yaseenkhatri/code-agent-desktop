# Contributing to Code Agent Desktop

Thanks for helping. This file covers **how changes get into the project**. For setup, architecture and how the code works, read the [Developer Guide](docs/DEVELOPMENT.md) first.

> **⚠️ Open every pull request into `staging`, not `main`.**
> `main` holds only released code and is the branch you see first on GitHub. Pull requests into `main` are not merged: an automatic check fails them. If you opened one by mistake, click **Edit** next to the PR title and change the base branch to `staging`.

## The short version
1. Branch off `staging` (not `main`, the default branch): `git checkout staging && git pull && git checkout -b feat/short-name`
2. Make one focused change, with tests.
3. Run the checks (below), then push and open a pull request **into `staging`**. GitHub suggests `main` as the base: change it to `staging` before you click **Create pull request**.
4. Get the maintainer's approval and green CI; the maintainer squash-merges.

Never push directly to `main` or `staging`. Both are protected, so GitHub will refuse.

---

## Branches

| Branch | Purpose | Who merges into it |
|---|---|---|
| `main` | **Default branch.** Released code only: what users see. Every release is a tag on `main`. | Maintainers only, from `staging` (or a hotfix). Other PRs into `main` fail the *Main PR Guard* check |
| `staging` | Integration branch: the next release, tested together. **Target for all PRs.** | The maintainer, through an approved PR |
| `feat/…`, `fix/…` etc. | Your work. One branch per change. | You |

```text
feat/router-ui ──PR──▶ staging ──release PR──▶ main ──tag vX.Y.Z──▶ installers
fix/edit-crlf  ──PR──▶ staging
```

### Branch names
`<type>/<short-description>` in lowercase with hyphens:

| Type | Use for |
|---|---|
| `feat/` | New feature (`feat/reorder-model-chain`) |
| `fix/` | Bug fix (`fix/undo-deleted-files`) |
| `docs/` | Documentation only |
| `refactor/` | Code change with no behaviour change |
| `test/` | Tests only |
| `chore/` | Tooling, CI, dependencies |
| `hotfix/` | Urgent fix for a released version (see [Hotfixes](#hotfixes)) |

### Keep your branch up to date
If `staging` moves while you work, update your branch before asking for review:
```bash
git fetch origin
git rebase origin/staging      # or: git merge origin/staging
git push --force-with-lease    # only needed after a rebase
```
Only force-push **your own** branches, never `main` or `staging`.

---

## Commits

We use [Conventional Commits](https://www.conventionalcommits.org):
```text
feat: show rate-limit countdown per model
fix(router): skip provider after 401 until key changes
docs: explain shadow-git checkpoints
```
- Type is one of: `feat`, `fix`, `docs`, `refactor`, `test`, `chore`, `perf`.
- Optional scope in brackets: `router`, `agent`, `tools`, `ui`, `db`, `ci`.
- Present tense, under 72 characters.

Because PRs are squash-merged, **the PR title becomes the commit on `staging`**, so the PR title must follow this format too.

---

## Pull requests

### Before you open one
Run exactly what CI runs:
```bash
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cd ..
npm run build
```
For UI or agent-loop changes, also try it in `npm run tauri dev` against a small project.

### Rules
1. **Target `staging`**, not `main`.
2. **One change per PR.** Aim for under about 400 changed lines; split bigger work into a series.
3. **Title** in Conventional Commit format (see above).
4. **Fill in the template:** what changed, why, how you tested it, screenshots for UI changes.
5. **Tests:** new logic needs unit tests. Bug fixes need a test that fails without the fix.
6. **CI must be green.** Clippy fails on any warning.
7. **Maintainer approval** is required: [`.github/CODEOWNERS`](.github/CODEOWNERS) lists who must approve. Other contributors are welcome to review too, but their approval alone doesn't unlock merging.
8. **The maintainer merges**, using squash and merge for feature PRs. The branch is deleted automatically after merge.
9. Mark work in progress as a **draft PR**.

### Reviewing
- Review within 2 working days, or say you can't.
- Check correctness first, then the [security rules](docs/DEVELOPMENT.md#security-rules-do-not-break-these), then readability.
- Approve when it's good enough to merge; leave optional nits as "nit:" comments.
- Ask for changes only for real problems, and say what would fix them.

### Changes that need discussion first
Open an issue before writing code for:
- new tools the agent can call (each one lowers small-model accuracy),
- new dependencies (build time and disk use matter for contributors on small machines),
- database schema changes,
- anything that touches approvals, checkpoints, path checks or API key storage.

---

## Releases (maintainers)

1. Make sure `staging` is green and has been tested in `npm run tauri dev`.
2. Bump the version in **all three** files on a `chore/release-x.y.z` branch, and merge it to `staging` through a PR:
   - `package.json`
   - `src-tauri/Cargo.toml`
   - `src-tauri/tauri.conf.json`
3. Open a PR from `staging` → `main` titled `release: vX.Y.Z`.
4. Merge it with **"Create a merge commit"** (not squash), so `main` and `staging` keep the same history.
5. Tag the merge commit on `main`:
   ```bash
   git checkout main && git pull
   git tag vX.Y.Z && git push origin vX.Y.Z
   ```
6. The Release workflow builds installers for Windows, macOS and Linux into a **draft** GitHub Release. Check it, write release notes, publish.
7. If one platform's build fails or is cancelled (for example, no macOS runner was available), rebuild just that platform: **Actions** → **Release** → **Run workflow**, enter the tag (`vX.Y.Z`) and pick the platform. The installers are added to the same draft.

We follow [Semantic Versioning](https://semver.org). Before 1.0, minor versions may contain breaking changes.

### Hotfixes
For an urgent bug in a released version:
1. Branch from `main`: `git checkout -b hotfix/short-name origin/main`
2. Open a PR into **`main`**, get it reviewed, merge, and tag a patch release (`vX.Y.Z+1`).
3. Immediately open a PR from `main` → `staging` so the fix isn't lost in the next release.

---

## Outside contributors
No write access? Fork the repo: on the fork page, **untick "Copy the `main` branch only"** so your fork gets `staging` too. Create your branch from `staging` in the fork, and open a PR from your fork into `staging` of this repository. Everything else is the same.

## Reporting bugs
Open an issue and choose **Bug report**: the form asks for what you did, what you expected, what happened, your OS, and which provider/model was active (shown in the app header). Ideas go in **Feature request**. **Never paste API keys** in issues, logs or screenshots.

**Security problems** (the agent escaping the project folder, skipping an approval, leaking keys) are reported privately: see [SECURITY.md](SECURITY.md).

## Dependency updates
Dependabot opens weekly PRs into `staging` for npm, Cargo and GitHub Actions updates (minor and patch updates grouped). They go through CI and maintainer approval like any other PR.

## Code of conduct
Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

## License
By contributing, you agree your contributions are licensed under the [MIT License](LICENSE).
