//! salted-sign: the maintainer's release-signing tool.
//!
//! ```text
//! salted-sign keygen <folder>          writes release-key.secret and release-key.pub
//! salted-sign sign <file>              writes <file>.sig; the secret key is read from
//!                                      the SALTED_SIGNING_KEY environment variable
//! salted-sign verify <public> <file> <sig>
//! ```
//!
//! The secret key never appears on the command line or in output, so it
//! cannot leak into shell history or a CI log.

use std::{
    env,
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

use salted_core::release;
use zeroize::Zeroizing;

const SECRET_VAR: &str = "SALTED_SIGNING_KEY";

fn main() -> ExitCode {
    // Paths stay `OsString`: a file name that is not UTF-8 is still a file.
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [command, folder] if command == "keygen" => keygen(Path::new(folder)),
        [command, file] if command == "sign" => sign(Path::new(file)),
        [command, public, file, sig] if command == "verify" => {
            verify(Path::new(public), Path::new(file), Path::new(sig))
        }
        _ => Err(
            "usage: salted-sign keygen <folder> | sign <file> | verify <public> <file> <sig>"
                .into(),
        ),
    };
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn keygen(folder: &Path) -> Result<String, String> {
    let secret_path = folder.join("release-key.secret");
    let public_path = folder.join("release-key.pub");
    if secret_path.exists() || public_path.exists() {
        return Err(format!(
            "{} already holds a key; nothing was overwritten",
            folder.display()
        ));
    }
    let (secret, public) = release::generate();
    write_new(&secret_path, secret.as_bytes(), private_options())?;
    // create_new, like the secret: a key that appears after the check
    // above is never overwritten either.
    if let Err(err) = write_new(&public_path, public.as_bytes(), fs::OpenOptions::new()) {
        // The secret this run wrote has no public half, and would block the
        // next keygen: it goes.
        return Err(undo(&secret_path, err));
    }
    Ok(format!(
        "wrote {} (keep it secret) and {}",
        secret_path.display(),
        public_path.display()
    ))
}

fn sign(file: &Path) -> Result<String, String> {
    let secret =
        Zeroizing::new(env::var(SECRET_VAR).map_err(|_| format!("{SECRET_VAR} is not set"))?);
    let message = fs::read(file).map_err(|err| err.to_string())?;
    let signature = release::sign(&secret, &message).map_err(|err| err.to_string())?;
    let mut out = file.as_os_str().to_owned();
    out.push(".sig");
    let out = PathBuf::from(out);
    fs::write(&out, signature).map_err(|err| err.to_string())?;
    Ok(format!("wrote {}", out.display()))
}

fn verify(public: &Path, file: &Path, sig: &Path) -> Result<String, String> {
    let read = |path: &Path| fs::read(path).map_err(|err| format!("{}: {err}", path.display()));
    let public_hex =
        String::from_utf8(read(public)?).map_err(|_| "the public key is not text".to_string())?;
    let public = release::from_hex(public_hex.trim()).ok_or("the public key is not hex")?;
    release::verify(&public, &read(file)?, &read(sig)?).map_err(|err| err.to_string())?;
    Ok("signature OK: Ed25519 and ML-DSA-87 both verify".into())
}

/// Options for a file only its owner may read (Unix; on Windows the
/// folder's permissions apply).
fn private_options() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// Writes and syncs `bytes` to a new file, never over one. A file this run
/// created but could not fill goes: a partial key would block the next
/// keygen.
fn write_new(path: &Path, bytes: &[u8], mut options: fs::OpenOptions) -> Result<(), String> {
    let failed = |err: std::io::Error| format!("{}: {err}", path.display());
    let mut file = options
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(failed)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    written.map_err(|err| undo(path, failed(err)))
}

/// Deletes a file this run created, after `why`. A delete that fails is
/// reported with it, never swallowed: the file would block the next keygen.
fn undo(path: &Path, why: String) -> String {
    match fs::remove_file(path) {
        Ok(()) => why,
        Err(err) => format!(
            "{why}; {} could not be removed, so delete it yourself: {err}",
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of the system's temporary folder, for this test and run.
    fn scratch(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("salted-sign-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Makes a key pair in `dir`, then signs `message` there as `file`.
    fn signed(dir: &Path, message: &[u8]) -> (PathBuf, PathBuf, PathBuf) {
        keygen(dir).unwrap();
        let secret = fs::read_to_string(dir.join("release-key.secret")).unwrap();
        let file = dir.join("file");
        let sig = dir.join("file.sig");
        fs::write(&file, message).unwrap();
        fs::write(&sig, release::sign(&secret, message).unwrap()).unwrap();
        (dir.join("release-key.pub"), file, sig)
    }

    #[test]
    fn keygen_never_overwrites_a_key() {
        let dir = scratch("keygen");
        keygen(&dir).unwrap();
        let secret = fs::read(dir.join("release-key.secret")).unwrap();
        let public = fs::read(dir.join("release-key.pub")).unwrap();

        assert!(keygen(&dir).is_err());
        assert_eq!(fs::read(dir.join("release-key.secret")).unwrap(), secret);
        assert_eq!(fs::read(dir.join("release-key.pub")).unwrap(), public);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A partial key is deleted, and a delete that fails is reported.
    #[test]
    fn undo_deletes_the_file_or_says_it_could_not() {
        let dir = scratch("undo");
        let partial = dir.join("release-key.pub");
        fs::write(&partial, b"half").unwrap();

        assert_eq!(undo(&partial, "write failed".into()), "write failed");
        assert!(!partial.exists());
        let kept = undo(&partial, "write failed".into());
        assert!(kept.starts_with("write failed; "));
        assert!(kept.contains("delete it yourself"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn verify_accepts_a_signature_of_the_generated_key() {
        let dir = scratch("verify-ok");
        let (public, file, sig) = signed(&dir, b"SHA512SUMS");

        assert!(verify(&public, &file, &sig).is_ok());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn verify_refuses_a_changed_file() {
        let dir = scratch("verify-changed");
        let (public, file, sig) = signed(&dir, b"SHA512SUMS");
        fs::write(&file, b"SHA512SUMS changed").unwrap();

        assert!(verify(&public, &file, &sig).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
