//! Story 3: trouble with the store never changes what the command does, and never goes unnoticed
//! (R7, R9, SC-002, SC-006, SC-007). Most tests need the feature `fault_injection`.

mod common;

use common::{LOGRUN, Place, Repository, User, require, run, text, wait};
use logrun::limits;
use logrun::platform::database::Access;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

const NOT_RECORDED: &str = "logrun: warning: run not recorded: ";
const NOT_CAPTURED: &str = "logrun: warning: run not recorded: output cannot be captured: ";

/// Writes to both streams and returns 4.
const COMMAND: [&str; 3] = ["sh", "-c", "echo out; echo err >&2; exit 4"];

/// Checks that a run of `COMMAND` was the same as without the tool, apart from warnings of the
/// tool at the end of stderr. Only the warning that output cannot be captured comes first, because
/// the tool knows that before it starts the command. Returns the warnings.
fn warnings(output: &Output) -> Vec<String> {
    assert_eq!(text(&output.stdout), "out\n", "{output:?}");
    assert_eq!(output.status.code(), Some(4), "{output:?}");
    let stderr = text(&output.stderr);
    let command_start =
        if stderr.starts_with(NOT_CAPTURED) { stderr.find('\n').unwrap() + 1 } else { 0 };
    let (early, rest) = stderr.split_at(command_start);
    let late = rest.strip_prefix("err\n").unwrap_or_else(|| panic!("{output:?}"));
    assert!(!late.contains(NOT_CAPTURED), "{output:?}");
    let warnings: Vec<String> = early.lines().chain(late.lines()).map(str::to_owned).collect();
    assert!(warnings.iter().all(|line| line.starts_with("logrun: warning: ")), "{output:?}");
    warnings
}

/// Runs `COMMAND` and expects one warning.
fn expect_warning(command: &mut Command, expected: &str) {
    let start = Instant::now();
    let output = run(command);
    assert_eq!(warnings(&output), [expected]);
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// Goal: scenario 1: every way in which a store cannot be opened. Method: run the tool with such
/// stores and compare the warning.
#[test]
fn unusable_stores_give_one_warning() {
    let place = Place::new("unusable");
    let folder = |name: &str| place.directory.join(name);
    std::fs::write(folder("empty"), "").unwrap();
    std::fs::write(
        folder("text"),
        "this is not a database, but has more than 100 bytes ".repeat(9),
    )
    .unwrap();
    std::fs::create_dir(folder("folder")).unwrap();
    std::fs::create_dir(folder("read-only")).unwrap();
    std::fs::set_permissions(folder("read-only"), PermissionsExt::from_mode(0o500)).unwrap();
    std::fs::write(folder("unreadable"), "").unwrap();
    std::fs::set_permissions(folder("unreadable"), PermissionsExt::from_mode(0o000)).unwrap();
    let cases = [
        ("empty", "the file is not a store of logrun"),
        ("text", "the file is not a store of logrun"),
        ("folder", "cannot open the store: Is a directory"),
        ("unreadable", "cannot open the store: Permission denied"),
        ("read-only/logrun.db", "cannot create the store: Permission denied"),
        ("read-only/new/logrun.db", "cannot create the directory of the store: Permission denied"),
        ("text/logrun.db", "cannot open the store: Not a directory"),
    ];
    for (name, reason) in cases {
        let mut command = place.logrun(&COMMAND);
        command.env("LOGRUN_STORE_PATH", folder(name));
        expect_warning(&mut command, &format!("{NOT_RECORDED}{reason}"));
    }
    let mut command = place.logrun(&COMMAND);
    command.env_remove("LOGRUN_STORE_PATH").env_remove("XDG_DATA_HOME").env_remove("HOME");
    let reason = "HOME is not set, so there is no place for it";
    expect_warning(&mut command, &format!("{NOT_RECORDED}{reason}"));
    assert_eq!(std::fs::read(folder("empty")).unwrap(), b"");
}

/// Goal: FR-023: files of other programs and of newer versions are not touched. Method: compare the
/// folder before and after a run.
#[test]
fn foreign_stores_are_left_alone() {
    let place = Place::new("foreign");
    run(&mut place.logrun(&["true"]));
    for (statement, reason) in [
        ("PRAGMA user_version = 2", "the store has the unknown layout version 2"),
        ("PRAGMA application_id = 7", "the file is not a store of logrun"),
    ] {
        place.execute(statement);
        let folder = place.store_path().parent().unwrap().to_owned();
        let content = || {
            let entries = std::fs::read_dir(&folder).unwrap();
            let mut files: Vec<_> = entries
                .map(|entry| entry.unwrap().path())
                .map(|path| (std::fs::read(&path).unwrap(), path))
                .collect();
            files.sort();
            files
        };
        let before = content();
        expect_warning(&mut place.logrun(&COMMAND), &format!("{NOT_RECORDED}{reason}"));
        assert!(content() == before, "{statement}");
    }
}

/// Goal: a damaged store is reported and does not stop the command. Method: overwrite everything
/// after the header of a store with several runs.
#[test]
fn damaged_stores_are_reported() {
    let place = Place::new("damaged");
    for _ in 0..3 {
        run(&mut place.logrun(&["seq", "1", "30000"]));
    }
    // Merges the write-ahead log into the file.
    place.execute("PRAGMA user_version");
    let mut bytes = std::fs::read(place.store_path()).unwrap();
    bytes[200..].fill(0x5a);
    std::fs::write(place.store_path(), bytes).unwrap();
    expect_warning(&mut place.logrun(&COMMAND), &format!("{NOT_RECORDED}the store is damaged"));
}

/// Goal: a full disk, simulated by the system's limit for file sizes. Method: allow files of up to
/// 1 MiB, and record more than that. The command itself writes no files.
#[test]
fn a_full_disk_does_not_stop_the_command() {
    let place = Place::new("file-size");
    let script = format!("ulimit -f 1024; exec {LOGRUN} seq 1 500000");
    let output = run(place.command("bash").args(["-c", &script]));
    let expected: String = (1..=500_000).map(|number| format!("{number}\n")).collect();
    assert!(text(&output.stdout) == expected);
    assert_eq!(output.status.code(), Some(0));
    let warning = text(&output.stderr);
    let start = "logrun: warning: record 1 is incomplete: ";
    assert!(warning.starts_with(start), "{warning}");
    assert_eq!(warning.lines().count(), 1);
    assert_eq!(place.query("PRAGMA integrity_check", &[])[0][0].text(), "ok");
}

/// Goal: 006/FR-004: if an environment cannot be stored, the run is not recorded at all, and the
/// command is not affected. Method: the same limit with an environment of more than 5 MiB.
#[test]
fn a_full_disk_leaves_no_part_of_an_environment() {
    let place = Place::new("file-size-environment");
    let value = "x".repeat(1_010);
    let large: Vec<Vec<u8>> =
        (0..5_200).map(|number| format!("V{number:04}={value}").into_bytes()).collect();
    let entries: Vec<&[u8]> = large.iter().map(Vec::as_slice).collect();
    let entries = place.with_store(&entries);
    let script = format!("ulimit -f 1024; exec {LOGRUN} --record-env /bin/sh -c '{}'", COMMAND[2]);
    let output = place.run_with_entries(&entries, &["/bin/sh", "-c", &script]);
    let warnings = warnings(&output);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].starts_with(NOT_RECORDED), "{warnings:?}");
    assert_eq!(place.records().len(), 0);
    assert_eq!(place.number("SELECT count(*) FROM run_environment"), 0);
    assert_eq!(place.query("PRAGMA integrity_check", &[])[0][0].text(), "ok");
}

/// Goal: a low limit for open files never keeps the command from running. Either there is a
/// complete record or exactly one warning. Method: all limits from 4, where the shell itself just
/// works, to 24, where everything fits.
#[test]
fn few_open_files_do_not_stop_the_command() {
    let (mut recorded, mut examined) = (Vec::new(), Vec::new());
    let folder = Place::new("open-files");
    let repository = Repository::new(&folder, "repository");
    for limit in 4..=24 {
        let place = Place::new(&format!("open-files-{limit}"));
        let script = format!("ulimit -n {limit}; exec {LOGRUN} \"$@\"");
        // Without redirections, for which the shell would need more files.
        let command = ["sh", "-c", &script, "sh", "sh", "-c", "echo out; exit 4"];
        let mut command_line = place.command(command[0]);
        command_line.args(&command[1..]).current_dir(&repository.directory);
        let output = run(command_line.env("LOGRUN_GIT_WAIT_MS_MAX", "10000"));
        assert_eq!(text(&output.stdout), "out\n", "with {limit}: {output:?}");
        assert_eq!(output.status.code(), Some(4), "with {limit}: {output:?}");
        let warnings: Vec<String> = text(&output.stderr).lines().map(str::to_owned).collect();
        if warnings.is_empty() {
            place.record().assert_exited(4);
            recorded.push(limit);
            let record = place.last_git_record();
            match record.problem.as_deref() {
                None => assert_eq!((record.modified, record.untracked), (Some(false), Some(false))),
                Some(problem) => assert_eq!(problem, "the system does not allow it"),
            }
            if record.lookup == "complete" {
                examined.push(limit);
            }
        } else {
            assert_eq!(warnings.len(), 1, "with {limit}: {warnings:?}");
            assert!(warnings[0].starts_with(NOT_RECORDED), "with {limit}: {warnings:?}");
            let is_new = !place.store_path().exists() || place.records().is_empty();
            assert!(is_new, "with {limit}: a record in spite of the warning");
        }
    }
    let first = *recorded.first().expect("24 files are enough");
    assert_eq!(recorded, (first..=24).collect::<Vec<_>>(), "more files are never worse");
    let first = *examined.first().expect("24 files are enough for Git too");
    assert_eq!(examined, (first..=24).collect::<Vec<_>>(), "more files are never worse");
}

/// Goal: FR-019: nobody else can read the store, whatever the user's settings are. Method: look at
/// the modes of new files after a run without a file mode mask.
#[test]
fn stores_are_private() {
    let place = Place::new("private");
    let script = format!("umask 0; {LOGRUN} true");
    run(place.command("sh").args(["-c", &script]));
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let folder = place.store_path().parent().unwrap().to_owned();
    assert_eq!(mode(&folder), 0o700);
    let files: Vec<_> = std::fs::read_dir(folder).unwrap().collect();
    assert_eq!(files.len(), 4, "database, log, shared memory and locks");
    for file in files {
        assert_eq!(mode(&file.unwrap().path()), 0o600);
    }
}

/// Goal: scenario 4: a locked store costs at most the allowed time. Method: lock the store, and
/// measure runs with a short limit and with the default of 5 seconds.
#[test]
fn a_locked_store_costs_a_limited_time() {
    let place = Place::in_memory("locked");
    run(&mut place.logrun(&["true"]));
    let database = place.database(Access::ReadAndWrite);
    database.begin().unwrap();
    std::thread::scope(|scope| {
        for limit_ms in [10, 300, 5_000] {
            let place = &place;
            scope.spawn(move || {
                let mut command = place.logrun(&COMMAND);
                if limit_ms != 5_000 {
                    command.env("LOGRUN_STORAGE_WAIT_MS_MAX", limit_ms.to_string());
                }
                let start = Instant::now();
                let output = run(&mut command);
                let elapsed_ms = start.elapsed().as_millis();
                let reason = "another program locked the store for more than";
                assert_eq!(warnings(&output), [format!("{NOT_RECORDED}{reason} {limit_ms} ms")]);
                assert!(elapsed_ms >= limit_ms);
                assert!(elapsed_ms < limit_ms + 400, "{elapsed_ms} ms instead of {limit_ms}");
            });
        }
    });
    database.roll_back().unwrap();
    assert_eq!(place.records().len(), 1);
}

/// Goal: a lock during the run does not delay anything as long as the queue has room, and the
/// record is still complete. Method: lock the store for a while between two outputs.
#[test]
fn a_short_lock_goes_unnoticed() {
    let place = Place::new("short-lock");
    let script = "echo 1; read line; seq 1 100000; echo done >&2; read line; exit 4";
    require("bash");
    let mut child = start(&mut place.logrun(&["bash", "-c", script]));
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let database = place.database(Access::ReadAndWrite);
    database.begin().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let begin = Instant::now();
    stdin.write_all(b"\n").unwrap();
    let last = stdout.lines().map(Result::unwrap).find(|line| line == "100000");
    assert!(last.is_some());
    assert!(begin.elapsed() < Duration::from_secs(1));
    database.roll_back().unwrap();
    stdin.write_all(b"\n").unwrap();
    assert_eq!(wait(&mut child).code(), Some(4));
    let record = place.record();
    record.assert_exited(4);
    assert_eq!(record.sizes[0], 2 + 588_895);
}

fn start(command: &mut Command) -> Child {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
}

/// Goal: when the queue is full and storage does not answer, the command waits for the allowed time
/// only once, and then all output is forwarded. Method: lock the store during a run that writes
/// much more than the queue holds, and unlock it once the output is through.
#[test]
fn a_full_queue_is_given_up_after_the_limit() {
    let place = Place::in_memory("full-queue");
    let script = "echo 1; read line; seq 1 3000000; sleep 4; exit 4";
    require("bash");
    let mut command = place.logrun(&["bash", "-c", script]);
    let mut child = start(command.env("LOGRUN_STORAGE_WAIT_MS_MAX", "500"));
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let database = place.database(Access::ReadAndWrite);
    database.begin().unwrap();
    let begin = Instant::now();
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    let mut output = Vec::new();
    let mut buffer = vec![0; 1 << 16];
    while !output.ends_with(b"\n3000000\n") {
        let length = stdout.read(&mut buffer).unwrap();
        assert!(length > 0);
        output.extend_from_slice(&buffer[..length]);
    }
    let elapsed = begin.elapsed();
    database.roll_back().unwrap();
    assert_eq!(output.len(), 22_888_896);
    // Waiting for the store at the start of the run has used up a part of the time already.
    assert!(elapsed >= Duration::from_millis(250), "{elapsed:?}");
    assert!(elapsed < Duration::from_millis(2_500), "{elapsed:?}");
    let output = child.wait_with_output().unwrap();
    let reason = "another program locked the store for more than 500 ms";
    let warning = format!("logrun: warning: record 1 is incomplete: {reason}\n");
    assert_eq!(text(&output.stderr), warning);
    assert_eq!(output.status.code(), Some(4));
    // The first repeated attempt comes after a second, while the command still sleeps.
    assert_eq!(place.record().recording, "incomplete");
    assert!(place.record().outcome.is_null());
}

/// Goal: a store that is deleted during a run is noticed. Method: delete it between two outputs.
#[test]
fn a_deleted_store_is_reported() {
    let place = Place::new("deleted");
    require("bash");
    let mut child = start(&mut place.logrun(&["bash", "-c", "echo 1; read line; exit 4"]));
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    stdout.read_line(&mut String::new()).unwrap();
    std::fs::remove_dir_all(place.store_path().parent().unwrap()).unwrap();
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    let output = child.wait_with_output().unwrap();
    let reason = "another program changed or deleted the record";
    let warning = format!("logrun: warning: record 1 is incomplete: {reason}\n");
    assert_eq!(text(&output.stderr), warning);
    assert_eq!(output.status.code(), Some(4));
}

/// Goal: scenario 3: runs that start together are all recorded, also when there is no store yet.
/// Method: start 100 runs at once and count complete records.
#[test]
fn a_hundred_runs_at_once_are_recorded() {
    let place = Place::new("hundred");
    let runs: Vec<Child> =
        (0..100).map(|number| start(&mut place.logrun(&["echo", &number.to_string()]))).collect();
    for run in runs {
        let output = run.wait_with_output().unwrap();
        assert_eq!(text(&output.stderr), "");
        assert_eq!(output.status.code(), Some(0));
    }
    assert_eq!(place.number("SELECT count(*) FROM runs WHERE recording = 'complete'"), 100);
    let query = "SELECT count(DISTINCT bytes) FROM run_output";
    assert_eq!(place.number(query), 100);
}

/// Goal: suspending works while the store is locked, within the time limit. Method: lock the store,
/// press Ctrl-Z in a shell, and continue the run afterwards.
#[test]
fn suspending_does_not_wait_for_a_locked_store() {
    let place = Place::in_memory("suspend-locked");
    // The quotes keep the typed command itself from looking like its output.
    let command = "sh -c 'echo rea\"\"dy; sleep 3; echo mo\"\"re; exit 4'";
    let mut user = User::start_in_shell(&place, command);
    user.wait_for("ready");
    let database = place.database(Access::ReadAndWrite);
    database.begin().unwrap();
    let start = Instant::now();
    user.press(b"\x1a");
    user.wait_for("Stopped");
    assert!(start.elapsed() < Duration::from_millis(5_500));
    database.roll_back().unwrap();
    user.press(b"fg\n");
    user.wait_for("more");
    user.wait_for("<4>");
    user.press(b"exit\n");
    user.end();
    assert_eq!(place.records().len(), 1);
}

/// Goal: SC-007: after the tool is killed, everything that was forwarded more than a second before
/// is in the store, and the store works. Method: feed 50 runs with a line every 10 ms, kill their
/// tools at 50 different moments, and compare. Half of the runs keep only a last part.
/// The store is in memory, because the promise only holds while the disk keeps up.
#[test]
fn killed_tools_lose_at_most_a_second() {
    const TRIALS: usize = 50;
    let place = Place::in_memory("killed-tools");
    run(&mut place.logrun(&["true"]));
    std::thread::scope(|scope| {
        for trial in 0..TRIALS {
            let place = &place;
            scope.spawn(move || {
                let mut command = place.logrun(&["cat"]);
                if trial % 2 == 1 {
                    command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "0");
                }
                kill_after(&mut command, Duration::from_millis(1_050 + 30 * trial as u64), place);
            });
        }
    });
    let unfinished = "SELECT count(*) FROM runs WHERE recording = 'unfinished' AND outcome IS NULL";
    assert_eq!(place.number(unfinished), i64::try_from(TRIALS).unwrap());
    assert_eq!(place.query("PRAGMA integrity_check", &[])[0][0].text(), "ok");
    run(&mut place.logrun(&["true"]));
    assert_eq!(place.records().last().unwrap().recording, "complete");
}

fn kill_after(command: &mut Command, duration: Duration, place: &Place) {
    let mut tool = start(command);
    let mut stdin = tool.stdin.take().unwrap();
    let mut stdout = BufReader::new(tool.stdout.take().unwrap());
    let name = tool.id();
    let begin = Instant::now();
    let mut forwarded = Vec::new();
    let mut number = 0;
    while begin.elapsed() < duration {
        let line = format!("run {name} line {number}\n");
        stdin.write_all(line.as_bytes()).unwrap();
        let mut answer = String::new();
        stdout.read_line(&mut answer).unwrap();
        assert_eq!(answer, line);
        forwarded.push((begin.elapsed(), line));
        number += 1;
        std::thread::sleep(Duration::from_millis(10));
    }
    let killed = begin.elapsed();
    tool.kill().unwrap();
    tool.wait().unwrap();
    let marker = format!("run {name} line 0\n");
    let query = "SELECT run_id FROM run_output WHERE offset_bytes = 0
        AND CAST(substr(bytes, 1, 40) AS TEXT) LIKE ?";
    let pattern = marker.clone() + "%";
    let value = logrun::platform::database::Value::Text(&pattern);
    let run_id = place.query(query, &[value])[0][0].number();
    let stored = text(&place.output(run_id, 1));
    let all: String = forwarded.iter().map(|(_, line)| &line[..]).collect();
    assert!(all.starts_with(&stored), "only what the command wrote");
    let safe: usize = forwarded
        .iter()
        .take_while(|(time, _)| *time + Duration::from_secs(1) < killed)
        .map(|(_, line)| line.len())
        .sum();
    let gaps = forwarded.windows(2).map(|pair| pair[1].0 - pair[0].0).max();
    let last = forwarded.iter().take_while(|(_, line)| stored.contains(&line[..])).last();
    assert!(
        stored.len() >= safe,
        "{} of {safe} bytes after {killed:?}; saved until {:?}, longest gap {gaps:?}",
        stored.len(),
        last.map(|(time, _)| *time)
    );
}

/// Runs a command whose stderr is a pipe that nobody reads, with room for so many bytes. Returns what
/// it wrote there. Messages may wait for a limited time, and there must not be more of them than told.
fn run_with_full_stderr(mut command: Command, room: usize, messages: u32) -> (ExitStatus, String) {
    let (mut reader, mut writer) = std::io::pipe().unwrap();
    let filling = vec![b'.'; (64 << 10) - room];
    writer.write_all(&filling).unwrap();
    let mut child = command.stderr(writer).spawn().unwrap();
    drop(command);
    let limit = messages * Duration::from_millis(limits::MESSAGE_WAIT_MS_MAX);
    let started = Instant::now();
    let mut ended = child.try_wait().unwrap();
    while ended.is_none() && started.elapsed() < limit + Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
        ended = child.try_wait().unwrap();
    }
    if ended.is_none() {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    let mut stderr = Vec::new();
    reader.read_to_end(&mut stderr).unwrap();
    let status = ended.expect("the tool waits for a reader without limit");
    (status, text(stderr.strip_prefix(&filling[..]).unwrap()))
}

/// Goal: a warning that nobody can receive is dropped, and the command is not held up for long
/// (001/FR-010 and its limits). Method: a store that cannot be created, and a stderr that is full or
/// has room for one message. The output of the command and its status arrive in both cases.
#[test]
fn a_full_stderr_holds_nothing_up_for_long() {
    let place = Place::new("stderr-full");
    for room in [4 << 10, 0] {
        let mut command = place.logrun(&["sh", "-c", "exit 7"]);
        command.env("LOGRUN_STORE_PATH", "/proc/none/store.db");
        let (status, stderr) = run_with_full_stderr(command, room, 1);
        assert_eq!(status.code(), Some(7), "{room}");
        assert_eq!(stderr.starts_with(NOT_RECORDED), room > 0, "{stderr}");
        assert_eq!(stderr.lines().count(), usize::from(room > 0), "{stderr}");
    }
}

/// Tests with injected faults: calls of the tool that fail at a chosen moment.
#[cfg(feature = "fault_injection")]
mod injected {
    use super::common::Earlier;
    use super::*;
    use common::{SIGNALS_SCRIPT, exists, hearing_until, wait_until};
    use logrun::platform::command::send_signal;
    use std::ffi::OsStr;
    use std::os::unix::process::ExitStatusExt;
    use std::path::PathBuf;

    /// More calls of one kind than a short run makes.
    const CALLS_MAX: u32 = 60;

    /// Looking up Git information needs calls of its own, which would change the count of the others.
    /// Their failures have tests of their own.
    const NO_GIT: (&str, &str) = ("LOGRUN_GIT_WAIT_MS_MAX", "0");

    fn with_fault(place: &Place, fault: &str) -> Output {
        run(place.logrun(&COMMAND).env("LOGRUN_FAULT", fault).env(NO_GIT.0, NO_GIT.1))
    }

    /// Goal: SC-006 for every single call: whichever one fails, the command is not affected, and
    /// there is a complete record or exactly one warning. Method: let the first, second, third...
    /// call of each kind fail, until all calls of a normal run have failed once. `PATH` has two
    /// folders with `sh` on every system, so that the command is found even if one lookup fails.
    #[test]
    fn every_failure_is_harmless_and_reported() {
        let cases = [
            ("begin", 13),
            ("begin", 10),
            ("checkpoint", 1034),
            ("commit", 13),
            ("commit", 1034),
            ("directory", libc::EACCES),
            ("link", libc::EPERM),
            ("lock", libc::ENOLCK),
            ("open", libc::EMFILE),
            ("step", 13),
            ("step", 11),
            ("step", 7),
            ("sync", libc::EIO),
            ("control", libc::EIO),
            ("signals", libc::EMFILE),
        ];
        std::thread::scope(|scope| {
            for (kind, code) in cases {
                scope.spawn(move || {
                    let place = Place::new(&format!("every-{kind}-{code}"));
                    let folders = [folder_with_shell(&place, "a"), folder_with_shell(&place, "b")];
                    let folders = std::env::join_paths(folders).unwrap();
                    // Existing stores, new ones and those of earlier versions take different paths.
                    for state in [
                        StoreState::New,
                        StoreState::Earlier(Earlier::WithoutGit),
                        StoreState::Earlier(Earlier::WithGit),
                        StoreState::Existing,
                    ] {
                        sweep(&place, &folders, kind, code, state);
                    }
                });
            }
        });
    }

    /// Creates a folder that contains only the shell.
    fn folder_with_shell(place: &Place, name: &str) -> PathBuf {
        let folder = place.directory.join(name);
        std::fs::create_dir(&folder).unwrap();
        std::os::unix::fs::symlink("/bin/sh", folder.join("sh")).unwrap();
        folder
    }

    /// What each run of a sweep finds.
    #[derive(Clone, Copy, Eq, PartialEq)]
    enum StoreState {
        New,
        /// Without the tables that this version did not know.
        Earlier(Earlier),
        Existing,
    }

    fn sweep(place: &Place, folders: &OsStr, kind: &str, code: i32, state: StoreState) {
        let is_new = state == StoreState::New;
        let mut quiet = 0;
        for number in 1..CALLS_MAX {
            if is_new {
                let _ = std::fs::remove_dir_all(place.store_path().parent().unwrap());
            }
            let fault = format!("{kind}:{number}:{code}");
            let count = || match place.store_path().exists() {
                true => place.number("SELECT count(*) FROM runs WHERE recording = 'complete'"),
                false => 0,
            };
            if let StoreState::Earlier(version) = state {
                place.execute(version.undo());
            }
            let before = if is_new { 0 } else { count() };
            // The environment is one more value that has to be stored completely or not at all.
            let words = [&["--record-env"], &COMMAND[..]].concat();
            let mut command = place.logrun_in_small_environment(&words);
            command.env("PATH", folders).env(NO_GIT.0, NO_GIT.1);
            let output = run(command.env("LOGRUN_FAULT", &fault));
            let warnings = warnings(&output);
            assert!(warnings.len() <= 1, "{fault}: {warnings:?}");
            if warnings.is_empty() {
                assert_eq!(count(), before + 1, "{fault}: no record and no warning");
                let rows = "SELECT count(*) FROM run_git JOIN run_environment USING (run_id)
                    WHERE run_id = (SELECT max(run_id) FROM runs)
                        AND json_extract(variables, '$.LOGRUN_FAULT') IS NOT NULL";
                assert_eq!(place.number(rows), 1, "{fault}: no Git information or environment");
                quiet += 1;
            }
            // After several runs without an effect, there are no more calls of this kind.
            if quiet == 4 {
                return;
            }
        }
        panic!("{kind} has more than {CALLS_MAX} calls");
    }

    /// Goal: 004/FR-007: if the system refuses what the lookup needs, the record says so, and there
    /// is no message. Method: let the calls fail that only the lookup makes, and its own pipe.
    #[test]
    fn a_refused_lookup_is_recorded_as_such() {
        let place = Place::new("lookup-refused");
        let repository = Repository::new(&place, "repository");
        for fault in ["fork:1:11", "rule:1:22", "rule:2:22", "pipe:1:24"] {
            let mut command = repository.logrun(&COMMAND);
            command.env("LOGRUN_GIT_WAIT_MS_MAX", "10000");
            let output = run(command.env("LOGRUN_FAULT", fault));
            assert_eq!(warnings(&output), [""; 0], "{fault}");
            let record = place.last_git_record();
            assert_eq!(record.lookup, "incomplete", "{fault}");
            assert_eq!(record.problem.as_deref(), Some("the system does not allow it"), "{fault}");
            assert_eq!((record.commit, record.modified, record.untracked), (None, None, None));
            assert_eq!(place.records().pop().unwrap().recording, "complete", "{fault}");
        }
    }

    /// Goal: the same for every call that the tool and its helper make during the lookup: the
    /// command is not affected, and the record never says something wrong about the repository.
    /// Method: let the first, second, third... call of each kind fail, as above, up to the last one
    /// of the lookup. The helper counts on from the same number as the tool, so that some faults hit
    /// both. Only the first three reads belong to the lookup for certain, one for each message and
    /// one for the end. Later ones are those of pipes inside the tool, which never fail in reality.
    /// The shell and Git are in two folders, so that they are found even if one search fails.
    #[test]
    fn every_failure_during_the_lookup_is_harmless() {
        let cases = [
            ("control", libc::EIO, 40),
            ("fork", libc::EAGAIN, 5),
            ("open", libc::EMFILE, 5),
            ("pipe", libc::EMFILE, 10),
            ("poll", libc::EINVAL, 8),
            ("read", libc::EIO, 3),
            ("rule", libc::EINVAL, 5),
        ];
        std::thread::scope(|scope| {
            for (kind, code, calls) in cases {
                scope.spawn(move || sweep_lookup(kind, code, calls));
            }
        });
    }

    fn sweep_lookup(kind: &str, code: i32, calls: u32) {
        const EXPECTED: [&str; 3] =
            ["the system does not allow it", "git failed", "the lookup ended unexpectedly"];
        let place = Place::new(&format!("lookup-{kind}"));
        let repository = Repository::new(&place, "repository");
        let folders = std::env::var("PATH").unwrap();
        let second = folder_with_shell(&place, "second");
        let git = std::env::split_paths(&folders).map(|folder| folder.join("git"));
        let git = git.into_iter().find(|path| path.exists()).unwrap();
        std::os::unix::fs::symlink(git, second.join("git")).unwrap();
        let folders = format!("{folders}:{}", second.display());
        let mut effects = 0;
        for number in 1..=calls {
            let fault = format!("{kind}:{number}:{code}");
            let mut command = repository.logrun(&COMMAND);
            command.env("LOGRUN_GIT_WAIT_MS_MAX", "10000").env("PATH", &folders);
            let output = run(command.env("LOGRUN_FAULT", &fault));
            assert_eq!(output.status.code(), Some(4), "{fault}: {output:?}");
            let warnings = warnings(&output);
            assert!(warnings.len() <= 1, "{fault}: {warnings:?}");
            if !warnings.is_empty() {
                effects += 1;
                continue;
            }
            let record = place.last_git_record();
            match record.problem.as_deref() {
                None => {
                    assert_eq!(record.lookup, "complete", "{fault}");
                    assert_eq!((record.modified, record.untracked), (Some(false), Some(false)));
                }
                Some(problem) => {
                    assert_eq!(record.lookup, "incomplete", "{fault}");
                    assert!(EXPECTED.contains(&problem), "{fault}: {problem}");
                    effects += 1;
                }
            }
        }
        assert!(effects > 0, "{kind}: no fault had an effect");
    }

    /// Goal: if the system does not know the command any more, the tool ends at once and says so,
    /// because it could never tell how the command ended. Method: let the first question fail.
    #[test]
    fn a_lost_command_ends_the_tool() {
        let place = Place::new("lost-command");
        let fault = format!("wait:1:{}", libc::ECHILD);
        let output = run(place.logrun(&COMMAND).env("LOGRUN_FAULT", fault));
        assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{output:?}");
        let message = "logrun: internal error: the command is lost: ";
        assert!(text(&output.stderr).contains(message), "{output:?}");
    }

    /// Goal: a program whose only folder cannot be searched is not found, as in a direct run, and
    /// that is recorded. Method: let the first, second, third... call that asks the system for
    /// something fail, with a single folder in `PATH`, until it is the search for the program.
    #[test]
    fn a_failed_search_means_not_found() {
        let place = Place::new("failed-search");
        let folder = folder_with_shell(&place, "only");
        for number in 1..CALLS_MAX {
            let fault = format!("control:{number}:{}", libc::EIO);
            let mut command = place.logrun(&COMMAND);
            command.env("PATH", &folder).env(NO_GIT.0, NO_GIT.1);
            let output = run(command.env("LOGRUN_FAULT", &fault));
            if output.status.code() != Some(127) {
                assert!(warnings(&output).len() <= 1, "{fault}");
                continue;
            }
            assert_eq!(text(&output.stderr), "logrun: sh: command not found\n");
            assert_eq!(text(&output.stdout), "");
            let record = place.records().pop().unwrap();
            assert_eq!(record.outcome.text(), "not_started");
            assert_eq!(record.recording, "complete");
            assert_eq!(record.command.text(), "sh");
            return;
        }
        panic!("none of the calls was the search");
    }

    /// Goal: a database error that lasts is reported once, and in plain words. Method: let all calls
    /// after the first record fail.
    #[test]
    fn lasting_failures_are_described() {
        let place = Place::new("lasting");
        for (fault, reason) in [
            ("commit:2+:13", "the disk is full"),
            ("commit:2+:11", "the store is damaged"),
            ("commit:2+:10", "disk I/O error (SQLite code 10)"),
            ("commit:2+:14", "the store cannot be opened or written"),
            ("commit:2+:7", "the database reached its memory limit"),
            ("commit:2+:1034", "the disk failed to save data"),
        ] {
            run(&mut place.logrun(&["true"]));
            let output = with_fault(&place, fault);
            let run_id = place.records().last().unwrap().run_id;
            let expected = format!("logrun: warning: record {run_id} is incomplete: {reason}");
            assert_eq!(warnings(&output), [expected]);
            assert_eq!(place.records().last().unwrap().recording, "unfinished");
        }
    }

    /// Goal: scenario 2: output that comes after a failure is still forwarded, and the record is
    /// marked. Method: let one commit fail in the middle of a long output.
    #[test]
    fn forwarding_goes_on_after_a_failure() {
        let place = Place::new("goes-on");
        let mut command = place.logrun(&["seq", "1", "2000000"]);
        let output = run(command.env("LOGRUN_FAULT", "commit:4:13"));
        let expected: String = (1..=2_000_000).map(|number| format!("{number}\n")).collect();
        assert!(text(&output.stdout) == expected);
        let warning = "logrun: warning: record 1 is incomplete: the disk is full\n";
        assert_eq!(text(&output.stderr), warning);
        let record = place.record();
        assert_eq!(record.recording, "incomplete");
        assert!(expected.as_bytes().starts_with(&place.output(1, 1)));
    }

    /// Goal: data that may not have reached the disk is never called complete. Method: let the
    /// first sync of a checkpoint fail, after a run with more output than the idle log may have.
    #[test]
    fn a_failed_sync_marks_the_record() {
        let place = Place::new("failed-sync");
        let mut command = place.logrun(&["seq", "1", "1000000"]);
        let output = run(command.env("LOGRUN_FAULT", "checkpoint:1:1034"));
        let warning = "logrun: warning: record 1 is incomplete: the disk failed to save data\n";
        assert_eq!(text(&output.stderr), warning);
        assert_eq!(output.status.code(), Some(0));
        let record = place.record();
        assert_eq!(record.recording, "incomplete");
        // On a busy computer the run lasts long enough to merge the log before the command ends.
        let is_end_known = !record.exit_code.is_null();
        assert!(!is_end_known || record.exit_code.number() == 0);
    }

    /// Goal: a sync that fails during the run ends the recording, but not the command. Method: let
    /// the command print more than 4 MiB and then wait until the record shows that the log could
    /// not be merged.
    #[test]
    fn a_failed_sync_during_the_run_does_not_stop_it() {
        let place = Place::in_memory("failed-sync-early");
        let script = "seq 1 1000000; until [ -e noticed ]; do sleep 0.01; done; echo end; exit 3";
        let mut command = place.logrun(&["sh", "-c", script]);
        command.env("LOGRUN_FAULT", "checkpoint:1:1034");
        let output = std::thread::scope(|scope| {
            scope.spawn(|| {
                let count = "SELECT count(*) FROM runs WHERE recording = 'incomplete'";
                wait_until("the failure", || {
                    place.store_path().exists() && place.number(count) == 1
                });
                std::fs::write(place.directory.join("noticed"), "").unwrap();
            });
            run(&mut command)
        });
        let warning = "logrun: warning: record 1 is incomplete: the disk failed to save data\n";
        assert_eq!(text(&output.stderr), warning);
        assert!(output.stdout.ends_with(b"1000000\nend\n"));
        assert_eq!(output.status.code(), Some(3));
        let record = place.record();
        assert_eq!(record.recording, "incomplete");
        assert!(record.exit_code.is_null(), "the end came after the failure");
    }

    /// Goal: a run whose output cannot be captured still runs, unrecorded. Method: let the calls
    /// fail that prepare capturing.
    #[test]
    fn commands_run_even_if_they_cannot_be_captured() {
        let place = Place::new("uncaptured");
        for fault in ["pipe:1:24", "pipe:2:24", "pipe:3:24", "pipe:4:24", "thread:1:11"] {
            let output = with_fault(&place, fault);
            assert_eq!(text(&output.stdout), "out\n");
            assert_eq!(output.status.code(), Some(4));
            let stderr = text(&output.stderr);
            let (warning, rest) = stderr.split_once('\n').unwrap();
            assert!(warning.starts_with(NOT_CAPTURED), "{stderr}");
            assert_eq!(rest, "err\n");
        }
        let mut command = place.logrun(&["sh", "-c", "kill -TERM $$"]);
        let output = run(command.env("LOGRUN_FAULT", "pipe:1:24").env(NO_GIT.0, NO_GIT.1));
        assert_eq!(output.status.signal(), Some(libc::SIGTERM));
        let mut command = place.logrun(&["missing"]);
        let output = run(command.env("LOGRUN_FAULT", "pipe:1:24").env(NO_GIT.0, NO_GIT.1));
        assert_eq!(output.status.code(), Some(127));
        assert!(text(&output.stderr).ends_with("logrun: missing: command not found\n"));
        assert!(!place.store_path().exists());
    }

    /// Goal: a program that cannot be started for lack of resources is reported as not started.
    /// Method: let the start fail.
    #[test]
    fn a_failed_start_is_recorded() {
        let place = Place::new("failed-start");
        let output = run(place.logrun(&COMMAND).env("LOGRUN_FAULT", "spawn:1:11"));
        assert_eq!(output.status.code(), Some(126));
        let record = place.record();
        assert_eq!(record.outcome.text(), "not_started");
        assert_eq!(record.recording, "complete");
        assert!(record.start_error.text().contains("Resource temporarily unavailable"));
    }

    /// Goal: interrupted and short-lived failures of waiting do not matter. Method: let some calls
    /// of `poll` fail.
    #[test]
    fn failed_waits_are_repeated() {
        let place = Place::new("failed-waits");
        for fault in ["poll:1:12", "poll:3:12,poll:4:11", "poll:2:4"] {
            assert_eq!(warnings(&with_fault(&place, fault)), [""; 0], "{fault}");
        }
        assert_eq!(place.records().len(), 3);
    }

    /// Whether the text after the first line lists the called functions, among them this one with its
    /// file and line. A build without additional checks has only the first line.
    fn check_called_functions(stderr: &str, function: &str) {
        let (first, list) = stderr.split_once('\n').unwrap();
        if !cfg!(debug_assertions) {
            assert_eq!(list, "", "{stderr}");
            return;
        }
        assert!(list.len() > 100 && list.len() <= limits::FAULT_TRACE_SIZE_BYTES_MAX, "{stderr}");
        let mut lines = list.lines().skip_while(|line| !line.ends_with(function));
        assert!(lines.next().is_some(), "{function} is missing: {stderr}");
        let place = lines.next().unwrap();
        assert!(place.contains("src/") && place.trim().starts_with("at "), "{place}");
        if first.contains("(src/report.rs:") {
            let line = first.rsplit_once(':').unwrap().1.trim_end_matches(')');
            assert!(place.contains(&format!("src/report.rs:{line}:")), "{place}, not {line}");
        }
    }

    /// Goal: a broken assumption stops the tool at once with a diagnostic that names the reason and
    /// its place in the code, and the store stays usable. A debug build also shows how the tool got
    /// there (007/FR-020). Method: let an assertion with values in its message fail in the main
    /// loop, and one before the memory of the message can be used, then use the store again.
    #[test]
    fn a_failed_assertion_stops_the_tool() {
        let place = Place::new("assertion");
        for (fault, reason, code_place, function) in [
            (
                "assertion:2:1",
                "a test asked for this failure",
                "(src/report.rs:",
                "logrun::report::check_injected_assertion",
            ),
            ("allocation:2:1", "memory was allocated after startup", "", "logrun::report::stop"),
        ] {
            let mut command = place.logrun(&["sleep", "0.1"]);
            let output = run(command.env("LOGRUN_FAULT", fault));
            assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{output:?}");
            let stderr = text(&output.stderr);
            assert!(stderr.starts_with("logrun: internal error: "), "{stderr}");
            assert!(stderr.contains(reason), "{stderr}");
            assert!(stderr.lines().next().unwrap().contains(code_place), "{stderr}");
            check_called_functions(&stderr, function);
        }
        assert_eq!(warnings(&run(&mut place.logrun(&COMMAND))), [""; 0]);
        assert_eq!(place.records().last().unwrap().recording, "complete");
    }

    /// Goal: 008/FR-007: a signal that the tool or the system raises because of a fault in the tool
    /// ends it at once, and the command is not told. Method: let the tool read from an address
    /// where there is no memory, and an assertion fail, while a command reports its signals. A
    /// second process of the command writes all the time, so that the fault comes some time after
    /// the start. A limit of one byte keeps the system from creating a crash dump.
    #[test]
    fn an_assertion_or_a_crash_is_not_passed_on() {
        let place = Place::new("own-fault");
        require("prlimit");
        let hear = [hearing_until(libc::SIGUSR1), vec![libc::SIGCHLD.to_string()]].concat();
        for (fault, signal) in [("crash:300:1", libc::SIGSEGV), ("assertion:300:1", libc::SIGABRT)]
        {
            let log = place.directory.join(fault);
            let script = format!(
                "(while echo x; do sleep 0.001; done) & exec {} >'{}'",
                hear.join(" "),
                log.display()
            );
            let words =
                ["prlimit --core=1 --pid $$; exec \"$@\"", "sh", LOGRUN, "sh", "-c", &script];
            let mut command = place.command("sh");
            command.arg("-c").args(words).env("LOGRUN_FAULT", fault);
            let output = run(&mut command);
            assert_eq!(output.status.signal(), Some(signal), "{output:?}");
            let is_reported = text(&output.stderr).starts_with("logrun: internal error: ");
            assert_eq!(is_reported, signal == libc::SIGABRT, "{output:?}");
            let report = || std::fs::read_to_string(&log).unwrap();
            let command: i32 = report().lines().next().unwrap()[6..].parse().unwrap();
            send_signal(command, libc::SIGUSR1).unwrap();
            wait_until("the end of the command", || !exists(command));
            let own = std::process::id();
            assert_eq!(report(), format!("ready {command}\nsignal 10 0 {own}\n"));
            assert_eq!(place.records().last().unwrap().recording, "unfinished");
        }
    }

    /// Goal: 008/R11: if blocked signals cannot be received, the command runs without a record, with
    /// one warning and with the signals that were blocked and ignored at the start. Method: let the
    /// command show them, with all signals blocked and ignored, directly and through the tool.
    #[test]
    fn without_a_descriptor_for_signals_nothing_is_recorded() {
        let place = Place::new("no-signals");
        let show = ["grep", "-E", "^Sig(Blk|Ign)", "/proc/self/status"];
        let restricted = |words: &[&str]| {
            let mut command = place.command("perl");
            // In this order, because Perl changes a few actions when it starts.
            command.args([SIGNALS_SCRIPT, "block", "perl", SIGNALS_SCRIPT, "ignore"]).args(words);
            command
        };
        let direct = run(&mut restricted(&show));
        assert!(text(&direct.stdout).starts_with("SigBlk:\tfffffffffffbfeff\nSigIgn:\tffff"));
        let mut command = restricted(&[&[LOGRUN, "--no-git"], &show[..]].concat());
        let output = run(command.env("LOGRUN_FAULT", "signals:1:24"));
        assert_eq!(output.stdout, direct.stdout, "{output:?}");
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(text(&output.stderr), format!("{NOT_CAPTURED}No file descriptors available\n"));
        assert!(!place.store_path().exists());
    }

    /// Goal: nobody has to read the message about a fault for the tool to end (007/FR-020). Method:
    /// pipes that nobody reads. One has room for the first line but not for the list of functions,
    /// the other one for nothing. The end comes after the time that a message may wait.
    #[test]
    fn an_assertion_does_not_wait_for_a_reader() {
        let place = Place::new("assertion-unread");
        for room in [4 << 10, 0] {
            let mut command = place.logrun(&["sleep", "0.1"]);
            command.env("LOGRUN_FAULT", "assertion:2:1");
            let (status, stderr) = run_with_full_stderr(command, room, 2);
            assert_eq!(status.signal(), Some(libc::SIGABRT), "{room}");
            assert_eq!(stderr.is_empty(), room == 0, "{stderr}");
            if room > 0 {
                assert!(stderr.starts_with("logrun: internal error: "), "{stderr}");
                assert!(stderr.lines().next().unwrap().ends_with(')'), "{stderr}");
            }
        }
    }

    /// Goal: a repeated attempt marks the record once the store works again. Method: let the first
    /// attempts fail in a run that goes on for two seconds.
    #[test]
    fn marking_a_record_is_tried_again() {
        let place = Place::in_memory("marking");
        let script = "echo out; echo err >&2; sleep 4; exit 4";
        let mut command = place.logrun(&["sh", "-c", script]);
        let mut child = start(command.env("LOGRUN_FAULT", "commit:2:13,commit:3:13"));
        wait_until("a record", || place.store_path().exists() && place.records().len() == 1);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(place.record().recording, "unfinished");
        wait_until("the second attempt", || place.record().recording == "incomplete");
        assert_eq!(wait(&mut child).code(), Some(4));
    }
}
