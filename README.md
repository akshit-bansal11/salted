<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/brand/salted/motion/salted-mark-dark.gif"><img src="assets/brand/salted/motion/salted-mark-light.gif" width="120" alt="Salted logo: salt is sprinkled, the view zooms in on one grain, a saffron crystal with a keyhole"></picture></p>

# Salted

**Make it salted.** [makeitsalted.com](https://makeitsalted.com)

Salted keeps your passwords, environment keys and backup codes in one encrypted file on your own computer: Windows, macOS or Linux. One window, one file, no network.

There is no account, no sync and no server. The vault is a file on your disk, encrypted under a master password only you know. The cost is the cloud's benefit: nothing syncs to your phone, and if the disk dies, only a backup you made brings the vault back. It is a key → value sheet per project, with no username or URL fields and no browser autofill.

This is **Salted 1.0.0, rebuilt from scratch** in 2026. It does not read the vaults or backups of the earlier app (1.0.0–1.1.0, 2025–2026), whose code is no longer published.

[![CI](https://github.com/akshit-bansal11/salted/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/akshit-bansal11/salted/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

## What protects your data, and against what

- **A copied vault file:** entries are sealed with **AES-256-GCM** under a random 256-bit data key, with a fresh key derived for every save (HKDF-SHA-512). The data key is sealed under a key derived from your master password with **Argon2id** (256 MiB, 3 passes), so every guess costs that much memory and time. A weak password is still the weak point; Salted refuses passwords under 15 characters and ones found in leaked-password lists. Vaults from earlier 1.0 builds still open and are re-saved in the current format on first unlock.
- **An edited vault file:** every byte of the header is authenticated. A file with a lowered cost, a swapped salt or any other change does not open.
- **Quantum computers:** the vault uses only symmetric cryptography with 256-bit keys, which a quantum computer weakens to roughly 128-bit strength, not to breakable. Nothing leaves the computer through public-key encryption, so there is nothing for someone to record now and decrypt later. Release files are signed with both **Ed25519 and ML-DSA-87** (FIPS 204), and both must verify. This is not a claim that anything is "quantum-proof": see [docs/DESIGN.md](docs/DESIGN.md#6-cnsa-20-and-post-quantum-cryptography).
- **Algorithms from NSA's CNSA 2.0 suite:** AES-256, SHA-512 and ML-DSA-87. The code is open-source RustCrypto and dalek crates, **not** a FIPS 140-3 validated module. Argon2id is outside CNSA's scope and is kept because it resists GPU and ASIC guessing better than PBKDF2.
- **The clipboard and the screen:** copied values are cleared after 30 seconds and kept out of clipboard history where the system allows; one value is shown at a time; the window is hidden from screenshots on Windows and macOS.
- **Someone at an unlocked computer, partly:** the vault locks after 5 minutes idle and on close; exporting, changing the password and deleting everything ask for the password again.

What it does **not** protect against (malware on your computer, a weak password, a recovery key someone finds, an older copy put back in place) is in [SECURITY.md](SECURITY.md). **No independent security audit has been done.**

## Install

Download your system's file and `SHA512SUMS.txt` and `SHA512SUMS.txt.sig` from the [releases page](https://github.com/akshit-bansal11/salted/releases). Release tags are named `salted-v1.0.0` and later. No build is code-signed, so each system warns on the first run.

Check the checksum before the first run ([Check the download](#check-the-download)).

### Windows 10/11 x64

1. Download `Salted-<version>.exe`. It is the whole app: no installer, no admin rights.
2. Double-click it. SmartScreen says "Windows protected your PC". Click **More info**, then **Run anyway**.

Salted draws its window with Microsoft Edge WebView2, which Windows 10 and 11 already include, so nothing is downloaded at install or at first run. Salted itself makes no network calls.

### macOS 10.13 or later (Intel and Apple silicon)

1. Download `Salted-<version>-macos-universal.dmg` and open it.
2. Drag **Salted** onto **Applications**.
3. Open Salted from Applications. macOS refuses the first time, saying "Apple could not verify "Salted" is free of malware that may harm your Mac or compromise your privacy." (macOS 15) or ""Salted" cannot be opened because Apple cannot check it for malicious software." (macOS 14 and earlier). Click **Done** (or **OK**).
4. Open **System Settings → Privacy & Security**, scroll to **Security**, and next to ""Salted" was blocked to protect your Mac" click **Open Anyway**. Confirm with **Open Anyway** and your Mac password.

This is needed because the app is not notarised: there is no Apple Developer ID yet, so the build is only ad-hoc signed (`signingIdentity: "-"` in `app/tauri.conf.json`). After the first open, it starts normally.

Instead of steps 3–4 you can remove the download mark in Terminal. Only do this after the checksum matched, because it skips Gatekeeper's check:

```text
xattr -dr com.apple.quarantine /Applications/Salted.app
```

### Linux x86_64 and arm64

Needs WebKitGTK 4.1 (preinstalled on Ubuntu 22.04+, Debian 12+, Fedora 39+). On arm64, use the `aarch64` / `arm64` files instead.

- **AppImage:** `chmod +x Salted-<version>-linux-x86_64.AppImage`, then run it. AppImages need FUSE 2: `sudo apt install libfuse2` on Ubuntu 22.04, `sudo apt install libfuse2t64` on Ubuntu 24.04.
- **deb** (Debian, Ubuntu): `sudo apt install ./Salted-<version>-linux-amd64.deb`
- **rpm** (Fedora, openSUSE): `sudo dnf install ./Salted-<version>-linux-x86_64.rpm`

The deb and rpm add Salted to the app menu under Utilities. Data lives in `~/.local/share/salted/` (see [Where the vault lives](#where-the-vault-lives)).

### Check the download

First install: compare the checksum, and check where it was built.

```text
sha512sum -c --ignore-missing SHA512SUMS.txt          # Linux
shasum -a 512 -c SHA512SUMS.txt --ignore-missing      # macOS
gh attestation verify <file> --repo akshit-bansal11/salted
```

On Windows, in PowerShell: `(Get-FileHash .\Salted-<version>.exe -Algorithm SHA512).Hash.ToLower()` must equal the line in `SHA512SUMS.txt`.

Later updates: in the app you already trust, **Settings → Check a downloaded update…** verifies the new file against the signed `SHA512SUMS.txt` with the Ed25519 and ML-DSA-87 key built into the app. Keep the three files in one folder.

## Use

- **First start:** choose a master password (15+ characters; a few random words work well), then a **recovery key** (recommended: 52 characters, shown once, which you type back to prove you saved it) or no recovery. There are no hints and no security questions.
- **Projects** keep the same key name apart: `DATABASE_URL` can exist in `web` and in `api`.
- **Keys:** add in the last row; show, copy, edit and delete on each row. Search filters the current project.
- **Notes:** free text kept encrypted in the vault, saved as you type. Import a text file (up to 1 MiB of UTF-8); Salted then offers to overwrite and delete the unencrypted original, but cannot reach copies an SSD, Windows, a backup or a sync tool kept, so use full-disk encryption too. "Save as plain text" writes an unencrypted copy after a warning.
- **Generator** (Ctrl+G): 8–128 characters from the sets you choose, drawn from the system's random number generator.
- **Keyboard:** everything works from the keyboard; F1 lists the shortcuts, Ctrl+K opens the command palette. On a Mac use Cmd.
- **Backups:** Settings → Export backup… writes the encrypted vault file; it opens with the password (or recovery key) current when you exported. Restore from the first screen, on a computer with no vault.

### Where the vault lives

- Windows: `%LOCALAPPDATA%\Salted\vault.salted` (for example `C:\Users\<you>\AppData\Local\Salted\vault.salted`)
- macOS: `~/Library/Application Support/Salted/vault.salted`
- Linux: `~/.local/share/salted/vault.salted`, or `$XDG_DATA_HOME/salted/vault.salted` when `XDG_DATA_HOME` is set

On macOS and Linux the folder is created readable by you only (0700) and every file in it 0600.

Beside it: `vault.salted.bak` (the previous version), `vault.salted.lock` and `vault.salted.lockout`. Set `SALTED_DIR` to keep them elsewhere.

The app was called Saltcellar until December 2026. On first start, if the folder above has no vault but the old `saltcellar` folder beside it has `vault.saltcellar`, the app copies it (and its `.bak`) in once and says so. The old files are left untouched; delete them when you're ready. Backups saved as `.saltcellar` still restore.

## Develop

Rust stable (1.92+). On Linux, the WebKitGTK 4.1 and GTK development packages Tauri lists. The page is plain HTML, CSS and JavaScript in `ui/` with no build step.

```text
bash scripts/check.sh                     # the whole gate: format, lint, types, tests
cd app && cargo tauri build --no-bundle   # the app (needs tauri-cli)
```

CI runs the same gate, plus Windows and macOS tests, `cargo deny`, fuzzing, benchmarks and the builds. See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/DESIGN.md](docs/DESIGN.md).

## Support

Email **support@makeitsalted.app**, or open an issue from a template. Security holes go to a [private advisory](https://github.com/akshit-bansal11/salted/security/advisories/new). Never send your master password, recovery key or vault file to anyone. More in [.github/SUPPORT.md](.github/SUPPORT.md).

## License

[MIT](LICENSE). Icons from [Lucide](https://lucide.dev) (ISC). The leaked-password list is derived from [SecLists](https://github.com/danielmiessler/SecLists) (MIT).
