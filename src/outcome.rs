//! How the command ended, and how the tool ends because of it.

use crate::platform::SystemError;
use crate::platform::command::Change;
use std::fmt;

/// The tool was used or configured incorrectly.
pub const STATUS_MISTAKE: u8 = 125;
const STATUS_NOT_EXECUTABLE: u8 = 126;
const STATUS_NOT_FOUND: u8 = 127;

const _: () = assert!(STATUS_MISTAKE < STATUS_NOT_EXECUTABLE);
const _: () = assert!(STATUS_NOT_EXECUTABLE < STATUS_NOT_FOUND);
const _: () = assert!(STATUS_NOT_FOUND < 128, "higher values stand for signals");

/// Why a command could not be started.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartError {
    NotFound,
    NotExecutable(SystemError),
}

impl StartError {
    #[must_use]
    pub const fn status(self) -> u8 {
        match self {
            Self::NotFound => STATUS_NOT_FOUND,
            Self::NotExecutable(_) => STATUS_NOT_EXECUTABLE,
        }
    }
}

impl fmt::Display for StartError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("command not found"),
            Self::NotExecutable(error) => write!(formatter, "cannot be executed: {error}"),
        }
    }
}

/// How the command ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Exited(u8),
    Killed(i32),
    NotStarted(StartError),
}

/// How the tool ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ending {
    Status(u8),
    Signal(i32),
}

impl Outcome {
    /// The outcome after a change of the command, unless it still exists.
    #[must_use]
    pub const fn from_change(change: Change) -> Option<Self> {
        match change {
            Change::Exited(code) => Some(Self::Exited(code)),
            Change::Killed(signal) => {
                assert!(signal > 0);
                assert!(signal <= 64);
                Some(Self::Killed(signal))
            }
            Change::Stopped(_) | Change::Continued => None,
        }
    }

    /// The tool ends the way the command ended (FR-004, FR-005).
    #[must_use]
    pub const fn ending(self) -> Ending {
        match self {
            Self::Exited(code) => Ending::Status(code),
            Self::Killed(signal) => {
                assert!(signal > 0);
                Ending::Signal(signal)
            }
            Self::NotStarted(error) => {
                assert!(error.status() > STATUS_MISTAKE, "statuses for mistakes stay apart");
                assert!(error.status() <= STATUS_NOT_FOUND);
                Ending::Status(error.status())
            }
        }
    }
}

/// The status that shells report for a program that was killed. Used if a signal does not end the
/// tool.
#[must_use]
pub fn status_of_signal(signal: i32) -> u8 {
    assert!(signal > 0);
    assert!(signal <= 64);
    let status = 128 + u8::try_from(signal).unwrap_or(0);
    assert!(status > 128);
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: the tool ends like the command. Method: convert every kind of change.
    #[test]
    fn endings_follow_the_command() {
        let ending = |change| Outcome::from_change(change).map(Outcome::ending);
        assert_eq!(ending(Change::Exited(0)), Some(Ending::Status(0)));
        assert_eq!(ending(Change::Exited(255)), Some(Ending::Status(255)));
        assert_eq!(ending(Change::Killed(15)), Some(Ending::Signal(15)));
        assert_eq!(ending(Change::Stopped(19)), None);
        assert_eq!(ending(Change::Continued), None);
        assert_eq!(status_of_signal(9), 137);
    }

    /// Goal: commands that do not start give the statuses that shells use, and a reason. Method:
    /// convert both kinds of errors.
    #[test]
    fn start_errors_have_a_status_and_a_reason() {
        let not_found = StartError::NotFound;
        assert_eq!(Outcome::NotStarted(not_found).ending(), Ending::Status(127));
        assert_eq!(not_found.to_string(), "command not found");
        let denied = StartError::NotExecutable(SystemError::new(13));
        assert_eq!(Outcome::NotStarted(denied).ending(), Ending::Status(126));
        assert_eq!(denied.to_string(), "cannot be executed: Permission denied");
    }
}
