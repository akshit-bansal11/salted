//! Importing a plain text file as a note, and then, if the person asks,
//! overwriting and deleting the unencrypted original.
//!
//! The original goes only when it is provably the file whose bytes were
//! imported (same file identity, same SHA-512 of its contents) and the note
//! made from it is still in the vault on disk. Links are never followed.
//!
//! What this cannot promise: on SSDs, and wherever the system, a backup or a
//! sync tool kept copies, the old text may still be recoverable. The app
//! says so; full-disk encryption protects those copies.

use std::{
    fs::{self, File},
    io::{self, Seek, SeekFrom, Write},
    path::Path,
};

use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use crate::{Error, Result, Session, crypto, notes::MAX_TEXT_BYTES, store::read_capped};

const NOT_REGULAR: &str =
    "Only a plain text file can be imported, not a folder, a link or a device.";
const NOT_UTF8: &str =
    "This file is not UTF-8 text, so it was not imported. Save it as UTF-8 and try again.";
const NOT_THE_ONE: &str =
    "The original file is no longer the one Salted imported, so Salted left it alone.";
const NOTE_GONE: &str =
    "The imported note is no longer in the vault, so Salted left the original alone.";
const IS_LINK: &str = "The original is a link, so Salted left it alone.";
const FOLDER_IS_LINK: &str = "The original's folder is a link, so Salted left the file alone.";
const LINKED: &str = concat!(
    "The original file has other hard links; ",
    "overwriting it would change them too, so Salted left it alone."
);
const NOT_DELETED: &str =
    "The original was overwritten and emptied but not deleted: delete the empty file yourself.";
const NOT_WHOLE: &str = "The original may be partly overwritten now: delete it yourself.";
/// Bytes of noise written per call.
const CHUNK: u64 = 64 * 1024;

/// The file an import read: its identity (Unix device and inode; Windows
/// volume serial and file index) and the SHA-512 of the exact bytes read.
/// The shred goes ahead only while both still match. A modified time is
/// not kept: the hash decides, so a same-length edit that kept its time is
/// caught as well. No `Debug`, so the digest is never printed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    identity: (u64, u64),
    digest: [u8; 64],
}

enum Kind {
    Regular,
    Link,
    Other,
}

/// Reads a regular file of at most 1 MiB of UTF-8, without a leading BOM.
/// Line endings stay as they are. Never follows a link on Unix, and never
/// blocks on a FIFO.
pub fn read_text_file(path: &Path) -> Result<(Zeroizing<String>, FileStamp)> {
    // A clear refusal for a folder or a link; the handle is checked below.
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(Error::Unsupported(NOT_REGULAR));
    }
    let file = imp::open(path, false).map_err(|err| {
        if imp::is_link_error(&err) {
            Error::Unsupported(NOT_REGULAR)
        } else {
            Error::Io(err)
        }
    })?;
    if !matches!(imp::kind(&file)?, Kind::Regular) {
        return Err(Error::Unsupported(NOT_REGULAR));
    }
    let identity = imp::identity(&file)?;
    let bytes = read_capped(&file, MAX_TEXT_BYTES as u64)?;
    if bytes.len() > MAX_TEXT_BYTES {
        return Err(Error::TooLarge(
            "This file is larger than 1 MiB, the most a note can hold.".into(),
        ));
    }
    let digest: [u8; 64] = Sha512::digest(bytes.as_slice()).into();
    let body = bytes
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(bytes.as_slice());
    let text = std::str::from_utf8(body).map_err(|_| Error::Unsupported(NOT_UTF8))?;
    Ok((
        Zeroizing::new(text.to_owned()),
        FileStamp { identity, digest },
    ))
}

impl Session {
    /// Overwrites and deletes the file imported as note `note_id`, only
    /// while that note is in the vault as read back from disk now, and the
    /// file is still the one `stamp` describes.
    pub fn shred_imported(&mut self, path: &Path, stamp: &FileStamp, note_id: &str) -> Result<()> {
        self.refresh()?;
        if self.note(note_id).is_err() {
            return Err(Error::Unsupported(NOTE_GONE));
        }
        shred_file(path, stamp, |_| Ok(()))
    }
}

/// Opens the file without following a link, checks it through that handle,
/// opens and checks its folder, overwrites the file with OS-random bytes,
/// syncs, empties it, syncs, renames it to a random name in its folder and
/// deletes it, through the same handle on Windows and relative to the
/// opened folder on Unix. Each failure names the step. `after_overwrite`
/// lets a test see the overwrite.
fn shred_file(
    path: &Path,
    stamp: &FileStamp,
    after_overwrite: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<()> {
    let mut file = imp::open(path, true).map_err(|err| {
        if imp::is_link_error(&err) {
            Error::Unsupported(IS_LINK)
        } else {
            step("open the original file")(err)
        }
    })?;
    let len = check_same(&file, stamp)?;
    // Before anything is written: a folder the delete cannot go through
    // (a link, say) fails while the file is still whole.
    let folder = imp::open_folder(path, &file)?;
    // From here noise may be on disk: the file no longer hashes as the one
    // imported, so a failure is `Emptied`, never offered for another try.
    let overwriting = written("overwrite the original file");
    overwrite(&mut file, len).map_err(&overwriting)?;
    after_overwrite(&mut file).map_err(&overwriting)?;
    file.sync_all()
        .map_err(written("write the overwritten file to disk"))?;
    file.set_len(0)
        .map_err(written("empty the original file"))?;
    file.sync_all()
        .map_err(|err| Error::Emptied(format!("{NOT_DELETED} {err}")))?;
    let removed = imp::remove(path, &folder, &file)
        .map_err(|err| Error::Emptied(format!("{NOT_DELETED} {err}")));
    // The file closes (on Windows: is deleted) while its folder is still
    // held, so the folder cannot move before the delete lands.
    drop(file);
    drop(folder);
    removed
}

/// The folder `path` names its file in: `.` for a bare file name.
fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn step(what: &'static str) -> impl Fn(io::Error) -> Error {
    move |err| {
        let message = format!("Salted could not {what}: {err}");
        Error::Io(io::Error::new(err.kind(), message))
    }
}

/// A failure once noise may have been written.
fn written(what: &'static str) -> impl Fn(io::Error) -> Error {
    move |err| Error::Emptied(format!("Salted could not {what}: {err}. {NOT_WHOLE}"))
}

/// A delete that failed after the rename: names where the emptied file is.
fn not_deleted(renamed: &Path) -> impl Fn(io::Error) -> Error + '_ {
    move |err| {
        let message = format!(
            "Salted could not delete the original file, now named {}: {err}",
            renamed.display()
        );
        Error::Io(io::Error::new(err.kind(), message))
    }
}

/// 32 hex digits: never a name with a meaning, such as a device's.
fn random_name() -> String {
    crate::release::to_hex(&crypto::random::<16>())
}

/// The length to overwrite, once the open file is known to be the one
/// read at import: a regular file with the same identity, one hard link,
/// and contents with the same hash, read through this handle.
fn check_same(file: &File, stamp: &FileStamp) -> Result<u64> {
    let checking = step("check the original file");
    match imp::kind(file).map_err(&checking)? {
        Kind::Regular => {}
        Kind::Link => return Err(Error::Unsupported(IS_LINK)),
        Kind::Other => return Err(Error::Unsupported(NOT_THE_ONE)),
    }
    if imp::identity(file).map_err(&checking)? != stamp.identity {
        return Err(Error::Unsupported(NOT_THE_ONE));
    }
    if imp::links(file).map_err(&checking)? != 1 {
        return Err(Error::Unsupported(LINKED));
    }
    let bytes = read_capped(file, MAX_TEXT_BYTES as u64).map_err(&checking)?;
    let digest: [u8; 64] = Sha512::digest(bytes.as_slice()).into();
    if bytes.len() > MAX_TEXT_BYTES || digest != stamp.digest {
        return Err(Error::Unsupported(NOT_THE_ONE));
    }
    Ok(bytes.len() as u64)
}

fn overwrite(file: &mut File, len: u64) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    let mut noise = vec![0u8; CHUNK as usize];
    let mut left = len;
    while left > 0 {
        let n = left.min(CHUNK) as usize;
        getrandom::fill(&mut noise[..n]).map_err(|err| io::Error::other(err.to_string()))?;
        file.write_all(&noise[..n])?;
        left -= n as u64;
    }
    file.flush()
}

#[cfg(unix)]
mod imp {
    use std::{
        ffi::CString,
        fs::{File, OpenOptions},
        io,
        os::unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawFd,
        },
        path::Path,
    };

    use super::{FOLDER_IS_LINK, Kind, NOT_THE_ONE, folder_of, not_deleted, random_name, step};
    use crate::{Error, Result};

    /// O_NOFOLLOW: a link fails to open (`is_link_error`). O_NONBLOCK: a
    /// FIFO cannot hang the thread; it is then refused as not regular.
    pub fn open(path: &Path, write: bool) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .write(write)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    }

    /// Linux and macOS answer ELOOP for a link opened with O_NOFOLLOW;
    /// FreeBSD answers EMLINK.
    pub fn is_link_error(err: &io::Error) -> bool {
        matches!(err.raw_os_error(), Some(libc::ELOOP | libc::EMLINK))
    }

    pub fn kind(file: &File) -> io::Result<Kind> {
        // O_NOFOLLOW keeps a link from opening at all; named for symmetry.
        let kind = file.metadata()?.file_type();
        Ok(if kind.is_file() {
            Kind::Regular
        } else if kind.is_symlink() {
            Kind::Link
        } else {
            Kind::Other
        })
    }

    pub fn identity(file: &File) -> io::Result<(u64, u64)> {
        let meta = file.metadata()?;
        Ok((meta.dev(), meta.ino()))
    }

    pub fn links(file: &File) -> io::Result<u64> {
        Ok(file.metadata()?.nlink())
    }

    /// The file's name in its folder, for the `*at` calls.
    fn name_of(path: &Path) -> io::Result<CString> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        c_name(name.as_bytes())
    }

    /// Opens the folder `path` names its file in, never through a link at
    /// its last step, and checks that the entry there is the open `file`.
    pub fn open_folder(path: &Path, file: &File) -> Result<File> {
        let checking = step("open the original file's folder");
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(folder_of(path))
            .map_err(|err| {
                if is_link_error(&err) {
                    Error::Unsupported(FOLDER_IS_LINK)
                } else {
                    checking(err)
                }
            })?;
        let name = name_of(path).map_err(&checking)?;
        let held = stat_fd(file).map_err(&checking)?;
        if !same(&stat_at(&dir, &name).map_err(&checking)?, &held) {
            return Err(Error::Unsupported(NOT_THE_ONE));
        }
        Ok(dir)
    }

    /// Renames, then deletes, relative to `dir` (from `open_folder`), and
    /// only while the entry is the open file: a folder or file swapped in
    /// meanwhile is never the one deleted.
    pub fn remove(path: &Path, dir: &File, file: &File) -> Result<()> {
        let renaming = step("rename the original file");
        let random = random_name();
        let renamed = folder_of(path).join(&random);
        let deleting = not_deleted(&renamed);
        let old = name_of(path).map_err(&renaming)?;
        let new = c_name(random.as_bytes()).map_err(&renaming)?;
        let held = stat_fd(file).map_err(&renaming)?;
        if !same(&stat_at(dir, &old).map_err(&renaming)?, &held) {
            return Err(Error::Unsupported(NOT_THE_ONE));
        }
        let fd = dir.as_raw_fd();
        // SAFETY: an open folder and two NUL-terminated names.
        if unsafe { libc::renameat(fd, old.as_ptr(), fd, new.as_ptr()) } != 0 {
            return Err(renaming(io::Error::last_os_error()));
        }
        if !same(&stat_at(dir, &new).map_err(&deleting)?, &held) {
            // Not the file checked: put it back as it was.
            // SAFETY: as above.
            unsafe { libc::renameat(fd, new.as_ptr(), fd, old.as_ptr()) };
            return Err(Error::Unsupported(NOT_THE_ONE));
        }
        // SAFETY: an open folder and a NUL-terminated name.
        if unsafe { libc::unlinkat(fd, new.as_ptr(), 0) } != 0 {
            return Err(deleting(io::Error::last_os_error()));
        }
        // Best effort, as for the vault: some file systems refuse it.
        let _ = dir.sync_all();
        Ok(())
    }

    fn c_name(bytes: &[u8]) -> io::Result<CString> {
        CString::new(bytes).map_err(|_| io::ErrorKind::InvalidInput.into())
    }

    fn same(a: &libc::stat, b: &libc::stat) -> bool {
        a.st_dev == b.st_dev && a.st_ino == b.st_ino
    }

    fn stat_fd(file: &File) -> io::Result<libc::stat> {
        // SAFETY: all-zero is a valid `stat`, which fstat fills in.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: an open descriptor and a pointer to a `stat`.
        if unsafe { libc::fstat(file.as_raw_fd(), &mut st) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(st)
    }

    /// The entry itself, never what a link names.
    fn stat_at(dir: &File, name: &CString) -> io::Result<libc::stat> {
        // SAFETY: as in `stat_fd`.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let fd = dir.as_raw_fd();
        let flags = libc::AT_SYMLINK_NOFOLLOW;
        // SAFETY: an open folder, a NUL-terminated name, a pointer to a `stat`.
        if unsafe { libc::fstatat(fd, name.as_ptr(), &mut st, flags) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(st)
    }
}

#[cfg(windows)]
mod imp {
    use std::{
        ffi::OsStr,
        fs::{File, OpenOptions},
        io, mem,
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        path::Path,
    };

    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_DISPOSITION_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileAttributeTagInfo,
            FileDispositionInfo, FileRenameInfo, GetFileInformationByHandle,
            GetFileInformationByHandleEx, SetFileInformationByHandle,
        },
        System::SystemServices::{IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK},
    };

    use super::{FOLDER_IS_LINK, Kind, NOT_THE_ONE, folder_of, not_deleted, random_name, step};
    use crate::{Error, Result};

    /// For the shred: the link itself, never what it names, opened for
    /// reading, writing and deleting, and shared with no other handle
    /// until it closes. For the import: an ordinary read.
    pub fn open(path: &Path, write: bool) -> io::Result<File> {
        if !write {
            return File::open(path);
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
    }

    /// A link opens as itself here, and `kind` names it.
    pub fn is_link_error(_err: &io::Error) -> bool {
        false
    }

    fn info(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
        // SAFETY: every field is an integer or a struct of integers, for
        // which zero is valid.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { mem::zeroed() };
        // SAFETY: an open handle, and a pointer to the struct the call fills.
        let filled = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        if filled == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }

    pub fn kind(file: &File) -> io::Result<Kind> {
        let attributes = info(file)?.dwFileAttributes;
        if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return Ok(Kind::Other);
        }
        Ok(if is_link(file, attributes)? {
            Kind::Link
        } else {
            Kind::Regular
        })
    }

    /// Only symbolic links and junctions count as links: other reparse
    /// points, such as OneDrive's, are regular files or folders with data.
    fn is_link(file: &File, attributes: u32) -> io::Result<bool> {
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            return Ok(false);
        }
        let mut tag = FILE_ATTRIBUTE_TAG_INFO {
            FileAttributes: 0,
            ReparseTag: 0,
        };
        let size = mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32;
        let handle = file.as_raw_handle();
        // SAFETY: an open handle, and a buffer of `size` bytes for this class.
        let filled = unsafe {
            GetFileInformationByHandleEx(handle, FileAttributeTagInfo, (&raw mut tag).cast(), size)
        };
        if filled == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(matches!(
            tag.ReparseTag,
            IO_REPARSE_TAG_SYMLINK | IO_REPARSE_TAG_MOUNT_POINT
        ))
    }

    /// Opens the folder `path` names its file in, as itself if it is a link,
    /// and refuses a link, or a folder on another volume than `file` (the
    /// rename in `remove` could not land there). Held without delete
    /// sharing, so the folder cannot be renamed or replaced until the
    /// shred is done.
    pub fn open_folder(path: &Path, file: &File) -> Result<File> {
        let checking = step("open the original file's folder");
        let dir = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(folder_of(path))
            .map_err(&checking)?;
        let attributes = info(&dir).map_err(&checking)?.dwFileAttributes;
        if attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(Error::Unsupported(NOT_THE_ONE));
        }
        if is_link(&dir, attributes).map_err(&checking)? {
            return Err(Error::Unsupported(FOLDER_IS_LINK));
        }
        let volume = |handle: &File| identity(handle).map(|(volume, _)| volume);
        if volume(&dir).map_err(&checking)? != volume(file).map_err(&checking)? {
            return Err(Error::Unsupported(NOT_THE_ONE));
        }
        Ok(dir)
    }

    pub fn identity(file: &File) -> io::Result<(u64, u64)> {
        let info = info(file)?;
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        Ok((u64::from(info.dwVolumeSerialNumber), index))
    }

    pub fn links(file: &File) -> io::Result<u64> {
        Ok(info(file)?.nNumberOfLinks.into())
    }

    /// Renames, then marks for deletion, through the open handle: whatever
    /// the path names by now, only the file checked is touched. It goes
    /// when the handle closes, and no other handle shares it. `_folder`
    /// (from `open_folder`) is held, without delete sharing, so the folder
    /// cannot move; the caller keeps it open until `file` has closed.
    pub fn remove(path: &Path, _folder: &File, file: &File) -> Result<()> {
        let handle = file.as_raw_handle();
        // kernel32 resolves a bare name against the current directory, not the
        // file's folder, and refuses a RootDirectory for this call (error 87),
        // so name the target in full, beside the original. The rename still
        // moves only the file this handle holds.
        let target = folder_of(path).join(random_name());
        let name: Vec<u16> = OsStr::new(&target).encode_wide().collect();
        let header = mem::offset_of!(FILE_RENAME_INFO, FileName);
        let size = header + 2 * name.len() + 2;
        // Zeroed: ReplaceIfExists false, no RootDirectory, a NUL after the
        // name. u64s align it for the handle field.
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let rename = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: the buffer is aligned, zeroed and holds the header, the
        // name and its NUL.
        let renamed = unsafe {
            (*rename).FileNameLength = (2 * name.len()) as u32;
            let at = buffer.as_mut_ptr().cast::<u8>().add(header).cast::<u16>();
            std::ptr::copy_nonoverlapping(name.as_ptr(), at, name.len());
            SetFileInformationByHandle(handle, FileRenameInfo, buffer.as_ptr().cast(), size as u32)
        };
        if renamed == 0 {
            return Err(step("rename the original file")(io::Error::last_os_error()));
        }
        let delete = FILE_DISPOSITION_INFO {
            DeleteFile: true.into(),
        };
        let size = mem::size_of::<FILE_DISPOSITION_INFO>() as u32;
        // SAFETY: an open handle with DELETE access, and the struct for this class.
        let marked = unsafe {
            SetFileInformationByHandle(
                handle,
                FileDispositionInfo,
                (&raw const delete).cast(),
                size,
            )
        };
        if marked == 0 {
            return Err(not_deleted(&target)(io::Error::last_os_error()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Read, path::PathBuf};

    use super::*;

    const MARKER: &[u8] = b"MARKER-7f3a-secret-text ";

    fn file_with(dir: &Path, bytes: &[u8]) -> PathBuf {
        let path = dir.join("secret.txt");
        fs::write(&path, bytes).unwrap();
        path
    }

    fn holds_marker(bytes: &[u8]) -> bool {
        bytes.windows(MARKER.len()).any(|w| w == MARKER)
    }

    fn shred(path: &Path, stamp: &FileStamp) -> Result<()> {
        shred_file(path, stamp, |_| Ok(()))
    }

    #[test]
    fn a_text_file_is_read_without_its_bom_and_with_its_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), b"\xEF\xBB\xBFa\r\nb\n");

        let (text, _) = read_text_file(&path).unwrap();

        assert_eq!(text.as_str(), "a\r\nb\n");
    }

    #[test]
    fn a_file_of_1_mib_is_read_and_one_byte_more_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), &vec![b'x'; MAX_TEXT_BYTES]);
        assert_eq!(read_text_file(&path).unwrap().0.len(), MAX_TEXT_BYTES);

        fs::write(&path, vec![b'x'; MAX_TEXT_BYTES + 1]).unwrap();

        assert!(matches!(read_text_file(&path), Err(Error::TooLarge(_))));
    }

    #[test]
    fn a_file_that_is_not_utf8_or_not_a_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), b"caf\xE9");

        assert!(matches!(
            read_text_file(&path),
            Err(Error::Unsupported(NOT_UTF8))
        ));
        assert!(matches!(
            read_text_file(dir.path()),
            Err(Error::Unsupported(NOT_REGULAR))
        ));
    }

    #[test]
    fn after_shredding_the_file_is_gone_and_no_file_in_the_folder_holds_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), &MARKER.repeat(5000));
        let (_, stamp) = read_text_file(&path).unwrap();

        shred(&path, &stamp).unwrap();

        assert!(!path.exists());
        for entry in fs::read_dir(dir.path()).unwrap() {
            assert!(!holds_marker(&fs::read(entry.unwrap().path()).unwrap()));
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// Fails if `overwrite` is dropped: the handle would still read the text.
    #[test]
    fn the_whole_file_is_overwritten_before_it_is_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let original = MARKER.repeat(5000);
        let path = file_with(dir.path(), &original);
        let (_, stamp) = read_text_file(&path).unwrap();
        let mut seen = Vec::new();

        shred_file(&path, &stamp, |file| {
            file.seek(SeekFrom::Start(0))?;
            file.read_to_end(&mut seen).map(|_| ())
        })
        .unwrap();

        assert_eq!(seen.len(), original.len());
        assert!(!holds_marker(&seen));
    }

    /// The modified time is not part of the stamp: the hash catches this.
    #[test]
    fn same_length_and_time_but_other_bytes_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), MARKER);
        let (_, stamp) = read_text_file(&path).unwrap();
        let time = fs::metadata(&path).unwrap().modified().unwrap();
        let mut edited = MARKER.to_vec();
        edited[0] ^= 1;
        fs::write(&path, &edited).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
        drop(file);

        let refused = shred(&path, &stamp);

        assert!(matches!(refused, Err(Error::Unsupported(NOT_THE_ONE))));
        assert_eq!(fs::read(&path).unwrap(), edited);
    }

    #[test]
    fn the_same_bytes_in_another_file_put_over_the_path_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), MARKER);
        let (_, stamp) = read_text_file(&path).unwrap();
        let copy = dir.path().join("copy.txt");
        fs::write(&copy, MARKER).unwrap();
        fs::rename(&copy, &path).unwrap();

        let refused = shred(&path, &stamp);

        assert!(matches!(refused, Err(Error::Unsupported(NOT_THE_ONE))));
        assert_eq!(fs::read(&path).unwrap(), MARKER);
    }

    #[test]
    fn a_file_with_another_hard_link_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), MARKER);
        let (_, stamp) = read_text_file(&path).unwrap();
        fs::hard_link(&path, dir.path().join("other.txt")).unwrap();

        let refused = shred(&path, &stamp);

        assert!(matches!(refused, Err(Error::Unsupported(LINKED))));
        assert_eq!(fs::read(&path).unwrap(), MARKER);
    }

    #[test]
    fn a_missing_file_fails_naming_the_step() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), MARKER);
        let (_, stamp) = read_text_file(&path).unwrap();
        fs::remove_file(&path).unwrap();

        let failed = shred(&path, &stamp).unwrap_err();

        assert!(matches!(failed, Error::Io(_)));
        assert!(failed.to_string().contains("open the original file"));
    }

    #[test]
    fn the_original_stays_unless_its_note_is_in_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let store = crate::Store::at(data.path());
        let created = store.create("correct horse battery staple", false);
        let mut session = created.unwrap().session;
        let path = file_with(dir.path(), MARKER);
        let (text, stamp) = read_text_file(&path).unwrap();
        let gone = session.create_note("T", &text).unwrap();
        session.delete_note(&gone).unwrap();

        let refused = session.shred_imported(&path, &stamp, &gone);

        assert!(matches!(refused, Err(Error::Unsupported(NOTE_GONE))));
        assert_eq!(fs::read(&path).unwrap(), MARKER);
        let kept = session.create_note("T", &text).unwrap();
        session.shred_imported(&path, &stamp, &kept).unwrap();
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let real = file_with(dir.path(), MARKER);
        let (_, stamp) = read_text_file(&real).unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let refused = shred(&link, &stamp);

        assert!(matches!(refused, Err(Error::Unsupported(IS_LINK))));
        assert!(matches!(
            read_text_file(&link),
            Err(Error::Unsupported(NOT_REGULAR))
        ));
        assert_eq!(fs::read(&real).unwrap(), MARKER);
    }

    /// The folder is opened and checked before the overwrite: a folder that
    /// is a link fails the shred while the file is still whole.
    #[cfg(unix)]
    #[test]
    fn a_file_reached_through_a_linked_folder_is_left_whole() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        file_with(&real, MARKER);
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let through_link = alias.join("secret.txt");
        let (_, stamp) = read_text_file(&through_link).unwrap();

        let refused = shred(&through_link, &stamp);

        assert!(refused.is_err());
        assert_eq!(fs::read(real.join("secret.txt")).unwrap(), MARKER);
    }

    /// A failure once noise is written is `Emptied`, never retryable: a
    /// retry would find the file changed and wrongly say it was left alone.
    #[test]
    fn a_failure_after_the_overwrite_is_reported_as_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), MARKER);
        let (_, stamp) = read_text_file(&path).unwrap();

        let failed = shred_file(&path, &stamp, |_| Err(io::Error::other("injected")));

        assert!(matches!(failed, Err(Error::Emptied(_))));
        assert!(!holds_marker(&fs::read(&path).unwrap()));
    }

    /// A delete that fails once the file is emptied (here another file was
    /// put at its path) says so, as `Emptied`, not as a retryable error.
    #[cfg(unix)]
    #[test]
    fn a_delete_that_fails_after_emptying_is_reported_as_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with(dir.path(), MARKER);
        let moved = dir.path().join("moved.txt");
        let (_, stamp) = read_text_file(&path).unwrap();

        let failed = shred_file(&path, &stamp, |_| {
            fs::rename(&path, &moved)?;
            fs::write(&path, b"another file")
        });

        assert!(matches!(failed, Err(Error::Emptied(_))));
        assert_eq!(fs::read(&moved).unwrap(), b"");
        assert_eq!(fs::read(&path).unwrap(), b"another file");
    }
}
