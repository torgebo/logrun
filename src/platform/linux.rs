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

/// Space for paths in `/proc`.
const PATH_SIZE_BYTES: usize = 32;
/// Space for the entries of a directory that are read at once.
const ENTRIES_SIZE_BYTES: usize = 4096;
/// Where an entry holds its length and its name, see getdents64(2).
const ENTRY_LENGTH_OFFSET: usize = 16;
const ENTRY_NAME_OFFSET: usize = 19;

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
    let mut path = [0; PATH_SIZE_BYTES];
    let path = write_path(&mut path, format_args!("/proc/self/fd/{descriptor}"));
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_CLOEXEC;
    // SAFETY: the path ends with a zero.
    let result = call(Call::Terminal, || unsafe { libc::open(path.as_ptr(), flags) as isize })?;
    Ok(Descriptor::from_result(result))
}

/// Writes a path into a buffer, because the tool must not allocate memory during a run.
fn write_path<'buffer>(
    buffer: &'buffer mut [u8; PATH_SIZE_BYTES],
    path: std::fmt::Arguments<'_>,
) -> &'buffer CStr {
    buffer.fill(0);
    let mut writer = std::io::Cursor::new(&mut buffer[..PATH_SIZE_BYTES - 1]);
    let written = std::io::Write::write_fmt(&mut writer, path);
    assert!(written.is_ok(), "the longest path has 24 characters");
    let path = CStr::from_bytes_until_nul(buffer);
    assert!(path.is_ok(), "the last byte stays zero");
    path.unwrap_or_default()
}

/// Whether a program in the tool's own group has opened a terminal a second time, only to read
/// from it. The `less` of BusyBox gets its keys in this way. Programs that have merely inherited
/// the terminal can also write to it, so they do not count.
///
/// Looks only at links in `/proc` and never at the files behind them, which may be on a drive that
/// does not answer. Programs of other users stay hidden.
pub(super) fn has_reader(terminal: &CStr) -> bool {
    assert!(!terminal.is_empty());
    // SAFETY: the call has no requirements.
    let own_group = unsafe { libc::getpgrp() };
    assert!(own_group >= 0);
    let is_reader = |process: i32| {
        assert!(process > 0, "`/proc` has no other numbers");
        // SAFETY: the call takes only an integer. It fails if the process has just ended.
        if unsafe { libc::getpgid(process) } != own_group {
            return false;
        }
        let mut path = [0; PATH_SIZE_BYTES];
        let files = open_directory(write_path(&mut path, format_args!("/proc/{process}/fd")));
        files.is_some_and(|files| any_number(&files, |file| only_reads(&files, file, terminal)))
    };
    open_directory(c"/proc").is_some_and(|processes| any_number(&processes, is_reader))
}

fn open_directory(path: &CStr) -> Option<Descriptor> {
    assert!(!path.is_empty());
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    // SAFETY: the path ends with a zero.
    let result = call(Call::Control, || unsafe { libc::open(path.as_ptr(), flags) as isize });
    result.ok().map(Descriptor::from_result)
}

/// Whether one of the entries of a directory is a number that has the property.
fn any_number(directory: &Descriptor, mut has_property: impl FnMut(i32) -> bool) -> bool {
    assert!(directory.number() > libc::STDERR_FILENO);
    for _ in 0..limits::DIRECTORY_READS_MAX {
        let mut entries = [0_u8; ENTRIES_SIZE_BYTES];
        // SAFETY: the buffer is writable for the given length.
        let result = call(Call::Control, || unsafe {
            let buffer = entries.as_mut_ptr();
            libc::syscall(libc::SYS_getdents64, directory.number(), buffer, entries.len()) as isize
        });
        // It fails if the process has just ended.
        let mut rest = &entries[..limits::index(result.unwrap_or(0))];
        if rest.is_empty() {
            return false;
        }
        while !rest.is_empty() {
            let length = usize::from(u16::from_ne_bytes([
                rest[ENTRY_LENGTH_OFFSET],
                rest[ENTRY_LENGTH_OFFSET + 1],
            ]));
            assert!(length > ENTRY_NAME_OFFSET, "each entry has a name, so the loop ends");
            let name = CStr::from_bytes_until_nul(&rest[ENTRY_NAME_OFFSET..length]);
            let name = name.ok().and_then(|name| name.to_str().ok());
            if name.and_then(|name| name.parse().ok()).is_some_and(&mut has_property) {
                return true;
            }
            rest = &rest[length..];
        }
    }
    false
}

/// Whether an open file of a process is the given terminal, opened only for reading.
fn only_reads(files: &Descriptor, file: i32, terminal: &CStr) -> bool {
    assert!(file >= 0);
    let mut name = [0; PATH_SIZE_BYTES];
    let name = write_path(&mut name, format_args!("{file}"));
    assert!(terminal.to_bytes().len() < PATH_SIZE_BYTES, "a longer name would never match");
    let mut target = [0_u8; PATH_SIZE_BYTES];
    // SAFETY: the name ends with a zero, and the buffer is writable for the given length.
    let result = call(Call::Control, || unsafe {
        let buffer = target.as_mut_ptr().cast::<c_char>();
        libc::readlinkat(files.number(), name.as_ptr(), buffer, target.len())
    });
    if target[..limits::index(result.unwrap_or(0))] != *terminal.to_bytes() {
        return false;
    }
    // SAFETY: a status may be all zeros before it is filled in.
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the name ends with a zero, and the status is writable.
    let result = call(Call::Control, || unsafe {
        let flags = libc::AT_SYMLINK_NOFOLLOW;
        libc::fstatat(files.number(), name.as_ptr(), &raw mut status, flags) as isize
    });
    // The permissions of the link show what the file was opened for.
    result.is_ok() && status.st_mode & (libc::S_IRUSR | libc::S_IWUSR) == libc::S_IRUSR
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

/// Size of the kernel's signal set, which has one bit for each of the 64 signals.
const SIGNAL_SET_SIZE_BYTES: usize = size_of::<u64>();
const _: () = assert!(size_of::<usize>() == SIGNAL_SET_SIZE_BYTES, "the set fits into one word");
const _: () = assert!(size_of::<libc::sigset_t>() >= SIGNAL_SET_SIZE_BYTES);

/// Changes which signals this thread blocks, and returns those that it blocked before. Bit `n - 1`
/// stands for signal `n`.
///
/// This calls the kernel directly, because C libraries refuse to work with the signals that they
/// reserve for themselves, and hide them: 32 and 33 in glibc, 32 to 34 in musl.
pub(super) fn change_signal_mask(operation: c_int, mask: u64) -> u64 {
    let operations = [libc::SIG_SETMASK, libc::SIG_BLOCK, libc::SIG_UNBLOCK];
    assert!(operations.contains(&operation));
    let mut previous = 0_u64;
    // SAFETY: both sets are valid and have the size that is passed.
    let result = unsafe {
        libc::syscall(
            libc::SYS_rt_sigprocmask,
            operation,
            &raw const mask,
            &raw mut previous,
            SIGNAL_SET_SIZE_BYTES,
        )
    };
    assert_eq!(result, 0, "the operation and the sets are valid");
    previous
}

/// The kernel's structure for the action of a signal, on both supported architectures: handler,
/// flags, restorer and mask. Zeros stand for the default action.
pub(super) type SignalAction = [u64; 4];

pub(super) const DEFAULT_ACTION: SignalAction = [libc::SIG_DFL as u64, 0, 0, 0];
pub(super) const IGNORING_ACTION: SignalAction = [libc::SIG_IGN as u64, 0, 0, 0];

/// What a signal does at the moment. This calls the kernel directly for the same reason.
pub(super) fn signal_action(signal: c_int) -> SignalAction {
    assert!(signal > 0);
    assert!(signal <= 64);
    let mut action = DEFAULT_ACTION;
    // SAFETY: the structure is writable, and a new action is not given.
    let result = unsafe {
        libc::syscall(
            libc::SYS_rt_sigaction,
            signal,
            std::ptr::null::<u64>(),
            action.as_mut_ptr(),
            SIGNAL_SET_SIZE_BYTES,
        )
    };
    assert_eq!(result, 0, "the signal exists");
    action
}

/// Changes what a signal does. The action is a constant or one that the kernel has returned.
pub(super) fn set_signal_action(signal: c_int, action: &SignalAction) {
    assert!(signal > 0);
    assert!(signal <= 64);
    assert!(signal != libc::SIGKILL, "nobody can change what this signal does");
    assert!(signal != libc::SIGSTOP, "nobody can change what this signal does");
    // SAFETY: the structure is valid for reading, and the previous action is not asked for.
    let result = unsafe {
        libc::syscall(
            libc::SYS_rt_sigaction,
            signal,
            action.as_ptr(),
            std::ptr::null_mut::<u64>(),
            SIGNAL_SET_SIZE_BYTES,
        )
    };
    assert_eq!(result, 0, "the signal and its action are valid");
}

/// A descriptor from which signals can be read that this thread blocks. This works for ignored ones
/// too.
pub(super) fn signal_descriptor(mask: u64) -> Result<Descriptor, SystemError> {
    assert!(mask != 0, "there is something to read");
    let flags = libc::SFD_CLOEXEC | libc::SFD_NONBLOCK;
    // SAFETY: the mask is valid and has the size that is passed.
    let result = call(Call::Signals, || unsafe {
        let mask = &raw const mask;
        libc::syscall(libc::SYS_signalfd4, -1, mask, SIGNAL_SET_SIZE_BYTES, flags) as isize
    })?;
    let descriptor = Descriptor::from_result(result);
    assert!(descriptor.number() > libc::STDERR_FILENO, "the standard streams are in use");
    Ok(descriptor)
}

/// A signal mask in the form that the C library expects. It can hold the reserved signals too, but
/// the C library's own functions would not add them.
pub(super) fn signal_set(mask: u64) -> libc::sigset_t {
    // SAFETY: a set may be all zeros.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: the set is at least as large as the mask, and starts with the same bits.
    unsafe { (&raw mut set).cast::<u64>().write_unaligned(mask) };
    // SAFETY: as above.
    let written = unsafe { (&raw const set).cast::<u64>().read_unaligned() };
    assert_eq!(written, mask);
    set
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

/// Lets the kernel kill this process as soon as its parent ends. Returns false if the parent has
/// ended already.
pub(super) fn end_with_parent(parent: u32) -> Result<bool, SystemError> {
    assert!(parent > 0);
    // SAFETY: this option takes only integers.
    let result = call(Call::Control, || unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) as isize
    })?;
    assert_eq!(result, 0);
    // The parent may have ended before the kernel knew about this.
    Ok(std::os::unix::process::parent_id() == parent)
}

/// Closes this descriptor and all with a higher number, whoever has opened them. Afterwards, only
/// the caller may use descriptors, and only those that are left.
pub(super) fn close_from(first: RawFd) {
    assert!(first > libc::STDERR_FILENO, "the standard streams are always open");
    let flags = 0;
    // SAFETY: the call takes only integers.
    let result = call(Call::Control, || unsafe {
        libc::syscall(libc::SYS_close_range, first, c_int::MAX, flags) as isize
    });
    if result.is_ok() {
        return;
    }
    // The call is newer than some supported kernels (Linux 5.9), and containers may refuse it.
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the structure is writable. If the call fails, the limit stays 0.
    let result = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) };
    assert_eq!(result, 0, "the limit exists");
    let end = limit.rlim_cur.min(u64::from(limits::DESCRIPTORS_CLOSED_MAX));
    for number in first..RawFd::try_from(end).unwrap_or(first) {
        // SAFETY: the caller uses none of them. Most numbers do not belong to an open file.
        unsafe { libc::close(number) };
    }
}

/// Lets this process and what it becomes use at most this much memory of its own.
pub(super) fn limit_memory(bytes: u64) -> Result<(), SystemError> {
    assert!(bytes >= limits::MEBIBYTE);
    let limit = libc::rlimit { rlim_cur: bytes, rlim_max: bytes };
    // SAFETY: the structure is valid for reading.
    let result =
        call(Call::Control, || unsafe { libc::setrlimit(libc::RLIMIT_DATA, &limit) as isize })?;
    assert_eq!(result, 0);
    Ok(())
}

/// The small programs that the kernel runs for each system call, see linux/filter.h. They work with
/// one value: load it, compare it and jump over some of the next steps, or answer.
const LOAD: u16 = 0x20;
const JUMP_IF_EQUAL: u16 = 0x15;
#[cfg(target_arch = "x86_64")]
const JUMP_IF_AT_LEAST: u16 = 0x35;
const JUMP_IF_BIT_IS_SET: u16 = 0x45;
const ANSWER: u16 = 0x06;

/// What such a program can load and answer, see linux/seccomp.h. Of an argument, this is the lower
/// half, because both supported architectures store that first.
const CALL_NUMBER: u32 = 0;
const ARCHITECTURE: u32 = 4;
const FIRST_ARGUMENT: u32 = 16;
const ALLOW: u32 = 0x7fff_0000;
const FAIL_WITH: u32 = 0x0005_0000;
const SECCOMP_MODE_FILTER: c_int = 2;

/// See linux/audit.h.
#[cfg(target_arch = "x86_64")]
const OWN_ARCHITECTURE: u32 = 0xc000_003e;
#[cfg(target_arch = "aarch64")]
const OWN_ARCHITECTURE: u32 = 0xc000_00b7;
#[cfg(target_arch = "x86_64")]
const X32_CALLS_START: u32 = 0x4000_0000;

const fn step(code: u16, k: u32, if_true: u8, if_false: u8) -> libc::sock_filter {
    libc::sock_filter { code, jt: if_true, jf: if_false, k }
}

const fn fail_with(error: c_int) -> libc::sock_filter {
    assert!(error > 0);
    assert!(error < super::ERROR_NUMBERS_END);
    step(ANSWER, FAIL_WITH | error.unsigned_abs(), 0, 0)
}

/// Skips the next step unless the loaded number is this one.
const fn unless(number: libc::c_long) -> libc::sock_filter {
    assert!(number >= 0);
    assert!(number < 1024);
    step(JUMP_IF_EQUAL, number as u32, 0, 1)
}

/// Refuses every new process, and allows everything else, also new threads (004/R3).
static NO_NEW_PROCESSES: &[libc::sock_filter] = &[
    // The numbers of the calls differ between architectures, and a program can use the calls of
    // another one.
    step(LOAD, ARCHITECTURE, 0, 0),
    step(JUMP_IF_EQUAL, OWN_ARCHITECTURE, 1, 0),
    fail_with(libc::EPERM),
    step(LOAD, CALL_NUMBER, 0, 0),
    #[cfg(target_arch = "x86_64")]
    step(JUMP_IF_AT_LEAST, X32_CALLS_START, 0, 1),
    #[cfg(target_arch = "x86_64")]
    fail_with(libc::EPERM),
    #[cfg(target_arch = "x86_64")]
    unless(libc::SYS_fork),
    #[cfg(target_arch = "x86_64")]
    fail_with(libc::EPERM),
    #[cfg(target_arch = "x86_64")]
    unless(libc::SYS_vfork),
    #[cfg(target_arch = "x86_64")]
    fail_with(libc::EPERM),
    // The kernel does not show what this call is asked for. C libraries use the older one if it
    // seems to be missing.
    unless(libc::SYS_clone3),
    fail_with(libc::ENOSYS),
    step(JUMP_IF_EQUAL, libc::SYS_clone as u32, 1, 0),
    step(ANSWER, ALLOW, 0, 0),
    step(LOAD, FIRST_ARGUMENT, 0, 0),
    step(JUMP_IF_BIT_IS_SET, libc::CLONE_THREAD as u32, 0, 1),
    step(ANSWER, ALLOW, 0, 0),
    fail_with(libc::EPERM),
];

/// Keeps this process and what it becomes from ever starting another process. Nothing can undo it.
/// It needs no special rights.
pub(super) fn forbid_new_processes() -> Result<(), SystemError> {
    let length = u16::try_from(NO_NEW_PROCESSES.len());
    assert!(length.is_ok(), "the kernel allows 4096 steps");
    let program =
        libc::sock_fprog { len: length.unwrap_or(0), filter: NO_NEW_PROCESSES.as_ptr().cast_mut() };
    // Without this, the kernel accepts such a program only from an administrator.
    // SAFETY: this option takes only integers.
    call(Call::Rule, || unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) as isize })?;
    // SAFETY: the structure and the steps are valid for reading, and the kernel copies them.
    let result = call(Call::Rule, || unsafe {
        let program = &raw const program;
        libc::prctl(libc::PR_SET_SECCOMP, SECCOMP_MODE_FILTER, program, 0, 0) as isize
    })?;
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
    use super::super::terminal::PseudoTerminal;
    use super::*;
    use crate::platform::descriptors::{ReadOutcome, read};
    use crate::platform::signals::tests::tests_of_actions;

    /// Goal: signal names match the numbers of this system. Method: compare the ends of the table
    /// and the signals that differ between systems. The real-time signals are given as the kernel's
    /// numbers, because C libraries disagree about the first one: 34 in glibc, 35 in musl.
    #[test]
    fn signal_names_match_the_numbers() {
        assert_eq!(signal_name(1), "SIGHUP");
        assert_eq!(signal_name(libc::SIGUSR1), "SIGUSR1");
        assert_eq!(signal_name(libc::SIGCHLD), "SIGCHLD");
        assert_eq!(signal_name(libc::SIGSYS), "SIGSYS");
        assert_eq!(signal_name(34), "SIGRTMIN");
        assert_eq!(signal_name(64), "SIGRTMAX");
        assert!(std::panic::catch_unwind(|| signal_name(0)).is_err());
        assert!(std::panic::catch_unwind(|| signal_name(65)).is_err());
    }

    /// Goal: a program that reads from a terminal is told apart from one that only has it. Method:
    /// open a terminal in different ways in this process.
    #[test]
    fn readers_of_a_terminal_are_found() {
        let terminal = PseudoTerminal::create().unwrap();
        let mut name = [0; 128];
        let name = pseudo_terminal_name(terminal.controller.number(), &mut name).unwrap();
        assert!(!has_reader(name), "this process has opened it for writing as well");
        let path = name.to_str().unwrap();
        let writer = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        assert!(!has_reader(name));
        let reader = std::fs::File::open(path).unwrap();
        assert!(has_reader(name));
        drop((reader, writer));
        assert!(!has_reader(name));
        assert!(!has_reader(c"/dev/pts/none"));
    }

    /// Goal: signals that a C library reserves can be blocked and unblocked like others. Method:
    /// block signal 34 on this thread, and see each previous mask.
    #[test]
    fn reserved_signals_can_be_blocked() {
        const RESERVED: u64 = 1 << 33;
        let original = change_signal_mask(libc::SIG_BLOCK, RESERVED);
        assert_eq!(change_signal_mask(libc::SIG_UNBLOCK, RESERVED), original | RESERVED);
        assert_eq!(change_signal_mask(libc::SIG_SETMASK, original), original & !RESERVED);
    }

    /// Goal: the action of a reserved signal can be read, set and reset. Method: let this process
    /// ignore signal 34 and reset it, and compare with what the kernel says elsewhere.
    #[test]
    fn reserved_signals_can_be_ignored_and_reset() {
        let _guard = tests_of_actions();
        let is_ignored = || {
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let line = status.lines().find_map(|line| line.strip_prefix("SigIgn:")).unwrap();
            u64::from_str_radix(line.trim(), 16).unwrap() & 1 << 33 != 0
        };
        set_signal_action(34, &IGNORING_ACTION);
        assert_eq!(signal_action(34), IGNORING_ACTION);
        assert!(is_ignored());
        set_signal_action(34, &DEFAULT_ACTION);
        assert_eq!(signal_action(34), DEFAULT_ACTION);
        assert!(!is_ignored());
    }

    /// Goal: blocked signals can be read with number, reason and sender, also if they are ignored.
    /// Method: block two that no other test uses, ignore one, and send both to this thread.
    #[test]
    fn blocked_signals_can_be_read() {
        let _guard = tests_of_actions();
        let mask = 1_u64 << (40 - 1) | 1 << (41 - 1);
        let original = change_signal_mask(libc::SIG_BLOCK, mask);
        set_signal_action(41, &IGNORING_ACTION);
        let descriptor = signal_descriptor(mask).unwrap();
        let mut record = [0; size_of::<libc::signalfd_siginfo>()];
        assert_eq!(read(descriptor.number(), &mut record), Ok(ReadOutcome::WouldBlock));
        for signal in [40, 41] {
            // SAFETY: the call takes only integers.
            assert_eq!(unsafe { libc::raise(signal) }, 0);
            let length = record.len() as u64;
            assert_eq!(read(descriptor.number(), &mut record), Ok(ReadOutcome::Data(length)));
            let field =
                |start: usize| i32::from_ne_bytes(record[start..start + 4].try_into().unwrap());
            let own = std::process::id().cast_signed();
            assert_eq!((field(0), field(8), field(12)), (signal, libc::SI_TKILL, own));
        }
        set_signal_action(41, &DEFAULT_ACTION);
        change_signal_mask(libc::SIG_SETMASK, original);
    }

    /// Goal: the C library reads a converted mask as intended. Method: ask it about each signal
    /// that no C library reserves.
    #[test]
    fn signal_sets_have_the_bits_of_the_mask() {
        let mask = 1 << (libc::SIGHUP - 1) | 1 << (libc::SIGTERM - 1) | 1 << (64 - 1);
        let set = signal_set(mask);
        for signal in (1..=64).filter(|signal| !(32..=34).contains(signal)) {
            // SAFETY: the set is valid, and the signal exists.
            let is_member = unsafe { libc::sigismember(&raw const set, signal) } == 1;
            assert_eq!(is_member, mask & 1 << (signal - 1) != 0, "signal {signal}");
        }
    }
}
