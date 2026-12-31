//! The only layer that talks to the operating system and to the database library. All `unsafe`
//! code of the project is in here, apart from the entry symbol in `main.rs`.

#![allow(unsafe_code)]

#[cfg(not(target_os = "linux"))]
compile_error!("logrun supports Linux only for now; macOS support is planned for a later release");

pub mod allocator;
pub mod command;
pub mod database;
pub mod descriptors;
pub mod files;
pub mod helper;
pub mod locks;
pub mod signals;
pub mod terminal;
pub mod wait;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub mod system;

use crate::limits;
use std::ffi::{CStr, c_char, c_int};
use std::fmt;

/// The kernel reserves the numbers below this one for errors.
const ERROR_NUMBERS_END: i32 = 4096;

/// Space for the description of an error. The longest one of glibc has 49 characters.
const DESCRIPTION_SIZE_BYTES_MAX: usize = 128;

/// Error number of a failed system call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemError(i32);

impl SystemError {
    #[must_use]
    pub const fn new(code: i32) -> Self {
        assert!(code > 0, "error numbers are positive");
        assert!(code < ERROR_NUMBERS_END, "error numbers are small");
        Self(code)
    }

    /// The error of the system call that just failed on this thread.
    #[must_use]
    pub fn last() -> Self {
        let code = std::io::Error::last_os_error().raw_os_error();
        assert!(code.is_some(), "the error comes from the system");
        assert_ne!(code, Some(0), "the call has failed");
        Self::new(code.unwrap_or(libc::EIO))
    }

    #[must_use]
    pub const fn code(self) -> i32 {
        assert!(self.0 < ERROR_NUMBERS_END);
        assert!(self.0 > 0);
        self.0
    }

    /// Whether the process or the whole system has too many open files.
    #[must_use]
    pub const fn is_out_of_descriptors(self) -> bool {
        assert!(self.0 < ERROR_NUMBERS_END);
        assert!(self.0 > 0);
        self.0 == libc::EMFILE || self.0 == libc::ENFILE
    }

    #[must_use]
    pub const fn is_would_block(self) -> bool {
        assert!(self.0 < ERROR_NUMBERS_END);
        assert!(self.0 > 0);
        self.0 == libc::EAGAIN || self.0 == libc::EWOULDBLOCK
    }
}

impl fmt::Display for SystemError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(self.0 > 0);
        let mut text_buffer = [0; DESCRIPTION_SIZE_BYTES_MAX];
        let mut unknown_buffer = [0; DESCRIPTION_SIZE_BYTES_MAX];
        let text = describe(self.0, &mut text_buffer);
        // musl reports success for unknown numbers and gives all of them the same text, which
        // would hide the number.
        let unknown = describe(ERROR_NUMBERS_END - 1, &mut unknown_buffer);
        match text {
            Some(text) if Some(text) != unknown => formatter.write_str(text),
            _ => write!(formatter, "system error {}", self.0),
        }
    }
}

/// The C library's text for an error number, if it has one that fits.
fn describe(code: i32, buffer: &mut [u8; DESCRIPTION_SIZE_BYTES_MAX]) -> Option<&str> {
    assert!(code > 0);
    // SAFETY: the buffer is writable for the given length, and the call ends it with a zero.
    let result =
        unsafe { libc::strerror_r(code, buffer.as_mut_ptr().cast::<c_char>(), buffer.len()) };
    assert!(result >= 0, "this call returns an error number");
    if result != 0 {
        return None;
    }
    CStr::from_bytes_until_nul(buffer).ok()?.to_str().ok()
}

/// Performs a system call that returns -1 on failure. An interrupted call is repeated within a
/// fixed bound, and tests can make it fail.
pub(crate) fn call(
    kind: fault::Call,
    mut operation: impl FnMut() -> isize,
) -> Result<u64, SystemError> {
    let mut error = SystemError::new(libc::EINTR);
    for _ in 0..limits::INTERRUPTIONS_MAX {
        let result = match fault::check(kind) {
            Ok(()) => operation(),
            Err(code) => {
                error = SystemError::new(code);
                if code == libc::EINTR {
                    continue;
                }
                return Err(error);
            }
        };
        if result >= 0 {
            return Ok(result.unsigned_abs() as u64);
        }
        assert_eq!(result, -1, "failure is reported as -1");
        error = SystemError::last();
        if error.code() != libc::EINTR {
            return Err(error);
        }
    }
    assert_eq!(error.code(), libc::EINTR);
    Err(error)
}

/// The arguments given to the program, including its own name.
///
/// # Safety
///
/// `values` must point to `count` strings that stay valid and unchanged until the process ends,
/// as the system guarantees for the arguments of `main`.
#[must_use]
pub unsafe fn arguments(count: c_int, values: *const *const c_char) -> Vec<&'static CStr> {
    assert!(!values.is_null());
    assert!(count >= 0);
    let mut arguments = Vec::with_capacity(limits::index(u64::from(count.unsigned_abs())));
    for position in 0..count.unsigned_abs() {
        let position = limits::index(u64::from(position));
        // SAFETY: the caller guarantees `count` valid strings that live until the process ends.
        arguments.push(unsafe { CStr::from_ptr(*values.add(position)) });
    }
    assert_eq!(limits::size(arguments.len()), u64::from(count.unsigned_abs()));
    arguments
}

/// Ends the process at once. Nothing is buffered, and the database survives this at any point, so
/// there is nothing to clean up that could take time or fail.
pub fn exit(status: u8) -> ! {
    assert!(!std::thread::panicking(), "a fault must not end like a normal run");
    // SAFETY: `_exit` has no requirements.
    unsafe { libc::_exit(c_int::from(status)) }
}

/// Failures that tests cause on purpose. Release builds contain only the empty check.
pub mod fault {
    /// Kinds of calls that can be made to fail.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    #[repr(u8)]
    pub enum Call {
        Allocation = 1,
        Assertion,
        Begin,
        Checkpoint,
        Commit,
        Control,
        Crash,
        Directory,
        Fork,
        Link,
        Lock,
        Open,
        Pipe,
        Poll,
        Read,
        Rule,
        Signals,
        Spawn,
        Step,
        Sync,
        Terminal,
        Thread,
        Wait,
        Write,
    }

    #[cfg(not(feature = "fault_injection"))]
    pub fn initialize() {}

    /// # Errors
    ///
    /// Never fails in a build without the feature `fault_injection`.
    #[cfg(not(feature = "fault_injection"))]
    #[inline(always)]
    pub fn check(_call: Call) -> Result<(), i32> {
        Ok(())
    }

    #[cfg(feature = "fault_injection")]
    pub use injected::{check, initialize};

    /// Makes the mistake that a test asks for: reads from an address where there is no memory.
    pub fn check_injected_crash() {
        if check(Call::Crash).is_err() {
            const { assert!(cfg!(target_pointer_width = "64")) };
            let nowhere = std::ptr::without_provenance::<u8>(8);
            // SAFETY: only a test asks for this, and it expects that the system ends the tool.
            unsafe { nowhere.read_volatile() };
            assert!(nowhere.is_null(), "the system has ended the tool");
        }
    }

    /// Reads faults such as `commit:2:13,sync:1+:5`: the kind of call, which call fails (`+` for
    /// all later ones too) and the error code.
    #[cfg(feature = "fault_injection")]
    mod injected {
        use super::Call;
        use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering};

        const FAULTS_MAX: usize = 4;

        struct Fault {
            call: AtomicU8,
            first: AtomicU32,
            lasting: AtomicBool,
            code: AtomicI32,
            seen: AtomicU32,
        }

        static FAULTS: [Fault; FAULTS_MAX] = [const {
            Fault {
                call: AtomicU8::new(0),
                first: AtomicU32::new(0),
                lasting: AtomicBool::new(false),
                code: AtomicI32::new(0),
                seen: AtomicU32::new(0),
            }
        }; FAULTS_MAX];

        fn call_named(name: &str) -> Call {
            assert!(!name.is_empty());
            match name {
                "allocation" => Call::Allocation,
                "assertion" => Call::Assertion,
                "begin" => Call::Begin,
                "checkpoint" => Call::Checkpoint,
                "commit" => Call::Commit,
                "control" => Call::Control,
                "crash" => Call::Crash,
                "directory" => Call::Directory,
                "fork" => Call::Fork,
                "link" => Call::Link,
                "lock" => Call::Lock,
                "open" => Call::Open,
                "pipe" => Call::Pipe,
                "poll" => Call::Poll,
                "read" => Call::Read,
                "rule" => Call::Rule,
                "signals" => Call::Signals,
                "spawn" => Call::Spawn,
                "step" => Call::Step,
                "sync" => Call::Sync,
                "terminal" => Call::Terminal,
                "thread" => Call::Thread,
                "wait" => Call::Wait,
                "write" => Call::Write,
                _ => panic!("unknown fault {name}"),
            }
        }

        /// Reads the faults that a test asks for.
        pub fn initialize() {
            let Ok(faults) = std::env::var("LOGRUN_FAULT") else {
                return;
            };
            for (index, fault) in faults.split(',').enumerate() {
                assert!(index < FAULTS_MAX, "too many faults");
                let parts: Vec<&str> = fault.split(':').collect();
                assert_eq!(parts.len(), 3, "a fault has three parts");
                let first = parts[1].trim_end_matches('+').parse().expect("a number");
                let code = parts[2].parse().expect("an error code");
                let slot = &FAULTS[index];
                slot.first.store(first, Ordering::Relaxed);
                slot.lasting.store(parts[1].ends_with('+'), Ordering::Relaxed);
                slot.code.store(code, Ordering::Relaxed);
                slot.call.store(call_named(parts[0]) as u8, Ordering::Release);
            }
        }

        /// # Errors
        ///
        /// Fails with the chosen code when it is the turn of a chosen call.
        pub fn check(call: Call) -> Result<(), i32> {
            assert!(call as u8 > 0);
            let mut result = Ok(());
            for fault in &FAULTS {
                if fault.call.load(Ordering::Acquire) != call as u8 {
                    continue;
                }
                // Every fault counts every call, also those that fail because of another fault.
                let seen = fault.seen.fetch_add(1, Ordering::Relaxed) + 1;
                let first = fault.first.load(Ordering::Relaxed);
                let is_later = seen > first && fault.lasting.load(Ordering::Relaxed);
                let is_chosen = seen == first || is_later;
                if is_chosen {
                    let code = fault.code.load(Ordering::Relaxed);
                    assert!(code > 0, "error codes are positive");
                    result = Err(code);
                }
            }
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: errors are described in plain words, and unknown ones keep their number. Method:
    /// format a known and two unknown numbers.
    #[test]
    fn system_errors_have_a_description() {
        assert_eq!(SystemError::new(libc::ENOENT).to_string(), "No such file or directory");
        for unknown in [4000, 4095] {
            assert_eq!(SystemError::new(unknown).to_string(), format!("system error {unknown}"));
        }
        assert!(SystemError::new(libc::EAGAIN).is_would_block());
        assert!(!SystemError::new(libc::EIO).is_would_block());
    }

    /// Goal: a call that is interrupted forever ends after a fixed number of tries. Method: count
    /// the tries of an operation that always reports an interruption.
    #[test]
    fn interruptions_are_repeated_within_a_limit() {
        let mut tries = 0;
        let result = call(fault::Call::Control, || {
            tries += 1;
            // SAFETY: the location of the error number is valid for this thread.
            unsafe { *system::error_number() = libc::EINTR };
            -1
        });
        assert_eq!(result, Err(SystemError::new(libc::EINTR)));
        assert_eq!(tries, limits::INTERRUPTIONS_MAX);
    }
}
