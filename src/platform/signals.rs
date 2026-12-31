//! Receiving signals as queued events, and ending or stopping by a signal (R6).

use super::descriptors::{Descriptor, ReadOutcome, pipe, read};
use super::fault::Call;
use super::{SystemError, call, system};
use crate::limits;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, Ordering};

/// Signals that the kernel raises when a program makes a mistake. They stay blocked and are read
/// from a descriptor. If the tool makes such a mistake, the kernel then ends it at once, as without
/// a handler. If another process sends one, it waits to be read and is passed on.
const FAULTS: [i32; 7] = [
    libc::SIGILL,
    libc::SIGTRAP,
    libc::SIGABRT,
    libc::SIGBUS,
    libc::SIGFPE,
    libc::SIGSEGV,
    libc::SIGSYS,
];

/// Signals for which the C library refuses to install a handler, because it keeps them for itself.
const RESERVED: [i32; 3] = [32, 33, 34];

/// Signals that no program can receive.
const UNCATCHABLE: [i32; 2] = [libc::SIGKILL, libc::SIGSTOP];
const SIGNAL_MAX: i32 = 64;

/// What the handler writes: number, reason and sender.
const RECORD_SIZE: usize = 12;
const RECORD_FIELDS: [usize; 3] = [0, 4, 8];

/// What the kernel writes for a blocked signal, and where it puts number, reason and sender.
const BLOCKED_RECORD_SIZE: usize = size_of::<libc::signalfd_siginfo>();
const BLOCKED_RECORD_FIELDS: [usize; 3] = [0, 8, 12];

/// Writing end of the event pipe, for the handler. -1 while there is none.
static EVENTS: AtomicI32 = AtomicI32::new(-1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sender {
    /// The kernel, for example because of a key press at the terminal.
    System,
    /// The process with this ID. The number is 0 if the process is outside the container, where the
    /// tool cannot see it. The kernel has the same number, so only the reason tells them apart.
    Process(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignalEvent {
    pub number: i32,
    pub sender: Sender,
}

impl SignalEvent {
    /// Puts together what the kernel has reported about a signal.
    fn new(number: i32, reason: i32, process: i32) -> Self {
        assert!(number > 0);
        assert!(number <= SIGNAL_MAX);
        // A signal of the kernel has other contents where the number of the process would be.
        let is_system = system::is_from_kernel(reason);
        let sender = if is_system { Sender::System } else { Sender::Process(process) };
        Self { number, sender }
    }

    /// Whether the command has this signal already, or it is about the tool alone. The kernel sends
    /// signals of the terminal to all programs in the foreground, and the command need not be told
    /// what it sent itself.
    #[must_use]
    pub fn has_reached(&self, command: i32) -> bool {
        assert!(self.number > 0);
        assert!(command > 0);
        let own = std::process::id().cast_signed();
        match (self.sender, self.number) {
            (Sender::Process(process), _) if process == command => true,
            // The first comes from writing to a closed pipe, which the command notices by itself.
            // The second is the news of a window size, which the tool sends to the whole group.
            (Sender::Process(process), libc::SIGPIPE | libc::SIGWINCH) => process == own,
            (Sender::Process(_), _) => false,
            // When a window is closed, only the leader of the session is told, and the shell that
            // usually is the leader tells the others.
            (Sender::System, libc::SIGHUP) => !is_session_leader(),
            (Sender::System, libc::SIGINT | libc::SIGQUIT) => true,
            (Sender::System, libc::SIGTSTP | libc::SIGTTIN | libc::SIGTTOU) => true,
            // The first is about the tool's own child.
            (Sender::System, libc::SIGCHLD | libc::SIGCONT | libc::SIGWINCH) => true,
            // For example a timer that was set before the tool was started.
            (Sender::System, _) => false,
        }
    }

    /// Whether the signal reports a mistake of the tool itself.
    #[must_use]
    pub fn is_own_fault(&self) -> bool {
        assert!(self.number > 0);
        let own = std::process::id().cast_signed();
        assert!(own > 0);
        let is_own = [Sender::System, Sender::Process(own)].contains(&self.sender);
        FAULTS.contains(&self.number) && is_own
    }
}

/// Reads number, reason and sender from the places where they are in a record.
fn event_in(record: &[u8], fields: [usize; 3]) -> SignalEvent {
    assert!(record.len() >= RECORD_SIZE);
    assert!(fields.is_sorted());
    let [number, reason, process] = fields.map(|start| {
        let bytes = [record[start], record[start + 1], record[start + 2], record[start + 3]];
        i32::from_ne_bytes(bytes)
    });
    SignalEvent::new(number, reason, process)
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

/// Every signal that a program can receive belongs to one of two groups. Most are handled: the
/// handler writes them into a pipe. The others stay blocked and are read from a descriptor. These
/// are the faults, and signals that were ignored when the tool started: their action must stay as
/// it is for the command, which may expect them nevertheless.
pub struct Signals {
    reader: Descriptor,
    /// Kept open for the handler.
    _writer: Descriptor,
    /// Signals that were blocked when the tool started. Bit `n - 1` stands for signal `n`.
    original_mask: u64,
    /// Signals that were ignored when the tool started. All others had their default action,
    /// because a program starts without handlers.
    ignored: u64,
    /// Delivers the signals that stay blocked.
    blocked_reader: Descriptor,
    blocked: u64,
}

impl Signals {
    /// Starts receiving signals. The end of the command would go unnoticed without SIGCHLD, so that
    /// is handled even if it was ignored.
    ///
    /// # Errors
    ///
    /// Fails if there are no free descriptors. Nothing has changed then.
    pub fn install() -> Result<Self, SystemError> {
        assert_eq!(EVENTS.load(Ordering::SeqCst), -1, "signals are installed once");
        let (reader, writer) = pipe()?;
        reader.set_nonblocking()?;
        writer.set_nonblocking()?;
        let ignored = ignored_signals();
        let blocked = (ignored | mask_of(&FAULTS)) & !mask_of(&[libc::SIGCHLD]);
        let blocked_reader = system::signal_descriptor(blocked)?;
        EVENTS.store(writer.number(), Ordering::SeqCst);
        // Read before the first handler is installed, because musl then unblocks 33 and 34.
        let original_mask = system::change_signal_mask(libc::SIG_BLOCK, 0);
        handle_signal(libc::SIGCHLD);
        let mut handled = mask_of(&[libc::SIGCHLD]);
        for signal in catchable().filter(|signal| blocked & mask_of(&[*signal]) == 0) {
            handle_signal(signal);
            handled |= mask_of(&[signal]);
        }
        assert_eq!(handled & blocked, 0, "no signal is in both groups");
        assert_eq!(handled | blocked, !mask_of(&UNCATCHABLE), "every signal is in one group");
        // A handled signal that is blocked here would never be passed on. The command still starts
        // with the original mask and finds the signal blocked.
        system::change_signal_mask(libc::SIG_SETMASK, blocked);
        Ok(Self { reader, _writer: writer, original_mask, ignored, blocked_reader, blocked })
    }

    /// Blocks the signals that are read once more. When it starts a program, the C library unblocks
    /// those that it keeps for itself, and they would be lost if they are ignored.
    pub fn repeat_mask(&self) {
        let previous = system::change_signal_mask(libc::SIG_SETMASK, self.blocked);
        assert_eq!(previous & !self.blocked, 0, "no other signal was blocked");
        assert_eq!((previous ^ self.blocked) & !mask_of(&RESERVED), 0);
    }

    /// The descriptors that become readable when a signal arrives.
    #[must_use]
    pub fn numbers(&self) -> [RawFd; 2] {
        assert!(self.reader.number() > 2);
        assert!(EVENTS.load(Ordering::Relaxed) >= 0);
        [self.reader.number(), self.blocked_reader.number()]
    }

    /// The signals that were blocked when the tool started, for starting the command.
    #[must_use]
    pub fn original_mask(&self) -> libc::sigset_t {
        assert!(self.reader.number() > 2);
        assert!(EVENTS.load(Ordering::Relaxed) >= 0);
        system::signal_set(self.original_mask)
    }

    /// Whether a signal was ignored when the tool started.
    #[must_use]
    pub fn was_ignored(&self, signal: i32) -> bool {
        assert!(signal != libc::SIGKILL, "nobody can ignore this signal");
        assert!(signal != libc::SIGSTOP, "nobody can ignore this signal");
        self.ignored & mask_of(&[signal]) != 0
    }

    /// The next signal, if there is one.
    ///
    /// # Errors
    ///
    /// Fails if a descriptor cannot be read.
    pub fn next(&self) -> Result<Option<SignalEvent>, SystemError> {
        const { assert!(RECORD_SIZE as u64 <= system::PIPE_WRITE_SIZE_BYTES_ATOMIC) };
        let mut record = [0_u8; RECORD_SIZE];
        if is_filled(self.reader.number(), &mut record)? {
            return Ok(Some(event_in(&record, RECORD_FIELDS)));
        }
        let mut record = [0_u8; BLOCKED_RECORD_SIZE];
        if is_filled(self.blocked_reader.number(), &mut record)? {
            let event = event_in(&record, BLOCKED_RECORD_FIELDS);
            assert!(self.blocked & mask_of(&[event.number]) != 0, "only these are read");
            return Ok(Some(event));
        }
        Ok(None)
    }

    /// Puts everything back as it was when the tool started, before another program replaces it.
    pub fn restore(self) {
        assert_eq!(EVENTS.load(Ordering::SeqCst), self._writer.number());
        for signal in catchable() {
            let was_ignored = self.was_ignored(signal);
            let action =
                if was_ignored { &system::IGNORING_ACTION } else { &system::DEFAULT_ACTION };
            system::set_signal_action(signal, action);
        }
        system::change_signal_mask(libc::SIG_SETMASK, self.original_mask);
        let previous = EVENTS.swap(-1, Ordering::SeqCst);
        assert_eq!(previous, self._writer.number());
        assert_eq!(ignored_signals(), self.ignored);
    }
}

/// Reads one record, if there is one.
fn is_filled(descriptor: RawFd, record: &mut [u8]) -> Result<bool, SystemError> {
    let length = match read(descriptor, record)? {
        ReadOutcome::Data(length) => length,
        ReadOutcome::WouldBlock => return Ok(false),
        ReadOutcome::End => 0,
    };
    assert_eq!(length, limits::size(record.len()), "records are read whole");
    Ok(true)
}

/// All signals that a program can receive.
fn catchable() -> impl Iterator<Item = i32> {
    assert!(UNCATCHABLE.contains(&libc::SIGKILL));
    assert!(UNCATCHABLE.contains(&libc::SIGSTOP));
    (1..=SIGNAL_MAX).filter(|signal| !UNCATCHABLE.contains(signal))
}

/// The mask of the signals that are ignored at the moment.
fn ignored_signals() -> u64 {
    let is_ignored = |signal: &i32| system::signal_action(*signal)[0] == system::IGNORING_ACTION[0];
    let ignored = catchable().filter(is_ignored).fold(0, |mask, signal| mask | mask_of(&[signal]));
    assert_eq!(ignored & mask_of(&UNCATCHABLE), 0);
    assert!(ignored.count_ones() < SIGNAL_MAX.unsigned_abs());
    ignored
}

impl Drop for Signals {
    fn drop(&mut self) {
        assert!(self._writer.number() > 2);
        // The handler must not use the pipe after it has been closed.
        EVENTS.store(-1, Ordering::SeqCst);
        assert!(self.reader.number() >= 0);
    }
}

fn queueing_action() -> libc::sigaction {
    // SAFETY: zeros stand for the default action with an empty mask and no flags.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) = handle;
    action.sa_sigaction = handler as *const () as libc::sighandler_t;
    // Stopping and continuing of the command are reported too, because SA_NOCLDSTOP is not set.
    action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
    // If several signals wait, the kernel would start one handler inside the other, and the last
    // one would write first.
    action.sa_mask = system::signal_set(u64::MAX);
    assert_ne!(action.sa_sigaction, libc::SIG_DFL);
    assert_ne!(action.sa_sigaction, libc::SIG_IGN);
    action
}

/// Lets the handler receive a signal. The C library has to know about it: it resets such signals in
/// a new process before that becomes the command, which could lose one otherwise.
fn handle_signal(signal: i32) {
    assert!(signal != libc::SIGKILL, "nobody can receive this signal");
    assert!(signal != libc::SIGSTOP, "nobody can receive this signal");
    if RESERVED.contains(&signal) {
        // The kernel has the finished action of another signal, with the code to return from the
        // handler that depends on the kind of processor.
        system::set_signal_action(signal, &system::signal_action(libc::SIGCHLD));
        return;
    }
    let action = queueing_action();
    // SAFETY: the structure is valid, and the handler only uses functions that are allowed.
    let result = unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) };
    assert_eq!(result, 0, "the signal and its action are valid");
}

/// The mask that contains the given signals.
pub(super) fn mask_of(signals: &[i32]) -> u64 {
    assert!(!signals.is_empty());
    let mut mask = 0;
    for signal in signals {
        assert!(*signal > 0);
        assert!(*signal <= SIGNAL_MAX);
        mask |= 1_u64 << (signal - 1);
    }
    mask
}

/// Runs an action with all signals blocked. A process or thread started by it begins like that. The
/// C library still unblocks 33 and 34 in a new thread, so that has to call `block_all` itself.
pub fn with_all_blocked<T>(action: impl FnOnce() -> T) -> T {
    let original = system::change_signal_mask(libc::SIG_SETMASK, u64::MAX);
    let outcome = action();
    let replaced = system::change_signal_mask(libc::SIG_SETMASK, original);
    let example = mask_of(&[libc::SIGTERM]);
    assert_eq!(replaced & example, example, "the action has left the signals blocked");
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
    // Whoever continues the tool has not sent a message to the command, so SIGCONT gets its default
    // action too. The caller finds out whether the command still has to be continued.
    let pair = [libc::SIGCONT, signal];
    let changed = if signal == libc::SIGSTOP { &pair[..1] } else { &pair[..] };
    let previous = pair.map(system::signal_action);
    for signal in changed {
        system::set_signal_action(*signal, &system::DEFAULT_ACTION);
    }
    // They are blocked if they were ignored when the tool started.
    let mask = system::change_signal_mask(libc::SIG_UNBLOCK, mask_of(changed));
    let result = raise(signal);
    system::change_signal_mask(libc::SIG_SETMASK, mask);
    for (signal, action) in changed.iter().zip(&previous) {
        system::set_signal_action(*signal, action);
    }
    result
}

/// Keeps all signals from the calling thread, so that only the main thread receives them.
pub fn block_all() {
    system::change_signal_mask(libc::SIG_SETMASK, u64::MAX);
    let blocked = system::change_signal_mask(libc::SIG_BLOCK, 0);
    assert_eq!(blocked, !mask_of(&UNCATCHABLE));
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
        system::set_signal_action(signal, &system::DEFAULT_ACTION);
        system::change_signal_mask(libc::SIG_UNBLOCK, mask_of(&[signal]));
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
pub(super) mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Actions belong to the whole process, so tests that change them take turns.
    pub fn tests_of_actions() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Goal: signals of processes are queued with their sender, ignored ones stay ignored, and
    /// everything can be put back. Method: ignore one signal, send two to this process, and
    /// compare actions before and after. This is one test because signals belong to the process.
    #[test]
    fn signals_become_events() {
        let _guard = tests_of_actions();
        system::set_signal_action(libc::SIGUSR2, &system::IGNORING_ACTION);
        let signals = Signals::install().unwrap();
        assert!(signals.was_ignored(libc::SIGUSR2));
        assert!(!signals.was_ignored(libc::SIGUSR1));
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
        signals.restore();
        assert_eq!(system::signal_action(libc::SIGUSR1)[0], system::DEFAULT_ACTION[0]);
        assert_eq!(system::signal_action(libc::SIGUSR2)[0], system::IGNORING_ACTION[0]);
        system::set_signal_action(libc::SIGUSR2, &system::DEFAULT_ACTION);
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

    /// Goal: 008/FR-002: only the reason tells the kernel from a process. A process outside the
    /// container has the number 0, like the kernel. Method: combine reasons, senders and signals.
    #[test]
    fn unseen_processes_are_not_the_system() {
        let command = 7;
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGTSTP, libc::SIGALRM] {
            for reason in [libc::SI_USER, libc::SI_QUEUE, libc::SI_TKILL] {
                for process in [0, 8, command, std::process::id().cast_signed()] {
                    let event = SignalEvent::new(signal, reason, process);
                    assert_eq!(event.sender, Sender::Process(process), "{signal} {reason}");
                    assert_eq!(event.has_reached(command), process == command);
                }
            }
            let event = SignalEvent::new(signal, libc::SI_KERNEL, 0);
            assert_eq!(event.sender, Sender::System);
        }
        assert!(SignalEvent::new(libc::SIGINT, libc::SI_KERNEL, 0).has_reached(command));
        let own = std::process::id().cast_signed();
        for (signal, is_news) in [(libc::SIGWINCH, true), (libc::SIGPIPE, true), (40, false)] {
            let from = |process: i32| SignalEvent::new(signal, libc::SI_USER, process);
            assert_eq!(from(own).has_reached(command), is_news, "{signal}");
            assert!(!from(0).has_reached(command));
            assert!(!from(8).has_reached(command));
        }
        assert!(!SignalEvent::new(libc::SIGALRM, libc::SI_KERNEL, 0).has_reached(command));
    }
}
