//! Locks that show which runs are still in progress (R10).

use super::SystemError;
use super::descriptors::Descriptor;
use super::fault::Call;
use super::{call, files};
use crate::limits;
use std::ffi::CStr;

/// A file whose bytes stand for runs. The system releases a lock however its holder ends.
pub struct LockFile {
    /// The only descriptor of this file: closing any other one would release the lock.
    descriptor: Descriptor,
    /// The run of this process, or 0. The system does not report a process's own lock.
    own_run_id: u64,
}

impl LockFile {
    /// # Errors
    ///
    /// Fails if the file cannot be created or opened.
    pub fn open(path: &CStr) -> Result<Self, SystemError> {
        assert!(!path.is_empty());
        let descriptor = files::open_or_create(path)?;
        assert!(descriptor.number() > 2);
        Ok(Self { descriptor, own_run_id: 0 })
    }

    /// Marks a run as in progress until this process ends.
    ///
    /// # Errors
    ///
    /// Fails if the system refuses the lock. Run IDs are unique, so nobody else can hold it.
    pub fn hold(&mut self, run_id: u64) -> Result<(), SystemError> {
        assert!(run_id > 0);
        assert_eq!(self.own_run_id, 0, "a process records one run");
        let mut request = request(run_id);
        // SAFETY: the structure is valid for reading and writing.
        let result = call(Call::Lock, || unsafe {
            libc::fcntl(self.descriptor.number(), libc::F_SETLK, &raw mut request) as isize
        })?;
        assert!(result < i32::MAX as u64);
        self.own_run_id = run_id;
        Ok(())
    }

    /// Whether a run is in progress, in this or another process.
    ///
    /// # Errors
    ///
    /// Fails if the system cannot tell.
    pub fn is_held(&self, run_id: u64) -> Result<bool, SystemError> {
        assert!(run_id > 0);
        if run_id == self.own_run_id {
            return Ok(true);
        }
        let mut request = request(run_id);
        // SAFETY: the structure is valid for reading and writing.
        call(Call::Lock, || unsafe {
            libc::fcntl(self.descriptor.number(), libc::F_GETLK, &raw mut request) as isize
        })?;
        let is_free = libc::c_int::from(request.l_type) == libc::F_UNLCK;
        if !is_free {
            let own = std::process::id().cast_signed();
            assert_ne!(request.l_pid, own, "the system reports only locks of others");
        }
        Ok(!is_free)
    }
}

fn request(run_id: u64) -> libc::flock {
    assert!(run_id > 0, "run IDs start at 1");
    // SAFETY: a structure of integers may be all zeros.
    let mut request: libc::flock = unsafe { std::mem::zeroed() };
    request.l_type = libc::F_WRLCK as libc::c_short;
    request.l_whence = libc::SEEK_SET as libc::c_short;
    request.l_start = limits::signed(run_id);
    request.l_len = 1;
    assert!(request.l_start > 0);
    assert_eq!(request.l_len, 1, "one byte stands for one run");
    request
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    /// Goal: a run counts as in progress for its own process too. Method: hold one run and ask
    /// about it and its neighbours. Locks between processes are covered by `tests/limits.rs`.
    #[test]
    fn a_lock_covers_exactly_one_run() {
        let name = format!("logrun-locks-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let path = CString::new(path.into_os_string().into_encoded_bytes()).unwrap();
        let mut locks = LockFile::open(&path).unwrap();
        locks.hold(42).unwrap();
        assert_eq!(locks.is_held(41), Ok(false));
        assert_eq!(locks.is_held(42), Ok(true));
        assert_eq!(locks.is_held(43), Ok(false));
        files::unlink(&path).unwrap();
    }
}
