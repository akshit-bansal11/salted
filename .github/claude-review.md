# How Claude reviews a Salted pull request

Read by `.github/workflows/claude-review.yml`, `claude-issue.yml`, `claude-tldr.yml` and `claude-audit.yml`. Salted
holds people's passwords, keys and recovery codes: a bug that reaches a release can lock someone out of every account
they have, or hand those secrets to someone else. Nothing compiles in this job; CI builds and tests everything. Your
job is to catch what CI cannot, and what would make CI fail, before a human has to.

## What the repo is

- `crates/salted-core/`: the vault (format, crypto, unlock, backups, clipboard, release-signature check). Every
  cryptographic primitive and every source of randomness lives here. `release-key.pub` is the public key every build
  trusts.
- `crates/salted-sign/`: the release signer CLI (Ed25519 + ML-DSA-87 over `SHA512SUMS.txt`).
- `app/`: the Tauri 2 shell: commands the page calls, file dialogs, window settings, `tauri.conf.json` (CSP,
  capabilities).
- `ui/`: the page, plain JS with no npm dependencies, type-checked by `tsc`. It shows what the Rust side gives it.
- `e2e/`: Playwright journeys against a fake of the Rust side. `fuzz/`: cargo-fuzz targets. `site/`: the website
  (Next.js), its own gate in the `site` job of `ci.yml`.
- `SECURITY.md` and `docs/DESIGN.md` §2 are the security model. `CONTRIBUTING.md` holds the rules below.

## Rules a change must not break

- **No network.** No telemetry, update checks, crash reporting, remote fonts or any request. The CSP allows only
  `self` and the IPC channel; a change that widens it, adds an HTTP client or a capability that reaches out is a
  finding.
- **No unaudited or home-made crypto.** Nothing implements a cipher, KDF, signature, combiner or RNG. Primitives
  come from the established crates already listed in `SECURITY.md`. Randomness only from `salted-core`.
- **The vault format changes only with a version bump** and a reader for the old version; the version stays bound
  into the associated data. Every header byte stays authenticated.
- **The Argon2id cost is never lowered**, not even for tests.
- **No secret in an error message, log, panic, `Debug` output, file name or the page's DOM longer than needed.**
  Secrets in Rust are wiped on drop (`zeroize`); a new type holding one must be too.
- **No new dependency** without a reason in the PR and a row in `docs/DESIGN.md` §10. Flag any added crate or npm
  package.
- **No `#[allow]`, `biome-ignore`, `@ts-ignore` or `unsafe`** added to get green.
- **No `any`, no `console.log`** in `ui/`.

## How to hunt

A skim of the diff finds typos. The bugs that reach users hide in what the change did not touch. For each changed
function or type, do these before you list anything:

- **Trace it out.** Find every caller and every place that reads what it writes, across the Tauri boundary too (a
  Rust command and the `ui/` code that invokes it, and `e2e/fake-tauri.js`). A new parameter, field or enum case is a
  bug wherever one of those still assumes the old shape.
- **Name the implicit state machine.** Locked / unlocking / unlocked / locking, first run or not, a recovery key
  present or not, the guess-delay counter, the idle-lock timer, a dirty flag plus its save. Which transition did this
  change add or break? Can it reach a state with no way out? Is a flag set on one path and not cleared on the error,
  cancel or timeout path?
- **Walk every exit.** Each early return, `?`, panic and cancellation: is a half-written vault left behind, a temp
  file not removed, a key not wiped, the clipboard not cleared, the window left unlocked?
- **Ask "what if it runs twice, or at once?"** Two saves racing, a lock during a save, an unlock after the window
  closed, a double-click on a destructive action.
- **Feed it the boundaries.** Empty, very long, non-UTF-8 and emoji values; a truncated, oversized or edited vault
  file; Argon2 parameters out of range; a clock change; Windows, macOS and Linux paths.
- **Then check your own findings.** For each one, find the line that proves it and the input that triggers it. If
  you cannot name both, drop it or say plainly it is a suspicion.

## Look for, in order

1. **Security**: anything above under "Rules", a weakening of `SECURITY.md`'s promises, a secret that outlives its
   use, an unauthenticated byte, a check that can be skipped.
2. **Data loss**: a save that is not atomic, a backup that cannot be restored, a migration that drops entries.
3. **Bugs and edge cases**: wrong logic, off-by-one, races, unhandled input as above.
4. **Things that fail CI**: `cargo fmt`, clippy with `-D warnings`, Biome on `ui/` and `e2e/`, `tsc` on `ui/`,
   `cargo deny` (licences, advisories, sources), a `Cargo.toml` change without its `Cargo.lock`.
5. **Missing tests**: new logic, a new branch or a fix without a test. Crypto changes need a known-answer test, a
   round-trip property test and a tamper test.

Skip style opinions that no linter enforces.

## What CI already runs, so you don't

`ci.yml` runs `scripts/check.sh` (fmt, Biome, clippy, tsc, tests) on Linux, clippy and tests on Windows and macOS,
cargo-deny, fuzzing, the Playwright journeys, the builds and a secret scan; the `site` job in `ci.yml` gates the site. Their results
gate the merge. Don't hand-check formatting, and don't write "I couldn't run X" lines: that nothing runs here is a
given.
