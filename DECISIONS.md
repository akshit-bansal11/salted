# DECISIONS.md — Salted

Append-only. Decisions of the 1.x app were on tag `legacy-1.1.0-final`, removed 2026-12-06 (entry at the end).
The maintainer's instruction for the rebuild (2026-12-05): "full rebuild … do not
ask me anything, make decisions yourself … secure, privacy first, PQC compliant",
and "a complete new app, so we start from version 1.0.0".

## 2026-12-05 — Tauri 2 with a Rust core, not a pure-Rust GUI

**Decided:** Tauri 2.13 shell, all cryptography and file handling in `saltcellar-core`,
a plain HTML/CSS/JS page with no npm runtime dependencies.
**Rejected:** eframe/egui 0.38 (its README names screen-reader support on Windows and
macOS only), Slint 1.19 (GPL or Slint licence; accessibility coverage not documented),
iced 0.14 (last release a year old; accessibility not documented). A pure-Rust UI
would drop the web view and npm from the attack surface, but accessibility on all
three systems is required (UI-SPEC), and the web view delivers it today.

## 2026-12-05 — XChaCha20-Poly1305 for the vault, not AES-256-GCM

**Decided:** XChaCha20-Poly1305 with random 192-bit nonces.
**Rejected:** AES-256-GCM (1.x). Random 96-bit nonces are bounded per key and fatal on
reuse; XChaCha needs no nonce bookkeeping and is constant-time without AES-NI.

## 2026-12-05 — Post-quantum only in release signing; no X-Wing yet

**Decided:** the vault stays symmetric. ML-DSA-65 + Ed25519 sign releases, both required.
**Rejected:** adding sync, sharing or device pairing (the only places X-Wing would
belong) in 1.0.0: they add network and key-exchange surface the product promises not
to have. The slot table leaves room for a future X-Wing slot.
**Rejected:** ML-DSA alone (its crate is unaudited by its own README) and
libcrux-ml-dsa 0.0.12 (pre-release per its README).

## 2026-12-05 — No in-app updater; the app checks downloads instead

**Decided:** the installed app verifies a downloaded release against its built-in
hybrid key (Settings → Check a downloaded update). Releases are drafts until the
maintainer publishes them.
**Rejected:** tauri-plugin-updater: it needs network access and signs classically only.

## 2026-12-05 — Import 1.x backups; do not open 1.x vaults as working vaults

**Decided:** a read-only importer for `.lokey` v1–v3 (AES-GCM), into an unlocked
new vault, newer entry wins. Files with a non-empty HPKE inbox are refused with
instructions, so `hpke` is not carried.
**Rejected:** a CSV/.env importer (the maintainer's backup format was not described;
the 1.x app's own export is the documented backup). Add one if needed.

## 2026-12-05 — Release tags `saltcellar-vX.Y.Z`

**Decided:** the rebuild restarts at 1.0.0 with tags `saltcellar-v1.0.0` onward.
**Rejected:** reusing `v1.0.0` (it names the legacy app's release; deleting or moving a
published tag breaks every link and checksum made against it).

## 2026-12-05 — Recovery key 256 bits; Argon2id 128 MiB

**Decided:** recovery keys are 256 random bits (52 characters); default Argon2id
128 MiB, t=3, p=1, floor 64 MiB / t=2.
**Rejected:** 160-bit keys (1.x): about 80 bits after Grover. 64 MiB default (1.x): the
benchmark target (≤ 1 s unlock) leaves room for twice the memory.

## 2026-12-05 — UI redesigned to the framed-sheet desktop style

**Decided:** a tinted frame (sidebar, top bar, status strip) around one white sheet, system fonts, one teal accent; saffron is kept only in the mark, because the 1.x web-page look read as a website, not a desktop tool.

2026-12-06: Removed the 1.x .lokey importer before release; the owner migrated by hand and no other 1.x users exist, so the AES-GCM/PBKDF2 code path and its fuzz target go.

2026-12-06: Renamed Saltcellar to Salted (tagline "Make it salted.", makeitsalted.com), chosen by the owner; identifier com.makeitsalted.salted; v1 magic bytes kept; one-time copy of the vault from the old data folder.

2026-12-06: The owner asked to move to NSA CNSA 2.0, "do everything CNSA requires and make it as secure as possible". Chosen: vault format v2 with AES-256-GCM, each seal under its own HKDF-SHA-512 key (32-byte salt, random 96-bit nonce), replacing XChaCha20-Poly1305 (kept read-only for v1); Argon2id 256 MiB, t=3, p=1; release signatures ML-DSA-87 + Ed25519, both required, replacing ML-DSA-65; SHA512SUMS.txt replacing SHA256SUMS.txt; no LMS/XMSS (stateful one-time keys cannot be kept safe in CI); no ML-KEM (no key exchange exists). Algorithms only: not a FIPS 140-3 validated module.

2026-12-06: The owner chose to publish Salted 1.0.0 on a clean repository: the six Saltcellar releases (v0.0.1–v1.1.0) and their tags, the `legacy` branch and the `legacy-powershell` / `legacy-1.1.0-final` tags are deleted, so the 1.x code and its history are no longer on GitHub. Rejected: keeping the legacy branch and tags as history.

2026-12-09: The owner chose theme A, "Rock Salt", from three options (A Rock Salt, B Saffron Cellar, C Sea Salt) shown as mock-ups, for both the website and the app: cool stone greys, near-black ink, saffron (the logo's colour) as the one accent; saffron ink #8a5a00 for text, focus and outlines on light. Replaced the app's teal accent and the site's warm cream. Form borders raised to 3.0:1 or more (WCAG 2.2 SC 1.4.11). Rejected: B (warm, closest to the old site) and C (navy primary).

2026-12-10: The owner had the GitHub repository deleted and created again, with the whole of Salted 1.0.0 in one commit on `main`, set up like Edgepad (rulesets for `main` and release tags, SHA-pinned actions, CodeQL default setup, a `release` environment with a required reviewer). The local git bundle `F:\tmp\salted-backup` keeps the old history. Rejected: renaming the old repository and archiving it privately. Merging into `main` requires only `ci-ok`, and every Claude workflow is skipped until the repository has a `CLAUDE_CODE_OAUTH_TOKEN` and the variable `CLAUDE_ENABLED=true`, so no job fails for want of a token. Rejected: requiring `claude-review` as Edgepad does.

2026-12-14: The owner chose how deleting a key or a note can be taken back. Deleting still asks to confirm; then the item leaves the screen and the status bar says "Deleted <name> · Undo" for 10 seconds. The page hides the item and sends the delete command only when the 10 seconds pass, another delete starts, the vault locks or the window hides; Undo cancels it. Nothing secret is kept in the page for this (the row is hidden, not copied). A lock from the Rust side (idle, stale) cannot send it: the item is still in the vault at the next unlock.

2026-12-14: The owner chose to keep the single-key shortcuts `/` (search) and `?` (shortcuts) and to add an off switch in Settings ("Single-key shortcuts (/ and ?)", on by default, stored in the browser storage key `salted.singleKeyShortcuts`, not secret) for WCAG 2.2 SC 2.1.4.

2026-12-14: The app's Content-Security-Policy gains `require-trusted-types-for 'script'`, so a script can never turn a string into HTML. The page already builds every element with `h()` and textContent, so nothing assigns an HTML string. Rejected: a `trusted-types` allow-list, since the page creates no policy and there is nothing to list. The e2e privacy journey runs the page under this policy; the real app was not run.

2026-12-14: The website CSP keeps `script-src 'unsafe-inline'`. The site is a static export (`output: "export"`): the inline scripts Next.js writes into each page change with every build, so a fixed hash list cannot be kept in `vercel.json`, and there is no server at request time to issue per-response nonces. Accepted because the site holds no user data and has no forms or cookies, and `connect-src`, `form-action`, `base-uri` and `object-src` still stop a script from sending anything anywhere. Rejected: moving to a server-rendered deployment only to get nonces. Revisit if the site ever takes input.

2026-12-16: The owner chose to publish releases directly: `release.yml` runs `gh release create --latest` instead of `--draft`, so a release is public as soon as the sign job passes. The owner's approval of the `release` environment, before signing, stays the last gate (CD-30). Rejected: keeping drafts that the owner publishes by hand, a second click after the approval that the owner found redundant.

2026-12-16: The owner deleted every release (1.0.0, 1.0.1) and their tags, with no users yet, to publish one fresh 1.0.0 once the house-rules review is done. The `## [1.0.1]` changelog section and the review's changes fold into that 1.0.0. Rejected: keeping 1.0.0 and 1.0.1 and shipping the review as 1.0.2. Accepted cost: copies of the deleted files (the hash in the closed winget pull request 507042) will not match the new 1.0.0.

2026-12-18: The owner chose to ship only the files a user installs: `Salted-X.Y.Z.exe`, the universal dmg, one AppImage each for Linux x86_64 and aarch64, plus `SHA512SUMS.txt` and its signature (6 files, down from 14). Rejected: keeping the Linux deb and rpm (the AppImage runs on every distribution; accepted cost: Ubuntu 22.04+ users install FUSE 2 first, and Salted is not added to the app menu) and keeping the `salted-sign` binaries as release assets (no user step used them; the app checks later downloads itself, and CI still uploads the signer as a workflow artifact for the owner's key setup). The published 1.0.0 keeps its 14 files unless the owner removes the extra 8.
