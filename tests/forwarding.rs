//! Story 1 with pipes and files: a command behaves the same with and without the tool (SC-001).

mod common;

use common::{Ending, LOGRUN, Place, User, run, run_with_input, text};
use std::os::unix::process::ExitStatusExt;

/// A shell script in which `RUN` stands for the tool or for nothing.
struct Scenario {
    name: &'static str,
    script: &'static str,
    input: Option<&'static [u8]>,
}

const fn scenario(name: &'static str, script: &'static str) -> Scenario {
    Scenario { name, script, input: None }
}

const fn with_input(name: &'static str, script: &'static str, input: &'static [u8]) -> Scenario {
    Scenario { name, script, input: Some(input) }
}

const SCENARIOS: &[Scenario] = &[
    // Exit codes
    scenario("success", "exec RUN true"),
    scenario("exit code 1", "exec RUN false"),
    scenario("exit code 3", "exec RUN sh -c 'exit 3'"),
    scenario("exit code 125", "exec RUN sh -c 'exit 125'"),
    scenario("exit code 126", "exec RUN sh -c 'exit 126'"),
    scenario("exit code 127", "exec RUN sh -c 'exit 127'"),
    scenario("exit code 255", "exec RUN sh -c 'exit 255'"),
    // Output
    scenario("text", "exec RUN echo hello"),
    scenario("no final newline", "exec RUN printf hello"),
    scenario("both streams", "exec RUN sh -c 'echo out; echo err >&2; exit 4'"),
    scenario("a lot of text", "exec RUN seq 1 300000"),
    scenario("a lot of errors", "exec RUN sh -c 'seq 1 100000 >&2'"),
    scenario(
        "every byte",
        r#"exec RUN bash -c 'for i in {0..255}; do printf "\\x$(printf %x $i)"; done'"#,
    ),
    scenario("binary output", "exec RUN cat /bin/ls"),
    scenario("both in one", "RUN sh -c 'echo a; sleep 0.05; echo b >&2; sleep 0.05; echo c' 2>&1"),
    scenario("late output", "RUN sh -c '(sleep 0.2; echo late) & echo early'"),
    // Stdin
    with_input("stdin", "exec RUN cat", b"from stdin\0\xff\n"),
    with_input("rest of stdin", "RUN sh -c 'read line; echo $line'; cat", b"one\ntwo\nthree\n"),
    scenario("here-document", "RUN tr a-z A-Z <<< words"),
    // Streams and descriptors that are closed or passed on
    scenario("closed stdin", "RUN sh -c 'cat 2>/dev/null || echo closed' <&-"),
    scenario("closed stdout", "RUN sh -c 'echo x 2>/dev/null; echo $? >&2' >&-"),
    scenario("closed stderr", "RUN sh -c 'echo x >&2; echo $?' 2>&-"),
    scenario("all closed", "RUN sh -c 'exit 5' <&- >&- 2>&-; echo $?"),
    scenario("streams closed by the command", "RUN sh -c 'exec >&- 2>&-; sleep 0.05; exit 6'"),
    scenario("another descriptor", "RUN sh -c 'echo passed >&7' 7>&1"),
    scenario("open descriptors", "RUN ls /proc/self/fd"),
    scenario("open descriptors after closing", "RUN ls /proc/self/fd <&-"),
    // Pipelines
    scenario("first in a pipeline", "RUN seq 1 5 | tac; echo ${PIPESTATUS[*]}"),
    scenario("last in a pipeline", "seq 1 5 | RUN tac; echo ${PIPESTATUS[*]}"),
    scenario("a reader that stops", "RUN yes | head -n 2; echo ${PIPESTATUS[*]}"),
    scenario(
        "a reader that stops early",
        "RUN sh -c 'sleep 0.1; yes' | true; echo ${PIPESTATUS[*]}",
    ),
    scenario("the tool twice", "RUN seq 1 100000 | RUN tail -n 1; echo ${PIPESTATUS[*]}"),
    // Signals
    scenario("SIGTERM", "exec RUN sh -c 'echo x; kill -TERM $$'"),
    scenario("SIGKILL", "exec RUN sh -c 'kill -KILL $$'"),
    scenario("SIGINT", "exec RUN sh -c 'kill -INT $$'"),
    scenario("SIGHUP", "exec RUN sh -c 'kill -HUP $$'"),
    scenario("SIGPIPE", "exec RUN sh -c 'kill -PIPE $$'"),
    scenario("SIGUSR1", "exec RUN sh -c 'kill -USR1 $$'"),
    scenario("ignored signal", "trap '' TERM; exec RUN sh -c 'kill -TERM $$; echo survived'"),
    // What the command inherits
    scenario("signal settings", "exec RUN grep -E '^Sig(Blk|Ign|Cgt)' /proc/self/status"),
    scenario("ignored signals", "trap '' HUP INT USR1; exec RUN grep SigIgn /proc/self/status"),
    scenario("limits", "exec RUN sh -c 'ulimit -a; umask'"),
    scenario("environment", "A='1 2' RUN env | grep -v ^_= | sort"),
    scenario("folder", "cd /usr; exec RUN pwd"),
    scenario("arguments", r#"exec RUN printf '[%s]' '' ' ' a\ b $'\n' $'\xff' -- '*' '"' "'""#),
    scenario("options of the command", "exec RUN echo --help -- --version"),
];

fn run_scenario(place: &Place, scenario: &Scenario, tool: &str) -> Ending {
    let script = scenario.script.replace("RUN", tool);
    let mut command = place.command("bash");
    run_with_input(command.args(["-c", &script]), scenario.input).into()
}

/// Goal: SC-001, no difference between a direct run and a recorded one. Method: run every scenario
/// both ways and compare output, errors and exit status byte by byte. Every record must be complete
/// and consistent.
#[test]
fn recorded_commands_behave_like_direct_ones() {
    assert!(SCENARIOS.len() >= 30);
    let place = Place::in_memory("scenarios");
    let direct = Place::in_memory("scenarios-direct");
    for scenario in SCENARIOS {
        let expected = run_scenario(&direct, scenario, "");
        let actual = run_scenario(&place, scenario, LOGRUN);
        let is_equal = replace_folder(expected, &direct) == replace_folder(actual, &place);
        if !is_equal {
            let expected = run_scenario(&direct, scenario, "");
            let actual = run_scenario(&place, scenario, LOGRUN);
            panic!("{}:\ndirect:   {expected:?}\nrecorded: {actual:?}", scenario.name);
        }
    }
    let runs = i64::try_from(SCENARIOS.len()).unwrap();
    assert!(place.number("SELECT count(*) FROM runs") > runs, "one scenario has two runs");
    assert_eq!(place.number("SELECT count(*) FROM runs WHERE recording != 'complete'"), 0);
    let query = "SELECT count(*) FROM runs WHERE stdout_size_bytes != (SELECT
        coalesce(sum(length(bytes)), 0) FROM run_output WHERE run_id = runs.run_id AND stream = 1)";
    assert_eq!(place.number(query), 0);
}

/// Both runs have a folder of their own, whose name shows up in their environment.
fn replace_folder(ending: Ending, place: &Place) -> Ending {
    if ending.stdout.len() > 1 << 16 {
        return ending;
    }
    let Ok(output) = String::from_utf8(ending.stdout.clone()) else {
        return ending;
    };
    let stdout = output.replace(place.directory.to_str().unwrap(), "FOLDER");
    Ending { stdout: stdout.into_bytes(), ..ending }
}

/// Goal: commands at a terminal look the same as without the tool. Method: run commands that show
/// what they know about their terminal, both ways, and compare the screens.
#[test]
fn recorded_commands_look_the_same_at_a_terminal() {
    let place = Place::in_memory("terminal-scenarios");
    for script in [
        "echo hello; exit 3",
        "printf 'no newline'",
        "printf 'a\\nb\\r\\nc\\td\\n'",
        "ls --color=auto -d / /usr",
        "test -t 0; echo $?; test -t 1; echo $?; test -t 2; echo $?",
        "stty size <&1; stty size <&2",
        "echo out; sleep 0.05; echo err >&2; sleep 0.05; echo out",
        "kill -TERM $$",
        "tput cols; tput lines",
    ] {
        let mut screens = Vec::new();
        for arguments in [&["sh", "-c", script][..], &[LOGRUN, "sh", "-c", script]] {
            let mut user = User::start(&place, arguments, common::ALL_SHOWN);
            let status = user.end();
            screens.push((status, user.screen_text()));
        }
        assert_eq!(screens[0], screens[1], "{script}");
    }
}

/// Goal: a script without `#!` runs as in a shell. Method: run one both ways.
#[test]
fn scripts_without_a_first_line_run() {
    let place = Place::new("script");
    let path = place.directory.join("script");
    // Written by another program: a file that this process has open for writing cannot be run.
    let create = "echo 'echo \"$0 $1\"; exit 9' > \"$1\"; chmod 755 \"$1\"";
    let created = place.command("sh").args(["-c", create, "sh"]).arg(&path).status().unwrap();
    assert!(created.success());
    let expected = run(place.command("bash").args(["-c", "./script 1"]));
    let actual = run(&mut place.logrun(&["./script", "1"]));
    assert_eq!(text(&actual.stdout), text(&expected.stdout));
    assert_eq!(actual.status.code(), Some(9));
}

/// Goal: the tool can record itself. Method: nest it and look at both records.
#[test]
fn the_tool_can_be_nested() {
    let place = Place::new("nested");
    let output = run(&mut place.logrun(&[LOGRUN, "sh", "-c", "echo inner; exit 8"]));
    assert_eq!(text(&output.stdout), "inner\n");
    assert_eq!(text(&output.stderr), "");
    assert_eq!(output.status.code(), Some(8));
    let records = place.records();
    assert_eq!(records.len(), 2);
    for record in records {
        record.assert_exited(8);
        assert_eq!(place.output(record.run_id, 1), b"inner\n");
    }
}

/// Goal: the tool's own statuses and messages. Method: use it wrongly, or with commands that cannot
/// start. Nothing may appear on stdout, and each message is one line.
#[test]
fn the_tool_reports_its_own_problems() {
    let place = Place::new("problems");
    let cases: &[(&[&str], i32, &str)] = &[
        (&[], 125, "logrun: no command given; see 'logrun --help'\n"),
        (&["--"], 125, "logrun: no command given; see 'logrun --help'\n"),
        (&["--unknown"], 125, "logrun: unknown option '--unknown'; see 'logrun --help'\n"),
        (&["no-such-command"], 127, "logrun: no-such-command: command not found\n"),
        (&["./missing"], 127, "logrun: ./missing: command not found\n"),
        (&["/etc/passwd"], 126, "logrun: /etc/passwd: cannot be executed: Permission denied\n"),
        (&["/"], 126, "logrun: /: cannot be executed: Is a directory\n"),
    ];
    for (arguments, status, message) in cases {
        let output = run(&mut place.logrun(arguments));
        assert_eq!(text(&output.stderr), *message, "{arguments:?}");
        assert_eq!(output.status.code(), Some(*status), "{arguments:?}");
        assert_eq!(output.stdout, b"", "{arguments:?}");
    }
    let invalid = run(place.logrun(&["true"]).env("LOGRUN_HEAD_SIZE_MIB_MAX", "many"));
    assert_eq!(invalid.status.code(), Some(125));
    let expected =
        "logrun: LOGRUN_HEAD_SIZE_MIB_MAX must be a whole number from 0 to 1024, not 'many'\n";
    assert_eq!(text(&invalid.stderr), expected);
    let outcomes = place.query("SELECT outcome, exit_code, start_error FROM runs", &[]);
    assert_eq!(outcomes.len(), 4, "wrong usage is not recorded");
    assert!(outcomes.iter().all(|row| row[0].text() == "not_started"));
    assert_eq!(outcomes[0][1].number(), 127);
    assert_eq!(outcomes[2][2].text(), "cannot be executed: Permission denied");
}

/// Goal: messages have at most 1 KiB and always end with a line feed. Method: name programs that do
/// not exist, so that the message is just as long, or one byte shorter or longer.
#[test]
fn messages_are_cut_after_1_kib() {
    let place = Place::new("long-message");
    let message = |length: usize| {
        let name = format!("/{}", "x/".repeat(600));
        run(&mut place.logrun(&[&name[..length]])).stderr
    };
    let limit = logrun::limits::MESSAGE_SIZE_BYTES_MAX;
    let around = message(2).len() - 2;
    for (length, expected) in [(limit - 1, limit - 1), (limit, limit), (limit + 1, limit)] {
        let message = message(length - around);
        assert_eq!(message.len(), expected);
        assert!(message.ends_with(b"\n"));
    }
}

/// Goal: help and version are the only things the tool prints on stdout. Method: ask for both, and
/// once with a stdout that does not accept them.
#[test]
fn help_and_version_go_to_stdout() {
    let place = Place::new("help");
    for (option, expected) in [("--help", "Usage: logrun"), ("--version", "logrun 0.1.0\n")] {
        let output = run(&mut place.logrun(&[option]));
        assert!(text(&output.stdout).contains(expected), "{output:?}");
        assert_eq!(output.stderr, b"");
        assert_eq!(output.status.code(), Some(0));
        let script = format!("{LOGRUN} {option} >/dev/full");
        let output = run(place.command("bash").args(["-c", &script]));
        assert_eq!(output.status.code(), Some(125));
    }
    assert!(!place.store_path().exists(), "nothing is recorded");
}

/// Goal: output that cannot be written is reported once and still recorded. Method: write to a full
/// device.
#[test]
fn output_that_cannot_be_written_is_reported() {
    let place = Place::new("full-output");
    let script = format!("{LOGRUN} sh -c 'echo text; sleep 0.1' >/dev/full");
    let output = run(place.command("bash").args(["-c", &script]));
    let message = "logrun: cannot write to stdout: No space left on device\n";
    assert_eq!(text(&output.stderr), message);
    let record = place.record();
    assert_eq!(place.output(record.run_id, 1), b"text\n");
    assert_eq!(output.status.signal(), None);
}

/// Goal: `--` ends the options of the tool. Method: run a command whose name starts with a dash. It
/// is a script, because a program that stands for many commands does not know this name.
#[test]
fn commands_may_start_with_a_dash() {
    let place = Place::new("dash");
    // Created by a program of its own: a file that this process has open for writing cannot be run.
    let create = r#"printf '#!/bin/sh\necho "$@"\n' > ./-echo && chmod +x ./-echo"#;
    assert!(place.command("sh").args(["-c", create]).status().unwrap().success());
    let mut command = place.logrun(&["--", "-echo", "x"]);
    let output = run(command.env("PATH", &place.directory));
    assert_eq!(text(&output.stdout), "x\n");
    place.record().assert_exited(0);
}
