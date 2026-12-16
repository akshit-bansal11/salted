# Salted 1.0.0 — design

The rebuilt app, from scratch. Where this document and the code
disagree, the code is right and this file is a bug (record it in `DRIFT.md`).

## 1. What it is

A local-only desktop vault for passwords, environment keys and backup codes:
one key → value sheet per project, plus free-text notes, in one encrypted file on the person's own
computer. No account, no sync, no server, no network requests. Windows x64,
macOS universal, Linux x86_64.

The page's theme ("Rock Salt", `ui/app.css`) marks the selected project, note, palette item and key row with a one-sided 2px accent bar, a deliberate choice (DES-18, DES-19) recorded beside the `--marker` token.

## 2. Threat model

### Assets

1. The values in the vault, and the names of keys and projects.
2. The master password and the recovery key.
3. The integrity of the app the person runs (a malicious build gets everything).

### Adversaries and what stops them

| # | Adversary / scenario | Control | Residual risk |
|---|---|---|---|
| T1 | **Someone who copies the vault file** (stolen laptop without disk encryption, a backup on a lost USB stick, a synced folder) | Entries sealed with AES-256-GCM under a random 256-bit data key, through a fresh HKDF-SHA-512 subkey per save; the data key sealed the same way under Argon2id(password), 256 MiB, 3 passes. Each guess costs that memory and time. | A weak password still falls to offline guessing. The policy (15+ characters, leaked-list check) stops the worst choices only. |
| T2 | **Someone who edits the vault file** (downgrade the KDF cost, swap a salt, truncate, splice two files) | Every header byte is in the associated data: each slot's AAD is the fixed header + kind + salt; the body's AAD is every byte before it; the version is in both. KDF settings outside 64 MiB–1 GiB / t 2–10 / p 1–4 are refused before deriving. Versions other than 1 and 2 refused; a v2 file relabelled v1 does not parse. | None known. Tests flip every byte of a real v2 and a real v1 file and require neither to open. |
| T3 | **Guessing at the prompt** | 1 s backoff doubling to 30 s, enforced: an attempt before it is over is refused (held in each app process, so a failed save of the count still holds it); 10 failures lock 15 min; counter shared by all windows. A lockout file that does not parse counts as a fresh 15-minute lockout and is written back whole, so damaging it never resets the count (fails closed); one that cannot be read, or whose repair cannot be saved, is an error naming the file, never a lock that could not end. Deleting the lockout file still resets the count: an accepted limit of a local-only file. | Irrelevant to T1: anyone holding the file skips it. Stated as such in the app and in SECURITY.md. |
| T4 | **Old passwords and recovery keys** | A password change, recovery change or recovery use seals a **fresh data key**; old credentials open only old copies. `.bak` is overwritten after deletions and key changes. | Old exported backups still open with the credentials they had. Documented. |
| T5 | **Shoulder surfing and screen capture** | One value shown at a time, auto-hidden after 30 s and on lock; fixed mask (value length not even sent to the page); window excluded from capture on Windows and macOS (`contentProtected`). | Linux has no capture exclusion. A person behind you sees what you reveal. |
| T6 | **Clipboard** | Copies happen in Rust, never in the page. Windows: excluded from clipboard history, cloud clipboard and monitors; cleared only if the sequence number is unchanged. macOS: current host only (no Universal Clipboard), Concealed and Transient markers; cleared only if `changeCount` is unchanged. Linux: KDE hint; cleared only if the text is unchanged. Cleared after 30 s and on exit. | Clipboard managers that ignore the markers (most non-KDE Linux ones); on Linux a newer copy of the same text is cleared too. |
| T7 | **Someone at the unlocked computer** | Idle lock 5 min, Ctrl+L, lock on close. Export, password change, recovery change and "delete all" re-ask the master password. | They can read what is unlocked until it locks. |
| T8 | **Malicious update / tampered download** | No in-app updater and no network code. Releases ship `SHA512SUMS.txt` signed with **Ed25519 + ML-DSA-87** (both must verify), plus SLSA build provenance. The installed app checks a download against its built-in key ("Check a downloaded update"), SHA-512 included. | First install is trust-on-first-use (checksums + `gh attestation verify`). GitHub's attestation digests are SHA-256 and winget's manifest accepts only SHA-256; neither is ours to choose. No OS code signing (costs money yearly); SmartScreen/Gatekeeper warn. |
| T9 | **Harvest now, decrypt later** — recording anything that leaves the device today to decrypt with a future quantum computer | Nothing leaves the device through public-key encryption: there is no sync, sharing or key exchange, so ML-KEM has nothing to protect. The vault and backups are symmetric (AES-256, Grover leaves ~128 bits). The only public-key operation, release signing, is ML-DSA-87 AND Ed25519. | A backup copied to a cloud folder is protected by the password's strength (T1), not by any public-key scheme. |
| T10 | **Memory disclosure** (crash dumps, swap) | Keys, the decrypted body and entries are `Zeroizing`/`ZeroizeOnDrop` in Rust; body buffers sized once so they are not reallocated; error messages never quote decrypted data. | Values sent to the web view (typed password, revealed value, generated password, new recovery key) live in WebView memory we cannot wipe. No `mlock`; swap and hibernation files are covered only by full-disk encryption. |
| T11 | **Supply chain** | Lockfile; `cargo deny` (advisories, licences, sources); Dependabot; actions pinned to SHAs; gitleaks over full history; the page has **zero npm runtime dependencies**. | Tauri's dependency tree is large; accepted advisories are listed in `deny.toml` with review dates. |
| T12 | **A crash or power cut mid-save** | Write to a temp file, fsync, keep the previous version as `.bak`, rename over the vault, fsync the folder (Unix). | None known. |

### Non-goals (explicit)

- Malware running as the user (keyloggers, screen readers, memory readers).
- A weak or reused master password against an offline attacker.
- Someone who holds a recovery key you wrote down.
- Rolling the vault back to an older copy: an attacker with write access to your
  files can put an old `vault.salted` back. Detecting that needs a trusted
  monotonic counter the OS does not give a portable app.
- SSD remanence after rewrites; stolen-disk confidentiality of anything else
  (use BitLocker / FileVault / LUKS).
- Sync, sharing, browser autofill, username/URL fields, mobile.
- "Quantum-proof" or "unbreakable": neither claim is made anywhere.

## 3. Key hierarchy

```text
master password ──Argon2id(salt_p, 256 MiB, t=3, p=1)──▶ KEK_p ─┐
                                                                 ├─ each seals the same DEK (slot)
recovery key (256 random bits) ──Argon2id(salt_r, same)──▶ KEK_r ┘
DEK (256 random bits, from the OS RNG) ──AES-256-GCM──▶ entries

every seal (slot or body):
  k = HKDF-SHA-512(ikm = KEK or DEK, salt = 32 fresh random bytes, info = label)
  AES-256-GCM(k, 96-bit random nonce, AAD = header bytes)
labels: "salted vault v2 file key", "salted vault v2 password slot key",
        "salted vault v2 recovery slot key"
```

- A password change re-derives KEK_p under a new salt and seals a **new** DEK;
  the recovery slot (if any) gets a new recovery key, shown once.
- Slots are typed (1 password, 2 recovery); the format reserves the slot table
  for future kinds (e.g. a device slot sealed with ML-KEM-1024, §6).
- The recovery key is random, so Argon2id is not needed for its strength; it is
  used anyway so one audited code path derives every KEK.
- Defaults raise automatically: a password change re-seals at `KdfParams::DEFAULT`.

## 4. AEAD choice and nonces

**AES-256-GCM** (`aes-gcm` 0.11.1) from format v2 on, because CNSA 2.0 names
AES with 256-bit keys for symmetric encryption (§6).

- **A fresh key for every seal.** Each seal derives its own 256-bit key with
  HKDF-SHA-512 (RFC 5869): `ikm` is the DEK (body) or the KEK (slot), `salt`
  is 32 random bytes stored beside the ciphertext, `info` names the purpose
  (`salted vault v2 file key`, `… password slot key`, `… recovery slot key`).
  A 96-bit random nonce is stored too.
- **Why the per-save key:** GCM with random 96-bit nonces is bounded to about
  2³² messages under one key (NIST SP 800-38D §8.3), and a repeated nonce
  breaks it badly (it leaks the authentication key). With a new key per save,
  every key meets exactly one nonce, so that limit never applies, however many
  times the vault is saved. Two seals share a key only if two 256-bit random
  salts collide.
- **Slots use the same helper as the body**, with their own labels, rather than
  plain GCM under the KEK. The KEK is *not* single-use per write:
  `set_recovery` re-wraps a new DEK under the KEK
  already derived (`restore`, `recover`, `change_master` and the v1 upgrade
  derive a fresh KEK under a new salt). One code
  path (`crypto::seal`) for every v2 seal is the simpler of the two options,
  and it holds no matter how often a KEK is reused.
- **Constant time:** the crate's README says its implementations are constant
  time with AES-NI/CLMUL, or with a portable fallback that is constant time
  only on CPUs with constant-time multiplication. Not every target has AES
  instructions: Intel Macs and older x86-64 CPUs may lack them. There the
  `aes` crate (0.9.4, from Cargo.lock) falls back to a software
  implementation that is constant time. The crate docs for 0.9.4
  (https://docs.rs/aes/=0.9.4/, checked 2026-12-06) say it uses runtime
  detection for AES-NI and otherwise "a constant-time software
  implementation" based on fixslicing, with no lookup tables.
- **Format v1 (read only)** used XChaCha20-Poly1305 (`chacha20poly1305` 0.11.0)
  with 192-bit random nonces. That crate stays only to open v1 vaults and
  backups; nothing outside the tests seals with it.

## 5. File format (`vault.salted`, version 2)

All integers little-endian. Implemented in `crates/salted-core/src/format.rs`.
Version 2 is written; versions 1 and 2 are read.

| Offset | Size | Field |
|---|---|---|
| 0 | 8 | magic `SALTCELR` |
| 8 | 2 | format version = 2 |
| 10 | 4 | Argon2id memory (KiB), 262144 by default |
| 14 | 4 | Argon2id passes, 3 |
| 18 | 4 | Argon2id lanes, 1 |
| 22 | 1 | slot count n ∈ {1, 2} |
| 23 | 109·n | slot: kind (1) · Argon2id salt (16) · HKDF salt (32) · GCM nonce (12) · sealed DEK (32 + 16 tag) |
| … | 32 | body HKDF salt |
| … | 12 | body GCM nonce |
| … | 4 | body length L |
| … | L | body ciphertext + 16-byte tag |

- **Slot AAD** = bytes 0–21 (version included) ‖ kind ‖ Argon2id salt.
  **Body AAD** = every byte before the body HKDF salt. The same binding as v1:
  any edit to the header, cost, salts or slot table fails authentication. The
  HKDF salts and nonces are not in the AAD; changing one changes the key or
  nonce, so the tag fails anyway.
- Exactly one password slot, at most one recovery slot, no trailing bytes, file ≤ 64 MiB.
- **Body plaintext** = u32 length ‖ JSON `{"entries":[{project,key,value,updated}]}` ‖
  zero padding to a multiple of 4096 bytes (hides the entry count).
- The magic predates the rename to Salted and stays, so every v1 file opens.
- **Version 1** (read only): the same header with version 1; slots are
  kind · salt (16) · XChaCha20 nonce (24) · sealed DEK (48) = 89 bytes; the
  body has one 24-byte nonce in place of salt and nonce. Its files carry their
  own Argon2id cost (128 MiB, t=3, p=1 when written).
- **Downgrade:** any version other than 1 or 2 is refused. A v2 file relabelled
  as v1 is read with v1's lengths, which do not fit, so it does not parse; were
  it to parse, the version in every AAD would make each slot fail. A lowered
  but in-bounds cost changes the AAD, so the slot fails to open.

### Notes (in the body)

- The body holds `notes` beside `entries`: `{ id, title, text, created, updated }`, id 32 hex characters from the OS random generator. A body without `notes` (saved before notes existed) reads as no notes, and an empty list is not written, so such bodies stay byte-identical.
- Limits: title 1–200 code points, no control characters; text up to 1 MiB of UTF-8; the whole file stays under 64 MiB.
- An edit keeps the previous version in `.bak`, like a key edit; a delete forgets it there, like a key delete.
- Each save names the `updated` it started from; a save based on an older version fails with a conflict, so two windows never silently overwrite each other's autosaves.
- Snapshots carry only id, title, time and size. Text crosses to the page only for the note being opened; search runs in the core.
- **Import** reads one regular UTF-8 file of at most 1 MiB and reads the vault back to confirm the note before offering to destroy the original. The app remembers that one path; the page cannot name a path. **Overwrite and delete** re-checks it is the same regular file with a single hard link, overwrites it with random bytes, syncs, empties it, renames it and deletes it. It cannot reach copies kept by SSD wear levelling, shadow copies, sync tools or other apps; full-disk encryption covers those, and the app says so.
- **Plain export** asks first, refuses the data folder and writes atomically.

### Upgrade from v1, restore, export

- **Unlock** of a v1 vault re-seals it as v2: a fresh DEK, a fresh password
  salt, Argon2id at `KdfParams::DEFAULT` (256 MiB), written atomically (§8).
  - Without a recovery slot the v1 file becomes `vault.salted.bak` (it opens
    only with the same password, which has not changed).
  - A recovery slot cannot be re-sealed without the recovery key, which unlock
    does not have. The upgrade issues a new recovery key, returned from the
    `unlock` command with `upgraded: true`; the page shows it in the usual
    type-it-back dialog, led by a notice that the old key no longer works and
    that backups exported before still open with it. Before that, the v2 file
    is read back from disk and opened with the new password key; only then is
    `.bak` overwritten (flagged before the write, so a crash in between leaves
    it to be overwritten at the next write), so no file in the data folder opens with the retired
    key. If the read-back fails, the v1 file is put back and unlock fails.
- **Recover** with a v1 recovery key opens v1 and writes v2.
- **Restore** accepts v1 and v2 backups and always writes v2 at today's cost.
- **Export** always writes v2: a session whose file is not v2 goes stale.

### Files on disk

| Path | What |
|---|---|
| `<data>/Salted/vault.salted` | the vault |
| `<data>/Salted/vault.salted.bak` | the previous version |
| `<data>/Salted/vault.salted.lock` | cross-process lock (empty) |
| `<data>/Salted/vault.salted.lockout` | wrong-attempt counter |

`<data>` = `%LOCALAPPDATA%` (Windows), `~/Library/Application Support` (macOS),
`$XDG_DATA_HOME` or `~/.local/share` (Linux, where the folder is `salted`);
`SALTED_DIR` overrides. Every name differs from 1.x's `vault.lokey*` and
`lockout.json`, so both coexist in the same folder until the owner deletes the
old files by hand.

**Rename migration.** The app was named Saltcellar before 1.0.0 shipped, with
folder `<data>/saltcellar` and vault `vault.saltcellar`. When the store opens
with no `SALTED_DIR`, no `vault.salted` and a `vault.saltcellar` in the old
folder, it copies that file (and its `.bak`) in as `vault.salted` (`.bak`):
temp file → fsync → rename, the vault last, under the vault lock. The old files
are only read. `status.migratedFrom` names the old vault so the page shows one
notice. A failed copy is an error, so the app never offers to create a new
vault over one it could not move. An old vault that does not parse is an error
naming it, and its `.bak`, when that parses, is kept aside as
`vault.salted.bak.orphan-<unix secs>`.

## 6. CNSA 2.0 and post-quantum cryptography

The owner asked on 2026-12-06 for everything CNSA 2.0 requires, as secure as
possible. Source: NSA, *The Commercial National Security Algorithm Suite 2.0
and Quantum Computing FAQ*, U/OO/6072712-26, PP-26-3194, October 2026, Ver.
2.2 (https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF,
read 2026-12-06).

What the FAQ says, quoted:

- Table, ML-DSA: "Asymmetric algorithm for digital signatures in any use case,
  including signing firmware and software", FIPS PUB 204, "ML-DSA-87 for all
  classification levels."
- Table, LMS and XMSS: "Asymmetric algorithm for digitally signing firmware and
  software", NIST SP 800-208, "All parameters approved for all classification
  levels. LMS SHA-256/192 is recommended."
- "Q: Can I use ML-DSA for firmware or software signing? … Validated ML-DSA is
  approved for all signing use cases, and it may be the most appropriate choice
  for some software/firmware signing use cases. For example, when a user's
  software signing strategy requires more signatures than can be reasonably
  used with a single LMS or XMSS key, or in software development environments
  with a distributed signing system, it would be reasonable to use ML-DSA."
- On LMS/XMSS: "To avoid weakening the security of these signatures, one should
  implement signing and state management in hardware, such as an HSM. Backup
  flows, which may involve transferring keys between modules, must prevent
  state re-use."

| CNSA 2.0 item | Salted | Why |
|---|---|---|
| AES-256 (FIPS 197) | **✓ AES-256-GCM** for the vault body and both key slots, format v2 | §4. A 256-bit key keeps about 128 bits against Grover. |
| ML-KEM-1024 (FIPS 203) | **n/a, not used** | Salted has no key exchange and no network: nothing is ever encapsulated to anyone. Inventing a use would add attack surface and no protection. If sync or sharing is ever built, the DEK would be sealed to a new slot kind with ML-KEM-1024 (hybrid with X25519). |
| ML-DSA-87 (FIPS 204) | **✓ release signatures**, AND-composed with Ed25519 | Both sign `"salted release signature v2\0" ‖ SHA512SUMS.txt`; both must verify. Ed25519 stays as a classical hedge in case ML-DSA or its young, unaudited crate has a flaw. ML-DSA-87 replaced ML-DSA-65 before any key existed: `release-key.pub` was still empty. |
| SHA-384 / SHA-512 (FIPS 180-4) | **✓ SHA-512**: `SHA512SUMS.txt`, the in-app download check, and HKDF-SHA-512 | No SHA-256 remains in Salted's own code. GitHub's build attestation and winget's `InstallerSha256` are SHA-256 and set by them. |
| LMS / XMSS (SP 800-208) | **Not used** | They are stateful: each one-time key may sign once, and the signer must remember which were used. Salted signs in a GitHub Actions job whose only key store is a secret; that job has no durable, exclusive state, so a re-run, a retried job or a restored backup could reuse a one-time key, which breaks those signatures completely. NSA itself asks for HSM-held state for them. The FAQ names ML-DSA as reasonable for distributed signing systems, which CI is. |

Not claimed:

- **Not a FIPS 140-3 validated module.** The algorithms are CNSA 2.0's; the
  implementations are RustCrypto and dalek crates, which are not CMVP
  validated. The FAQ's "Validated ML-DSA" means a validated implementation,
  which this is not.
- **Argon2id is outside CNSA 2.0's scope.** CNSA lists no password-based KDF.
  Argon2id (RFC 9106) is kept because its memory hardness resists GPU and ASIC
  guessing far better than PBKDF2. Its 256-bit output keys AES-256 through
  HKDF-SHA-512.
- Nothing here is "quantum-proof" or "unbreakable".

Other places public-key cryptography could appear:

| Place | Status | Why |
|---|---|---|
| Sync, sharing, device pairing, remote recovery | **Not built** | No key exchange exists, so there is nothing for harvest-now-decrypt-later to record. Declined: it would add network and key-exchange attack surface to a product whose promise is "nothing leaves this computer". |
| OS code signing (Authenticode, Apple notarization) | No | Classical only, set by Microsoft and Apple, and paid yearly; not adopted (OPEN_ITEMS). |
| Tauri's built-in updater | Not used | Its signatures are classical only, and it needs network access, which the product forbids. |

## 7. Memory hygiene

- `Zeroizing<[u8; 32]>` for every key; `ZeroizeOnDrop` on the body and each entry;
  the session drops (and wipes) on lock, idle, stale and exit.
- Errors never carry secret data: decrypted-body parse failures map to a fixed
  sentence (serde's messages can quote input). `Entry`'s `Debug` redacts the value.
- No log files and no telemetry. The only output is a line on stderr when the app
  cannot watch for sleep or screen lock (`app/src/os_events.rs`); it names the OS
  call that failed and carries no vault data. No panic message includes data.
- Core dumps off at startup: `RLIMIT_CORE` 0 on macOS and Linux, and
  `PR_SET_DUMPABLE` 0 on Linux (app/src/main.rs). Windows writes no dump unless
  WER LocalDumps is configured.
- Not done: `mlock`/`VirtualLock` (swap is covered by full-disk encryption), and
  wiping WebView memory (impossible from Rust).

## 8. Atomic writes and concurrency

Take an exclusive OS lock on `vault.salted.lock` → re-read → apply one change →
seal → write temp (0600 on Unix) → fsync → read back and open → copy current to a
second temp → fsync → rename the copy over `.bak` → rename the new vault over the vault
(`.bak` is never rewritten in place) → fsync folder → release. Two windows merge
instead of overwriting; a window whose password key no longer opens the file goes
**stale** and locks.

## 9. 1.x app files

Not read. 1.0.0 has no importer for the 1.x `.lokey` format. (The AES-GCM in format v2
is new code over `aes-gcm`, unrelated to 1.x's.)

## 10. Crates

Versions read from the crates.io API (https://crates.io/api/v1/crates/<name>) on 2026-12-05, and on 2026-12-06 for aes-gcm, hkdf and ml-dsa; where they differ, `Cargo.lock` and `e2e/package-lock.json` as of 2026-12-15 win. "Audit" is what the
project's own README says.

| Crate | Version | Licence | Audit / status | Used for | Rejected alternative |
|---|---|---|---|---|---|
| aes-gcm | 0.11.1 (published 2026-08-21) | Apache-2.0 OR MIT | RustCrypto. README: "This crate has received one security audit by NCC Group, with no significant findings." NCC's public report (https://www.nccgroup.com/research/public-report-rustcrypto-aesgcm-and-chacha20pluspoly1305-implementation-review/) is dated 26 February 2020 for work done in December 2019 and names no crate version or commit; neither does the README. So the audit covered a 2019 release, not 0.11.1. | vault AEAD, format v2 (features `aes`, `alloc`, `zeroize`; no default features) | chacha20poly1305 (not in CNSA 2.0; kept for v1 reading only) |
| hkdf | 0.13.0 (published 2026-03-30) | MIT OR Apache-2.0 | RustCrypto; no audit stated | per-seal AES-256-GCM keys, HKDF-SHA-512 (RFC 5869) | a nonce counter stored in the file (state to persist, and wrong on any rollback) |
| chacha20poly1305 | 0.11.0 | Apache-2.0 OR MIT | RustCrypto; the same NCC review (2019, version unnamed) | **read-only legacy**: opens format v1 vaults and backups | — |
| argon2 | 0.6.0 | MIT OR Apache-2.0 | RustCrypto; README states no audit | KDF | scrypt, PBKDF2 (not memory-hard / weaker) |
| ed25519-dalek | 3.0.0 | BSD-3-Clause | dalek; README states no audit | release signing | ring (C/asm, broader API) |
| ml-dsa | 0.1.3 (Cargo.lock, 2026-12-15; 0.1.2 was published 2026-10-31) | Apache-2.0 OR MIT | RustCrypto, FIPS 204 final; README: "The implementation contained in this crate has never been independently audited!" | release signing, ML-DSA-87, AND with Ed25519 | libcrux-ml-dsa 0.0.12 (pre-release per its README), pqcrypto-mldsa (C bindings) |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | RustCrypto | SHA-512: release checksums and HKDF | — |
| getrandom | 0.4.4 | MIT OR Apache-2.0 | OS RNG directly | all randomness | rand (larger API) |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | — | wiping | secrecy (zeroize plus redacted Debug done by hand; one crate fewer) |
| serde / serde_json | 1.0.230 / 1.0.157 | MIT OR Apache-2.0 | — | body | postcard (another format to review) |
| tauri / tauri-build | 2.13.0 / 2.8.0 | Apache-2.0 OR MIT | — | desktop shell | egui/eframe 0.38.0 (screen readers only on Windows/macOS per its README), slint 1.19.1 (GPL or Slint licence; accessibility coverage undocumented), iced 0.14.0 (last release a year old; accessibility undocumented) |
| arboard | 3.7.0 | MIT OR Apache-2.0 | — | clipboard (Linux, BSD: X11 and Wayland) | x11rb + wl-clipboard-rs directly (two crates to drive by hand) |
| objc2 / objc2-app-kit / objc2-foundation | 0.6.5 / 0.3.2 / 0.3.2 | MIT | already linked by Tauri | macOS clipboard: changeCount, current-host-only, one pasteboard item carrying the text and the nspasteboard.org markers | arboard (no changeCount, no current-host-only option) |
| libc | 0.2.191 | MIT OR Apache-2.0 | already linked by Tauri | core dumps off (macOS, Linux) | rustix (not a direct Tauri dependency) |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 | — | Windows clipboard, dialogs | windows (heavier) |
| rfd | 0.18.0 | MIT | — | dialogs (macOS, Linux) | tauri-plugin-dialog (adds a page capability) |
| proptest | 1.12.0 | MIT OR Apache-2.0 | dev only | property tests | quickcheck |
| criterion | 0.8.2 | Apache-2.0 OR MIT | dev only | benchmarks | divan |
| tempfile | 3.27.0 | MIT OR Apache-2.0 | dev only | test folders | — |
| libfuzzer-sys | 0.4.13 | (MIT OR Apache-2.0) AND NCSA | fuzz only | fuzzing | afl |
| @playwright/test (npm, CI only) | 1.66.0 | Apache-2.0 | — | browser journeys over `ui/` with a fake Rust side | a WebDriver run of the real app through tauri-driver (deferred: OPEN_ITEMS) |
| @axe-core/playwright (npm, CI only) | 4.14.1 | MPL-2.0 | — | accessibility scan floor in the journeys | — |

Standards, each read on its official page on 2026-12-06 unless noted:

- FIPS 204 (ML-DSA): final, 13 August 2024 (https://csrc.nist.gov/pubs/fips/204/final). Table 2 sizes for ML-DSA-87: public key 2592 bytes, signature 4627 (https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf).
- FIPS 197 (AES): final, published 26 November 2001, updated 9 May 2023 (https://csrc.nist.gov/pubs/fips/197/final).
- NIST SP 800-38D (GCM): final, November 2007; NIST noted on 6 March 2024 that it will revise it (https://csrc.nist.gov/pubs/sp/800/38/d/final).
- RFC 5869 (HKDF): Informational, May 2010 (https://www.rfc-editor.org/info/rfc5869).
- FIPS 180-4 (SHA-512) and SP 800-208 (LMS/XMSS): their csrc.nist.gov pages returned 503 on 2026-12-06; both are cited as the CNSA 2.0 FAQ cites them.
- CNSA 2.0 FAQ: Ver. 2.2, October 2026, quoted in §6.
X-Wing (ML-KEM-768 + X25519), once named here for a future key exchange, is dropped: CNSA 2.0 names ML-KEM-1024, not ML-KEM-768.

The page uses **no npm packages**. Biome 2.6.10 and TypeScript 7.0.2 run in CI
through `npx` at exact versions, as linters only; Playwright and axe run the
journeys in `e2e/` from their own lockfile. Nothing from npm ships.

## 11. Pre-mortem: the four likeliest ways this ships broken

| # | Failure | Prevention |
|---|---|---|
| 1 | **A header edit opens a weakened vault** | Every byte authenticated; test flips each byte of a real file; in-bounds cost downgrade test; version test. |
| 2 | **A crash during save loses the vault** | temp + fsync + rename + `.bak`; fuzzed parser cannot panic on a damaged file; restore-from-backup path tested. |
| 3 | **Secrets leak through error text, logs or the clipboard** | No log files; stderr only when OS lock events cannot be watched, with no vault data; fixed messages for decrypted-data errors (tested); value length not sent to the page; clipboard cleared only if unchanged; copy never via `navigator.clipboard`. |
| 4 | **A release ships unsigned or with a key the app can't verify** | Release job fails closed without the secret or with an empty public key, and verifies its own signature with the key built into the app before publishing, and publishes only after the checksums and asset count check out (a failure leaves a draft); nothing is signed or published until the owner approves the `release` environment. |

## 12. Efficiency targets

Decided for 1.0.0 (the owner may revise), measured by the `bench` CI job on
`ubuntu-22.04` runners and reported in the job summary:

| Target | Value | How CI measures it |
|---|---|---|
| Unlock (Argon2id 256 MiB + open 1,000 entries) | ≤ 1.0 s on a CI runner (≈ a mid-range laptop); not yet measured at 256 MiB | criterion `vault/unlock` |
| Save one change in a 1,000-entry vault | ≤ 50 ms | criterion `vault/save one entry` |
| Vault size supported | 64 MiB file cap; 1,000 entries benchmarked | file cap enforced in code |
| Memory ceiling | ≈ 256 MiB for Argon2id + the vault, below 450 MiB peak RSS for the core (raised from 300 MiB with the move to 256 MiB; CI re-measures) | `/usr/bin/time -v` peak RSS of the bench process |
