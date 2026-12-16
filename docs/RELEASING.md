# Releasing

`.github/workflows/release.yml` runs on a `salted-vX.Y.Z` tag. It checks the changelog, builds Windows, macOS, Linux x64 and Linux arm64, writes `SHA512SUMS.txt`, waits for your approval, signs the sums with Ed25519 + ML-DSA-87, attests provenance, and publishes the release: it creates a draft, checks `SHA512SUMS.txt` and the asset count, then makes it public (the latest release, or a pre-release when the version has a `-`). A failed check leaves a draft, never a public partial release. Your approval of the sign job is the last gate before it is public. It refuses to sign without the signing key.

## One-time setup

### 1. Make the release key pair

1. Open the latest green CI run of the branch you release from: `https://github.com/akshit-bansal11/salted/actions/workflows/ci.yml`.
2. Under **Artifacts**, download `salted-sign-Windows` and unzip it to a folder you control, for example `C:\Users\<you>\salted-keys\`.
3. In PowerShell: `C:\Users\<you>\salted-keys\salted-sign.exe keygen C:\Users\<you>\salted-keys`
   It writes `release-key.secret` (keep it secret: whoever has it can sign releases) and `release-key.pub`.
4. Copy the contents of `release-key.pub` (hex, 5,260 characters, starting `5343504b3200`) into `crates/salted-core/release-key.pub` in the repo and commit it. That is the key every later build trusts.
5. Keep an offline copy of `release-key.secret` (for example a USB stick in a drawer). If it is lost, a new key needs a new app release that users install by checksum, not by the in-app check.

### 2. Make the `release` environment and put the key in it

The sign job is the only job that can read the key, and only after you approve it.

1. Open `https://github.com/akshit-bansal11/salted/settings/environments`.
2. Click **New environment**, type `release`, click **Configure environment**.
3. Tick **Required reviewers**, add `akshit-bansal11`, click **Save protection rules**.
4. Under **Deployment branches and tags**, choose **Selected branches and tags**, click **Add deployment branch or tag rule**, choose **Tag**, type `salted-v*`, click **Add rule**. A run from a branch can then never ask for the key.
5. Under **Environment secrets**, click **Add environment secret**. Name: `SALTED_SIGNING_KEY`. Value: the one line in `C:\Users\<you>\salted-keys\release-key.secret` (hex starting `5343534b3200`, like `5343534b3200XXXXXXXX…`, 140 characters). Click **Add secret**.
   Or from a terminal, reading the file so the key never passes through chat:
   `gh secret set SALTED_SIGNING_KEY --env release --repo akshit-bansal11/salted < C:\Users\<you>\salted-keys\release-key.secret`
6. If a repository-level secret `SALTED_SIGNING_KEY` exists from before, delete it at `https://github.com/akshit-bansal11/salted/settings/secrets/actions`, so only the environment holds the key.

Because of step 4, a hand-run dry run of the release workflow from a branch builds and sums but stops at the sign job.

## Each release

1. In `CHANGELOG.md`, move the work under `## [Unreleased]` into a section `## [X.Y.Z] - YYYY-MM-DD` (today's date). The workflow refuses a tag without that section, and the release notes are exactly that section.
2. Bump `version` in `Cargo.toml` and `app/tauri.conf.json` to `X.Y.Z`. They must match the tag. Bump the same crates in `Cargo.lock` (`salted-app`, `salted-core`, `salted-sign`) and `salted-core` in `fuzz/Cargo.lock`: CI builds with `--locked`, so a stale lockfile fails the gate and the fuzz job.
3. For winget: copy the newest `packaging/winget/<version>/` folder to `packaging/winget/X.Y.Z/` and change the version in its three files (`PackageVersion`, `InstallerUrl`, `ReleaseNotesUrl`). Set `InstallerSha256` to 64 zeros (the copied folder holds the previous release's real hash, and `packaging/winget/submit.sh` refuses only the zeros); the workflow fills it with the exe's SHA-256, the only hash winget's manifest accepts.
4. Merge to `main`, then tag from an up-to-date `main`:
   ```
   git tag -a salted-vX.Y.Z -m "Salted X.Y.Z"
   git push origin salted-vX.Y.Z
   ```
5. Open `https://github.com/akshit-bansal11/salted/actions/workflows/release.yml` and click the new run. When the builds finish, the run shows **Review deployments**. Click it, tick `release`, click **Approve and deploy**. The sign job then builds its own signer, signs `SHA512SUMS.txt` and checks the signature against `crates/salted-core/release-key.pub`.
6. When the run is green, open `https://github.com/akshit-bansal11/salted/releases`. `Salted X.Y.Z`, marked **Latest**, should hold:
   - `Salted-X.Y.Z.exe`, `Salted-X.Y.Z-macos-universal.dmg`
   - `Salted-X.Y.Z-linux-x86_64.AppImage`, `Salted-X.Y.Z-linux-amd64.deb`, `Salted-X.Y.Z-linux-x86_64.rpm`
   - `Salted-X.Y.Z-linux-aarch64.AppImage`, `Salted-X.Y.Z-linux-arm64.deb`, `Salted-X.Y.Z-linux-aarch64.rpm`
   - `salted-sign-X.Y.Z-windows-x64.exe`, `-macos-arm64`, `-linux-x86_64`, `-linux-aarch64`
   - `SHA512SUMS.txt` and `SHA512SUMS.txt.sig`
   Read the notes. Optionally check provenance: `gh attestation verify Salted-X.Y.Z.exe --repo akshit-bansal11/salted`. If anything is wrong, follow "If something goes wrong after you published" below.
7. Submit to winget (Windows Package Manager):
   1. Download the filled manifest: `gh run download <run-id> --repo akshit-bansal11/salted -n winget-manifest -D winget-X.Y.Z` (the run id is the number in the run's URL).
   2. Optional check, on Windows: `winget validate --manifest winget-X.Y.Z`
   3. `bash packaging/winget/submit.sh X.Y.Z winget-X.Y.Z`
   4. On the pull request it opens at `https://github.com/microsoft/winget-pkgs/pulls`, sign Microsoft's CLA the first time when the bot asks. A person at Microsoft approves a new package.
   5. Commit the filled `InstallerSha256` into `packaging/winget/X.Y.Z/MakeItSalted.Salted.installer.yaml`, so the repo records what was submitted.
8. Once the release is public, set `RELEASED = true` in `site/lib/nav.ts`, open a pull request and merge it; Vercel redeploys and the site's Download buttons appear. Publish first, flip after, so the button never lands on an empty page.

If something goes wrong after the tag but before you approve the sign job: cancel the run, delete the tag (`git push origin :refs/tags/salted-vX.Y.Z` and `git tag -d salted-vX.Y.Z`), fix, and tag again. Nothing was published.

If something goes wrong after you published (a bad build, a wrong file, a key that may have leaked):

1. Open `https://github.com/akshit-bansal11/salted/releases`, click the pencil on the release, tick **Set as a pre-release**, click **Update release**. It no longer shows as the latest release, so `releases/latest` links stop pointing at it. Delete it only once the fixed version is up, so the page never has nothing to download.
2. Do not reuse the version number. Fix the problem, then release `X.Y.(Z+1)` from the top of this section, with a `CHANGELOG.md` line saying what was wrong.
3. If winget already has the bad version, close its pull request at `https://github.com/microsoft/winget-pkgs/pulls` if it is still open. If it was merged, submit the fixed version the same way.
4. If `release-key.secret` may have leaked, follow step 5 of "Make the release key pair": make a new key and ship it in a new app release, which users install by checksum.
