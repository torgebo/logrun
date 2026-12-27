//! The command line of the tool (`contracts/cli.md`, "Usage").

use crate::NAME;
use crate::report::Printable;
use std::ffi::CStr;
use std::fmt;

/// What the user asks for.
#[derive(Debug, Eq, PartialEq)]
pub enum Invocation {
    Help,
    Version,
    /// The command name and its arguments, exactly as given.
    Run(&'static [&'static CStr]),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Mistake {
    NoCommand,
    UnknownOption(&'static CStr),
}

impl fmt::Display for Mistake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCommand => write!(formatter, "no command given; see '{NAME} --help'"),
            Self::UnknownOption(option) => {
                let option = Printable(option.to_bytes());
                write!(formatter, "unknown option '{option}'; see '{NAME} --help'")
            }
        }
    }
}

/// Reads the arguments after the tool's own name. Only the first one can be an option.
///
/// # Errors
///
/// Fails if there is no command or the option is unknown.
pub fn parse(arguments: &'static [&'static CStr]) -> Result<Invocation, Mistake> {
    let Some(first) = arguments.first() else {
        return Err(Mistake::NoCommand);
    };
    let command = match first.to_bytes() {
        b"--help" => return Ok(Invocation::Help),
        b"--version" => return Ok(Invocation::Version),
        b"--" => &arguments[1..],
        option if option.starts_with(b"-") => return Err(Mistake::UnknownOption(first)),
        _ => arguments,
    };
    assert!(command.len() <= arguments.len());
    if first.is_empty() {
        assert_eq!(command.len(), arguments.len(), "an empty name is no option");
    }
    if command.is_empty() {
        return Err(Mistake::NoCommand);
    }
    assert_eq!(command.last(), arguments.last(), "arguments are never dropped");
    assert!(arguments.len() - command.len() <= 1, "only the first one is for the tool");
    Ok(Invocation::Run(command))
}

pub const HELP: &str = "\
Runs a command unchanged and records its output, outcome and timing.

Usage: logrun [--] <command> [argument...]
       logrun --help
       logrun --version

Only the first argument can be an option of logrun. Everything from the command
name onward goes to the command. Use -- if the name starts with a dash.

Settings (environment variables):
  LOGRUN_STORE_PATH          database file (default: logrun/logrun.db below
                             $XDG_DATA_HOME or ~/.local/share)
  LOGRUN_STORE_SIZE_MIB_MAX  size limit of the store, 0 for none (default: 10240)
  LOGRUN_HEAD_SIZE_MIB_MAX   first part kept of each stream (default: 64)
  LOGRUN_TAIL_SIZE_MIB_MAX   last part kept of each stream (default: 1)
  LOGRUN_STORAGE_WAIT_MS_MAX total time a run may wait for storage (default: 5000)
  LOGRUN_OUTPUT_WAIT_MS_MAX  time to wait for output that other programs hold open
                             after the command has exited (default: no limit)

Exit status: that of the command, or 125 for wrong usage, 126 if the command
cannot be executed, and 127 if it is not found.
";

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn arguments(words: &[&str]) -> &'static [&'static CStr] {
        let words = words.iter().map(|word| {
            let word: &'static CStr = Box::leak(CString::new(*word).unwrap().into_boxed_c_str());
            word
        });
        Box::leak(words.collect::<Vec<_>>().into_boxed_slice())
    }

    /// Goal: everything from the command name onward is left alone. Method: parse commands whose
    /// arguments look like options of the tool.
    #[test]
    fn commands_are_passed_on_unchanged() {
        for words in [&["ls"][..], &["ls", "--help"], &["ls", "--", "-x"], &["", "a"]] {
            let given = arguments(words);
            assert_eq!(parse(given), Ok(Invocation::Run(given)));
        }
        let given = arguments(&["--", "--help", "--"]);
        assert_eq!(parse(given), Ok(Invocation::Run(&given[1..])));
    }

    /// Goal: only the first argument can be an option. Method: parse all options and mistakes.
    #[test]
    fn options_come_first() {
        assert_eq!(parse(arguments(&["--help", "x"])), Ok(Invocation::Help));
        assert_eq!(parse(arguments(&["--version"])), Ok(Invocation::Version));
        assert_eq!(parse(arguments(&[])), Err(Mistake::NoCommand));
        assert_eq!(parse(arguments(&["--"])), Err(Mistake::NoCommand));
        for option in ["-", "-h", "--helper", "--Version"] {
            assert_eq!(
                parse(arguments(&[option])),
                Err(Mistake::UnknownOption(arguments(&[option])[0]))
            );
        }
    }
}
