# Contributing

Salted is small on purpose. The bar for a change is that it makes the vault better for someone using it, and that it passes the gate CI runs.

## Rules that are not up for debate

- **No network code, ever.** No telemetry, update checks, crash reporting or remote fonts. The content security policy allows only `self` and the IPC channel.
- **No new cryptography.** Every primitive comes from an established crate. Nothing in this repo implements a cipher, KDF, signature, combiner or random number generator.
- **Every primitive and every source of randomness lives in `salted-core`.** The page shows what the Rust side gives it.
- **The vault format changes only with a version bump** and a reader for the old version, and the new version stays bound into the associated data.
- **The Argon2id cost is never lowered,** not even for tests. Tests use fewer password operations instead.
- **No secret in an error message, log or panic.**
- **A new dependency needs a reason** in the pull request and a row in `docs/DESIGN.md` §10.

## Making a change

1. Branch from `main`.
2. Add or change a test when you add logic, a branch or a fix. Crypto changes need a known-answer test from the spec, a round-trip property test and a tamper test.
3. Run `bash scripts/check.sh` until it is clean (format, Biome, clippy with `-D warnings`, TypeScript check of `ui/`, all tests). No `#[allow]`, `biome-ignore` or `@ts-ignore` to get green.
4. After changing a `Cargo.toml`, run the **lockfile** workflow on your branch (`gh workflow run lockfile.yml --ref <branch>`); it commits `Cargo.lock`.
5. Commit with a [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) subject and a body that says what changed, why, and what you rejected.
6. Add a line under **Unreleased** in `CHANGELOG.md`, and open a pull request against `main`. CI's `ci-ok` check must pass.

## Releases

The maintainer releases from `salted-vX.Y.Z` tags; the workflow publishes the release once the maintainer approves the `release` environment. See [docs/RELEASING.md](docs/RELEASING.md).
