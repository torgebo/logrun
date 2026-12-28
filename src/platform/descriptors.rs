//! Pipes, and reads and writes that never block the main loop.

use super::fault::Call;
use super::wait::{Interest, readiness_within};
use super::{SystemError, call, system};
use crate::limits;
use std::os::fd::RawFd;
use std::time::Duration;

/// An open descriptor that belongs to the tool and is closed when dropped.
#[derive(Debug)]
pub struct Descriptor {
    number: RawFd,
}

impl Descriptor {
    pub(super) fn new(number: RawFd) -> Self {
        assert!(number >= 0, "the descriptor is open");
        Self { number }
    }

    /// Takes ownership of the result of a system call that opened a descriptor.
    pub(super) fn from_result(result: u64) -> Self {
        assert!(result <= i32::MAX as u64);
        let number = RawFd::try_from(result);
        assert!(number.is_ok(), "descriptors are small numbers");
        Self::new(number.unwrap_or(-1))
    }

    #[must_use]
    pub fn number(&self) -> RawFd {
        assert!(self.number >= 0);
        self.number
    }

    /// Makes reads and writes return at once. Only for descriptors that no other program shares.
    ///
    /// # Errors
    ///
    /// Fails if the system refuses it.
    pub fn set_nonblocking(&self) -> Result<(), SystemError> {
        assert!(self.number > libc::STDERR_FILENO, "other programs share the standard streams");
        // SAFETY: this command of `fcntl` takes no pointer.
        let flags =
            call(Call::Control, || unsafe { libc::fcntl(self.number, libc::F_GETFL) as isize })?;
        let flags = libc::c_int::try_from(flags).unwrap_or(0) | libc::O_NONBLOCK;
        // SAFETY: this command of `fcntl` takes an integer.
        let result = call(Call::Control, || unsafe {
            libc::fcntl(self.number, libc::F_SETFL, flags) as isize
        })?;
        assert_eq!(result, 0);
        Ok(())
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        assert!(self.number >= 0);
        // SAFETY: the descriptor is open and has no other owner.
        let result = unsafe { libc::close(self.number) };
        // The descriptor is closed even if an error is reported, so there is no second try. Only
        // a descriptor that was not open is a fault of the tool.
        if result == -1 {
            assert!(SystemError::last().code() != libc::EBADF, "descriptors are closed once");
        }
    }
}

/// Creates a pipe that programs started by the tool do not inherit.
///
/// # Errors
///
/// Fails if the system has no free descriptors or memory.
pub fn pipe() -> Result<(Descriptor, Descriptor), SystemError> {
    let (reader, writer) = system::pipe()?;
    assert!(reader.number() > libc::STDERR_FILENO, "standard streams are never used otherwise");
    assert!(writer.number() > libc::STDERR_FILENO, "standard streams are never used otherwise");
    assert!(reader.number() != writer.number());
    Ok((reader, writer))
}

/// Opens `/dev/null` in place of standard streams that were closed when the tool started, so that
/// no file of the tool can take their place. Programs do not inherit the replacement.
///
/// # Errors
///
/// Fails if there is no `/dev/null` to open.
pub fn reserve_standard() -> Result<[bool; 3], SystemError> {
    let mut was_closed = [false; 3];
    for number in 0..3 {
        // SAFETY: this command of `fcntl` takes no pointer.
        let flags = unsafe { libc::fcntl(number, libc::F_GETFD) };
        if flags != -1 {
            continue;
        }
        assert_eq!(SystemError::last().code(), libc::EBADF);
        // SAFETY: the path is a constant that ends with a zero.
        let opened = call(Call::Open, || unsafe {
            libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) as isize
        })?;
        assert_eq!(opened, u64::from(number.unsigned_abs()), "the lowest free number is used");
        was_closed[limits::index(opened)] = true;
    }
    Ok(was_closed)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadOutcome {
    Data(u64),
    End,
    WouldBlock,
}

/// Reads once from a descriptor that does not block.
///
/// # Errors
///
/// Fails if the system reports anything but data, the end or "nothing yet".
pub fn read(descriptor: RawFd, buffer: &mut [u8]) -> Result<ReadOutcome, SystemError> {
    assert!(descriptor >= 0);
    assert!(!buffer.is_empty(), "an empty read looks like the end");
    // SAFETY: the pointer and length describe the buffer, which is writable.
    let result = call(Call::Read, || unsafe {
        libc::read(descriptor, buffer.as_mut_ptr().cast(), buffer.len())
    });
    match result {
        Ok(0) => Ok(ReadOutcome::End),
        Ok(length) => {
            assert!(length > 0);
            assert!(length <= limits::size(buffer.len()));
            Ok(ReadOutcome::Data(length))
        }
        Err(error) if error.is_would_block() => Ok(ReadOutcome::WouldBlock),
        // The programs at the other end of a pseudo-terminal have closed it.
        Err(error) if error.code() == libc::EIO => Ok(ReadOutcome::End),
        Err(error) => Err(error),
    }
}

/// Writes once. It may write less than asked for.
///
/// # Errors
///
/// Fails with the error of the system, including "would block".
pub fn write(descriptor: RawFd, bytes: &[u8]) -> Result<u64, SystemError> {
    assert!(descriptor >= 0);
    assert!(!bytes.is_empty());
    // SAFETY: the pointer and length describe the bytes, which are readable.
    let written = call(Call::Write, || unsafe {
        libc::write(descriptor, bytes.as_ptr().cast(), bytes.len())
    })?;
    assert!(written <= limits::size(bytes.len()));
    Ok(written)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteOutcome {
    Written(u64),
    WouldBlock,
    /// Nobody will ever read what is written here.
    ReaderGone,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SinkKind {
    /// Holds the size of the pipe in bytes.
    Pipe(u64),
    Socket,
    Terminal,
    /// Files and devices, which do not make a writer wait for a reader.
    Other,
}

/// Where the output of the tool goes: one of its own standard streams.
#[derive(Debug)]
pub struct Sink {
    number: RawFd,
    kind: SinkKind,
    /// Second way to the same terminal that can be written to without blocking.
    reopened: Option<Descriptor>,
}

impl Sink {
    #[must_use]
    pub fn new(number: RawFd) -> Self {
        assert!(number >= libc::STDOUT_FILENO);
        assert!(number <= libc::STDERR_FILENO);
        // SAFETY: a structure of integers may be all zeros.
        let mut status: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: the structure is writable.
        let result =
            call(Call::Control, || unsafe { libc::fstat(number, &raw mut status) as isize });
        let kind = match (result, status.st_mode & libc::S_IFMT) {
            (Ok(_), libc::S_IFIFO) => SinkKind::Pipe(system::pipe_capacity(number)),
            (Ok(_), libc::S_IFSOCK) => SinkKind::Socket,
            (Ok(_), libc::S_IFCHR) if super::terminal::is_terminal(number) => SinkKind::Terminal,
            _ => SinkKind::Other,
        };
        let reopened = match kind {
            SinkKind::Terminal => system::reopen_terminal(number).ok(),
            _ => None,
        };
        Self { number, kind, reopened }
    }

    /// The descriptor to wait for.
    #[must_use]
    pub fn number(&self) -> RawFd {
        if self.reopened.is_some() {
            assert_eq!(self.kind, SinkKind::Terminal, "only terminals can be opened again");
        }
        assert!(self.number > libc::STDIN_FILENO);
        self.reopened.as_ref().map_or(self.number, Descriptor::number)
    }

    /// Writes as much as is certain not to block.
    ///
    /// # Errors
    ///
    /// Fails if the output cannot be written at all, for example because the disk is full.
    pub fn write(&self, bytes: &[u8]) -> Result<WriteOutcome, SystemError> {
        assert!(!bytes.is_empty());
        let allowed = self.length_without_blocking(limits::size(bytes.len()));
        if allowed == 0 {
            return Ok(WriteOutcome::WouldBlock);
        }
        let bytes = &bytes[..limits::index(allowed)];
        let result = match self.kind {
            SinkKind::Socket => send(self.number, bytes),
            _ => write(self.number(), bytes),
        };
        match result {
            Ok(written) => {
                assert!(written <= allowed);
                Ok(WriteOutcome::Written(written))
            }
            Err(error) if error.is_would_block() => Ok(WriteOutcome::WouldBlock),
            Err(error) if self.is_reader_gone(error) => Ok(WriteOutcome::ReaderGone),
            Err(error) => Err(error),
        }
    }

    /// The write rule: a pipe that is empty takes its whole capacity. One that is merely ready
    /// takes a single atomic block.
    fn length_without_blocking(&self, length: u64) -> u64 {
        assert!(length > 0);
        let limit = match (self.kind, &self.reopened) {
            (SinkKind::Socket | SinkKind::Other, _) | (_, Some(_)) => return length,
            // An empty pipe is always ready, and a closed one reports that when it is written to.
            (SinkKind::Pipe(capacity), None) if self.is_empty_pipe() => {
                return length.min(capacity.max(system::PIPE_WRITE_SIZE_BYTES_ATOMIC));
            }
            (SinkKind::Pipe(_), None) => system::PIPE_WRITE_SIZE_BYTES_ATOMIC,
            (SinkKind::Terminal, None) => limits::TERMINAL_WRITE_SIZE_BYTES_MAX,
        };
        assert!(limit > 0);
        // A closed reader is reported by the write itself. If the system cannot answer for a
        // moment, the output waits: the main loop repeats this and has a limit for such failures.
        let is_ready = readiness_within(self.number, Interest::Write, Duration::ZERO)
            .is_ok_and(|readiness| readiness.writable || readiness.closed);
        if is_ready { length.min(limit) } else { 0 }
    }

    fn is_empty_pipe(&self) -> bool {
        assert!(self.reopened.is_none(), "pipes are used as they are");
        assert!(matches!(self.kind, SinkKind::Pipe(_)));
        unread_size(self.number) == Ok(0)
    }

    fn is_reader_gone(&self, error: SystemError) -> bool {
        assert!(!error.is_would_block());
        match self.kind {
            SinkKind::Terminal => error.code() == libc::EIO,
            _ => error.code() == libc::EPIPE || error.code() == libc::ECONNRESET,
        }
    }
}

/// Bytes in a pipe or a terminal that have not been read yet.
pub(super) fn unread_size(descriptor: RawFd) -> Result<u64, SystemError> {
    assert!(descriptor >= 0);
    let mut size: libc::c_int = 0;
    // SAFETY: the request writes one integer to the given place.
    call(Call::Control, || unsafe {
        libc::ioctl(descriptor, libc::FIONREAD, &raw mut size) as isize
    })?;
    assert!(size >= 0);
    Ok(u64::from(size.unsigned_abs()))
}

/// Writes to a socket without blocking, also when other programs use it in blocking mode.
fn send(descriptor: RawFd, bytes: &[u8]) -> Result<u64, SystemError> {
    assert!(descriptor >= 0);
    assert!(!bytes.is_empty());
    let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
    // SAFETY: the pointer and length describe the bytes, which are readable.
    let written = call(Call::Write, || unsafe {
        libc::send(descriptor, bytes.as_ptr().cast(), bytes.len(), flags)
    })?;
    assert!(written <= limits::size(bytes.len()));
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::terminal::PseudoTerminal;

    /// Goal: reading tells data, "nothing yet" and the end apart. Method: take a pipe through
    /// these states.
    #[test]
    fn reading_reports_data_waiting_and_the_end() {
        let (reader, writer) = pipe().unwrap();
        reader.set_nonblocking().unwrap();
        let mut buffer = [0; 8];
        assert_eq!(read(reader.number(), &mut buffer), Ok(ReadOutcome::WouldBlock));
        assert_eq!(write(writer.number(), b"abc"), Ok(3));
        assert_eq!(read(reader.number(), &mut buffer), Ok(ReadOutcome::Data(3)));
        assert_eq!(&buffer[..3], b"abc");
        drop(writer);
        assert_eq!(read(reader.number(), &mut buffer), Ok(ReadOutcome::End));
    }

    /// Goal: the write rule never blocks. Method: write to a pipe that is empty, partly full and
    /// full, and check how much is accepted each time.
    #[test]
    fn a_pipe_takes_its_capacity_when_empty_and_one_block_otherwise() {
        let (reader, writer) = pipe().unwrap();
        let capacity = system::pipe_capacity(writer.number());
        let sink = Sink { number: writer.number(), kind: SinkKind::Pipe(capacity), reopened: None };
        let bytes = vec![7; limits::index(capacity) * 2];
        let block = system::PIPE_WRITE_SIZE_BYTES_ATOMIC;
        assert_eq!(sink.write(&bytes), Ok(WriteOutcome::Written(capacity)));
        assert_eq!(sink.write(&bytes), Ok(WriteOutcome::WouldBlock));
        let mut buffer = vec![0; limits::index(block)];
        assert_eq!(read(reader.number(), &mut buffer), Ok(ReadOutcome::Data(block)));
        assert_eq!(sink.write(&bytes), Ok(WriteOutcome::Written(block)));
        assert_eq!(sink.write(&bytes), Ok(WriteOutcome::WouldBlock));
    }

    /// Goal: a terminal that cannot be opened again gets small blocks. Method: ask for blocks of a
    /// size just below, at and just above the limit.
    #[test]
    fn a_shared_terminal_takes_256_bytes() {
        let terminal = PseudoTerminal::create().unwrap();
        let number = terminal.device.number();
        let sink = Sink { number, kind: SinkKind::Terminal, reopened: None };
        for (length, expected) in [(255, 255), (256, 256), (257, 256)] {
            assert_eq!(sink.length_without_blocking(length), expected);
        }
    }

    /// Goal: a reader that went away is recognised. Method: close the reading end of a pipe.
    #[test]
    fn a_closed_reader_is_reported() {
        let (reader, writer) = pipe().unwrap();
        let sink = Sink { number: writer.number(), kind: SinkKind::Pipe(65_536), reopened: None };
        drop(reader);
        // Test programs written in Rust ignore SIGPIPE, so the write returns an error.
        assert_eq!(sink.write(b"x"), Ok(WriteOutcome::ReaderGone));
    }
}
