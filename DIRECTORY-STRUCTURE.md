# DIRECTORY-STRUCTURE.md — Salted

Regenerate with `git ls-files | sed 's#/[^/]*$##' | sort -u` when folders change; do not hand-edit entries.

```text
.github/workflows/      ci.yml (gate, platforms, deny, fuzz, bench, build, signer, secrets),
                        lockfile.yml, release.yml (drafts only), site.yml
app/                    Tauri shell: src/main.rs (commands), src/dto.rs, src/file_dialog.rs,
                        tauri.conf.json, capabilities/, icons/
assets/                 logo and social previews
crates/salted-core/     the engine: crypto, format, store, vault, release
                        (signatures), lockout, names, password, generator, clipboard;
                        tests/kat.rs, benches/vault.rs, release-key.pub
crates/salted-sign/     release key generation and signing tool
docs/                   DESIGN.md (threat model, format, PQ placement), RELEASING.md
fuzz/                   cargo-fuzz targets: parse_vault, verify_release
scripts/check.sh        the quality gate
site/                   the website (Next.js, its own gate in site.yml)
ui/                     the page: index.html, *.js (ES modules), app.css, tsconfig.json
```
