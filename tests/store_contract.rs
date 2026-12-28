//! Stories 1 and 4: what the store contains, and how to look it up with the documented queries.

mod common;

use common::{Field, LOGRUN, Place, Repository, run, text, wait};
use logrun::platform::database::Value;
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

const CONTRACT: &str = include_str!("../specs/001-command-capture/contracts/store.sql");
const GIT_CONTRACT: &str =
    include_str!("../specs/004-git-commit-history/contracts/git-information.md");
const QUICKSTART: &str = include_str!("../specs/001-command-capture/quickstart.md");
const README: &str = include_str!("../README.md");

fn now_us() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(now.as_micros()).unwrap()
}

/// Goal: the store has exactly the documented layout. Method: compare the contract with the text in
/// the program, and with the tables and options of a new store.
#[test]
fn new_stores_follow_the_contract() {
    assert_eq!(logrun::store::LAYOUT, CONTRACT);
    let place = Place::new("layout");
    run(&mut place.logrun(&["true"]));
    let query = "SELECT name, sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE
        'sqlite_%' ORDER BY rowid";
    let tables = place.query(query, &[]);
    let names: Vec<&str> = tables.iter().map(|row| row[0].text()).collect();
    assert_eq!(names, ["runs", "run_arguments", "run_output", "run_git"]);
    for table in &tables {
        assert!(CONTRACT.contains(table[1].text()), "{table:?}");
    }
    let options = [
        ("page_size", 16384),
        ("auto_vacuum", 2),
        ("application_id", 1280264018),
        ("user_version", 1),
    ];
    for (option, value) in options {
        assert_eq!(place.number(&format!("PRAGMA {option}")), value, "{option}");
    }
    assert_eq!(place.query("PRAGMA journal_mode", &[])[0][0].text(), "wal");
    assert_eq!(place.query("PRAGMA integrity_check", &[])[0][0].text(), "ok");
}

/// Goal: 004/FR-013: a store of an earlier version gets the table for Git information on its next
/// use, exactly as in a new store, and keeps its layout version and its runs. Method: create a
/// store with the earlier layout and a run, use it twice, and compare everything with a new store.
#[test]
fn earlier_stores_get_the_table_for_git_information() {
    let place = Place::new("earlier");
    place.create_earlier_store(
        "INSERT INTO runs (command, started_at_us, recording) VALUES ('old', 7, 'complete')",
    );
    let new = Place::new("earlier-compared");
    for place in [&place, &place, &new] {
        assert!(run(&mut place.logrun(&["true"])).stderr.is_empty());
    }
    let schema = "SELECT type, name, sql FROM sqlite_schema ORDER BY rowid";
    assert_eq!(place.query(schema, &[]), new.query(schema, &[]));
    assert_eq!(place.number("PRAGMA user_version"), 1);
    assert_eq!(place.records().len(), 3);
    assert_eq!(place.records()[0].command.text(), "old");
    let with_information = place.query("SELECT run_id FROM run_git ORDER BY run_id", &[]);
    assert_eq!(with_information, [[Field::Number(2)], [Field::Number(3)]]);
}

/// Goal: 004/FR-012: Git information goes together with its run. Method: record runs with output up
/// to the size limit of the store, and compare the runs in both tables.
#[test]
fn git_information_is_deleted_with_its_run() {
    let place = Place::new("git-deleted");
    for _ in 0..12 {
        let mut command = place.logrun(&["head", "-c", "8M", "/dev/zero"]);
        command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "8").env("LOGRUN_TAIL_SIZE_MIB_MAX", "0");
        // The run may wait for the disk as long as it needs.
        command.env("LOGRUN_STORAGE_WAIT_MS_MAX", "60000");
        let output = run(command.env("LOGRUN_STORE_SIZE_MIB_MAX", "80"));
        assert_eq!(text(&output.stderr), "");
    }
    let runs = place.query("SELECT run_id FROM runs ORDER BY run_id", &[]);
    assert!(runs.len() < 12, "old runs have been deleted");
    assert!(!runs.is_empty());
    assert_eq!(place.query("SELECT run_id FROM run_git ORDER BY run_id", &[]), runs);
}

/// Goal: FR-008 to FR-012 for a command that ran. Method: compare every field of the record with
/// what the test knows about the run.
#[test]
fn records_describe_the_run() {
    let place = Place::new("fields");
    let before_us = now_us();
    let script = "echo out; sleep 0.1; printf err >&2; sleep 0.1; exit 3";
    let output = run(&mut place.logrun(&["sh", "-c", script, ""]));
    let after_us = now_us();
    assert_eq!(output.status.code(), Some(3));
    let record = place.record();
    record.assert_exited(3);
    assert_eq!(record.command, Field::Text("sh".to_owned()));
    let arguments = ["-c", script, ""].map(|argument| Field::Text(argument.to_owned()));
    assert_eq!(record.arguments, arguments);
    assert!(record.program_path.text().ends_with("/sh"));
    assert!(record.program_path.text().starts_with('/'));
    assert_eq!(record.working_directory.text(), place.directory.to_str().unwrap());
    assert!(record.started_at_us >= before_us);
    assert!(record.duration_us.number() >= 200_000);
    assert!(record.started_at_us + record.duration_us.number() <= after_us);
    assert!(record.signal_name.is_null());
    assert!(record.start_error.is_null());
    assert_eq!(record.sizes, [4, 3]);
    assert_eq!(record.gaps, [0, 0]);
    let (stdout, stderr) = (place.segments(1, 1), place.segments(1, 2));
    assert_eq!((stdout.len(), stderr.len()), (1, 1));
    assert_eq!((stdout[0].offset, stdout[0].order), (0, 0));
    assert_eq!((stderr[0].offset, stderr[0].order), (0, 4));
    assert_eq!((&stdout[0].bytes[..], &stderr[0].bytes[..]), (&b"out\n"[..], &b"err"[..]));
    assert!(stdout[0].arrived_us < 100_000);
    assert!(stderr[0].arrived_us >= 100_000);
}

/// Goal: FR-011 for a command that did not run. Method: look at every field of its record.
#[test]
fn records_describe_commands_that_did_not_start() {
    let place = Place::new("not-started");
    run(&mut place.logrun(&["no-such-command", "-x"]));
    let record = place.record();
    assert_eq!(record.recording, "complete");
    assert_eq!(record.outcome.text(), "not_started");
    assert_eq!(record.exit_code.number(), 127);
    assert_eq!(record.start_error.text(), "command not found");
    assert_eq!(record.command.text(), "no-such-command");
    assert_eq!(record.arguments, [Field::Text("-x".to_owned())]);
    assert!(record.program_path.is_null());
    assert!(record.duration_us.is_null());
    assert!(record.signal_number.is_null());
    assert_eq!((record.sizes, record.gaps), ([0, 0], [0, 0]));
}

/// Goal: names and arguments are stored exactly, as text where possible. Method: use arguments with
/// unusual bytes, and compare values and types.
#[test]
fn unusual_arguments_are_stored_exactly() {
    let place = Place::new("arguments");
    let arguments: [&[u8]; 6] =
        [b"true", b"", b"\xff\xfe", b"line\nbreak", "é漢".as_bytes(), b"'\""];
    run(&mut place.logrun(&arguments.map(OsStr::from_bytes)));
    let record = place.record();
    let expected = [
        Field::Text(String::new()),
        Field::Blob(b"\xff\xfe".to_vec()),
        Field::Text("line\nbreak".to_owned()),
        Field::Text("é漢".to_owned()),
        Field::Text("'\"".to_owned()),
    ];
    assert_eq!(record.arguments, expected);
}

/// Goal: FR-014, the record exists before any output is seen, and output is stored while the
/// command still runs (FR-015). Method: read the first line of a command that then waits, and look
/// at the store; one second later, the line must be there too.
#[test]
fn records_exist_before_output_is_forwarded() {
    let place = Place::new("early-record");
    let mut command = place.logrun(&["sh", "-c", "echo first; read line; echo $line"]);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut first = [0; 6];
    stdout.read_exact(&mut first).unwrap();
    let record = place.record();
    assert_eq!(record.recording, "unfinished");
    assert!(record.outcome.is_null());
    assert!(record.duration_us.is_null());
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(place.output(1, 1), b"first\n");
    assert_eq!(place.record().sizes, [6, 0]);
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"second\n").unwrap();
    assert_eq!(wait(&mut child).code(), Some(0));
    assert_eq!(place.output(1, 1), b"first\nsecond\n");
}

/// The statements that a document prints.
fn statements(document: &str) -> Vec<String> {
    let blocks = document.split("```sql\n").skip(1);
    blocks.map(|block| block.split("```").next().unwrap().trim().to_owned()).collect()
}

/// The queries for users, as printed in the quickstart and in the README.
fn documented_queries() -> [String; 2] {
    let in_quickstart = statements(QUICKSTART);
    assert_eq!(statements(README)[..2], in_quickstart);
    in_quickstart.try_into().unwrap()
}

/// Goal: the remaining statements in the README work: listing arguments and deleting a run. Method:
/// run them as printed, for a store whose run 42 exists.
#[test]
fn statements_in_the_readme_work() {
    let place = Place::new("readme");
    run(&mut place.logrun(&["echo", "one"]));
    place.execute("UPDATE sqlite_sequence SET seq = 41 WHERE name = 'runs'");
    run(&mut place.logrun(&["echo", "two", "three"]));
    let statements = statements(README);
    let arguments = place.query(statements[2].trim_end_matches(';'), &[]);
    assert_eq!(arguments.len(), 2);
    assert_eq!(arguments[1][1].text(), "three");
    assert!(place.git_record(42).is_some());
    place.execute(&statements[5]);
    assert_eq!(place.record().run_id, 1);
    for table in ["run_output", "run_arguments", "run_git"] {
        let count = format!("SELECT count(*) FROM {table} WHERE run_id = 42");
        assert_eq!(place.number(&count), 0, "{table}");
    }
    assert_eq!(statements.len(), 6, "every statement is covered");
}

/// Goal: 004/FR-012: runs can be found by their commit and by the state of the files, and unknown
/// is never shown as unchanged. Method: runs on three commits with different states, one of them
/// with a damaged index, and the queries from the README, which are those of the contract.
#[test]
fn runs_are_found_by_commit_with_the_documented_queries() {
    let place = Place::new("find-commit");
    let repository = Repository::new(&place, "repository");
    let record = |status: &str| {
        run(&mut repository.logrun(&["sh", "-c", status]));
    };
    record("exit 0"); // Run 1, on the first commit.
    repository.write("file", "changed");
    record("exit 2");
    repository.commit("second");
    let commit = repository.git(&["rev-parse", "HEAD"]);
    record("exit 1"); // Run 3, on the second commit.
    repository.write("new", "new");
    record("exit 1");
    let index = std::fs::read(repository.directory.join(".git/index")).unwrap();
    repository.write(".git/index", "damaged");
    record("exit 1");
    std::fs::write(repository.directory.join(".git/index"), index).unwrap();
    repository.commit("third");
    record("exit 0"); // Run 6, on the third commit.
    assert_eq!(place.git_record(5).unwrap().problem.as_deref(), Some("git failed"));

    let queries = &statements(README)[3..5];
    let in_contract = statements(GIT_CONTRACT);
    assert_eq!(*queries, in_contract[in_contract.len() - 2..]);
    let of_commit = queries[0].replace("4a4afad", &commit[..7]);
    let rows = place.query(&of_commit, &[]);
    let found: Vec<i64> = rows.iter().map(|row| row[0].number()).collect();
    assert_eq!(found, [3, 4, 5]);
    assert_eq!(
        rows[1][3..],
        [Field::Number(0), Field::Number(1), rows[1][5].clone(), Field::Number(1)]
    );
    assert!(rows[2][3].is_null());
    let rows = place.query(&queries[1].replace("'make'", "'sh'"), &[]);
    let found: Vec<i64> = rows.iter().map(|row| row[0].number()).collect();
    assert_eq!(found, [1, 3, 6], "only on unchanged code");
    assert_eq!((rows[1][1].text(), rows[1][3].number()), (commit.trim(), 1));

    let condition = "WHERE modified = 1 OR untracked = 1";
    assert!(README.contains(&format!("`{condition}`")));
    let rows = place.query(&format!("SELECT run_id FROM run_git {condition}"), &[]);
    assert_eq!(rows, [[Field::Number(2)], [Field::Number(4)]]);
}

/// Goal: users can look up every reason for unknown information. Method: compare the first column
/// of the table in the README with the one in the contract.
#[test]
fn the_readme_explains_every_reason() {
    let reasons = |document: &str| -> Vec<String> {
        let table = document.split("| `problem` | Meaning").nth(1).unwrap();
        let lines = table.lines().skip(2).take_while(|line| line.starts_with("| `"));
        lines.map(|line| line.split('`').nth(1).unwrap().to_owned()).collect()
    };
    assert_eq!(reasons(README), reasons(GIT_CONTRACT));
    assert_eq!(reasons(README).len(), 10);
}

/// Goal: Story 4, scenario 1: failed runs of one command can be found. Method: record runs with
/// different names, results and ages, and use the documented query.
#[test]
fn failed_runs_are_found_with_the_documented_query() {
    let place = Place::new("find-failed");
    run(&mut place.logrun(&["sh", "-c", "exit 2"]));
    run(&mut place.logrun(&["sh", "-c", "exit 0"]));
    run(&mut place.logrun(&["sh", "-c", "kill -TERM $$"]));
    run(&mut place.logrun(&["false"]));
    run(&mut place.logrun(&["sh", "-c", "exit 1"]));
    let day_us = 24 * 60 * 60 * 1_000_000_i64;
    place.execute(&format!(
        "UPDATE runs SET started_at_us = started_at_us - {day_us} - 1000000 WHERE run_id = 5"
    ));
    let query = documented_queries()[0].replace("'make'", "'sh'");
    let rows = place.query(&query, &[]);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!((rows[0][0].number(), rows[0][5].text()), (3, "SIGTERM"));
    assert_eq!((rows[1][0].number(), rows[1][4].number()), (1, 2));
}

/// Goal: Story 4, scenario 2: a stream can be extracted byte for byte. Method: record output with
/// every byte value and several segments, and use the documented query.
#[test]
fn output_is_extracted_with_the_documented_query() {
    let place = Place::new("extract");
    let expected: Vec<u8> = (0..200_000_u32).map(|index| (index * 7 % 256) as u8).collect();
    std::fs::write(place.directory.join("bytes"), &expected).unwrap();
    let output = run(&mut place.logrun(&["sh", "-c", "cat bytes; echo x >&2; cat bytes >&2"]));
    assert_eq!(output.stdout, expected);
    let query = documented_queries()[1].replace("42", "1");
    assert!(place.query(&query, &[])[0][0].bytes() == expected);
    let query = query.replace("stream = 1", "stream = 2");
    let stderr = place.query(&query, &[]);
    assert_eq!(stderr[0][0].bytes()[..2], *b"x\n");
    assert!(stderr[0][0].bytes()[2..] == expected);
}

/// Goal: Story 4, scenario 3: a cut record shows its beginning, its end and what is missing.
/// Method: record 5 MiB of numbered lines with room for 1 MiB at each end.
#[test]
fn cut_records_keep_both_ends() {
    let place = Place::new("cut");
    let mut command = place.logrun(&["seq", "-w", "1", "655360"]);
    let output = run(command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "1"));
    let size = output.stdout.len();
    assert_eq!(size, 655_360 * 7);
    let record = place.record();
    assert_eq!(record.recording, "cut");
    assert_eq!(record.outcome.text(), "exited");
    assert_eq!(record.sizes, [i64::try_from(size).unwrap(), 0]);
    assert_eq!(record.gaps, [record.sizes[0] - (2 << 20), 0]);
    let stored = place.output(1, 1);
    assert_eq!(stored.len(), 2 << 20);
    assert!(stored[..1 << 20] == output.stdout[..1 << 20]);
    assert!(stored[1 << 20..] == output.stdout[size - (1 << 20)..]);
    let after_gap = "SELECT offset_bytes FROM run_output WHERE run_id = ? AND offset_bytes >= ?
        ORDER BY offset_bytes LIMIT 1";
    let values = [Value::Integer(1), Value::Integer(1 << 20)];
    let start = place.query(after_gap, &values)[0][0].number();
    assert_eq!(start, record.sizes[0] - (1 << 20));
    let last = place.segments(1, 1).pop().unwrap();
    assert_eq!(last.offset + i64::try_from(last.bytes.len()).unwrap(), record.sizes[0]);
    assert!(last.order >= last.offset);
}

/// Goal: order and time of output can be reconstructed. Method: write to both streams in turn with
/// pauses, and sort the segments by their order. The store exists already and is in memory, because
/// output that has to wait for the disk loses its order across the streams.
#[test]
fn arrival_order_covers_both_streams() {
    let place = Place::in_memory("order");
    run(&mut place.logrun(&["true"]));
    let script = "for i in 1 2 3; do echo o$i; sleep 0.1; echo e$i >&2; sleep 0.1; done";
    let output = run(&mut place.logrun(&["sh", "-c", script]));
    assert_eq!(text(&output.stderr), "e1\ne2\ne3\n");
    let query = "SELECT group_concat(CAST(bytes AS TEXT), ''), count(*), max(arrived_us)
        FROM (SELECT * FROM run_output WHERE run_id = 2 ORDER BY arrival_order)";
    let row = place.query(query, &[]).remove(0);
    assert_eq!(row[0].text(), "o1\ne1\no2\ne2\no3\ne3\n");
    assert_eq!(row[1].number(), 6);
    assert!(row[2].number() >= 500_000);
}

/// Goal: the store can be used by other programs at the same time. Method: record a run while
/// another connection reads, then look at both.
#[test]
fn records_can_be_read_during_other_runs() {
    let place = Place::new("concurrent-reader");
    run(&mut place.logrun(&["echo", "one"]));
    let script = format!("{LOGRUN} echo two; {LOGRUN} echo three");
    let query = "SELECT run_id FROM runs, (SELECT 1 UNION SELECT 2)";
    let rows = place.query(query, &[]);
    let output = run(place.command("sh").args(["-c", &script]));
    assert_eq!(rows.len(), 2);
    assert_eq!(text(&output.stdout), "two\nthree\n");
    assert_eq!(place.records().len(), 3);
}
