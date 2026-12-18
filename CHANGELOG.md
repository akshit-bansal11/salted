# Changelog

All notable changes to Salted are recorded here, following
[Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/). Versions follow
[Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html).

Salted (then named Saltcellar) was rebuilt from scratch in December 2026 and numbering restarted at
1.0.0. Release tags are `salted-vX.Y.Z`. The earlier app's releases, tags and history were removed
from GitHub on 2026-12-06 at the owner's request.

## [Unreleased]

### Changed

- Releases ship one file per system: the Windows exe, the macOS dmg and a
  Linux AppImage for x86_64 and aarch64, plus the signed sums. The Linux deb
  and rpm and the `salted-sign` binaries are no longer attached.

## [1.0.0] - 2026-12-17

### Added

- Vault format v2, with algorithms from NSA's CNSA 2.0 suite: AES-256-GCM
  under a random data key, each save under its own HKDF-SHA-512 key, the data
  key wrapped per slot the same way under Argon2id keys (256 MiB, 3 passes);
  every header byte authenticated; bodies padded to 4 KiB so the file size
  hides the entry count. Not a FIPS 140-3 validated module.
- Vaults and backups of the earlier 1.0 pre-release format (v1:
  XChaCha20-Poly1305, Argon2id 128 MiB) still open. The first unlock moves a
  v1 vault to v2; one with a recovery key gets a new recovery key, shown once
  with a notice, and no file in the data folder opens with the old one.
- 256-bit recovery keys (52 characters).
- Encrypted notes inside the vault: free text up to 1 MiB each, saved as you
  type, searchable. Import a UTF-8 text file and optionally overwrite and delete
  the unencrypted original; export a note as plain text after a warning.
- Master passwords are compared in Unicode NFC form, so the same password
  typed on another keyboard or system unlocks.
- Release signatures with Ed25519 and ML-DSA-87, both required, over
  `SHA512SUMS.txt`, and an in-app check of downloaded updates against the
  built-in key.
- A redesigned window, keyboard shortcuts and command palette.
- Linux arm64 builds (AppImage, deb, rpm), rpm for Linux x64, and the
  `salted-sign` checker for each platform, attached to every release.
- A winget manifest for `MakeItSalted.Salted`.
- macOS: copies stay off Universal Clipboard, carry the nspasteboard.org
  Concealed and Transient markers, and are cleared only if `changeCount` is
  unchanged. Core dumps are off on macOS and Linux.
- Linux desktop entry (Utility;Security;) for deb and rpm; Mac key glyphs
  (⌘ ⇧ ⌥) in shortcut labels; per-OS install steps in the README.
- Values that span lines (SSH keys, certificates) keep their line breaks;
  Shift+Enter adds a line.
- A backup with no vault beside it is never overwritten: Salted keeps it as
  `vault.salted.bak.orphan-<time>` and says so.
- A recovery key counts as made only once it has been typed back; one never
  confirmed is replaced at the next unlock. No key is ever shown after the
  vault locks.
- The vault locks at once on sleep, lid close and screen lock (Windows, macOS,
  Linux), after the idle time even across sleep, and Ctrl+L locks with
  a dialog open.
- Deleting a key or a note can be undone for 10 seconds. If the vault locks
  first, the item is kept and Salted says so.
- A setting to turn off the single-key shortcuts `/` (search) and `?`
  (shortcuts).
- The app's Content-Security-Policy requires Trusted Types, so no script can
  turn a string into HTML.

### Changed

- Exporting a note as plain text asks for the master password again, as backup export does.
- Deleting a project asks you to type its name.
- Each project keeps its own filter, selection and scroll position when you switch away and back.
- Ctrl+Z undoes the last delete; rows slide into place on reorder and undo (instant with reduced motion).
- New look, "Rock Salt", shared by the app and the website: stone greys, near-black text and saffron, the logo's colour, as the one accent, in light and dark.

- Renamed Saltcellar to Salted ("Make it salted.", makeitsalted.com): app
  identifier `com.makeitsalted.salted`, data folder `Salted` (`salted` on
  Linux), vault `vault.salted`, backups `.salted`, `SALTED_DIR`, tags
  `salted-vX.Y.Z`. On first start a vault in the old `saltcellar` folder is
  copied in once and left in place; `.saltcellar` backups still restore. The
  v1 file magic `SALTCELR` is unchanged.

### Removed

- The 1.x vault format (`.lokey`): 1.0.0 does not import it. Also the HPKE inbox
  and the `hpke` dependency, and the lokey folder migration.

### Fixed

- "Try again" on the problem screen opens the vault again, so moving a damaged file aside works without restarting.
- A clipboard clear that Windows refuses is retried until the clear window ends, instead of leaving the secret on the clipboard.
- A key replaced from another window within the same second now refreshes a revealed value.
- Locking while a dialog or delete is in flight no longer shows "Master password changed." or the Undo bar on the unlock screen.
- Double-clicking Save, Add, New note or Import no longer runs it twice; Cancel is disabled while a save is in flight.
- The narrow window layout keeps the note editor, status bar and value column visible.
- A damaged lockout file locks once and is then repaired; one that cannot be read at all shows an error naming the file instead of locking you out.
- An empty lockout file, which the old app could leave after a crash, no longer locks you out for 15 minutes.
- A damaged vault from the old app stops the move with an error naming it, and keeps a good backup beside it aside, instead of offering to create a new vault.
- A failed import is undone, and an emptied file that could not be deleted is reported as such.
- Delete confirmations no longer say "cannot be undone" when Undo is offered.
- Asking for the master password again checks it against the vault this window opened: a vault swapped in on disk is refused instead of passing with its own password.
- A shred that fails after writing over the original says it may be partly overwritten, instead of a retry claiming the file was left alone; an emptied file that could not be deleted is named by its new path.

[Unreleased]: https://github.com/akshit-bansal11/salted/compare/salted-v1.0.0...HEAD
[1.0.0]: https://github.com/akshit-bansal11/salted/releases/tag/salted-v1.0.0
