//! Receiving signals as queued events, and ending or stopping by a signal (R6).

use super::descriptors::{Descriptor, ReadOutcome, pipe, read};
use super::fault::Call;
use super::{SystemError, call, system};
use crate::limits;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, Ordering};

/// Signals that reach the main loop as events. All others keep their default action.
const HANDLED: [i32; 15] = [
    libc::SIGCHLD,
    libc::SIGWINCH,
    libc::SIGPIPE,
    // Sent when a file gets larger than `ulimit -f` allows. The write fails as well.
    libc::SIGXFSZ,
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGUSR1,
    libc::SIGUSR2,
    libc::SIGALRM,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
    libc::SIGCONT,
];

const RECORD_SIZE: usize = 12;

/// Writing end of the event pipe, for the handler. -1 while there is none.
static EVENTS: AtomicI32 = AtomicI32::new(-1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sender {
    /// The kernel, for example because of a key press at the terminal.
    System,
    /// The process with this ID.
    Process(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignalEvent {
    pub number: i32,
    pub sender: Sender,
}

impl SignalEvent {
    /// Whether the command has this signal already. The kernel sends signals of the terminal to
    /// all programs in the foreground, and the command need not be told what it sent itself.
    #[must_use]
    pub fn has_reached(&self, command: i32) -> bool {
        assert!(self.number > 0);
        assert!(command > 0);
        match (self.sender, self.number) {
            (Sender::Process(process), _) => process == command,
            // When a window is closed, only the leader of the session is told, and the shell that
            // usually is the leader tells the others.
            (Sender::System, libc::SIGHUP) => !is_session_leader(),
            (Sender::System, libc::SIGINT | libc::SIGQUIT) => true,
            (Sender::System, libc::SIGTSTP | libc::SIGTTIN | libc::SIGTTOU) => true,
            // For example a timer that was set before the tool was started.
            (Sender::System, _) => false,
        }
    }
}

/// Whether the terminal or service started the tool directly, without a shell in between.
fn is_session_leader() -> bool {
    // SAFETY: neither call has a condition, and 0 stands for the calling process.
    let (process, leader) = unsafe { (libc::getpid(), libc::getsid(0)) };
    assert!(process > 0);
    assert!(leader >= 0, "a process may ask for its own session");
    process == leader
}

/// Puts signal, reason and sender into the event pipe and does nothing else.
extern "C" fn handle(
    number: libc::c_int,
    information: *mut libc::siginfo_t,
    _context: *mut libc::c_void,
) {
    // Assertions could allocate memory, which a signal handler must not do.
    let events = EVENTS.load(Ordering::Relaxed);
    if events < 0 {
        return;
    }
    if information.is_null() {
        return;
    }
    // SAFETY: the system passes a valid structure. The sender is only used if a process sent it.
    let (code, process) = unsafe { ((*information).si_code, (*information).si_pid()) };
    let mut record = [0_u8; RECORD_SIZE];
    record[0..4].copy_from_slice(&number.to_ne_bytes());
    record[4..8].copy_from_slice(&code.to_ne_bytes());
    record[8..12].copy_from_slice(&process.to_ne_bytes());
    // SAFETY: the location of the error number is valid. It is restored, because the handler can
    // interrupt code that is about to read it. Records are written whole or, if thousands are
    // waiting already, not at all.
    unsafe {
        let error_number = libc::__errno_location();
        let saved = *error_number;
        libc::write(events, record.as_ptr().cast(), RECORD_SIZE);
        *error_number = saved;
    }
}

pub struct Signals {
    reader: Descriptor,
    /// Kept open for the handler.
    _writer: Descriptor,
    original_mask: libc::sigset_t,
    original_actions: [libc::sigaction; HANDLED.len()],
}

impl Signals {
    /// Starts receiving signals. Those that were ignored when the tool started stay ignored, except
    /// for SIGCHLD, without which the end of the command would go unnoticed.
    ///
    /// # Errors
    ///
    /// Fails if there are no free descriptors.
    pub fn install() -> Result<Self, SystemError> {
        assert_eq!(EVENTS.load(Ordering::SeqCst), -1, "signals are installed once");
        let (reader, writer) = pipe()?;
        reader.set_nonblocking()?;
        writer.set_nonblocking()?;
        EVENTS.store(writer.number(), Ordering::SeqCst);
        let mut original_actions = [default_action(); HANDLED.len()];
        for (index, signal) in HANDLED.into_iter().enumerate() {
            let original = replace_action(signal, None)?;
            original_actions[index] = original;
            let is_ignored = original.sa_sigaction == libc::SIG_IGN;
            let is_wanted = !is_ignored || signal == libc::SIGCHLD;
            if is_wanted {
                replace_action(signal, Some(&queueing_action()))?;
            }
        }
        // A signal that is blocked here would never be passed on. The command still starts with
        // the original mask and finds the signal blocked.
        let original_mask = change_mask(libc::SIG_UNBLOCK, &set_of(&HANDLED));
        assert!(reader.number() != writer.number());
        assert_eq!(EVENTS.load(Ordering::SeqCst), writer.number());
        Ok(Self { reader, _writer: writer, original_mask, original_actions })
    }

    /// The descriptor that becomes readable when a signal arrives.
    #[must_use]
    pub fn number(&self) -> RawFd {
        assert!(self.reader.number() > 2);
        assert!(EVENTS.load(Ordering::Relaxed) >= 0);
        self.reader.number()
    }

    #[must_use]
    pub fn original_mask(&self) -> &libc::sigset_t {
        assert!(self.reader.number() > 2);
        assert!(EVENTS.load(Ordering::Relaxed) >= 0);
        &self.original_mask
    }

    /// The next signal, if there is one.
    ///
    /// # Errors
    ///
    /// Fails if the event pipe cannot be read.
    pub fn next(&self) -> Result<Option<SignalEvent>, SystemError> {
        let mut record = [0_u8; RECORD_SIZE];
        let length = match read(self.reader.number(), &mut record)? {
            ReadOutcome::Data(length) => length,
            ReadOutcome::WouldBlock => return Ok(None),
            ReadOutcome::End => 0,
        };
        assert_eq!(length, limits::size(RECORD_SIZE), "records are read whole");
        assert!(length <= system::PIPE_WRITE_SIZE_BYTES_ATOMIC, "records are written whole");
        let field = |start: usize| {
            let bytes = [record[start], record[start + 1], record[start + 2], record[start + 3]];
            i32::from_ne_bytes(bytes)
        };
        let is_system = system::is_from_kernel(field(4)) || field(8) == 0;
        let sender = if is_system { Sender::System } else { Sender::Process(field(8)) };
        assert!(HANDLED.contains(&field(0)));
        Ok(Some(SignalEvent { number: field(0), sender }))
    }

    /// Puts everything back as it was when the tool started, before another program replaces it.
    ///
    /// # Errors
    ///
    /// Fails if the system refuses an action, which is a fault of the tool.
    pub fn restore(self) -> Result<(), SystemError> {
        assert_eq!(EVENTS.load(Ordering::SeqCst), self._writer.number());
        for (index, signal) in HANDLED.into_iter().enumerate() {
            replace_action(signal, Some(&self.original_actions[index]))?;
        }
        change_mask(libc::SIG_SETMASK, &self.original_mask);
        let previous = EVENTS.swap(-1, Ordering::SeqCst);
        assert_eq!(previous, self._writer.number());
        assert_eq!(self.original_actions.len(), HANDLED.len());
        Ok(())
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        assert!(self._writer.number() > 2);
        // The handler must not use the pipe after it has been closed.
        EVENTS.store(-1, Ordering::SeqCst);
        assert!(self.reader.number() >= 0);
    }
}

fn default_action() -> libc::sigaction {
    // SAFETY: zeros stand for the default action with an empty mask and no flags.
    let action: libc::sigaction = unsafe { std::mem::zeroed() };
    assert_eq!(action.sa_sigaction, libc::SIG_DFL);
    assert_eq!(action.sa_flags, 0);
    action
}

fn queueing_action() -> libc::sigaction {
    let mut action = default_action();
    let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) = handle;
    action.sa_sigaction = handler as *const () as libc::sighandler_t;
    // Stopping and continuing of the command are reported too, because SA_NOCLDSTOP is not set.
    action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
    assert_ne!(action.sa_sigaction, libc::SIG_DFL);
    assert_ne!(action.sa_sigaction, libc::SIG_IGN);
    action
}

/// Sets the action of a signal, or only asks for it. Returns the previous one.
fn replace_action(
    signal: i32,
    action: Option<&libc::sigaction>,
) -> Result<libc::sigaction, SystemError> {
    assert!(signal > 0);
    assert!(signal != libc::SIGKILL, "nobody can change what this signal does");
    assert!(signal != libc::SIGSTOP, "nobody can change what this signal does");
    let mut previous = default_action();
    let action = action.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: both structures are valid, and the handler only uses functions that are allowed.
    let result = call(Call::Control, || unsafe {
        libc::sigaction(signal, action, &raw mut previous) as isize
    })?;
    assert_eq!(result, 0);
    Ok(previous)
}

fn set_of(signals: &[i32]) -> libc::sigset_t {
    assert!(!signals.is_empty());
    // SAFETY: a set may be all zeros before it is initialized.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: the set is writable, and all signals are valid.
    unsafe {
        libc::sigemptyset(&raw mut set);
        for signal in signals {
            let result = libc::sigaddset(&raw mut set, *signal);
            assert_eq!(result, 0, "the signal exists");
        }
    }
    set
}

fn change_mask(operation: libc::c_int, set: &libc::sigset_t) -> libc::sigset_t {
    let operations = [libc::SIG_SETMASK, libc::SIG_BLOCK, libc::SIG_UNBLOCK];
    assert!(operations.contains(&operation));
    // SAFETY: a set may be all zeros before it is initialized.
    let mut previous: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: both sets are valid.
    let result = unsafe { libc::pthread_sigmask(operation, set, &raw mut previous) };
    assert_eq!(result, 0, "the operation and the sets are valid");
    previous
}

/// Runs an action with all signals blocked. A thread started by it never receives a signal.
pub fn with_all_blocked<T>(action: impl FnOnce() -> T) -> T {
    // SAFETY: a set may be all zeros before it is initialized.
    let mut all: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: the set is writable.
    let result = unsafe { libc::sigfillset(&raw mut all) };
    assert_eq!(result, 0);
    let original = change_mask(libc::SIG_SETMASK, &all);
    let outcome = action();
    let replaced = change_mask(libc::SIG_SETMASK, &original);
    // SAFETY: the set was filled by the call above, and the signal exists.
    let was_blocked = unsafe { libc::sigismember(&raw const replaced, libc::SIGTERM) };
    assert_eq!(was_blocked, 1, "the action has left the signals blocked");
    outcome
}

/// Stops the tool as a signal stopped the command. Returns when the tool is continued.
///
/// # Errors
///
/// Fails if the system refuses the action, which is a fault of the tool.
pub fn stop_by(signal: i32) -> Result<(), SystemError> {
    let stops = [libc::SIGSTOP, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU];
    assert!(stops.contains(&signal), "the signal stops programs");
    if signal == libc::SIGSTOP {
        return raise(signal);
    }
    let previous = replace_action(signal, Some(&default_action()))?;
    raise(signal)?;
    let replaced = replace_action(signal, Some(&previous))?;
    assert_eq!(replaced.sa_sigaction, libc::SIG_DFL);
    Ok(())
}

/// Ends the tool as a signal ended the command, without leaving a crash dump (FR-004). Returns
/// only if the system protects this process from the signal, as it does for the first process of a
/// container.
pub fn end_by(signal: i32) {
    assert!(signal <= 64);
    assert!(signal > 0);
    if system::disable_crash_dump().is_err() {
        // A crash dump that was not asked for is better than hiding how the command ended.
    }
    if signal != libc::SIGKILL {
        // An error means that the signal cannot be received, and the caller deals with that.
        let _ = replace_action(signal, Some(&default_action()));
        change_mask(libc::SIG_UNBLOCK, &set_of(&[signal]));
    }
    let _ = raise(signal);
}

fn raise(signal: i32) -> Result<(), SystemError> {
    assert!(signal > 0);
    assert!(signal <= 64);
    // SAFETY: the call takes only an integer.
    let result = call(Call::Control, || unsafe { libc::raise(signal) as isize })?;
    assert_eq!(result, 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: signals of processes are queued with their sender, ignored ones stay ignored, and
    /// everything can be put back. Method: ignore one signal, send two to this process, and
    /// compare actions before and after. This is one test because signals belong to the process.
    #[test]
    fn signals_become_events() {
        let mut ignore = default_action();
        ignore.sa_sigaction = libc::SIG_IGN;
        let original = replace_action(libc::SIGUSR2, Some(&ignore)).unwrap();
        let signals = Signals::install().unwrap();
        // SAFETY: the calls take only integers.
        unsafe {
            libc::kill(libc::getpid(), libc::SIGUSR2);
            libc::kill(libc::getpid(), libc::SIGUSR1);
        }
        let mut event = None;
        for _ in 0..1000 {
            event = signals.next().unwrap();
            if event.is_some_and(|event| event.number == libc::SIGUSR1) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let own = std::process::id().cast_signed();
        let expected = SignalEvent { number: libc::SIGUSR1, sender: Sender::Process(own) };
        assert_eq!(event, Some(expected));
        assert!(expected.has_reached(own));
        assert!(!expected.has_reached(own + 1));
        signals.restore().unwrap();
        let after = replace_action(libc::SIGUSR1, None).unwrap();
        assert_eq!(after.sa_sigaction, libc::SIG_DFL);
        let ignored = replace_action(libc::SIGUSR2, Some(&original)).unwrap();
        assert_eq!(ignored.sa_sigaction, libc::SIG_IGN);
    }

    /// Goal: signals from the terminal are not passed on a second time. Method: ask about events
    /// from the kernel and from another process.
    #[test]
    fn signals_from_the_terminal_have_reached_the_command() {
        let from_terminal = SignalEvent { number: libc::SIGINT, sender: Sender::System };
        assert!(from_terminal.has_reached(7));
        let from_timer = SignalEvent { number: libc::SIGALRM, sender: Sender::System };
        assert!(!from_timer.has_reached(7));
        let from_process = SignalEvent { number: libc::SIGINT, sender: Sender::Process(8) };
        assert!(!from_process.has_reached(7));
    }
}
