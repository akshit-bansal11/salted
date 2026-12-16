# OPEN_ITEMS.md — Salted

Deferred, accepted or unprovisioned work. An entry is **deleted** when done, never struck through.

| Item | Why it is open | What closing it means | Opened |
| --- | --- | --- | --- |
| Claude workflows switched off | The repository has no `CLAUDE_CODE_OAUTH_TOKEN`; every Claude job (`claude*.yml`) is skipped unless the repository variable `CLAUDE_ENABLED` is `true` | Add the secret (made with `claude setup-token`), set `CLAUDE_ENABLED=true`, and optionally require `claude-review` in the "Protect main" ruleset | 2026-12-10 |
| macOS and Linux builds never run on real hardware | CI only | A person runs the dmg, AppImage and deb | 2026-12-05 |
| Not code-signed or notarized | Authenticode and Apple Developer Program cost money yearly | Sign in `release.yml`; the maintainer decides | 2026-12-05 |
| No pre-commit hook (CI-SPEC CI-10), so no staged-diff secret scan (CI-12) either | The maintainer's machine runs no toolchain; a hook would have nothing to run. Secrets are caught by push protection and by gitleaks over full history in CI | Add a hook running the lint and a staged-diff scan if contributors with toolchains appear | 2026-12-05 |
| Accepted advisories in `deny.toml` | Tauri's Linux GTK stack and tauri-utils pull unmaintained crates | Re-check by 2027-03-05, or when Tauri drops them | 2026-12-05 |
| `crates/salted-core/src/vault/tests.rs` is 1,208 lines, over the 1,000-line limit | Left over after the file splits in #10; noted in that PR | Split it by area (create, unlock, notes, recovery) | 2026-12-15 |
| Biome, TypeScript and linkinator run through `npx` at exact versions with no lockfile (CI-15) | The page has no `package.json`, so there is nothing to lock; the versions are written in `scripts/check.sh`, `lockfile.yml` and `ci.yml` | Re-check the pins by 2027-03-15, or give the tools a lockfile | 2026-12-15 |
| Dependabot ignores TypeScript >= 6.1.0 for `site/` | `eslint-config-next` peers on `typescript` below 6.1.0, and typescript-eslint does not support TS 7 | Re-check by 2027-03-15 and drop the ignore in `.github/dependabot.yml` once both support it | 2026-12-15 |
| `ui/app.css` is about 1,870 lines, over the 1,000-line limit (CODE-06) | Deferred from the 2026-12-16 review; a split changes how the page loads its styles | Split it along its section boundaries (base and tokens, gate and vault layout, dialogs and notes) | 2026-12-16 |
| The `release` environment's only reviewer is the owner who pushes the tag (`prevent_self_review: false`) | Accepted for a single-maintainer repo (CD-02): approving the environment is the one human check before signing and publishing | Add a second reviewer if the repo gets another maintainer | 2026-12-16 |
| Field-level errors in `askDialog` (UX-17) | Deferred from the 2026-12-16 review: `work` can only throw one message, shown under the form; the mismatch on "Confirm new master password" is not marked on its field | Let `work` name the field a failure belongs to, mark it with `setError` and focus it | 2026-12-16 |
| Leaving an edit row or the Notes view by switching project or view drops unsaved input without asking, and Notes loses its scroll positions | Deferred from the 2026-12-16 review; only starting another row's edit asks first | Route `switchTo` and `setNotesShown` through the same discard prompt, and keep the note list and note text scroll across hide and show | 2026-12-16 |
