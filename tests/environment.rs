//! Spec 006: with `--record-env`, the record holds exactly the environment that the command has
//! received. Without it, no record holds any of it.

mod common;

use common::{LOGRUN, Place, Repository, exists, run, split_entries, text, wait, wait_until};
use std::io::Write;
use std::process::Stdio;

const PRINT: [&str; 4] = [LOGRUN, "--record-env", "/bin/cat", "/proc/self/environ"];
const COUNT: &str = "SELECT count(*) FROM run_environment";

/// Compares two environments. The message shows only the beginning of the first difference.
fn compare(name: &str, expected: &[Vec<u8>], actual: &[Vec<u8>]) {
    let is_different = |(one, other): (&Vec<u8>, &Vec<u8>)| one != other;
    if let Some(position) = expected.iter().zip(actual).position(is_different) {
        let start = |entries: &[Vec<u8>]| {
            let entry = &entries[position];
            (entry.len(), text(&entry[..entry.len().min(100)]))
        };
        panic!("{name}, entry {position}: {:?} became {:?}", start(expected), start(actual));
    }
    assert_eq!(expected.len(), actual.len(), "{name}: number of entries");
}

/// Runs a command that prints its environment, and compares it with the record.
fn check(name: &str, entries: &[&[u8]], is_text: bool) {
    let place = Place::in_memory(&format!("environment-{name}"));
    let entries = place.with_store(entries);
    let output = place.run_with_entries(&entries, &PRINT);
    assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()), "{name}");
    compare(&format!("{name}: received"), &entries, &split_entries(&output.stdout));
    let recorded = place.recorded_environment(1).expect(name);
    assert_eq!(recorded.is_text, is_text, "{name}");
    compare(&format!("{name}: recorded"), &entries, &recorded.entries);
    assert_eq!(place.record().recording, "complete", "{name}");
}

/// Goal: 006/FR-001 to FR-003, SC-001 for environments E1 to E12 of `tasks.md`: whatever text is in
/// it, the record holds the environment byte for byte. Method: start the tool with exactly these
/// entries, let the command print what it has received, and restore the entries from the record.
#[test]
fn text_is_recorded_exactly() {
    let usual: Vec<Vec<u8>> = (0..85)
        .map(|number| format!("VARIABLE_{number}={}", "x".repeat(45)).into_bytes())
        .collect();
    let usual: Vec<&[u8]> = usual.iter().map(Vec::as_slice).collect();
    let controls: Vec<u8> = (1..=31).chain([127]).collect();
    let controls = [&b"CONTROLS="[..], &controls].concat();
    let cases: [(&str, &[&[u8]]); 12] = [
        ("nothing-else", &[]),
        ("usual", &usual),
        ("values", &[b"EMPTY=", b"OPTIONS=a=b=c", b"SPACES=   "]),
        ("lines", &[b"A=\n", b"B=\r\nfirst\tsecond\n", b"C=\t", b"D\n=x"]),
        ("quotes", &[b"A=\"", b"B=\\", b"\"C\\\"=\\\\\"'", b"D=\\u0041"]),
        ("controls", &[&controls]),
        ("letters", &["GR\u{dc}N=gr\u{fc}n \u{1f642} \u{ffff} \u{10ffff}".as_bytes()]),
        ("repeated", &[b"A=1", b"B=x", b"A=2", b"A=1", b"A=1"]),
        ("no-equals-sign", &[b"word", b"two words", b"word"]),
        ("empty-entry", &[b"", b"A=1", b""]),
        ("no-name", &[b"=value", b"=", b"==", b"=C:=C:\\"]),
        ("function", &[b"BASH_FUNC_f%%=() {  echo \"$1\";\n echo b\n}"]),
    ];
    for (name, entries) in cases {
        check(name, entries, true);
    }
}

/// Goal: the same for bytes that are not text, E16. Method: such bytes in a value, in a name and at
/// the end, each beside entries that are text.
#[test]
fn other_bytes_are_recorded_exactly() {
    let cases: [(&str, &[&[u8]]); 4] = [
        ("bytes-in-value", &[b"A=1", b"B=\xff\xfe\n", b"C=\"\\"]),
        ("bytes-in-name", &[b"\x80=1", b"word", b""]),
        ("half-a-character", &[b"A=gr\xc3", b"B=1"]),
        ("half-of-a-pair", &[b"A=\xed\xa0\x80", b"A=2", b"=x"]),
    ];
    for (name, entries) in cases {
        check(name, entries, false);
    }
}

/// Goal: the same for the largest environments, E13 to E15, E17 and E18. Method: one entry of the
/// largest size, more than 5 MiB, 390,000 entries, and quotation marks, which take twice as much
/// room in the object: once just below its limit, and once above.
#[test]
fn large_environments_are_recorded_exactly() {
    let many = |count: u32, value: &str| -> Vec<Vec<u8>> {
        (0..count).map(|number| format!("V{number:05}={value}").into_bytes()).collect()
    };
    let largest = [&b"LARGE="[..], &vec![b'x'; (128 << 10) - 7]].concat();
    let small = (0..390_000).map(|number| format!("{number:x}=").into_bytes()).collect();
    let cases = [
        ("one-large", vec![largest], true),
        ("large", many(5_900, &"x".repeat(992)), true),
        ("many", small, true),
        ("quotes-below", many(3_900, &"\"".repeat(1_060)), true),
        ("quotes-above", many(5_300, &"\"".repeat(1_060)), false),
    ];
    std::thread::scope(|scope| {
        for (name, entries, is_text) in &cases {
            let entries: Vec<&[u8]> = entries.iter().map(Vec::as_slice).collect();
            scope.spawn(move || check(name, &entries, *is_text));
        }
    });
}

/// Goal: 006/FR-006: a failed start is recorded with the environment as well. Method: a command
/// that does not exist, and one that is no program.
#[test]
fn failed_starts_have_an_environment() {
    let place = Place::in_memory("environment-not-started");
    let entries = place.with_store(&[b"A=1", b"word"]);
    for (run_id, path, status) in [(1, "/no-such-command", 127), (2, "/etc/passwd", 126)] {
        let output = place.run_with_entries(&entries, &[LOGRUN, "--record-env", path]);
        assert_eq!(output.status.code(), Some(status), "{output:?}");
        compare(path, &entries, &place.recorded_environment(run_id).unwrap().entries);
    }
    let outcomes = place.query("SELECT outcome FROM runs", &[]);
    assert!(outcomes.iter().all(|row| row[0].text() == "not_started"));
}

/// Goal: 006/FR-006: the environment is there as soon as the record. Method: look for it while the
/// command still waits for input and has written nothing.
#[test]
fn the_environment_is_there_during_the_run() {
    let place = Place::in_memory("environment-early");
    let mut command = place.logrun_in_small_environment(&["--record-env", "cat"]);
    let mut tool = command.stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    wait_until("the record", || {
        place.store_path().exists() && place.number("SELECT count(*) FROM runs") == 1
    });
    assert_eq!(place.number(COUNT), 1);
    assert_eq!(place.record().recording, "unfinished");
    assert!(exists(tool.id().cast_signed()));
    tool.stdin.take().unwrap().write_all(b"x").unwrap();
    assert!(wait(&mut tool).success());
    assert_eq!(place.record().recording, "complete");
}

/// Goal: the record shows what the command has received, not what it has made of it. Method:
/// commands that change their environment or that of another one, and a function of a shell.
#[test]
fn the_environment_is_that_of_the_start() {
    let place = Place::in_memory("environment-changed");
    let last = || {
        let run_id = place.number("SELECT max(run_id) FROM runs");
        let entries = place.recorded_environment(run_id).unwrap().entries;
        entries.iter().map(|entry| text(entry)).collect::<Vec<_>>()
    };
    let words = ["--record-env", "sh", "-c", "A=changed; export A B=new; env"];
    let output = run(place.logrun_in_small_environment(&words).env("A", "before"));
    assert!(text(&output.stdout).contains("A=changed\n"));
    let recorded = last();
    assert!(recorded.contains(&"A=before".to_owned()), "{recorded:?}");
    assert!(!recorded.iter().any(|entry| entry.starts_with("B=")), "{recorded:?}");

    let words = ["--record-env", "env", "CC=clang", "env"];
    let output = run(&mut place.logrun_in_small_environment(&words));
    assert!(text(&output.stdout).contains("CC=clang\n"));
    assert!(!last().iter().any(|entry| entry.starts_with("CC=")));
    assert_eq!(place.records()[1].arguments[0].text(), "CC=clang");

    let script = format!("f() {{ echo a; }}; export -f f; {LOGRUN} --record-env true");
    let mut bash = place.command("bash");
    bash.env_clear().env("LOGRUN_STORE_PATH", place.store_path()).args(["-c", &script]);
    assert_eq!(text(&run(&mut bash).stderr), "");
    let function = "BASH_FUNC_f%%=() {  echo a\n}".to_owned();
    assert!(last().contains(&function), "{:?}", last());
}

/// A value that occurs nowhere else.
const SECRET: &str = "marker-7f3a91c2";

/// Goal: 006/FR-007, SC-002: without the flag, no variable gets into the store, not even for a
/// moment. Method: search all of its files after 100 runs, and during one. A run with the flag
/// shows that the search finds it.
#[test]
fn nothing_is_recorded_without_the_flag() {
    let place = Place::in_memory("environment-secret");
    for _ in 0..100 {
        let output = run(place.logrun_in_small_environment(&["true"]).env("SECRET", SECRET));
        assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
    }
    assert_eq!(place.count_in_store(SECRET), 0);
    let mut command = place.logrun_in_small_environment(&["cat"]);
    let mut tool = command.env("SECRET", SECRET).stdin(Stdio::piped()).spawn().unwrap();
    wait_until("the record", || place.number("SELECT count(*) FROM runs") == 101);
    assert_eq!(place.count_in_store(SECRET), 0, "during the run");
    drop(tool.stdin.take());
    assert!(wait(&mut tool).success());
    assert_eq!(place.number(COUNT), 0);

    let words = ["--record-env", "true"];
    run(place.logrun_in_small_environment(&words).env("SECRET", SECRET));
    assert!(place.count_in_store(SECRET) >= 1, "the search works");
    run(place.logrun_in_small_environment(&["true"]).env("SECRET", SECRET));
    let rows = place.query("SELECT run_id FROM run_environment", &[]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0].number(), 102, "the flag is for one run");
}

/// Goal: 006/FR-008, FR-012: the flag does not reach a run inside the run, and the command cannot
/// notice it. Method: nest the tool, and compare the environment of the inner command with that in
/// a run without the flag.
#[test]
fn the_flag_does_not_reach_other_runs() {
    let place = Place::in_memory("environment-nested");
    let print = ["cat", "/proc/self/environ"];
    let start = |words: &[&str]| {
        let words = [words, &print].concat();
        let output = run(place.logrun_in_small_environment(&words).env("A", "1"));
        assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
        output.stdout
    };
    let expected = start(&[LOGRUN]);
    assert_eq!(place.number(COUNT), 0);
    assert_eq!(start(&["--record-env", LOGRUN]), expected);
    let query = "SELECT command FROM runs JOIN run_environment USING (run_id)";
    assert_eq!(place.query(query, &[])[0][0].text(), LOGRUN);
    assert_eq!((place.records().len(), place.number(COUNT)), (4, 1), "only the outer run");
}

/// Goal: 006/FR-009: no message shows a variable. Method: a command that does not exist, a store
/// that cannot be opened, an unknown option, and a disk that is too small.
#[test]
fn messages_do_not_show_variables() {
    let place = Place::in_memory("environment-messages");
    let folder = place.directory.to_str().unwrap();
    let cases = [
        ("--record-env no-such-command", "command not found"),
        ("--record-env --unknown", "unknown option"),
        ("--record-env true", "run not recorded"),
    ];
    for (words, expected) in cases {
        let words: Vec<&str> = words.split(' ').collect();
        let mut command = place.logrun_in_small_environment(&words);
        if expected == "run not recorded" {
            command.env("LOGRUN_STORE_PATH", folder);
        }
        let message = text(&run(command.env("SECRET", SECRET)).stderr);
        assert!(message.contains(expected), "{message}");
        assert!(!message.contains(SECRET), "{message}");
    }
    let place = Place::in_memory("environment-messages-full");
    let secret = format!("SECRET={}", SECRET.repeat(5_000));
    let entries = place.with_store(&[secret.as_bytes()]);
    let script = format!("ulimit -f 64; exec {LOGRUN} --record-env true");
    let message = text(&place.run_with_entries(&entries, &["/bin/sh", "-c", &script]).stderr);
    assert!(message.starts_with("logrun: warning: run not recorded: "), "{message}");
    assert!(!message.contains(SECRET), "{message}");
}

/// Goal: 006/FR-013, FR-014: both flags have their own effect in any order, and what comes after
/// the name of the command belongs to it. Method: runs in a repository, with a command that prints
/// its arguments.
#[test]
fn the_flag_fits_in_with_the_others() {
    let place = Place::new("environment-flags");
    let repository = Repository::new(&place, "repository");
    let print = ["printf", "[%s]"];
    let cases: [(&[&str], &[&str], bool, &str); 8] = [
        (&[], &["--record-env"], false, "complete"),
        (&["--record-env"], &["--no-git"], true, "complete"),
        (&["--no-git"], &["--record-env"], false, "off"),
        (&["--no-git", "--record-env"], &["x"], true, "off"),
        (&["--record-env", "--no-git"], &["x"], true, "off"),
        (&["--record-env", "--no-git", "--record-env"], &["x"], true, "off"),
        (&["--record-env", "--"], &["--record-env", "--"], true, "complete"),
        (&["--"], &["--record-env"], false, "complete"),
    ];
    for (flags, arguments, is_recorded, lookup) in cases {
        let words = [flags, &print, arguments].concat();
        let mut command = place.logrun_in_small_environment(&words);
        command.current_dir(&repository.directory).env("GIT_CONFIG_GLOBAL", "/dev/null");
        let output = run(command.env("LOGRUN_GIT_WAIT_MS_MAX", "10000"));
        let expected: String = arguments.iter().map(|word| format!("[{word}]")).collect();
        assert_eq!((text(&output.stdout), text(&output.stderr)), (expected, String::new()));
        let run_id = place.number("SELECT max(run_id) FROM runs");
        assert_eq!(place.recorded_environment(run_id).is_some(), is_recorded, "{flags:?}");
        assert_eq!(place.last_git_record().lookup, lookup, "{flags:?}");
    }
}

/// Goal: 006/FR-016: environments count towards the size limit of the store, and each one is
/// deleted with its run. Method: record 5 MiB again and again with a limit of 64 MiB.
#[test]
fn environments_are_deleted_with_their_runs() {
    let place = Place::in_memory("environment-limit");
    let large: Vec<Vec<u8>> = (0..5_200)
        .map(|number| format!("V{number:04}={}", "x".repeat(1_010)).into_bytes())
        .collect();
    let mut entries: Vec<&[u8]> = large.iter().map(Vec::as_slice).collect();
    entries.extend([
        &b"LOGRUN_STORE_SIZE_MIB_MAX=64"[..],
        b"LOGRUN_HEAD_SIZE_MIB_MAX=0",
        b"LOGRUN_TAIL_SIZE_MIB_MAX=0",
    ]);
    let entries = place.with_store(&entries);
    for _ in 0..16 {
        let output = place.run_with_entries(&entries, &[LOGRUN, "--record-env", "/bin/true"]);
        assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
    }
    let runs = place.query("SELECT run_id FROM runs ORDER BY run_id", &[]);
    assert!(runs.len() < 16, "old runs have been deleted");
    assert!(runs.len() >= 5, "{} runs are left", runs.len());
    assert_eq!(place.query("SELECT run_id FROM run_environment ORDER BY run_id", &[]), runs);
    assert!(place.store_path().metadata().unwrap().len() <= 64 << 20);
}
