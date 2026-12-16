# STATE.md — Salted

Snapshot, rewritten in place. Current facts only; history is in `CHANGELOG.md`, `DECISIONS.md` and git.

## Where it stands

- Latest published: 1.0.1, released 2026-12-16: tag `salted-v1.0.1` on `dd85dac`, release run 49749925582, signed with Ed25519 + ML-DSA-87, provenance attested, published at https://github.com/akshit-bansal11/salted/releases/tag/salted-v1.0.1. 1.0.0 (2026-12-15, `013eb2b`) is the previous release. The site links its Download buttons to the latest release (`RELEASED = true`).
- Releases publish directly: `release.yml` creates the release with `--latest` once the owner approves the `release` environment (`DECISIONS.md`, 2026-12-16).
- winget: https://github.com/microsoft/winget-pkgs/pull/507042 (1.0.0) failed Microsoft's Installers Scan (label `Validation-Defender-Error`): Defender blocked the unsigned installer. Next step is the owner's: submit `Salted-1.0.1.exe` to https://www.microsoft.com/en-us/wdsi/filesubmission as a false positive, then submit 1.0.1 to winget in place of 1.0.0.
- Release key: the public half is in `crates/salted-core/release-key.pub`; the secret is in the `release` environment as `SALTED_SIGNING_KEY`.
- Stack (`TECH-STACK.md`): Rust workspace (`crates/salted-core`, `crates/salted-sign`, `app` on Tauri 2.13), plain-JS page in `ui/`, static site in `site/`. Design: `docs/DESIGN.md`. Theme "Rock Salt" in `ui/app.css` and `site/app/globals.css` (`DECISIONS.md`).
- Work goes through pull requests. Repository settings: ruleset "Protect main" (no deletion or force-push, pull request with squash merge, `ci-ok` required), ruleset "Protect release tags" (`salted-v*`, admins only), SHA-pinned actions required, read-only workflow token, CodeQL default setup, secret scanning with push protection, Dependabot alerts and security updates, private vulnerability reporting, `release` environment with the owner as required reviewer and only `salted-v*` tags.
- CI (`.github/workflows/ci.yml`): gate, Windows and macOS tests, cargo-deny, fuzzing, page journeys in Chromium and WebKit, site gate, builds, signer, secret scan, icons, benchmarks, dependency review, pull request title check, coverage (reported, no threshold yet). `ci-ok` waits for all of them. `post-deploy` checks the live site after a push to `main` and is not part of `ci-ok`. `release.yml` refuses a tag whose commit is not on `main` or has no passing `ci-ok`.
- Lockout: wrong attempts back off 1 s doubling to 30 s, 10 failures lock 15 min. A lockout file that cannot be read or parsed fails closed: it locks for 15 min and is written back whole, never reset to no failures (`lockout.rs`, `docs/DESIGN.md` T3).
- Open and accepted work: `OPEN_ITEMS.md`. Docs and code that disagree: `DRIFT.md`.

## Measured (CI, ubuntu-22.04, run 47496835084)

| What | Result | Target |
| --- | --- | --- |
| Unlock, Argon2id 128 MiB (format v1 default then), 1,000 entries | 273 ms | ≤ 1 s, now at 256 MiB: UNKNOWN until CI re-measures |
| Save one entry in 1,000 | 1.70 ms | ≤ 50 ms |
| Peak RSS of the benchmark process | 191 MB (at 128 MiB) | < 450 MiB (raised for Argon2id 256 MiB): UNKNOWN until CI re-measures |

The `bench` job writes the current numbers to each run's summary and uploads `bench.txt`.

## Not verified

- The page is driven in Chromium and WebKit by `e2e/` against a fake Rust side (`e2e/fake-tauri.js`). The owner checked the real Windows app by hand (create, recover, add/edit/delete, Undo, shortcut switch, generator, idle lock, export, restore, check a download).
- macOS and Linux builds have not run on hardware.
- `release.yml` has not completed a release yet.
- Vercel Deployment Protection for the site: not verified (`TECH-STACK.md`).

## Housekeeping on CI

No Rust or Node toolchain runs on the maintainer's machine. After a `Cargo.toml` change or a format failure: `gh workflow run lockfile.yml --ref <branch>`. It commits the lockfile, `cargo fmt` and Biome's safe fixes. Its commit does not start CI; push again afterwards.
