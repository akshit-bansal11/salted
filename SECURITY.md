# Security

Everything here is taken from the code in `crates/salted-core` and `app`; where the code and this file disagree, the code is right and this file is a bug. The full threat model is [docs/DESIGN.md](docs/DESIGN.md#2-threat-model).

## What it protects against

- **Someone who copies the vault file.** `vault.salted` holds your entries sealed with AES-256-GCM under a random 256-bit data key; each save uses its own key, derived from the data key with HKDF-SHA-512. The data key is stored only sealed, the same way: under a key derived from the master password, and, if you made one, under a key derived from the recovery key. Both derivations are Argon2id at 256 MiB, 3 passes, 1 lane. A file asking for less than 64 MiB or 2 passes, or for more than 1 GiB, is refused before anything is derived. Vaults and backups made by earlier 1.0 builds (format v1: XChaCha20-Poly1305, 128 MiB) still open. The first unlock re-saves such a vault in the current format. Without a recovery key, the old file stays as `vault.salted.bak` (it opens only with the same password). With one, the old recovery key cannot be carried over, so you are shown a new one to save, and once the new file has been read back and opened, `vault.salted.bak` is overwritten: no file in the data folder opens with the old key. Backups you exported before this still open with your old recovery key; delete them once you have a new backup.
- **Someone who edits the vault file.** Every byte of the header and key table is authenticated as associated data. An edited file fails to open; it never opens weakened.
- **Old passwords and recovery keys.** Changing the password, or making, replacing, removing or using a recovery key, seals a new data key. An old password or recovery key opens only copies made before the change.
- **Guessing at the prompt.** Wrong passwords and recovery keys wait 1 s, doubling to 30 s; 10 in a row lock for 15 minutes. This does not slow down someone who holds a copy of the file.
- **Quantum computers, as far as the design reaches.** The vault is symmetric only (256-bit keys keep about 128-bit strength against Grover's algorithm). Nothing leaves the device through public-key encryption. Release signatures are Ed25519 **and** ML-DSA-87; both must verify.
- **The algorithms, not the implementation, follow NSA's CNSA 2.0 suite**: AES-256, SHA-512, ML-DSA-87. The code is RustCrypto and dalek crates, which are **not** a FIPS 140-3 validated module. Argon2id is outside CNSA's scope; it is kept because it resists GPU and ASIC guessing better than PBKDF2. Details: [docs/DESIGN.md](docs/DESIGN.md#6-cnsa-20-and-post-quantum-cryptography).
- **Tampered downloads.** Releases carry SHA-512 checksums (`SHA512SUMS.txt`) signed as above, plus SLSA build provenance. The app checks a downloaded update with its built-in key (Settings → Check a downloaded update). GitHub's build attestation itself uses SHA-256, which Salted does not choose.
- **The clipboard.** Copies are made by the app's Rust side, cleared after 30 seconds and on exit, but only if nothing newer was copied (see the table below for how each system decides).
- **Screenshots, core dumps and file access**, as far as each system allows: see [Per system](#per-system).
- **The network.** The app makes no network requests; its content security policy blocks them.
- **Secrets in memory, partly.** Keys and decrypted entries in Rust are wiped when dropped. Values the window shows (a typed password, a revealed value, a generated password, a new recovery key) live in web-view memory the app cannot wipe.

## What it does not protect against

- **Malware running as you**: it can record what you type, read the screen or the process's memory.
- **A weak or reused master password** against someone with a copy of the file.
- **Someone who finds your recovery key**: it opens the vault as fully as the password. Replace it in Settings if it may have been seen.
- **Someone at your unlocked computer**, until it locks.
- **Old copies**: a backup or `vault.salted.bak` opens with the credentials it had. Delete old backups after changing them, and after the format upgrade replaced your recovery key.
- **An older copy of the vault put back** by someone with write access to your files. Salted cannot tell an older copy of its file from the current one.
- **Screen capture on Linux**, and clipboard managers that ignore the "do not keep" markers.
- **SSD remanence and swap files**: use full-disk encryption (BitLocker, FileVault, LUKS).

## Known limits

- **No independent audit.** The primitives come from RustCrypto's `aes-gcm`, `hkdf`, `argon2`, `ml-dsa`, `sha2`, `chacha20poly1305` (reading format v1 only) and dalek's `ed25519-dalek`; `aes-gcm` states one NCC Group review (2020) with no significant findings, made in December 2019, years before the 0.11.1 used here (the report page names no version); the `ml-dsa` crate states it has never been independently audited, which is one reason it is used only alongside Ed25519. How Salted combines them has been reviewed only by its maintainers.
- **Not code-signed.** SmartScreen and Gatekeeper warn on first run.
- **macOS and Linux builds** pass CI but have not been run on real machines by the maintainer.
- **Not notarised on macOS.** There is no Apple Developer ID yet, so the app is ad-hoc signed (`signingIdentity: "-"`): enough for Apple silicon to run it, not enough for Gatekeeper to trust it without the "Open Anyway" step in the README.

## Per system

| Protection | Windows | macOS | Linux |
| --- | --- | --- | --- |
| Window excluded from screen capture | Yes (`contentProtected`) | Yes (`contentProtected`, window sharing off) | **No**: neither X11 nor Wayland offers it |
| Copy kept out of clipboard history | Yes: Win+V history, cloud clipboard and monitoring tools skip it | Concealed and Transient markers (nspasteboard.org) for clipboard managers that honour them; kept off Universal Clipboard (current host only) | KDE's `x-kde-passwordManagerHint` = `secret` (X11 and Wayland); honoured by Klipper and some others, ignored by many |
| Clear only if unchanged | Yes: clipboard sequence number | Yes: `NSPasteboard.changeCount` | Partly: no change counter exists, so the clipboard's text is compared with what was copied; a newer copy of the very same text is cleared too |
| Core dumps off | Not needed by default: Windows writes a full dump only if WER LocalDumps is set up system-wide, which the app does not change | Yes: `RLIMIT_CORE` 0 for the app process (WebKit's helper processes are started by the system and keep the default) | Yes: `RLIMIT_CORE` 0, inherited by WebKitGTK's processes, and `PR_SET_DUMPABLE` 0, which also blocks same-user debugger attach |
| Private files | Inherited from `%LOCALAPPDATA%`, which only you can read | Folder 0700, vault, backup, lock and lockout files 0600 | Same as macOS |
| Memory locked against swap | No (`VirtualLock` not used) | No (`mlock` not used) | No (`mlock` not used) |

## Reporting

Open a [security advisory](https://github.com/akshit-bansal11/salted/security/advisories/new); it reaches the maintainer privately. If you cannot use GitHub, email support@makeitsalted.com with "Security" in the subject and no exploit details; you will get a private channel back. Please do not open a public issue for something exploitable.

You will get an acknowledgement within 7 days, and a fix plan or a status update within 30 days.
