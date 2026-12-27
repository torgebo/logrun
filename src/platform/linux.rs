//! Everything that is specific to Linux. A macOS version of this file will offer the same
//! functions.

use super::descriptors::Descriptor;
use super::fault::Call;
use super::{SystemError, call};
use crate::limits;
use std::ffi::{CStr, c_char, c_int};
use std::os::fd::RawFd;

/// Name of the directory for data below the home directory.
pub const DATA_DIRECTORY: &str = ".local/share";
/// Variable that overrides the directory for data, if the platform has one.
pub const DATA_DIRECTORY_VARIABLE: Option<&str> = Some("XDG_DATA_HOME");
/// Where a shell looks for programs if `PATH` is not set.
pub const PROGRAM_DIRECTORIES_DEFAULT: &str = "/bin:/usr/bin";

/// Largest write to a pipe that never blocks once the pipe is reported as writable.
pub const PIPE_WRITE_SIZE_BYTES_ATOMIC: u64 = libc::PIPE_BUF as u64;

const SIGNAL_NAMES: [&str; 64] = [
    "SIGHUP",
    "SIGINT",
    "SIGQUIT",
    "SIGILL",
    "SIGTRAP",
    "SIGABRT",
    "SIGBUS",
    "SIGFPE",
    "SIGKILL",
    "SIGUSR1",
    "SIGSEGV",
    "SIGUSR2",
    "SIGPIPE",
    "SIGALRM",
    "SIGTERM",
    "SIGSTKFLT",
    "SIGCHLD",
    "SIGCONT",
    "SIGSTOP",
    "SIGTSTP",
    "SIGTTIN",
    "SIGTTOU",
    "SIGURG",
    "SIGXCPU",
    "SIGXFSZ",
    "SIGVTALRM",
    "SIGPROF",
    "SIGWINCH",
    "SIGIO",
    "SIGPWR",
    "SIGSYS",
    "SIG32",
    "SIG33",
    "SIGRTMIN",
    "SIGRTMIN+1",
    "SIGRTMIN+2",
    "SIGRTMIN+3",
    "SIGRTMIN+4",
    "SIGRTMIN+5",
    "SIGRTMIN+6",
    "SIGRTMIN+7",
    "SIGRTMIN+8",
    "SIGRTMIN+9",
    "SIGRTMIN+10",
    "SIGRTMIN+11",
    "SIGRTMIN+12",
    "SIGRTMIN+13",
    "SIGRTMIN+14",
    "SIGRTMIN+15",
    "SIGRTMAX-14",
    "SIGRTMAX-13",
    "SIGRTMAX-12",
    "SIGRTMAX-11",
    "SIGRTMAX-10",
    "SIGRTMAX-9",
    "SIGRTMAX-8",
    "SIGRTMAX-7",
    "SIGRTMAX-6",
    "SIGRTMAX-5",
    "SIGRTMAX-4",
    "SIGRTMAX-3",
    "SIGRTMAX-2",
    "SIGRTMAX-1",
    "SIGRTMAX",
];

/// Name of a signal as used by `kill -l`, with the prefix `SIG`.
#[must_use]
pub fn signal_name(signal: i32) -> &'static str {
    assert!(signal >= 1, "signals start at 1");
    assert!(signal <= 64, "signals end at 64");
    SIGNAL_NAMES[limits::index(u64::from(signal.unsigned_abs())) - 1]
}

/// Creates a pipe whose ends close when a program is started.
pub(super) fn pipe() -> Result<(Descriptor, Descriptor), SystemError> {
    let mut ends: [c_int; 2] = [-1; 2];
    // SAFETY: the array has room for the two descriptors that the call writes.
    call(Call::Pipe, || unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) as isize })?;
    assert!(ends[0] >= 0);
    assert!(ends[1] >= 0);
    assert_ne!(ends[0], ends[1]);
    Ok((Descriptor::new(ends[0]), Descriptor::new(ends[1])))
}

/// Size of a pipe in bytes, or 0 if it cannot be determined.
pub(super) fn pipe_capacity(descriptor: RawFd) -> u64 {
    assert!(descriptor >= 0);
    // SAFETY: this command of `fcntl` takes no pointer.
    let result =
        call(Call::Control, || unsafe { libc::fcntl(descriptor, libc::F_GETPIPE_SZ) as isize });
    let capacity = result.unwrap_or(0);
    assert!(capacity <= i32::MAX as u64);
    capacity
}

/// Opens the terminal behind a descriptor a second time, for use without blocking. Changing
/// the original descriptor instead would affect every program that shares it.
pub(super) fn reopen_terminal(descriptor: RawFd) -> Result<Descriptor, SystemError> {
    assert!(descriptor >= 0);
    let mut path = [0_u8; 32];
    let mut writer = std::io::Cursor::new(&mut path[..31]);
    let written =
        std::io::Write::write_fmt(&mut writer, format_args!("/proc/self/fd/{descriptor}"));
    assert!(written.is_ok(), "the longest path has 24 characters");
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_CLOEXEC;
    // SAFETY: the path ends with a zero, because the array starts out as zeros.
    let result = call(Call::Terminal, || unsafe {
        libc::open(path.as_ptr().cast::<c_char>(), flags) as isize
    })?;
    Ok(Descriptor::from_result(result))
}

/// Path of the terminal that belongs to the controlling side of a pseudo-terminal.
pub(super) fn pseudo_terminal_name(
    controller: RawFd,
    name: &mut [u8; 128],
) -> Result<&CStr, SystemError> {
    assert!(controller >= 0);
    // SAFETY: the buffer is writable for the given length.
    let code =
        unsafe { libc::ptsname_r(controller, name.as_mut_ptr().cast::<c_char>(), name.len()) };
    if code != 0 {
        return Err(SystemError::new(code));
    }
    let name = CStr::from_bytes_until_nul(name);
    assert!(name.is_ok(), "the call ends the name with a zero");
    name.map_err(|_| SystemError::new(libc::ERANGE))
}

/// Whether the kernel sent a signal, for example because of a key press, and not a process.
pub(super) const fn is_from_kernel(code: c_int) -> bool {
    const { assert!(libc::SI_USER == 0) };
    const { assert!(libc::SI_KERNEL > 0) };
    code > libc::SI_USER
}

/// Prevents a crash dump of this process, even where a program collects the dumps.
pub(super) fn disable_crash_dump() -> Result<(), SystemError> {
    let limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the structure is valid for reading.
    call(Call::Control, || unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) as isize })?;
    // SAFETY: this option takes only integers.
    let result =
        call(Call::Control, || unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) as isize })?;
    assert_eq!(result, 0);
    Ok(())
}

#[cfg(test)]
pub(super) fn error_number() -> *mut c_int {
    // SAFETY: the function has no requirements.
    let location = unsafe { libc::__errno_location() };
    assert!(!location.is_null());
    location
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: signal names match the numbers of this system. Method: compare the ends of the table
    /// and the signals that differ between systems.
    #[test]
    fn signal_names_match_the_numbers() {
        assert_eq!(signal_name(1), "SIGHUP");
        assert_eq!(signal_name(libc::SIGUSR1), "SIGUSR1");
        assert_eq!(signal_name(libc::SIGCHLD), "SIGCHLD");
        assert_eq!(signal_name(libc::SIGSYS), "SIGSYS");
        assert_eq!(signal_name(libc::SIGRTMIN()), "SIGRTMIN");
        assert_eq!(signal_name(libc::SIGRTMAX()), "SIGRTMAX");
        assert!(std::panic::catch_unwind(|| signal_name(0)).is_err());
        assert!(std::panic::catch_unwind(|| signal_name(65)).is_err());
    }
}
