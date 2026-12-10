## What

<!-- One or two sentences: what changes for someone using Salted. -->

## Why

<!-- The problem, and what you rejected on the way to this. -->

## Checks

- [ ] `bash scripts/check.sh` is clean (or CI's `ci-ok` is green)
- [ ] Tests added or changed for new logic, a new branch or a bug fix (crypto: known-answer, round-trip and tamper tests)
- [ ] No network code, no new cryptography, no secret in an error, log or panic
- [ ] New dependency: the reason is below, and `docs/DESIGN.md` §10 has its row
- [ ] Vault format change: version bumped, the old version still reads
- [ ] A line under Unreleased in `CHANGELOG.md`
- [ ] Docs updated if behaviour or setup changed
