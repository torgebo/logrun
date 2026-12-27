//! File operations for creating and measuring the store. All paths are prepared during startup,
//! because these functions run when no memory may be allocated any more.

use super::descriptors::Descriptor;
use super::fault::Call;
use super::{SystemError, call};
use crate::limits;
use std::ffi::CStr;

/// Readable and writable by the owner only (FR-019).
const FILE_MODE: libc::c_uint = 0o600;
const DIRECTORY_MODE: libc::mode_t = 0o700;

/// Opens a file for reading and writing, and creates it if needed.
pub(super) fn open_or_create(path: &CStr) -> Result<Descriptor, SystemError> {
    assert!(!path.is_empty());
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC;
    // SAFETY: the path ends with a zero.
    let opened =
        call(Call::Open, || unsafe { libc::open(path.as_ptr(), flags, FILE_MODE) as isize })?;
    assert!(opened > 2, "standard streams are never used otherwise");
    Ok(Descriptor::from_result(opened))
}

/// Creates an empty file that must not exist yet.
///
/// # Errors
///
/// Fails if the file exists or the directory is not writable.
pub fn create_new(path: &CStr) -> Result<(), SystemError> {
    assert!(!path.is_empty());
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    // SAFETY: the path ends with a zero.
    let opened =
        call(Call::Open, || unsafe { libc::open(path.as_ptr(), flags, FILE_MODE) as isize })?;
    assert!(opened > 2, "standard streams are never used otherwise");
    drop(Descriptor::from_result(opened));
    Ok(())
}

/// Creates a directory for the owner only. Returns whether it is new.
///
/// # Errors
///
/// Fails if it neither exists nor can be created.
pub fn create_directory(path: &CStr) -> Result<bool, SystemError> {
    assert!(!path.is_empty());
    assert!(path.to_bytes().starts_with(b"/"));
    // SAFETY: the path ends with a zero.
    let result =
        call(Call::Directory, || unsafe { libc::mkdir(path.as_ptr(), DIRECTORY_MODE) as isize });
    match result {
        Ok(result) => {
            assert_eq!(result, 0);
            Ok(true)
        }
        Err(error) if error.code() == libc::EEXIST => Ok(false),
        Err(error) => Err(error),
    }
}

/// Writes a file or directory to disk. A failure is final: a second try could wrongly succeed.
///
/// # Errors
///
/// Fails if the data may not have reached the disk.
pub fn sync(path: &CStr) -> Result<(), SystemError> {
    assert!(path.to_bytes().starts_with(b"/"));
    assert!(!path.is_empty());
    let flags = libc::O_RDONLY | libc::O_CLOEXEC;
    // SAFETY: the path ends with a zero.
    let opened = call(Call::Open, || unsafe { libc::open(path.as_ptr(), flags) as isize })?;
    let file = Descriptor::from_result(opened);
    // SAFETY: the descriptor is open.
    let result = call(Call::Sync, || unsafe { libc::fsync(file.number()) as isize })?;
    assert_eq!(result, 0);
    Ok(())
}

/// Gives a file a second name. Returns false if that name is taken.
///
/// # Errors
///
/// Fails if the file system does not allow it.
pub fn link(existing: &CStr, new: &CStr) -> Result<bool, SystemError> {
    assert!(!new.is_empty());
    assert!(!existing.is_empty());
    assert!(existing != new);
    // SAFETY: both paths end with a zero.
    let result =
        call(Call::Link, || unsafe { libc::link(existing.as_ptr(), new.as_ptr()) as isize });
    match result {
        Ok(_) => Ok(true),
        Err(error) if error.code() == libc::EEXIST => Ok(false),
        Err(error) => Err(error),
    }
}

/// Deletes one name of a file. A missing file is no error.
///
/// # Errors
///
/// Fails if the directory cannot be changed.
pub fn unlink(path: &CStr) -> Result<(), SystemError> {
    assert!(!path.is_empty());
    // SAFETY: the path ends with a zero.
    let result = call(Call::Link, || unsafe { libc::unlink(path.as_ptr()) as isize });
    match result {
        Ok(result) => {
            assert_eq!(result, 0);
            Ok(())
        }
        Err(error) if error.code() == libc::ENOENT => Ok(()),
        Err(error) => Err(error),
    }
}

/// Reads the beginning of a file. Returns how much there was, or `None` if there is no file.
///
/// # Errors
///
/// Fails if the file exists but cannot be read.
pub fn read_beginning(path: &CStr, buffer: &mut [u8]) -> Result<Option<u64>, SystemError> {
    assert!(!path.is_empty());
    assert!(!buffer.is_empty());
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK;
    // SAFETY: the path ends with a zero.
    let opened = call(Call::Open, || unsafe { libc::open(path.as_ptr(), flags) as isize });
    let file = match opened {
        Ok(opened) => Descriptor::from_result(opened),
        Err(error) if error.code() == libc::ENOENT => return Ok(None),
        Err(error) => return Err(error),
    };
    // SAFETY: the pointer and length describe the buffer, which is writable.
    let length = call(Call::Read, || unsafe {
        libc::pread(file.number(), buffer.as_mut_ptr().cast(), buffer.len(), 0)
    })?;
    assert!(length <= limits::size(buffer.len()));
    Ok(Some(length))
}

/// Asks the system about a file. Returns `None` if there is none.
fn status(path: &CStr) -> Result<Option<libc::stat>, SystemError> {
    assert!(!path.is_empty());
    // SAFETY: a structure of integers may be all zeros.
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the path ends with a zero, and the structure is writable.
    let result =
        call(Call::Control, || unsafe { libc::stat(path.as_ptr(), &raw mut status) as isize });
    match result {
        Ok(_) => {
            assert!(status.st_ino > 0);
            Ok(Some(status))
        }
        Err(error) if error.code() == libc::ENOENT => Ok(None),
        Err(error) => Err(error),
    }
}

/// Size of a file in bytes. A missing file has size 0.
///
/// # Errors
///
/// Fails if the file cannot be examined.
pub fn size(path: &CStr) -> Result<u64, SystemError> {
    assert!(path.to_bytes().starts_with(b"/"));
    let size = status(path)?.map_or(0, |status| status.st_size);
    assert!(size >= 0);
    Ok(size.unsigned_abs())
}

/// Tells one file from another, whatever its name is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    device: u64,
    number: u64,
}

/// Identity of the file that has this name now, or `None` if there is none.
///
/// # Errors
///
/// Fails if the file cannot be examined.
pub fn identity(path: &CStr) -> Result<Option<Identity>, SystemError> {
    assert!(path.to_bytes().starts_with(b"/"));
    let status = status(path)?;
    assert!(status.is_none_or(|status| status.st_nlink > 0));
    Ok(status.map(|status| Identity { device: status.st_dev, number: status.st_ino }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::os::unix::fs::PermissionsExt;

    fn path(name: &str) -> CString {
        let directory = std::env::temp_dir();
        let name = format!("logrun-files-{}-{name}", std::process::id());
        CString::new(directory.join(name).into_os_string().into_encoded_bytes()).unwrap()
    }

    fn mode(path: &CStr) -> u32 {
        std::fs::metadata(path.to_str().unwrap()).unwrap().permissions().mode() & 0o777
    }

    /// Goal: new files are private, and a taken name is reported. Method: create, link, measure
    /// and delete a file, repeating each step that depends on what exists.
    #[test]
    fn files_are_private_and_names_are_unique() {
        let (first, second) = (path("first"), path("second"));
        create_new(&first).unwrap();
        assert_eq!(mode(&first), 0o600);
        assert_eq!(create_new(&first), Err(SystemError::new(libc::EEXIST)));
        assert_eq!(link(&first, &second), Ok(true));
        assert_eq!(link(&first, &second), Ok(false));
        std::fs::write(second.to_str().unwrap(), "abc").unwrap();
        assert_eq!(size(&first), Ok(3));
        let mut buffer = [0; 2];
        assert_eq!(read_beginning(&first, &mut buffer), Ok(Some(2)));
        assert_eq!(sync(&first), Ok(()));
        assert_eq!(unlink(&first), Ok(()));
        assert_eq!(unlink(&first), Ok(()));
        assert_eq!(unlink(&second), Ok(()));
        assert_eq!(size(&first), Ok(0));
        assert_eq!(read_beginning(&first, &mut buffer), Ok(None));
    }

    /// Goal: new directories are private. Method: create one twice and look at its mode.
    #[test]
    fn directories_are_private() {
        let directory = path("directory");
        assert_eq!(create_directory(&directory), Ok(true));
        assert_eq!(create_directory(&directory), Ok(false));
        assert_eq!(mode(&directory), 0o700);
        std::fs::remove_dir(directory.to_str().unwrap()).unwrap();
    }
}
