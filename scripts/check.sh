#!/usr/bin/env bash
# The quality gate. CI runs exactly this; so does anyone with the toolchains.
# Format → lint (Rust, JS, CSS) → type-check (JS) → tests. Any finding exits non-zero.
#
# The page has no npm dependencies and no lockfile, so Biome and TypeScript
# run through npx at exact pinned versions (TECH-STACK.md records why).
set -euo pipefail

BIOME="@biomejs/biome@2.6.10"
TYPESCRIPT="typescript@7.0.2"

cargo fmt --all --check
npx --yes "$BIOME" ci ui e2e
cargo clippy --workspace --all-targets --locked -- -D warnings
npx --yes -p "$TYPESCRIPT" tsc -p ui/tsconfig.json
cargo test --workspace --locked
