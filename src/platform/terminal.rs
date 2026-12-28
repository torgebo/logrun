//! Pseudo-terminals for the command, and what makes them look like the user's terminal (R2).

use super::descriptors::{Descriptor, ReadOutcome, read, unread_size, write};
use super::fault::Call;
use super::{SystemError, call, system};
use crate::limits;
use std::os::fd::RawFd;

/// Whether a descriptor belongs to a terminal.
#[must_use]
pub fn is_terminal(descriptor: RawFd) -> bool {
    assert!(descriptor >= 0);
    // SAFETY: the call takes only an integer.
    let result = unsafe { libc::isatty(descriptor) };
    assert!(matches!(result, 0 | 1));
    result == 1
}

/// Settings of a terminal, such as echo and line editing.
#[derive(Clone, Copy)]
pub struct Modes(libc::termios);

impl PartialEq for Modes {
    fn eq(&self, other: &Self) -> bool {
        let (own, other) = (&self.0, &other.0);
        assert_eq!(own.c_cc.len(), other.c_cc.len());
        assert!(!own.c_cc.is_empty());
        let own_flags = [own.c_iflag, own.c_oflag, own.c_cflag, own.c_lflag];
        let other_flags = [other.c_iflag, other.c_oflag, other.c_cflag, other.c_lflag];
        own_flags == other_flags && own.c_cc == other.c_cc
    }
}

impl Modes {
    /// # Errors
    ///
    /// Fails if the descriptor is no terminal or the terminal is gone.
    pub fn of(descriptor: RawFd) -> Result<Self, SystemError> {
        assert!(descriptor >= 0);
        // SAFETY: a structure of integers may be all zeros.
        let mut modes: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: the structure is writable.
        let result = call(Call::Control, || unsafe {
            libc::tcgetattr(descriptor, &raw mut modes) as isize
        })?;
        assert_eq!(result, 0);
        Ok(Self(modes))
    }

    /// # Errors
    ///
    /// Fails if the descriptor is no terminal or the terminal is gone.
    pub fn apply(&self, descriptor: RawFd) -> Result<(), SystemError> {
        assert!(descriptor >= 0);
        // SAFETY: the structure is valid for reading.
        let result = call(Call::Control, || unsafe {
            libc::tcsetattr(descriptor, libc::TCSANOW, &raw const self.0) as isize
        })?;
        assert_eq!(result, 0);
        Ok(())
    }

    /// Whether the terminal changes output, for example by adding a carriage return to each line.
    #[must_use]
    pub fn processes_output(&self) -> bool {
        self.0.c_oflag & libc::OPOST != 0
    }

    #[must_use]
    pub fn with_output_processing(mut self, enabled: bool) -> Self {
        let before = self.0.c_oflag;
        if enabled {
            self.0.c_oflag |= libc::OPOST;
        } else {
            self.0.c_oflag &= !libc::OPOST;
        }
        assert_eq!(self.processes_output(), enabled);
        assert_eq!(self.0.c_oflag & !libc::OPOST, before & !libc::OPOST, "nothing else changes");
        self
    }

    /// Whether a program has turned off line editing and echo to read single keys.
    #[must_use]
    pub fn delivers_single_keys(&self) -> bool {
        self.0.c_lflag & (libc::ICANON | libc::ECHO) == 0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowSize {
    pub rows: u16,
    pub columns: u16,
    width_pixels: u16,
    height_pixels: u16,
}

impl WindowSize {
    #[must_use]
    pub const fn new(rows: u16, columns: u16) -> Self {
        assert!(rows > 0);
        assert!(columns > 0);
        Self { rows, columns, width_pixels: 0, height_pixels: 0 }
    }

    /// # Errors
    ///
    /// Fails if the descriptor is no terminal or the terminal is gone.
    pub fn of(descriptor: RawFd) -> Result<Self, SystemError> {
        assert!(descriptor >= 0);
        let mut size = libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: the request writes to the given structure.
        let result = call(Call::Control, || unsafe {
            libc::ioctl(descriptor, libc::TIOCGWINSZ, &raw mut size) as isize
        })?;
        assert_eq!(result, 0);
        Ok(Self {
            rows: size.ws_row,
            columns: size.ws_col,
            width_pixels: size.ws_xpixel,
            height_pixels: size.ws_ypixel,
        })
    }

    /// # Errors
    ///
    /// Fails if the descriptor is no terminal or the terminal is gone.
    pub fn apply(&self, descriptor: RawFd) -> Result<(), SystemError> {
        assert!(descriptor >= 0);
        let size = libc::winsize {
            ws_row: self.rows,
            ws_col: self.columns,
            ws_xpixel: self.width_pixels,
            ws_ypixel: self.height_pixels,
        };
        // SAFETY: the request reads from the given structure.
        let result = call(Call::Control, || unsafe {
            libc::ioctl(descriptor, libc::TIOCSWINSZ, &raw const size) as isize
        })?;
        assert_eq!(result, 0);
        Ok(())
    }
}

/// A terminal without a screen: what programs write to `device` can be read from `controller`.
pub struct PseudoTerminal {
    pub controller: Descriptor,
    pub device: Descriptor,
}

impl PseudoTerminal {
    /// # Errors
    ///
    /// Fails if the system has no free pseudo-terminal or descriptor.
    pub fn create() -> Result<Self, SystemError> {
        let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
        // SAFETY: the calls take only integers.
        let controller = Descriptor::from_result(call(Call::Terminal, || unsafe {
            libc::posix_openpt(flags) as isize
        })?);
        // SAFETY: as above.
        call(Call::Control, || unsafe { libc::grantpt(controller.number()) as isize })?;
        // SAFETY: as above.
        call(Call::Control, || unsafe { libc::unlockpt(controller.number()) as isize })?;
        let mut name = [0; 128];
        let name = system::pseudo_terminal_name(controller.number(), &mut name)?;
        // SAFETY: the name ends with a zero.
        let device = Descriptor::from_result(call(Call::Terminal, || unsafe {
            libc::open(name.as_ptr(), flags) as isize
        })?);
        assert!(is_terminal(device.number()));
        assert!(controller.number() != device.number());
        Ok(Self { controller, device })
    }
}

/// The terminal that the user controls the tool from, if there is one.
pub struct ControllingTerminal(Option<Descriptor>);

impl ControllingTerminal {
    #[must_use]
    pub fn open() -> Self {
        let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
        // SAFETY: the path is a constant that ends with a zero.
        let opened =
            call(Call::Terminal, || unsafe { libc::open(c"/dev/tty".as_ptr(), flags) as isize });
        let terminal = opened.ok().map(Descriptor::from_result);
        if let Some(terminal) = &terminal {
            assert!(terminal.number() > libc::STDERR_FILENO);
            assert!(is_terminal(terminal.number()));
        }
        Self(terminal)
    }

    /// The group of programs that receives keys and signals from the terminal. The system reports 0
    /// for a group that the tool cannot see, because it runs in a container of its own.
    fn foreground_group(&self) -> Option<i32> {
        let terminal = self.0.as_ref()?;
        assert!(terminal.number() > libc::STDERR_FILENO);
        // SAFETY: the call takes only an integer.
        let group = unsafe { libc::tcgetpgrp(terminal.number()) };
        assert!(group >= -1);
        (group >= 0).then_some(group)
    }

    /// Whether the tool may use the terminal. Without job control, everybody may.
    #[must_use]
    pub fn is_in_foreground(&self) -> bool {
        // SAFETY: the call has no requirements.
        let own = unsafe { libc::getpgrp() };
        assert!(own >= 0);
        self.0.is_none() || self.foreground_group() == Some(own)
    }

    /// Repeats the news of a changed window size, because the first signal from the kernel may
    /// have arrived before the command's own terminal had the new size.
    pub fn announce_size(&self) {
        let Some(group) = self.foreground_group().filter(|group| *group > 0) else {
            return;
        };
        assert!(group != 1, "this value would stand for all processes");
        // SAFETY: the call takes only integers. A group that has just ended is no problem.
        let result = unsafe { libc::kill(-group, libc::SIGWINCH) };
        if result != 0 {
            assert!(SystemError::last().code() != libc::EINVAL, "the signal exists");
        }
    }
}

/// Links one output stream of the command, which is a terminal of its own, to the real terminal.
pub struct TerminalLink {
    controller: RawFd,
    real: RawFd,
    /// Second way to the real terminal, so that reading keys cannot block. `None` if the system
    /// does not allow it, and then no keys are passed on.
    keyboard: Option<Descriptor>,
    /// Whether the user's terminal processed output when the tool started.
    real_processes_output: bool,
    seen: Modes,
    size: WindowSize,
    /// Keys that the program has not accepted yet.
    keys: [u8; limits::KEYS_SIZE_BYTES_MAX as usize],
    keys_length: usize,
}

impl TerminalLink {
    /// What is always true between two calls.
    fn check(&self) {
        assert!(self.real >= libc::STDOUT_FILENO);
        assert!(self.controller > libc::STDERR_FILENO);
        assert!(self.controller != self.real);
        assert!(self.keys_length <= self.keys.len());
        assert!(!self.seen.processes_output(), "output is processed once, at the real terminal");
        if let Some(keyboard) = &self.keyboard {
            assert!(keyboard.number() > libc::STDERR_FILENO);
            assert!(keyboard.number() != self.controller);
        }
    }

    /// Creates a terminal that looks like the real one. It must not change output, because the
    /// real terminal does that already and the record has to stay unaltered.
    ///
    /// # Errors
    ///
    /// Fails if there is no free pseudo-terminal or the real terminal is gone.
    pub fn create(real: RawFd) -> Result<(Self, PseudoTerminal), SystemError> {
        assert!(is_terminal(real));
        let modes = Modes::of(real)?;
        let size = WindowSize::of(real)?;
        let terminal = PseudoTerminal::create()?;
        let quiet = modes.with_output_processing(false);
        quiet.apply(terminal.device.number())?;
        size.apply(terminal.device.number())?;
        terminal.controller.set_nonblocking()?;
        let link = Self {
            controller: terminal.controller.number(),
            real,
            keyboard: system::reopen_terminal(real).ok(),
            real_processes_output: modes.processes_output(),
            // Read back, because the system may adjust what it was given.
            seen: Modes::of(terminal.controller.number())?,
            size,
            keys: [0; limits::KEYS_SIZE_BYTES_MAX as usize],
            keys_length: 0,
        };
        link.check();
        Ok((link, terminal))
    }

    /// Copies modes that the command has set on its terminal to the real one. `is_allowed` tells
    /// whether the tool may change the terminal. If not, the change is copied later.
    ///
    /// # Errors
    ///
    /// Fails if one of the terminals is gone.
    pub fn follow_modes(&mut self, is_allowed: impl FnOnce() -> bool) -> Result<(), SystemError> {
        self.check();
        let modes = Modes::of(self.controller)?;
        if modes == self.seen {
            return Ok(());
        }
        if !is_allowed() {
            return Ok(());
        }
        let quiet = modes.with_output_processing(false);
        if modes.processes_output() {
            // The command turned processing on, which now happens at the real terminal only.
            quiet.apply(self.controller)?;
        }
        self.apply(modes)?;
        self.seen = quiet;
        self.check();
        Ok(())
    }

    /// Applies the command's modes to the real terminal, also if they have not changed.
    ///
    /// # Errors
    ///
    /// Fails if the real terminal is gone.
    pub fn apply_modes(&self) -> Result<(), SystemError> {
        self.check();
        self.apply(self.seen)
    }

    fn apply(&self, modes: Modes) -> Result<(), SystemError> {
        assert!(self.real >= libc::STDOUT_FILENO);
        let processes_output = modes.processes_output() || self.real_processes_output;
        let modes = modes.with_output_processing(processes_output);
        assert_eq!(modes.processes_output(), processes_output);
        with_background_writes_allowed(|| modes.apply(self.real))
    }

    /// Copies the size of the real terminal. Returns whether it has changed.
    ///
    /// # Errors
    ///
    /// Fails if one of the terminals is gone.
    pub fn follow_size(&mut self) -> Result<bool, SystemError> {
        self.check();
        let size = WindowSize::of(self.real)?;
        if size == self.size {
            return Ok(false);
        }
        size.apply(self.controller)?;
        self.size = size;
        self.check();
        Ok(true)
    }

    /// Whether a program may read single keys from this terminal, as pagers do.
    #[must_use]
    pub fn wants_keys(&self) -> bool {
        self.check();
        self.keyboard.is_some() && self.seen.delivers_single_keys()
    }

    /// Whether earlier keys have to be delivered before new ones can be read.
    #[must_use]
    pub fn has_keys(&self) -> bool {
        self.check();
        self.keys_length > 0
    }

    /// The descriptor that becomes readable when the user presses a key.
    #[must_use]
    pub fn keyboard(&self) -> Option<RawFd> {
        self.check();
        self.keyboard.as_ref().map(Descriptor::number)
    }

    #[must_use]
    pub fn controller(&self) -> RawFd {
        self.check();
        self.controller
    }

    /// Whether keys that are still waiting belong to this terminal. Programs that set the modes of
    /// stderr read from there. Most that set those of stdout read from stdin, such as editors, and
    /// would lose the keys if they are busy.
    fn may_take_keys(&self, keyboard: RawFd) -> bool {
        assert!(keyboard > libc::STDERR_FILENO);
        assert!(self.keys_length == 0, "earlier keys come first");
        if self.real == libc::STDERR_FILENO {
            return true;
        }
        if unread_size(keyboard).unwrap_or(0) == 0 {
            return false;
        }
        let mut name = [0; 128];
        let name = system::pseudo_terminal_name(self.controller, &mut name);
        name.is_ok_and(system::has_reader)
    }

    /// Passes keys from the real terminal to the program. Must only be called in the foreground,
    /// because the system stops programs that read keys in the background.
    ///
    /// # Errors
    ///
    /// Fails if one of the terminals is gone.
    pub fn pass_keys(&mut self) -> Result<(), SystemError> {
        assert!(self.wants_keys());
        let Some(keyboard) = self.keyboard() else {
            return Ok(());
        };
        if !self.has_keys() {
            if !self.may_take_keys(keyboard) {
                return Ok(());
            }
            self.keys_length = match read(keyboard, &mut self.keys)? {
                ReadOutcome::Data(length) => limits::index(length),
                ReadOutcome::WouldBlock | ReadOutcome::End => 0,
            };
        }
        if !self.has_keys() {
            return Ok(());
        }
        match write(self.controller, &self.keys[..self.keys_length]) {
            Ok(written) => {
                let written = limits::index(written);
                self.keys.copy_within(written..self.keys_length, 0);
                self.keys_length -= written;
                assert!(self.keys_length < self.keys.len());
                self.check();
                Ok(())
            }
            Err(error) if error.is_would_block() => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// Changes the terminal even if the tool has just moved to the background. Otherwise the system
/// would stop the tool and the command at that moment.
fn with_background_writes_allowed<T>(action: impl FnOnce() -> T) -> T {
    // SAFETY: a set may be all zeros before it is initialized.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    let mut original = set;
    // SAFETY: both sets are valid, and the signal exists.
    let result = unsafe {
        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, libc::SIGTTOU);
        libc::pthread_sigmask(libc::SIG_BLOCK, &raw const set, &raw mut original)
    };
    assert_eq!(result, 0);
    let outcome = action();
    // SAFETY: the set was filled by the call above.
    let result = unsafe {
        libc::pthread_sigmask(libc::SIG_SETMASK, &raw const original, std::ptr::null_mut())
    };
    assert_eq!(result, 0);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: the command's terminal has the size and modes of the real one but leaves output
    /// alone. Method: link a pseudo-terminal that plays the real one and write a line.
    #[test]
    fn a_linked_terminal_looks_the_same_and_keeps_output_unaltered() {
        let real = PseudoTerminal::create().unwrap();
        WindowSize::new(33, 111).apply(real.device.number()).unwrap();
        let (_, terminal) = TerminalLink::create(real.device.number()).unwrap();
        assert_eq!(WindowSize::of(terminal.device.number()), Ok(WindowSize::new(33, 111)));
        write(terminal.device.number(), b"a\nb\tc").unwrap();
        let mut buffer = [0; 16];
        let outcome = read(terminal.controller.number(), &mut buffer);
        assert_eq!(outcome, Ok(ReadOutcome::Data(5)));
        assert_eq!(&buffer[..5], b"a\nb\tc");
    }

    /// Goal: modes follow the command, and output processing stays with the real terminal.
    /// Method: change the modes as a pager does and compare both terminals.
    #[test]
    fn modes_follow_the_command() {
        let real = PseudoTerminal::create().unwrap();
        let (mut link, terminal) = TerminalLink::create(real.device.number()).unwrap();
        assert!(!link.wants_keys());
        let mut modes = Modes::of(terminal.device.number()).unwrap();
        modes.0.c_lflag &= !(libc::ICANON | libc::ECHO);
        modes.with_output_processing(true).apply(terminal.device.number()).unwrap();
        link.follow_modes(|| false).unwrap();
        assert!(!link.wants_keys());
        link.follow_modes(|| true).unwrap();
        assert!(link.wants_keys());
        let real_modes = Modes::of(real.device.number()).unwrap();
        assert!(real_modes.delivers_single_keys());
        assert!(real_modes.processes_output());
        assert!(!Modes::of(terminal.device.number()).unwrap().processes_output());
    }

    /// Goal: size changes are passed on once. Method: change the size of the real terminal.
    #[test]
    fn size_changes_are_followed() {
        let real = PseudoTerminal::create().unwrap();
        WindowSize::new(24, 80).apply(real.device.number()).unwrap();
        let (mut link, terminal) = TerminalLink::create(real.device.number()).unwrap();
        assert_eq!(link.follow_size(), Ok(false));
        WindowSize::new(50, 132).apply(real.device.number()).unwrap();
        assert_eq!(link.follow_size(), Ok(true));
        assert_eq!(link.follow_size(), Ok(false));
        assert_eq!(WindowSize::of(terminal.device.number()), Ok(WindowSize::new(50, 132)));
    }
}
