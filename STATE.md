# STATE.md — Salted

Snapshot, rewritten in place. Last updated 2026-12-15 (1.0.0 release prepared).

## Where it stands

- **Salted 1.0.0, release under way.** On 2026-12-15 the owner confirmed the Windows build of `main` at `7ffdc80` works and asked for the release; `CHANGELOG.md` dates 1.0.0 2026-12-15, then `salted-v1.0.0` is tagged and `release.yml` drafts the release for the owner to approve and publish. Release key made by the owner 2026-12-09 (public half in `crates/salted-core/release-key.pub`, secret in the `release` environment as `SALTED_SIGNING_KEY`).
- 2026-12-10: the repository was deleted and created again with all of the above as one commit on `main` (DECISIONS.md). All work since goes through pull requests.
- Stack (recorded in `TECH-STACK.md`): Rust workspace (`crates/salted-core`, `crates/salted-sign`, `app` on Tauri 2.13), plain-JS page in `ui/`, static site in `site/`. Design: `docs/DESIGN.md`. Theme "Rock Salt" in both `ui/app.css` and `site/app/globals.css` (DECISIONS.md).
- CI on the same tree before the recreation (old repository, commit a0a42c2): every job green, `ci-ok` included, on Windows, macOS and Linux, page journeys in Chromium and WebKit.
- 2026-12-09 bug hunt: three reviews (core, shell, page), fixes, then an independent final review and its fixes. Fixed, each with a test: an orphaned `.bak` is kept as `vault.salted.bak.orphan-<secs>` by create, restore and migration, never overwritten; an issued recovery key is never lost and stays unconfirmed until typed back, with confirmation tied to that key's token; no key is shown after a lock; export writes atomically and refuses the data folder; lockout clamped to 15 min and written back; idle lock counts wall-clock time, so a long sleep locks; the old Saltcellar vault is copied in once (marker file); hidden values sit in password inputs; dialogs cannot close mid-request. Accepted limits are in `OPEN_ITEMS.md`.
- 2026-12-10, at the owner's request: master passwords compared in NFC (NIST SP 800-63B Rev. 4 section 3.1.1.2), a wiping global allocator in the app, lock on OS sleep and screen lock on all three OSes, the GTK file dialog on Linux, and the watcher reading without the file lock.
- 2026-12-10: encrypted notes inside the vault (docs/DESIGN.md "Notes (in the body)"), with import, overwrite-and-delete of the imported original (identity and SHA-512 checked through the open handle), plain export after a warning, autosave and conflict checks. Deep-reviewed; findings fixed.
- Repository set up like Edgepad: ruleset "Protect main" (no deletion or force-push, pull request with squash merge, `ci-ok` required), ruleset "Protect release tags" (`salted-v*`, admins only), SHA-pinned actions required, read-only workflow token, CodeQL default setup, secret scanning with push protection, Dependabot alerts and security updates, private vulnerability reporting, `release` environment with the owner as required reviewer and only `salted-v*` tags.
- 2026-12-14 to 2026-12-15: a house-rules audit of the whole project, merged as PRs #6 (CI hardening, site gate inside `ci-ok`, Node 26, `DIRECTORY-STRUCTURE.md` check, support address `support@makeitsalted.com`, a 7-day acknowledgement promise in `SECURITY.md`), #7 (site headers, motion, copy, accessibility; download buttons say "Coming with 1.0.0"), #8 (clipboard clear reads the sequence after closing, 16 KiB master-password cap, lockout on the wall clock, `.bak` replaced before the vault, shred handle fixes), #9 (10-second Undo for deletes, an off switch for the `/` and `?` shortcuts, Trusted Types in the app CSP, accessibility) and #10 (cleanup, file splits, HKDF-SHA-512 Wycheproof and ML-DSA-87 ACVP sigVer known-answer vectors). Every merge had `ci-ok` green.

## Measured (CI, ubuntu-22.04, run 47496835084)

| What | Result | Target |
| --- | --- | --- |
| Unlock, Argon2id 128 MiB (format v1 default then), 1,000 entries | 273 ms | ≤ 1 s, now at 256 MiB: CI re-measures |
| Save one entry in 1,000 | 1.70 ms | ≤ 50 ms |
| Peak RSS of the benchmark process | 191 MB (at 128 MiB) | < 450 MiB (raised for Argon2id 256 MiB; CI re-measures) |
| Rust tests (CI run 49467853661, PR #10) | 172 + 20 unit/property + 7 known-answer, all pass | |
| Fuzzing, 60 s per target | parse_vault 16.9 M, verify_release 22.9 M runs; no crash | |

## Not verified

- The page is driven in Chromium and WebKit by `e2e/` against a fake Rust side (`e2e/fake-tauri.js`). The real Windows app was checked by hand by the owner on 2026-12-10 (migration, unlock, lock, notes) and on 2026-12-15 (create, recover, add/edit/delete, Undo, shortcut switch, generator, idle lock, export, restore, check a download).
- macOS and Linux builds not run on hardware.
- `release.yml` has not run before `salted-v1.0.0`.

## Housekeeping on CI

No Rust or Node toolchain runs on the maintainer's machine. After a `Cargo.toml` change or a format failure: `gh workflow run lockfile.yml --ref <branch>`. It commits the lockfile, `cargo fmt` and Biome's safe fixes. Its commit does not start CI; push again afterwards.
