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
        /// Whether the environment variables of this run are recorded.
        is_with_environment: bool,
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

/// Reads the arguments after the tool's own name. Its options come first. The flags can be given in
/// any order and repeated, and what follows them is read as if they were not there (004/R10,
/// 006/R6).
///
/// # Errors
///
/// Fails if there is no command or the option is unknown.
pub fn parse(arguments: &'static [&'static CStr]) -> Result<Invocation, Mistake> {
    let is_flag = |argument: &&&CStr| FLAGS.contains(&argument.to_bytes());
    let (flags, rest) = arguments.split_at(arguments.iter().take_while(is_flag).count());
    let is_given = |flag: &[u8]| flags.iter().any(|argument| argument.to_bytes() == flag);
    let Some(first) = rest.first() else {
        return Err(Mistake::NoCommand);
    };
    assert!(!is_flag(&first), "all flags have been read");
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
    Ok(Invocation::Run {
        command,
        is_without_git: is_given(NO_GIT),
        is_with_environment: is_given(RECORD_ENV),
    })
}

const NO_GIT: &[u8] = b"--no-git";
const RECORD_ENV: &[u8] = b"--record-env";
const FLAGS: [&[u8]; 2] = [NO_GIT, RECORD_ENV];

pub const HELP: &str = "\
Runs a command unchanged and records its output, outcome and timing.

Usage: logrun [--no-git] [--record-env] [--] <command> [argument...]
       logrun --help
       logrun --version

Options of logrun come before the command. Everything from the command name
onward goes to the command. Use -- if the name starts with a dash.

Options:
  --no-git                   leave out Git information for this run only. For a
                             whole session, and for commands that use logrun
                             themselves, set LOGRUN_GIT_WAIT_MS_MAX=0
  --record-env               record all environment variables of this run as they
                             are, including passwords and tokens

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
        include_str!("../specs/006-record-environment/contracts/command-line.md");
    const GIT_CONTRACT: &str =
        include_str!("../specs/004-git-commit-history/contracts/command-line.md");

    /// A run with the given flags.
    fn run(words: &[&str], is_without_git: bool, is_with_environment: bool) -> Invocation {
        Invocation::Run { command: arguments(words), is_without_git, is_with_environment }
    }

    /// Compares command lines with what is expected, and with the lines in the table of a contract.
    fn check(contract: &str, cases: &[(&str, Result<Invocation, Mistake>)]) {
        for (line, expected) in cases {
            assert!(contract.contains(&format!("| `logrun {line}` |")), "{line}");
            let words: Vec<&str> = line.split(' ').collect();
            assert_eq!(parse(arguments(&words)), *expected, "{line}");
        }
        assert_eq!(contract.matches("| `logrun ").count(), cases.len(), "all of the contract");
    }

    fn unknown(option: &str) -> Result<Invocation, Mistake> {
        Err(Mistake::UnknownOption(arguments(&[option])[0]))
    }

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
            assert_eq!(parse(arguments(words)), Ok(run(words, false, false)));
        }
        let expected = run(&["--help", "--"], false, false);
        assert_eq!(parse(arguments(&["--", "--help", "--"])), Ok(expected));
    }

    /// Goal: options come before the command. Method: parse all options and mistakes.
    #[test]
    fn options_come_first() {
        assert_eq!(parse(arguments(&["--help", "x"])), Ok(Invocation::Help));
        assert_eq!(parse(arguments(&["--version"])), Ok(Invocation::Version));
        assert_eq!(parse(arguments(&[])), Err(Mistake::NoCommand));
        assert_eq!(parse(arguments(&["--"])), Err(Mistake::NoCommand));
        for option in ["-", "-h", "--helper", "--Version"] {
            assert_eq!(parse(arguments(&[option])), unknown(option));
        }
    }

    /// Goal: 004/SC-011, FR-018 and FR-019: `--no-git` works at its place and nowhere else. Method:
    /// the examples and mistakes of the contract, with the command that is expected for each one.
    #[test]
    fn the_git_flag_comes_before_the_command() {
        let run = |words: &[&str], is_without_git| Ok(run(words, is_without_git, false));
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
        check(GIT_CONTRACT, &cases);
    }

    /// Goal: 006/SC-006, FR-013 and FR-014: the same for `--record-env`, also together with the
    /// other flag. Method: the examples and mistakes of its contract.
    #[test]
    fn the_environment_flag_comes_before_the_command() {
        let make = &["make"][..];
        let cases = [
            ("make", Ok(run(make, false, false))),
            ("--record-env make", Ok(run(make, false, true))),
            ("--record-env --record-env make", Ok(run(make, false, true))),
            ("--no-git --record-env make", Ok(run(make, true, true))),
            ("--record-env --no-git make", Ok(run(make, true, true))),
            ("--record-env --no-git --record-env make", Ok(run(make, true, true))),
            ("make --record-env", Ok(run(&["make", "--record-env"], false, false))),
            ("--no-git make --record-env", Ok(run(&["make", "--record-env"], true, false))),
            ("--record-env make --no-git", Ok(run(&["make", "--no-git"], false, true))),
            ("--record-env -- make", Ok(run(make, false, true))),
            ("--record-env -- -tool x", Ok(run(&["-tool", "x"], false, true))),
            ("--record-env -- --record-env", Ok(run(&["--record-env"], false, true))),
            ("--record-env -- --no-git", Ok(run(&["--no-git"], false, true))),
            ("-- --record-env make", Ok(run(&["--record-env", "make"], false, false))),
            ("--record-env PATH make", Ok(run(&["PATH", "make"], false, true))),
            ("--record-env --help", Ok(Invocation::Help)),
            ("--no-git --record-env --version", Ok(Invocation::Version)),
            ("--record-env", Err(Mistake::NoCommand)),
            ("--record-env --", Err(Mistake::NoCommand)),
            ("--record-evn make", unknown("--record-evn")),
            ("--record-env=PATH make", unknown("--record-env=PATH")),
            ("--env make", unknown("--env")),
            ("--record-env -x make", unknown("-x")),
        ];
        check(CONTRACT, &cases);
    }

    /// The rule before there were flags: only the first argument can be an option.
    fn earliest_rule(given: &'static [&'static CStr]) -> Result<Invocation, Mistake> {
        let run = |command| {
            Ok(Invocation::Run { command, is_without_git: false, is_with_environment: false })
        };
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

    /// The same rule for what comes after flags. Each flag has its own effect and no other.
    fn rule(given: &'static [&'static CStr], flags: &[&CStr]) -> Result<Invocation, Mistake> {
        let count = given.iter().take_while(|word| flags.contains(word)).count();
        let has = |flag: &CStr| given[..count].contains(&flag);
        match earliest_rule(&given[count..]) {
            Ok(Invocation::Run { command, .. }) => Ok(Invocation::Run {
                command,
                is_without_git: has(c"--no-git"),
                is_with_environment: has(c"--record-env"),
            }),
            other => other,
        }
    }

    /// Goal: 004/FR-020, 006/FR-015: command lines that were valid in a version before mean the
    /// same, and the flags in front have only their own effects. Method: all command lines of up to
    /// four arguments from ten words, compared with the rules of all versions.
    #[test]
    fn earlier_command_lines_keep_their_meaning() {
        const WORDS: [&str; 10] = [
            "--no-git",
            "--record-env",
            "--",
            "--help",
            "--version",
            "-x",
            "--no-git=1",
            "--record-evn",
            "",
            "ls",
        ];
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
        assert_eq!(lines.len(), 1 + 10 + 100 + 1_000 + 10_000);
        let mut valid_before = [0, 0];
        for line in lines {
            let given: &'static [&'static CStr] = Box::leak(line.into_boxed_slice());
            for (version, flags) in [&[][..], &[c"--no-git"]].iter().enumerate() {
                let earlier = rule(given, flags);
                if earlier.is_ok() {
                    valid_before[version] += 1;
                    assert_eq!(parse(given), earlier, "{given:?}");
                }
            }
            let expected = rule(given, &[c"--no-git", c"--record-env"]);
            assert_eq!(parse(given), expected, "{given:?}");
        }
        assert!(valid_before[0] > 4_000, "{valid_before:?}");
        assert!(valid_before[1] > valid_before[0], "{valid_before:?}");
    }

    /// Goal: 004/FR-021, 006/FR-010: the help is the one of the contract, and warns about secrets
    /// where it describes the flag. Method: compare its beginning.
    #[test]
    fn the_help_begins_as_in_the_contract() {
        let expected = CONTRACT.split("## Help text").nth(1).unwrap();
        let expected = expected.split("```text\n").nth(1).unwrap().split("```").next().unwrap();
        assert!(HELP.starts_with(expected), "{HELP}");
        assert!(expected.contains("LOGRUN_GIT_WAIT_MS_MAX=0"));
        let flag = &expected[expected.find("  --record-env ").unwrap()..];
        assert!(flag.contains("passwords and tokens"));
    }
}
