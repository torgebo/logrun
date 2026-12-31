//! Messages on stderr. They need no heap memory, because most are written after startup.

use crate::NAME;
use crate::limits;
use crate::platform::allocator;
use crate::platform::database::{DatabaseError, ErrorGroup};
use crate::platform::descriptors::write;
use crate::platform::system::PIPE_WRITE_SIZE_BYTES_ATOMIC;
use crate::platform::terminal::is_terminal;
use crate::platform::wait::{Interest, is_writable_until, readiness_within};
use crate::platform::{SystemError, fault};
use std::fmt::{self, Write as _};
use std::time::{Duration, Instant};

const STDOUT: i32 = 1;
const STDERR: i32 = 2;

/// Text of a fixed size. What does not fit is cut off.
pub struct Text<const SIZE: usize> {
    bytes: [u8; SIZE],
    length: usize,
}

impl<const SIZE: usize> Text<SIZE> {
    /// Writes a value as text.
    #[must_use]
    pub fn of(value: fmt::Arguments<'_>) -> Self {
        const { assert!(SIZE > 0) };
        let mut text = Self { bytes: [0; SIZE], length: 0 };
        let result = text.write_fmt(value);
        assert!(result.is_ok(), "writing to memory does not fail");
        assert!(text.length <= SIZE);
        text
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        assert!(self.length <= SIZE);
        let text = std::str::from_utf8(&self.bytes[..self.length]);
        assert!(text.is_ok(), "text is only cut between characters");
        text.unwrap_or_default()
    }
}

impl<const SIZE: usize> fmt::Write for Text<SIZE> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        assert!(self.length <= SIZE);
        let room = SIZE - self.length;
        let length = text.floor_char_boundary(room);
        assert!(length <= room);
        let target = &mut self.bytes[self.length..self.length + length];
        target.copy_from_slice(&text.as_bytes()[..length]);
        self.length += length;
        assert!(self.length <= SIZE);
        Ok(())
    }
}

/// Bytes from the user, shown as text without control characters that could affect a terminal.
pub struct Printable<'a>(pub &'a [u8]);

impl fmt::Display for Printable<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.0.utf8_chunks() {
            for character in chunk.valid().chars() {
                let shown = if character.is_control() { '?' } else { character };
                assert!(!shown.is_control());
                formatter.write_char(shown)?;
            }
            if !chunk.invalid().is_empty() {
                formatter.write_char('?')?;
            }
        }
        Ok(())
    }
}

/// The message of a failed assertion on a single line. Rust puts the values on lines of their own.
struct OneLine<'a>(&'a str);

impl fmt::Display for OneLine<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, line) in self.0.lines().enumerate() {
            assert!(!line.contains('\n'));
            if index > 0 {
                formatter.write_char(' ')?;
            }
            write!(formatter, "{}", Printable(line.trim().as_bytes()))?;
        }
        Ok(())
    }
}

/// Writes one line that names the tool as its sender (FR-010).
pub fn message(content: fmt::Arguments<'_>) {
    // Nothing can be done if nobody reads it.
    let _is_written = write_line(content);
}

/// Returns whether the whole line was written.
fn write_line(content: fmt::Arguments<'_>) -> bool {
    let mut line =
        Text::<{ limits::MESSAGE_SIZE_BYTES_MAX }>::of(format_args!("{NAME}: {content}"));
    // The line always ends, even if its text had to be cut.
    line.length = line.as_str().floor_char_boundary(limits::MESSAGE_SIZE_BYTES_MAX - 1);
    line.bytes[line.length] = b'\n';
    line.length += 1;
    assert!(line.length > NAME.len());
    assert!(line.length <= limits::MESSAGE_SIZE_BYTES_MAX);
    write_to_stderr(&line.bytes[..line.length])
}

/// Writes text to stderr, within a time limit for all of it. Returns whether all of it was written.
///
/// Stderr is usually not set to "would block", so a write to a full pipe or a stopped terminal
/// would wait without limit. That is why each piece is written only when there is room for it.
fn write_to_stderr(bytes: &[u8]) -> bool {
    assert!(!bytes.is_empty());
    let end = Instant::now() + Duration::from_millis(limits::MESSAGE_WAIT_MS_MAX);
    let size_max = if is_terminal(STDERR) {
        limits::TERMINAL_WRITE_SIZE_BYTES_MAX
    } else {
        PIPE_WRITE_SIZE_BYTES_ATOMIC
    };
    let mut rest = bytes;
    for _ in 0..=bytes.len() {
        if rest.is_empty() {
            return true;
        }
        if !is_writable_until(STDERR, end) {
            return false;
        }
        let piece = &rest[..rest.len().min(limits::index(size_max))];
        match write(STDERR, piece) {
            Ok(written) => {
                assert!(written > 0, "each pass makes progress");
                rest = &rest[limits::index(written)..];
            }
            Err(error) if error.is_would_block() => {}
            // There is no other place to report that a message cannot be written.
            Err(_) => return false,
        }
    }
    assert!(!rest.is_empty());
    false
}

/// Writes text that the user asked for to stdout. Returns whether all of it was written.
pub fn write_to_stdout(bytes: &[u8]) -> bool {
    assert!(!bytes.is_empty());
    let mut rest = bytes;
    let wait = Duration::from_millis(limits::MESSAGE_WAIT_MS_MAX);
    for _ in 0..=bytes.len() {
        if rest.is_empty() {
            return true;
        }
        match write(STDOUT, rest) {
            Ok(written) => {
                assert!(written > 0, "each pass makes progress");
                rest = &rest[limits::index(written)..];
            }
            Err(error) if error.is_would_block() => {
                match readiness_within(STDOUT, Interest::Write, wait) {
                    Ok(readiness) if readiness.writable => {}
                    _ => return false,
                }
            }
            Err(_) => return false,
        }
    }
    assert!(!rest.is_empty());
    false
}

/// Stops the tool at once because of a fault in its own logic (FR-025).
pub fn stop(reason: fmt::Arguments<'_>) -> ! {
    allocator::GUARD.allow_for_stopping();
    const { assert!(limits::MESSAGE_SIZE_BYTES_MAX > 256, "a reason and its place fit in") };
    let _is_written = write_line(format_args!("internal error: {reason}"));
    assert!(allocator::GUARD.permits());
    #[cfg(debug_assertions)]
    if _is_written {
        write_to_stderr(called_functions().as_bytes());
    }
    std::process::abort();
}

/// The functions that are being called at the moment, with file and line. Only a debug build knows
/// them, so the program that most users have shows nothing of this.
#[cfg(debug_assertions)]
fn called_functions() -> String {
    assert!(allocator::GUARD.permits(), "the list needs memory");
    let mut list = std::backtrace::Backtrace::force_capture().to_string();
    list.truncate(list.floor_char_boundary(limits::FAULT_TRACE_SIZE_BYTES_MAX));
    assert!(list.len() <= limits::FAULT_TRACE_SIZE_BYTES_MAX);
    list
}

/// Makes failed assertions stop the whole tool with a one-line diagnostic, on any thread.
pub fn stop_on_failed_assertions() {
    std::panic::set_hook(Box::new(|information| {
        allocator::GUARD.allow_for_stopping();
        let reason = OneLine(information.payload_as_str().unwrap_or("unknown reason"));
        match information.location() {
            Some(place) => stop(format_args!("{reason} ({}:{})", place.file(), place.line())),
            None => stop(format_args!("{reason}")),
        }
    }));
    assert!(allocator::GUARD.permits());
}

/// Fails an assertion or crashes if a test asks for it.
pub fn check_injected_assertion() {
    fault::check_injected_crash();
    // With values in its message, which is put together in newly allocated memory.
    assert_eq!(fault::check(fault::Call::Assertion), Ok(()), "a test asked for this failure");
}

/// What the tool was doing with a file when a system call failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    CreateDirectory,
    CreateStore,
    OpenStore,
    LockRun,
}

/// Why a run is not recorded completely.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Problem {
    /// Neither a setting nor the environment says where the store is.
    NoLocation,
    /// The time for waiting is used up, in milliseconds.
    TooSlow(u64),
    /// The same, while another program had the store locked.
    Locked(u64),
    NotAStore,
    /// Holds the unknown version of the layout.
    UnknownVersion(u32),
    /// Another program changed or deleted the record during the run.
    Altered,
    EnvironmentTooLarge,
    System(Step, SystemError),
    Database(DatabaseError),
}

impl From<DatabaseError> for Problem {
    fn from(error: DatabaseError) -> Self {
        assert!(error.code > 0);
        Self::Database(error)
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLocation => formatter.write_str("HOME is not set, so there is no place for it"),
            Self::TooSlow(limit) => {
                write!(formatter, "storage held the command up for more than {limit} ms")
            }
            Self::Locked(limit) => {
                write!(formatter, "another program locked the store for more than {limit} ms")
            }
            Self::NotAStore => write!(formatter, "the file is not a store of {NAME}"),
            Self::UnknownVersion(version) => {
                write!(formatter, "the store has the unknown layout version {version}")
            }
            Self::Altered => formatter.write_str("another program changed or deleted the record"),
            Self::EnvironmentTooLarge => formatter.write_str("the environment is too large"),
            Self::System(step, error) => {
                let action = match step {
                    Step::CreateDirectory => "cannot create the directory of the store",
                    Step::CreateStore => "cannot create the store",
                    Step::OpenStore => "cannot open the store",
                    Step::LockRun => "cannot lock the run",
                };
                write!(formatter, "{action}: {error}")
            }
            Self::Database(error) => {
                let reason = match error.group() {
                    ErrorGroup::Busy => "another program locked the store",
                    ErrorGroup::Full => "the disk is full",
                    ErrorGroup::Damaged => "the store is damaged",
                    ErrorGroup::Unreadable => "the store cannot be opened or written",
                    ErrorGroup::Sync => "the disk failed to save data",
                    ErrorGroup::Memory => "the database reached its memory limit",
                    ErrorGroup::Interrupted => "the database was interrupted",
                    ErrorGroup::Other => return write!(formatter, "{error}"),
                };
                formatter.write_str(reason)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: text never exceeds its size and stays valid. Method: write text that is one byte
    /// below, at and above the size, with a character of two bytes at the end.
    #[test]
    fn text_is_cut_between_characters() {
        assert_eq!(Text::<4>::of(format_args!("abc")).as_str(), "abc");
        assert_eq!(Text::<4>::of(format_args!("ab{}", 'é')).as_str(), "abé");
        assert_eq!(Text::<4>::of(format_args!("abc{}", 'é')).as_str(), "abc");
        assert_eq!(Text::<4>::of(format_args!("{}{}", "abcd", "e")).as_str(), "abcd");
    }

    /// Goal: names chosen by the user cannot control the terminal. Method: show control
    /// characters and invalid text.
    #[test]
    fn control_characters_are_not_shown() {
        assert_eq!(Printable(b"a\x1b[31m\nb\xffc").to_string(), "a?[31m?b?c");
    }

    /// Goal: the message of a failed assertion fits on one line and keeps its values. Method: show
    /// messages with no, one and several line feeds.
    #[test]
    fn failed_assertions_are_shown_on_one_line() {
        assert_eq!(OneLine("reason").to_string(), "reason");
        assert_eq!(OneLine("reason\n").to_string(), "reason");
        let message = "assertion `left == right` failed: reason\n  left: 1\n right: \"a\\nb\"";
        let expected = "assertion `left == right` failed: reason left: 1 right: \"a\\nb\"";
        assert_eq!(OneLine(message).to_string(), expected);
    }

    /// Goal: 007/FR-020: the list of functions has a limit, however deep the calls are. Method: ask
    /// for it after more calls than fit in.
    #[test]
    #[cfg(debug_assertions)]
    fn the_list_of_functions_has_a_limit() {
        fn deeper(calls: u32) -> String {
            // The addition keeps the compiler from reusing the place on the stack.
            if calls == 0 { called_functions() } else { deeper(calls - 1) + "" }
        }
        let list = deeper(2_000);
        assert!(list.len() <= limits::FAULT_TRACE_SIZE_BYTES_MAX);
        assert!(list.len() > limits::FAULT_TRACE_SIZE_BYTES_MAX - 4);
        assert!(list.contains("deeper"));
    }

    /// Goal: every result group has a reason in plain words. Method: format one code of each and
    /// check that no code is shown, except for unknown ones.
    #[test]
    fn problems_are_described_in_plain_words() {
        for code in [5, 13, 11, 14, 1034, 7, 9] {
            let text = Problem::from(DatabaseError::new(code)).to_string();
            assert!(!text.contains("code"), "{text}");
        }
        assert!(Problem::from(DatabaseError::new(1)).to_string().contains("code 1"));
        assert_eq!(Problem::EnvironmentTooLarge.to_string(), "the environment is too large");
        let error = SystemError::new(13);
        let text = Problem::System(Step::OpenStore, error).to_string();
        assert_eq!(text, "cannot open the store: Permission denied");
    }
}
