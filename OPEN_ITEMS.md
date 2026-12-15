# OPEN_ITEMS.md — Salted

Deferred, accepted or unprovisioned work. An entry is **deleted** when done, never struck through.

| Item | Why it is open | What closing it means | Opened |
| --- | --- | --- | --- |
| Real-desktop pass only partly done | The owner ran the Windows CI build on 2026-12-10: migration from Saltcellar, unlock, lock, lock on Windows+L and notes work. CI drives everything else only against `e2e/fake-tauri.js` | The rest by hand on Windows: create (with and without recovery), recover, add/edit/delete, generator, export, restore, check a download, idle lock, Undo after a delete, and the Trusted Types CSP (`app/tauri.conf.json`) in the real WebView | 2026-12-05 |
| Claude workflows switched off | The repository has no `CLAUDE_CODE_OAUTH_TOKEN`; every Claude job (`claude*.yml`) is skipped unless the repository variable `CLAUDE_ENABLED` is `true` | Add the secret (made with `claude setup-token`), set `CLAUDE_ENABLED=true`, and optionally require `claude-review` in the "Protect main" ruleset | 2026-12-10 |
| macOS and Linux builds never run on real hardware | CI only | A person runs the dmg, AppImage and deb | 2026-12-05 |
| Not code-signed or notarized | Authenticode and Apple Developer Program cost money yearly | Sign in `release.yml`; the maintainer decides | 2026-12-05 |
| No pre-commit hook (CI-SPEC CI-10) | The maintainer's machine runs no toolchain; a hook would have nothing to run | Add one if contributors with toolchains appear | 2026-12-05 |
| Accepted advisories in `deny.toml` | Tauri's Linux GTK stack and tauri-utils pull unmaintained crates | Re-check by 2027-03-05, or when Tauri drops them | 2026-12-05 |
| `site/` describes the 1.x app | The website was kept as-is; its copy names AES-256-GCM and the 1.x format | Update the site's copy when 1.0.0 is released | 2026-12-05 |
| `crates/salted-core/src/vault/tests.rs` is 1,208 lines, over the 1,000-line limit | Left over after the file splits in #10; noted in that PR | Split it by area (create, unlock, notes, recovery) | 2026-12-15 |
| Dependabot PR #5 (site group) is stale | It was opened before `dependabot.yml` ignored TypeScript >= 6.1.0, fails `site`, and did not answer `@dependabot recreate` | Close it, or let Dependabot replace it on its next run | 2026-12-15 |
