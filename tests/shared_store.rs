//! User story 3 of spec 004 and 4 of spec 006: stores of the versions before Git information and
//! before environments were recorded go on working, for all versions.

mod common;

use common::{Earlier, Field, Place, run, text};
use logrun::platform::database::Access;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// Statements that create runs with everything that one can have.
fn runs(count: u32) -> String {
    let numbers = format!(
        "WITH RECURSIVE numbers (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers
         WHERE n < {count})"
    );
    format!(
        "{numbers} INSERT INTO runs (command, program_path, working_directory, started_at_us,
            duration_us, recording, outcome, exit_code, stdout_size_bytes)
         SELECT 'command ' || n, '/bin/x', x'ff2f', n, n * 7, 'complete', 'exited', n % 256, 9
         FROM numbers;
         {numbers} INSERT INTO run_arguments (run_id, position, value) SELECT n, 1, 'argument ' || n FROM numbers;
         {numbers} INSERT INTO run_output
            (run_id, stream, offset_bytes, arrival_order, arrived_us, bytes)
         SELECT n, 1, 0, 0, n, CAST('output ' || n % 10 AS BLOB) FROM numbers"
    )
}

/// A store of an earlier version with everything that it can contain.
fn create_store(place: &Place, version: Earlier, count: u32) {
    let mut statements = runs(count);
    if version == Earlier::WithGit {
        statements += "; INSERT INTO run_git
            SELECT run_id, 'complete', NULL, printf('%040x', run_id), run_id % 2, 0 FROM runs";
    }
    place.create_earlier_store(version, &statements);
}

/// Everything in the store that existed before the present version, up to a certain run.
fn contents(place: &Place, version: Earlier, last: u32) -> Vec<Vec<Vec<Field>>> {
    let tables = ["runs", "run_arguments", "run_output", "run_git"];
    let tables = if version == Earlier::WithGit { &tables[..] } else { &tables[..3] };
    let query = |table| format!("SELECT * FROM {table} WHERE run_id <= {last} ORDER BY 1, 2, 3");
    tables.iter().map(|table| place.query(&query(table), &[])).collect()
}

const WORDS: [&str; 2] = ["--record-env", "true"];

fn is_intact(place: &Place) -> bool {
    place.query("PRAGMA integrity_check", &[])[0][0].text() == "ok"
}

const HAS_TABLE: &str = "SELECT count(*) FROM sqlite_schema WHERE name = 'run_environment'";

/// Goal: 004/FR-013, 006/FR-017: no earlier record is lost or changed, and it does not look as if
/// somebody had examined a repository or recorded an environment. Method: compare 1,000 runs of
/// each earlier version before and after the first new one.
#[test]
fn earlier_records_stay_as_they_are() {
    for version in Earlier::ALL {
        let place = Place::new(&format!("shared-kept-{version:?}"));
        create_store(&place, version, 1_000);
        let before = contents(&place, version, 1_000);
        assert!(before.iter().all(|rows| rows.len() == 1_000));
        assert_eq!(place.number(HAS_TABLE), 0);
        let output = run(&mut place.logrun_in_small_environment(&WORDS));
        assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
        assert!(before == contents(&place, version, 1_000), "an earlier record has changed");
        let rows = place.query("SELECT run_id FROM run_environment", &[]);
        assert_eq!(rows, [[Field::Number(1_001)]], "only the new run has a row");
        let rows = place.number("SELECT count(*) FROM run_git");
        assert_eq!(rows, if version == Earlier::WithGit { 1_001 } else { 1 });
        assert_eq!(place.records().last().unwrap().run_id, 1_001);
        assert!(is_intact(&place));
    }
}

/// Goal: SC-006: many first runs at once prepare the store once, and all of them are recorded.
/// Method: start 100 runs with a store of 1,000 earlier ones, and lock it for a second. Meanwhile
/// all of them find that the table is missing, and wait for their turn to add it.
#[test]
fn a_hundred_runs_prepare_a_store_together() {
    for version in Earlier::ALL {
        prepare_together(version);
    }
}

fn prepare_together(version: Earlier) {
    let place = Place::in_memory("shared-at-once");
    create_store(&place, version, 1_000);
    let before = contents(&place, version, 1_000);
    let start = |_| {
        let mut command = place.logrun_in_small_environment(&WORDS);
        // Other tests may keep the computer busy, so the runs may wait longer for each other.
        command.env("LOGRUN_STORAGE_WAIT_MS_MAX", "10000");
        command.stderr(Stdio::piped()).spawn().unwrap()
    };
    let lock = place.database(Access::ReadAndWrite);
    lock.begin().unwrap();
    let tools: Vec<Child> = (0..100).map(start).collect();
    std::thread::sleep(Duration::from_secs(1));
    lock.commit().unwrap();
    drop(lock);
    for tool in tools {
        let output = tool.wait_with_output().unwrap();
        assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
    }
    let complete = "SELECT count(*) FROM runs JOIN run_git USING (run_id)
        JOIN run_environment USING (run_id) WHERE recording = 'complete' AND run_id > 1000";
    assert_eq!(place.number(complete), 100, "{version:?}");
    assert_eq!(place.number("SELECT count(*) FROM run_environment"), 100);
    assert_eq!(place.number(HAS_TABLE), 1);
    assert!(before == contents(&place, version, 1_000), "an earlier record has changed");
    assert!(is_intact(&place));
}

/// Goal: SC-006: whenever the preparation is interrupted, the store stays usable, and the next run
/// completes it. Method: kill the tool at 50 different moments, spread over the time that a run
/// takes, and use the store again. Some of them come before the table exists, and some after.
#[test]
fn an_interrupted_preparation_is_completed() {
    for version in Earlier::ALL {
        interrupt_preparation(version);
    }
}

fn interrupt_preparation(version: Earlier) {
    const TRIALS: u32 = 50;
    let place = Place::in_memory("shared-killed");
    create_store(&place, version, 100);
    let template = std::fs::read(place.store_path()).unwrap();
    let before = contents(&place, version, 100);
    let mut command = place.logrun_in_small_environment(&WORDS);
    let start = Instant::now();
    run(&mut command);
    let whole = start.elapsed();
    let mut prepared = 0;
    for trial in 0..TRIALS {
        let trial_place = Place::in_memory(&format!("shared-killed-{trial}"));
        std::fs::create_dir(trial_place.store_path().parent().unwrap()).unwrap();
        std::fs::write(trial_place.store_path(), &template).unwrap();
        let mut tool = trial_place.logrun_in_small_environment(&WORDS).spawn().unwrap();
        std::thread::sleep(whole * trial / TRIALS);
        tool.kill().unwrap();
        let status = tool.wait().unwrap();
        assert!(status.success() || status.signal() == Some(libc::SIGKILL), "{status:?}");
        assert!(is_intact(&trial_place), "trial {trial}");
        prepared += trial_place.number(HAS_TABLE);
        let output = run(&mut trial_place.logrun_in_small_environment(&WORDS));
        assert_eq!(text(&output.stderr), "", "trial {trial}");
        assert!(before == contents(&trial_place, version, 100), "trial {trial}");
        let run_id = trial_place.number("SELECT max(run_id) FROM runs");
        assert!(trial_place.recorded_environment(run_id).is_some(), "trial {trial}");
        assert_eq!(trial_place.last_git_record().lookup, "no_repository", "trial {trial}");
        assert!(is_intact(&trial_place), "trial {trial}");
    }
    assert!(prepared > 0, "no trial came after the preparation");
    assert!(prepared < i64::from(TRIALS), "no trial came before the preparation");
}

/// Goal: 004/FR-013, 006/FR-017: the time for the preparation does not depend on the number of
/// runs. Method: prepare a store with 10 runs and one with 100,000 in turns, ten times each, and
/// compare the medians. A new column in `runs` would take about a second.
#[test]
fn the_preparation_is_fast_for_any_store() {
    let places = [Place::in_memory("shared-small"), Place::in_memory("shared-large")];
    create_store(&places[0], Earlier::WithoutGit, 10);
    create_store(&places[1], Earlier::WithoutGit, 100_000);
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..10 {
        for (place, times) in places.iter().zip(&mut times) {
            place.execute(Earlier::WithoutGit.undo());
            let start = Instant::now();
            let output = run(&mut place.logrun_in_small_environment(&WORDS));
            times.push(start.elapsed());
            assert_eq!(text(&output.stderr), "");
            assert_eq!(place.number("SELECT count(*) FROM run_environment"), 1);
        }
    }
    let [small, large] = times.map(|mut times| {
        times.sort_unstable();
        times[times.len() / 2]
    });
    assert!(large < small + Duration::from_millis(10), "{small:?} and {large:?}");
}

/// The statements with which both earlier versions record and delete a run. Commit `8a5d1da` also
/// writes a row into `run_git`.
const EARLIER_RECORDING: [&str; 6] = [
    "INSERT INTO runs (command, program_path, working_directory, started_at_us, recording)
     VALUES ('make', '/usr/bin/make', '/', 5, 'unfinished')",
    "INSERT INTO run_arguments (run_id, position, value) VALUES (3, 1, 'all')",
    "INSERT INTO run_output (run_id, stream, offset_bytes, arrival_order, arrived_us, bytes)
     VALUES (3, 1, 0, 0, 1, x'61')
     ON CONFLICT (run_id, stream, offset_bytes) DO UPDATE SET bytes = excluded.bytes",
    "UPDATE run_output SET offset_bytes = offset_bytes + 0, arrival_order = arrival_order + 0,
         bytes = substr(bytes, 0 + 1)
     WHERE run_id = 3 AND stream = 1 AND offset_bytes = 0",
    "UPDATE runs SET stdout_size_bytes = 1, stdout_gap_bytes = 0, stderr_size_bytes = 0,
         stderr_gap_bytes = 0
     WHERE run_id = 3 AND recording = 'unfinished'",
    "UPDATE runs SET recording = 'complete', outcome = coalesce('exited', outcome),
         exit_code = coalesce(0, exit_code), signal_number = coalesce(NULL, signal_number),
         signal_name = coalesce(NULL, signal_name), start_error = coalesce(NULL, start_error),
         duration_us = coalesce(9, duration_us)
     WHERE run_id = 3",
];
const EARLIER_DELETION: [&str; 3] = [
    "DELETE FROM run_output WHERE run_id = 2",
    "DELETE FROM run_arguments WHERE run_id = 2",
    "DELETE FROM runs WHERE run_id = 2",
];

/// What only the later one of them (commit `8a5d1da`) writes in addition.
const EARLIER_GIT_RECORDING: &str =
    "INSERT INTO run_git (run_id, lookup, problem, commit_id, modified, untracked)
     VALUES (3, 'off', NULL, NULL, NULL, NULL)";

/// Goal: 004/FR-014, 006/FR-016, FR-018: the versions before can go on using the store, and nothing
/// is left of an environment whose run they delete. Method: run their statements in a store that
/// the tool has prepared, where they record a run and delete one with Git information and an
/// environment. Their check of the layout version is the number 1. Quickstart check 5 of spec 006
/// uses the real programs.
#[test]
fn earlier_versions_can_go_on_recording() {
    for version in Earlier::ALL {
        let place = Place::new(&format!("shared-earlier-{version:?}"));
        create_store(&place, version, 1);
        run(&mut place.logrun_in_small_environment(&["--record-env", "echo", "x"]));
        assert_eq!(place.number("PRAGMA user_version"), 1);
        assert!(place.recorded_environment(2).is_some());
        let mut statements = EARLIER_RECORDING.to_vec();
        if version == Earlier::WithGit {
            statements.push(EARLIER_GIT_RECORDING);
        }
        let database = place.database(Access::ReadAndWrite);
        for statement in statements.iter().chain(&EARLIER_DELETION) {
            let statement = std::ffi::CString::new(*statement).unwrap();
            database.prepare(&statement).unwrap().run(&[]).unwrap();
            // They stop if a statement for one row has changed another number of rows.
            assert_eq!(database.changed_rows(), 1, "{statement:?}");
        }
        drop(database);
        let records = place.records();
        assert_eq!(records.iter().map(|record| record.run_id).collect::<Vec<_>>(), [1, 3]);
        records[1].assert_exited(0);
        assert_eq!(place.output(3, 1), b"a");
        assert_eq!(place.git_record(2), None, "deleted with its run");
        assert_eq!(place.git_record(3).is_some(), version == Earlier::WithGit);
        assert_eq!(place.number("SELECT count(*) FROM run_environment"), 0, "deleted as well");
        run(&mut place.logrun_in_small_environment(&["--record-env", "true"]));
        assert!(place.git_record(4).is_some(), "this version has looked again");
        assert!(place.recorded_environment(4).is_some());
        assert!(is_intact(&place));
    }
}
