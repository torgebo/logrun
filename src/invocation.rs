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
    Run {
        /// The command name and its arguments, exactly as given.
        command: &'static [&'static CStr],
        /// Whether this run is recorded without Git information.
        is_without_git: bool,
    },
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

/// Reads the arguments after the tool's own name. Its options come first. `--no-git` can be
/// repeated, and what follows it is read as if it were not there (004/R10).
///
/// # Errors
///
/// Fails if there is no command or the option is unknown.
pub fn parse(arguments: &'static [&'static CStr]) -> Result<Invocation, Mistake> {
    let flags = arguments.iter().take_while(|argument| argument.to_bytes() == NO_GIT).count();
    let rest = &arguments[flags..];
    let Some(first) = rest.first() else {
        return Err(Mistake::NoCommand);
    };
    assert_ne!(first.to_bytes(), NO_GIT, "all flags have been read");
    let command = match first.to_bytes() {
        b"--help" => return Ok(Invocation::Help),
        b"--version" => return Ok(Invocation::Version),
        b"--" => &rest[1..],
        option if option.starts_with(b"-") => return Err(Mistake::UnknownOption(first)),
        _ => rest,
    };
    if first.is_empty() {
        assert_eq!(command.len(), rest.len(), "an empty name is no option");
    }
    if command.is_empty() {
        return Err(Mistake::NoCommand);
    }
    assert_eq!(command.as_ptr_range().end, arguments.as_ptr_range().end, "nothing is dropped");
    assert!(
        rest.len() - command.len() <= 1,
        "only `--` can come between the flags and the command"
    );
    Ok(Invocation::Run { command, is_without_git: flags > 0 })
}

const NO_GIT: &[u8] = b"--no-git";

pub const HELP: &str = "\
Runs a command unchanged and records its output, outcome and timing.

Usage: logrun [--no-git] [--] <command> [argument...]
       logrun --help
       logrun --version

Options of logrun come before the command. Everything from the command name
onward goes to the command. Use -- if the name starts with a dash.

Options:
  --no-git                   leave out Git information for this run only. For a
                             whole session, and for commands that use logrun
                             themselves, set LOGRUN_GIT_WAIT_MS_MAX=0

Settings (environment variables):
  LOGRUN_STORE_PATH          database file (default: logrun/logrun.db below
                             $XDG_DATA_HOME or ~/.local/share)
  LOGRUN_STORE_SIZE_MIB_MAX  size limit of the store, 0 for none (default: 10240)
  LOGRUN_HEAD_SIZE_MIB_MAX   first part kept of each stream (default: 64)
  LOGRUN_TAIL_SIZE_MIB_MAX   last part kept of each stream (default: 1)
  LOGRUN_STORAGE_WAIT_MS_MAX total time a run may wait for storage (default: 5000)
  LOGRUN_OUTPUT_WAIT_MS_MAX  time to wait for output that other programs hold open
                             after the command has exited (default: no limit)
  LOGRUN_GIT_WAIT_MS_MAX     time to look up Git information, 0 for none
                             (default: 100)

Exit status: that of the command, or 125 for wrong usage, 126 if the command
cannot be executed, and 127 if it is not found.
";

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    const CONTRACT: &str =
        include_str!("../specs/004-git-commit-history/contracts/command-line.md");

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
            let command = arguments(words);
            let expected = Invocation::Run { command, is_without_git: false };
            assert_eq!(parse(command), Ok(expected));
        }
        let given = arguments(&["--", "--help", "--"]);
        let expected = Invocation::Run { command: &given[1..], is_without_git: false };
        assert_eq!(parse(given), Ok(expected));
    }

    /// Goal: options come before the command. Method: parse all options and mistakes.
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

    /// Goal: 004/SC-011, FR-018 and FR-019: the flag works at its place and nowhere else. Method:
    /// the examples and mistakes of the contract, with the command that is expected for each one.
    #[test]
    fn the_flag_comes_before_the_command() {
        let run = |words: &[&str], is_without_git: bool| {
            Ok(Invocation::Run { command: arguments(words), is_without_git })
        };
        let unknown = |option: &str| Err(Mistake::UnknownOption(arguments(&[option])[0]));
        let cases = [
            ("make", run(&["make"], false)),
            ("--no-git make", run(&["make"], true)),
            ("--no-git --no-git make", run(&["make"], true)),
            ("make --no-git", run(&["make", "--no-git"], false)),
            ("-- make", run(&["make"], false)),
            ("--no-git -- -tool x", run(&["-tool", "x"], true)),
            ("--no-git -- --no-git", run(&["--no-git"], true)),
            ("-- --no-git make", run(&["--no-git", "make"], false)),
            ("--no-git --help", Ok(Invocation::Help)),
            ("--no-git --version", Ok(Invocation::Version)),
            ("--no-git", Err(Mistake::NoCommand)),
            ("--no-git --", Err(Mistake::NoCommand)),
            ("--no-gti make", unknown("--no-gti")),
            ("--no-git=1 make", unknown("--no-git=1")),
            ("--no-git -x make", unknown("-x")),
        ];
        for (line, expected) in &cases {
            assert!(CONTRACT.contains(&format!("| `logrun {line}` |")), "{line}");
            let words: Vec<&str> = line.split(' ').collect();
            assert_eq!(parse(arguments(&words)), *expected, "{line}");
        }
        assert_eq!(CONTRACT.matches("| `logrun ").count(), cases.len(), "all of the contract");
    }

    /// The rule before there was the flag: only the first argument can be an option.
    fn earlier_rule(given: &'static [&'static CStr]) -> Result<Invocation, Mistake> {
        let run = |command| Ok(Invocation::Run { command, is_without_git: false });
        match given.first().map(|first| first.to_bytes()) {
            None => Err(Mistake::NoCommand),
            Some(b"--help") => Ok(Invocation::Help),
            Some(b"--version") => Ok(Invocation::Version),
            Some(b"--") if given.len() == 1 => Err(Mistake::NoCommand),
            Some(b"--") => run(&given[1..]),
            Some(word) if word.first() == Some(&b'-') => Err(Mistake::UnknownOption(given[0])),
            Some(_) => run(given),
        }
    }

    /// Goal: 004/FR-020: every command line that was valid means the same as before, and the flags
    /// in front only leave out Git information. Method: all command lines of up to four arguments
    /// from nine words, compared with the earlier rule.
    #[test]
    fn earlier_command_lines_keep_their_meaning() {
        const WORDS: [&str; 9] =
            ["--no-git", "--", "--help", "--version", "-x", "--no-git=1", "--no-gti", "", "ls"];
        let words = arguments(&WORDS);
        let mut lines: Vec<Vec<&'static CStr>> = vec![Vec::new()];
        let mut start = 0;
        for _ in 0..4 {
            let end = lines.len();
            for index in start..end {
                for word in words {
                    let longer = [&lines[index][..], &[*word]].concat();
                    lines.push(longer);
                }
            }
            start = end;
        }
        assert_eq!(lines.len(), 1 + 9 + 81 + 729 + 6_561);
        let mut valid_before = 0;
        for line in lines {
            let given: &'static [&'static CStr] = Box::leak(line.into_boxed_slice());
            let earlier = earlier_rule(given);
            if earlier.is_ok() {
                valid_before += 1;
                assert_eq!(parse(given), earlier, "{given:?}");
            }
            let flags = given.iter().take_while(|word| **word == words[0]).count();
            let expected = match earlier_rule(&given[flags..]) {
                Ok(Invocation::Run { command, .. }) => {
                    Ok(Invocation::Run { command, is_without_git: flags > 0 })
                }
                other => other,
            };
            assert_eq!(parse(given), expected, "{given:?}");
        }
        assert!(valid_before > 4_000, "{valid_before}");
    }

    /// Goal: FR-021: the help is the one of the contract. Method: compare its beginning.
    #[test]
    fn the_help_begins_as_in_the_contract() {
        let expected = CONTRACT.split("## Help text").nth(1).unwrap();
        let expected = expected.split("```text\n").nth(1).unwrap().split("```").next().unwrap();
        assert!(HELP.starts_with(expected), "{HELP}");
        assert!(expected.contains("LOGRUN_GIT_WAIT_MS_MAX=0"));
    }
}
