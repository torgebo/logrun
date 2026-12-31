//! Every limit just below, at and just above its value, as far as it can be seen from outside.
//! Limits of single modules are tested next to their code.

mod common;

use common::{Field, GitRecord, LOGRUN, Place, Repository};
use common::{exists, require, run, run_with_input, text, wait, wait_until};
use logrun::git::GitInformation;
use logrun::limits;
use logrun::outcome::Outcome;
use logrun::platform::database::Monitor;
use logrun::platform::descriptors::pipe;
use logrun::queue::{Finish, Notice, Part, Piece, Queue, Request};
use logrun::recorder::{self, Buffers, Setup};
use logrun::store::{RunStart, StoreFiles};
use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MIB: i64 = 1 << 20;

/// Goal: a test that needs a missing program fails and names it, instead of passing unchecked.
/// Method: ask for a program that does not exist.
#[test]
#[should_panic(expected = "not run: the program 'logrun-missing' is not installed")]
fn missing_programs_are_named() {
    require("sh");
    require("logrun-missing");
}

/// Goal: settings are accepted exactly within their ranges. Method: run the tool with values at and
/// next to both ends of each range.
#[test]
fn settings_have_ranges() {
    let place = Place::new("ranges");
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "STORE_SIZE_MIB_MAX",
            &["0", "194", "8796093022207"],
            &["1", "193", "8796093022208", "-1"],
        ),
        ("HEAD_SIZE_MIB_MAX", &["0", "1024"], &["1025", "", "1.5", " 1", "+1"]),
        ("TAIL_SIZE_MIB_MAX", &["0", "16"], &["17", "0x1"]),
        ("STORAGE_WAIT_MS_MAX", &["10", "60000"], &["9", "60001"]),
        ("OUTPUT_WAIT_MS_MAX", &["0", "86400000"], &["86400001", "-1"]),
        ("GIT_WAIT_MS_MAX", &["0", "10000"], &["10001", "-1", "text"]),
        ("STORE_PATH", &[], &["", "relative.db", "/"]),
    ];
    for (name, valid, invalid) in cases {
        let name = format!("LOGRUN_{name}");
        for value in *valid {
            let mut command = place.logrun(&["echo", "x"]);
            // The smallest size limit depends on the parts that are kept.
            let output = run(command.env(&name, value));
            assert_eq!(output.status.code(), Some(0), "{name}={value}: {}", text(&output.stderr));
            assert_eq!(output.stdout, b"x\n", "{name}={value}");
        }
        for value in *invalid {
            let output = run(place.logrun(&["echo", "x"]).env(&name, value));
            assert_eq!(output.status.code(), Some(125), "{name}={value}");
            assert_eq!(output.stdout, b"");
            assert!(text(&output.stderr).starts_with(&format!("logrun: {name} must be")));
        }
    }
}

/// Writes `size` bytes with a recognizable pattern to a file and returns them.
fn create_input(place: &Place, size: i64) -> Vec<u8> {
    let bytes: Vec<u8> = (0..size).map(|index| (index % 253) as u8).collect();
    std::fs::write(place.directory.join("input"), &bytes).unwrap();
    bytes
}

/// Goal: the first part is kept exactly. Method: record 1 MiB, one byte less and one more, with
/// room for 1 MiB and no last part.
#[test]
fn the_first_part_ends_at_its_limit() {
    let place = Place::new("first-part");
    for (size, gap) in [(MIB - 1, 0), (MIB, 0), (MIB + 1, 1)] {
        let expected = create_input(&place, size);
        let mut command = place.logrun(&["cat", "input"]);
        command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "1").env("LOGRUN_TAIL_SIZE_MIB_MAX", "0");
        assert!(run(&mut command).stdout == expected);
        let record = place.records().pop().unwrap();
        assert_eq!((record.sizes[0], record.gaps[0]), (size, gap));
        assert_eq!(record.recording, if gap == 0 { "complete" } else { "cut" });
        let stored = place.output(record.run_id, 1);
        assert!(stored == expected[..usize::try_from(size - gap).unwrap()]);
    }
}

/// Goal: first and last part together leave no gap, and the gap is exact above that. Method: record
/// streams just below, at and above 2 MiB with room for 1 MiB at each end, on both streams.
#[test]
fn the_last_part_closes_the_gap() {
    let place = Place::new("last-part");
    for (size, gap) in
        [(MIB + 1, 0), (2 * MIB - 1, 0), (2 * MIB, 0), (2 * MIB + 1, 1), (5 * MIB, 3 * MIB)]
    {
        let expected = create_input(&place, size);
        let mut command = place.logrun(&["sh", "-c", "cat input >&2; cat input"]);
        let output = run(command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "1"));
        assert!(output.stdout == expected);
        assert!(output.stderr == expected);
        let record = place.records().pop().unwrap();
        assert_eq!((record.sizes, record.gaps), ([size; 2], [gap; 2]));
        assert_eq!(record.recording, if gap == 0 { "complete" } else { "cut" });
        let first = usize::try_from(MIB).unwrap();
        let after_gap = first + usize::try_from(gap).unwrap();
        for stream in [1, 2] {
            let stored = place.output(record.run_id, stream);
            assert!(stored[..first] == expected[..first], "size {size}");
            assert!(stored[first..] == expected[after_gap..], "size {size}");
        }
    }
}

/// Goal: nothing is stored if both parts are turned off. Method: record some output that way.
#[test]
fn both_parts_can_be_turned_off() {
    let place = Place::new("no-parts");
    let mut command = place.logrun(&["echo", "text"]);
    command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "0").env("LOGRUN_TAIL_SIZE_MIB_MAX", "0");
    assert_eq!(run(&mut command).stdout, b"text\n");
    let record = place.record();
    assert_eq!((record.sizes, record.gaps), ([5, 0], [5, 0]));
    assert_eq!(record.recording, "cut");
    assert_eq!(place.segments(1, 1), []);
}

/// Goal: the last part is right when output arrives in tiny pieces, and it is saved during the run.
/// Method: record single bytes without a first part, and look at the store in between.
#[test]
fn the_last_part_is_saved_in_steps() {
    let place = Place::in_memory("trickle");
    let script = "for i in $(seq 100 399); do printf $i; done; sleep 1.2; printf end";
    require("bash");
    let mut command = place.logrun(&["bash", "-c", script]);
    let mut child =
        command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "0").stdout(Stdio::null()).spawn().unwrap();
    let expected: String = (100..400).map(|number| number.to_string()).collect();
    wait_until("the first numbers", || {
        place.store_path().exists() && text(&place.output(1, 1)) == expected
    });
    assert_eq!(place.record().recording, "unfinished");
    assert_eq!(place.record().sizes, [900, 0]);
    assert!(wait(&mut child).success());
    assert_eq!(text(&place.output(1, 1)), expected + "end");
    assert_eq!(place.record().recording, "complete");
    assert_eq!(place.segments(1, 1).len(), 1, "a block is replaced, not repeated");
}

/// Goal: no segment is larger than 64 KiB. Method: record output just below, at and above that.
#[test]
fn segments_have_at_most_64_kib() {
    let place = Place::new("segments");
    for (size, segments_min) in [(65_535, 1), (65_536, 1), (65_537, 2), (200_000, 4)] {
        let expected = create_input(&place, size);
        run(&mut place.logrun(&["cat", "input"]));
        let run_id = place.records().pop().unwrap().run_id;
        let segments = place.segments(run_id, 1);
        assert!(segments.len() >= segments_min);
        assert!(segments.iter().all(|segment| segment.bytes.len() <= 65_536));
        assert!(place.output(run_id, 1) == expected);
    }
}

/// A storage thread that gets its work from the test instead of the main loop.
struct Storage {
    queue: &'static Queue,
    sizes: [u64; 2],
    order: u64,
}

impl Storage {
    fn start(place: &Place, head_size: u64) -> Self {
        let (alarm, ring) = pipe().unwrap();
        // Keeps the reading end open until the test has ended.
        std::mem::forget(alarm);
        let queue: &'static Queue = Box::leak(Box::new(Queue::new(ring).unwrap()));
        let path = CString::new(place.store_path().into_os_string().into_encoded_bytes()).unwrap();
        let setup = Setup {
            queue,
            monitor: Box::leak(Box::new(Monitor::new(queue))),
            files: Some(StoreFiles::new(&path)),
            start: RunStart {
                command: &[c"test"],
                program_path: None,
                working_directory: None,
                started_at_us: 1,
                git: GitInformation::OFF,
                environment: None,
            },
            head_size_bytes_max: head_size,
            tail_size_bytes_max: 0,
            store_size_bytes_max: None,
            buffers: Buffers::allocate(),
        };
        recorder::start(setup).unwrap();
        queue.announce_command();
        let storage = Self { queue, sizes: [0; 2], order: 0 };
        assert_eq!(storage.next_notice(), Notice::Recorded(1));
        storage
    }

    fn next_notice(&self) -> Notice {
        let mut notice = None;
        wait_until("the storage thread", || {
            notice = self.queue.next_notice();
            notice.is_some()
        });
        notice.unwrap()
    }

    fn write(&mut self, stream: usize, arrived_us: u64, bytes: &[u8]) {
        let length = limits::size(bytes.len());
        let piece = Piece {
            stream,
            part: Part::First,
            offset: self.sizes[stream],
            order: self.order,
            arrived_us,
            length,
        };
        wait_until("room in the queue", || self.queue.push(piece, bytes));
        self.sizes[stream] += length;
        self.order += length;
    }
}

/// Goal: 8,192 segments keep exact times; after that, output is collected into large segments but
/// still saved within a second. Method: give the storage thread bytes that seem to arrive 20 ms
/// apart, one segment more than that, and count the rows.
#[test]
fn exact_times_end_after_8192_segments() {
    let place = Place::new("timed-segments");
    let mut storage = Storage::start(&place, limits::MEBIBYTE);
    let segments_max = u64::from(limits::SEGMENTS_TIMED_MAX);
    for number in 0..segments_max - 1 {
        storage.write(0, number * 20_000, b"a");
    }
    let count = "SELECT count(*) FROM run_output";
    wait_until("all rows", || place.number(count) == 8_191);
    storage.write(0, segments_max * 20_000, b"b");
    wait_until("the last exact row", || place.number(count) == 8_192);
    for number in 1..=100 {
        storage.write(0, (segments_max + number) * 20_000, b"c");
        std::thread::sleep(Duration::from_millis(1));
    }
    let start = Instant::now();
    wait_until("the trickle", || place.number("SELECT stdout_size_bytes FROM runs") == 8_292);
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(place.number(count), 8_192, "later output is joined with the last segment");
    storage.queue.push_request(Request::Finish(Finish {
        outcome: Outcome::Exited(0),
        duration_us: Some(1),
        sizes: storage.sizes,
        gaps: [0, 0],
    }));
    assert_eq!(storage.next_notice(), Notice::Finished);
    assert_eq!(storage.next_notice(), Notice::Maintained);
    assert_eq!(place.record().recording, "complete");
    let output = place.output(1, 1);
    assert_eq!(output.len(), 8_292);
    assert_eq!(output[8_190..8_194], *b"abcc");
}

/// Starts a run that goes on until its stdin is closed.
fn start_waiting_run(command: &mut Command) -> Child {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap()
}

fn store_size(place: &Place) -> u64 {
    let path = place.store_path().into_os_string().into_string().unwrap();
    ["", "-wal", "-shm", "-lock"]
        .iter()
        .map(|ending| std::fs::metadata(format!("{path}{ending}")).map_or(0, |data| data.len()))
        .sum()
}

/// Goal: FR-019 and SC-009: the store stays within its limit by deleting the oldest runs, except
/// those in progress. Method: keep one run going, kill the tool of another, then record more than
/// the limit, and look at the size after every run.
#[test]
fn old_runs_make_room_for_new_ones() {
    let place = Place::new("store-limit");
    create_input(&place, MIB);
    let logrun = |arguments: &[&str]| {
        let mut command = place.logrun(arguments);
        command
            .env("LOGRUN_HEAD_SIZE_MIB_MAX", "1")
            .env("LOGRUN_TAIL_SIZE_MIB_MAX", "0")
            .env("LOGRUN_STORE_SIZE_MIB_MAX", "66");
        command
    };
    let mut in_progress = start_waiting_run(&mut logrun(&["sh", "-c", "echo 1; cat"]));
    wait_until("the first run", || store_size(&place) > 0 && place.records().len() == 1);
    let mut dead = start_waiting_run(&mut logrun(&["sh", "-c", "echo 2; cat"]));
    wait_until("the second run", || place.records().len() == 2);
    dead.kill().unwrap();
    dead.wait().unwrap();
    for number in 3..60 {
        run(&mut logrun(&["sh", "-c", "cat input; cat input >&2"]));
        let size = store_size(&place);
        assert!(size <= 66 << 20, "{size} bytes after run {number}");
    }
    let records = place.records();
    assert!(records.len() >= 22, "only as many runs are deleted as necessary: {}", records.len());
    assert_eq!(records[0].run_id, 1, "the run in progress is kept");
    assert!(records[1].run_id > 2, "the unfinished run of the dead tool is deleted");
    assert_eq!(records.last().unwrap().run_id, 59);
    let orphans = "SELECT count(*) FROM run_output WHERE run_id NOT IN (SELECT run_id FROM runs)";
    assert_eq!(place.number(orphans), 0);
    drop(in_progress.stdin.take());
    assert!(wait(&mut in_progress).success());
    assert_eq!(place.output(1, 1), b"1\n");
    assert_eq!(place.records()[0].recording, "complete");
    assert_eq!(place.query("PRAGMA integrity_check", &[])[0][0].text(), "ok");
}

/// Adds finished runs to a store, each with some output.
fn add_runs(place: &Place, count: u64, segments: u64) {
    place.execute(&format!(
        "BEGIN;
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count})
        INSERT INTO runs (command, started_at_us, recording, outcome, exit_code)
        SELECT 'added', 0, 'complete', 'exited', 0 FROM n;
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {segments})
        INSERT INTO run_output (run_id, stream, offset_bytes, arrival_order, arrived_us, bytes)
        SELECT (SELECT max(run_id) FROM runs), 1, i * 65536, i, 0, zeroblob(65536) FROM n;
        COMMIT;"
    ));
}

/// Goal: at most 10,000 runs are deleted after one run, and the next run continues. Method: put
/// 10,000 small runs in front of two large ones, of which only one fits in the store.
#[test]
fn deleting_stops_after_10000_runs() {
    let place = Place::new("many-deleted");
    let record = || {
        let mut command = place.logrun(&["true"]);
        for (name, value) in [
            ("LOGRUN_HEAD_SIZE_MIB_MAX", "0"),
            ("LOGRUN_TAIL_SIZE_MIB_MAX", "0"),
            ("LOGRUN_STORE_SIZE_MIB_MAX", "64"),
            ("LOGRUN_STORAGE_WAIT_MS_MAX", "60000"),
        ] {
            command.env(name, value);
        }
        let output = run(&mut command);
        assert_eq!(text(&output.stderr), "");
    };
    record();
    let many = u64::from(limits::DELETED_RUNS_MAX);
    add_runs(&place, many - 1, 1);
    add_runs(&place, 1, 500);
    add_runs(&place, 1, 500);
    let oldest = || place.number("SELECT min(run_id) FROM runs");
    record();
    assert_eq!(oldest(), limits::signed(many) + 1);
    record();
    assert_eq!(oldest(), limits::signed(many) + 2);
}

/// Goal: at most 10,000 runs in progress are skipped to find one that can be deleted. Method: lock
/// that many, and then one less, in front of a large run.
#[test]
fn searching_stops_after_10000_runs_in_progress() {
    const LOCK: &str = "import fcntl, sys; file = open(sys.argv[1], 'r+b'); \
        fcntl.lockf(file, fcntl.LOCK_EX, int(sys.argv[3]), int(sys.argv[2])); \
        print('locked', flush=True); sys.stdin.read()";
    let place = Place::new("many-skipped");
    require("python3");
    let record = || {
        let mut command = place.logrun(&["true"]);
        command.env("LOGRUN_HEAD_SIZE_MIB_MAX", "0").env("LOGRUN_TAIL_SIZE_MIB_MAX", "0");
        run(command.env("LOGRUN_STORE_SIZE_MIB_MAX", "64"));
    };
    record();
    let many = u64::from(limits::SKIPPED_RUNS_MAX);
    add_runs(&place, many - 1, 1);
    add_runs(&place, 1, 900);
    let lock_file = place.store_path().with_extension("db-lock");
    let large = format!("SELECT count(*) FROM runs WHERE run_id = {}", many + 1);
    for (first, count, expected) in [(1, many, 1), (2, many - 1, 0)] {
        let mut locker = place.command("python3");
        locker.args(["-c", LOCK]).arg(&lock_file).args([first.to_string(), count.to_string()]);
        let mut locker = start_waiting_run(&mut locker);
        let mut line = String::new();
        BufReader::new(locker.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line, "locked\n");
        record();
        assert_eq!(place.number(&large), expected, "{count} runs in progress");
        drop(locker.stdin.take());
        assert!(wait(&mut locker).success());
    }
}

/// Goal: the size limit can be turned off. Method: record more than the smallest limit without one.
#[test]
fn the_size_limit_can_be_turned_off() {
    let place = Place::new("no-store-limit");
    create_input(&place, 20 * MIB);
    for _ in 0..4 {
        run(place.logrun(&["cat", "input"]).env("LOGRUN_STORE_SIZE_MIB_MAX", "0"));
    }
    assert!(store_size(&place) > 80 << 20);
    assert_eq!(place.records().len(), 4);
}

/// Goal: the log is merged when nobody has to wait for it, and at the end of a run only if that is
/// quick. Method: look at its size after a short run with much output, after one with a pause, and
/// after a run whose log is just above the limit. If the computer is busy, the first run can last
/// long enough for a merge in a pause of its input, which takes 10 ms for each MiB in the log.
#[test]
fn the_log_is_merged_when_idle() {
    let place = Place::in_memory("log-size");
    create_input(&place, 20 * MIB);
    let log = place.store_path().with_extension("db-wal");
    let log_size = || std::fs::metadata(&log).unwrap().len();
    let start = Instant::now();
    run(&mut place.logrun(&["cat", "input"]));
    let duration = start.elapsed();
    if log_size() <= 20 << 20 {
        let mebibytes = limits::LOG_SIZE_BYTES_IDLE_MAX / limits::MEBIBYTE;
        let earliest = Duration::from_millis(mebibytes * limits::LOG_MERGE_MS_PER_MIB);
        assert!(duration > earliest, "a short run leaves it to others: {duration:?}");
    }
    run(&mut place.logrun(&["sh", "-c", "sleep 0.6; echo end"]));
    assert!(log_size() <= limits::LOG_SIZE_BYTES_IDLE_MAX, "after a pause: {}", log_size());
    run(&mut place.logrun(&["head", "-c", "5M", "input"]));
    assert!(log_size() <= limits::LOG_SIZE_BYTES_IDLE_MAX, "after 5 MiB: {}", log_size());
}

/// How often all threads of a process were woken up so far.
fn count_wake_ups(process: u32) -> u64 {
    let threads = std::fs::read_dir(format!("/proc/{process}/task")).unwrap();
    let mut count = 0;
    for thread in threads {
        let status = std::fs::read_to_string(thread.unwrap().path().join("status")).unwrap();
        let line = status.lines().find(|line| line.starts_with("voluntary_ctxt_switches:"));
        count += line.unwrap().split_whitespace().nth(1).unwrap().parse::<u64>().unwrap();
    }
    assert!(count > 0, "a run has waited for something before its command was started");
    count
}

/// Goal: a run whose command is silent does nothing. Each wake-up needs parts of the program in
/// memory, and a system whose memory is used up then reads them from the disk again and again.
/// Method: wait until the first line is saved, and then count the wake-ups in 3 seconds.
#[test]
fn a_silent_run_stays_asleep() {
    let place = Place::new("asleep");
    let mut command = place.logrun(&["sh", "-c", "echo x; cat"]);
    let mut child = start_waiting_run(command.stderr(Stdio::null()));
    let mut last = 0;
    wait_until("the run to fall asleep", || {
        std::thread::sleep(Duration::from_millis(600));
        let before = std::mem::replace(&mut last, count_wake_ups(child.id()));
        last == before
    });
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(count_wake_ups(child.id()) - last, 0, "wake-ups in 3 seconds");
    drop(child.stdin.take());
    assert_eq!(wait(&mut child).code(), Some(0));
    let record = place.record();
    record.assert_exited(0);
    assert_eq!(place.output(record.run_id, 1), b"x\n");
}

/// Goal: `LOGRUN_OUTPUT_WAIT_MS_MAX` ends the wait for background processes, and the default waits
/// for them. Method: leave a process behind that writes after 500 ms.
#[test]
fn waiting_for_background_output_has_a_limit() {
    let place = Place::in_memory("output-wait");
    let script = "(echo $BASHPID; sleep 0.5; echo late) & echo early";
    require("bash");
    let logrun = || place.logrun(&["bash", "-c", script]);
    let output = run(&mut logrun());
    assert!(text(&output.stdout).ends_with("late\n"));
    for wait_ms in ["0", "100"] {
        let start = Instant::now();
        let output = run(logrun().env("LOGRUN_OUTPUT_WAIT_MS_MAX", wait_ms));
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_millis(400), "{elapsed:?}");
        assert!(elapsed >= Duration::from_millis(wait_ms.parse().unwrap()));
        assert!(!text(&output.stdout).contains("late"));
        assert_eq!(output.status.code(), Some(0));
        let record = place.records().pop().unwrap();
        record.assert_exited(0);
        assert!(text(&place.output(record.run_id, 1)).contains("early\n"));
        assert_eq!(record.command, Field::Text("bash".to_owned()));
    }
    assert!(!exists(-1));
}

/// Goal: a background process that never stops writing cannot keep the tool from ending. Method:
/// leave one behind, end the wait for it after 100 ms, and see that the output ends soon. One
/// process writes as much as it can, which can be more than a record keeps: its middle is then
/// missing. The other one writes two bytes at a time, so its record has to be complete.
#[test]
fn endless_background_output_is_cut_off() {
    for (name, script) in [
        ("endless-much", "yes & echo first"),
        ("endless-little", "while echo y; do :; done & echo first"),
    ] {
        let place = Place::in_memory(name);
        let mut command = place.logrun(&["sh", "-c", script]);
        let start = Instant::now();
        let output = run(command.env("LOGRUN_OUTPUT_WAIT_MS_MAX", "100"));
        assert!(start.elapsed() < Duration::from_secs(5), "{name}: {:?}", start.elapsed());
        assert_eq!(output.status.code(), Some(0), "{name}");
        assert_eq!(output.stderr, b"", "{name}");
        let record = place.record();
        assert_eq!(record.outcome, Field::Text("exited".to_owned()), "{name}");
        assert_eq!(record.sizes[0], i64::try_from(output.stdout.len()).unwrap(), "{name}");
        let is_whole = record.gaps[0] == 0;
        assert_eq!(record.recording, if is_whole { "complete" } else { "cut" }, "{name}");
        let kept = i64::try_from(place.output(record.run_id, 1).len()).unwrap();
        assert_eq!(kept + record.gaps[0], record.sizes[0], "{name}");
        assert!(is_whole || name == "endless-much", "{name}: {} bytes", record.sizes[0]);
    }
}

/// Goal: 006/FR-020, SC-005: the tool needs less than 64 MiB with the largest environments as well,
/// also if there is a lot of output afterwards. Method: the command reads the largest memory use of
/// its parent, first at once, and once after 40 MiB on each stream with the largest last parts.
#[test]
fn memory_stays_below_64_mib_with_large_environments() {
    let place = Place::in_memory("environment-memory");
    let many = |count: u32, value: &str| -> Vec<Vec<u8>> {
        (0..count).map(|number| format!("V{number:05}={value}").into_bytes()).collect()
    };
    let small = (0..390_000).map(|number| format!("{number:x}=").into_bytes()).collect();
    let cases = [
        many(5_900, &"x".repeat(992)),
        small,
        many(3_900, &"\"".repeat(1_060)),
        many(5_300, &"\"".repeat(1_060)),
    ];
    let script = "case $1 in 2) head -c 40M /dev/zero; head -c 40M /dev/zero >&2; sleep 1;; esac
        echo; grep VmHWM: /proc/$PPID/status";
    for entries in cases {
        let mut entries: Vec<&[u8]> = entries.iter().map(Vec::as_slice).collect();
        entries.push(b"LOGRUN_TAIL_SIZE_MIB_MAX=16");
        // Other tests may keep the computer busy.
        entries.push(b"LOGRUN_STORAGE_WAIT_MS_MAX=60000");
        let entries = place.with_store(&entries);
        for turn in ["1", "2"] {
            // The shell of Alpine is very slow with so many variables, so it gets only one.
            let command = ["/usr/bin/env", "-i", "PATH=/usr/bin:/bin", "/bin/sh", "-c", script];
            let words = [&[LOGRUN, "--record-env"], &command[..], &["sh", turn]].concat();
            let output = place.run_with_entries(&entries, &words);
            let line = text(output.stdout.rsplit(|byte| *byte == b'\n').nth(1).unwrap());
            let used_kib: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
            println!("{} entries, turn {turn}: {used_kib} KiB", entries.len());
            assert!(used_kib > 1024, "{line}");
            assert!(used_kib < 64 * 1024, "{line}");
            let output = output.stderr.strip_prefix(&vec![0; 40 << 20][..]);
            assert!(turn == "1" || output == Some(b""), "messages of the tool");
        }
    }
    let environments = place.number("SELECT count(*) FROM run_environment");
    assert_eq!(environments, 8);
}

/// The part of a document from one heading to the next one of the same or a higher level.
fn section<'a>(document: &'a str, heading: &str) -> &'a str {
    let start = document.find(&format!("\n{heading}\n")).unwrap() + heading.len() + 2;
    let rest = &document[start..];
    &rest[..rest.find("\n#").unwrap_or(rest.len())]
}

/// A number as the documents show it, with a comma after each group of three digits.
fn count(number: u64) -> String {
    match number {
        1_000_000.. => {
            format!("{},{:03},{:03}", number / 1_000_000, number / 1000 % 1000, number % 1000)
        }
        1000.. => format!("{},{:03}", number / 1000, number % 1000),
        _ => number.to_string(),
    }
}

/// Goal: users find the limits that the code has, in both documents. Method: compare the tables of
/// the README and the contract, and look for the value of each constant in the row that is about it.
#[test]
fn limits_are_documented_as_they_are() {
    let readme = include_str!("../README.md");
    let contract = include_str!("../specs/001-command-capture/contracts/cli.md");
    let rows = |text: &'static str| -> Vec<&'static str> {
        text.lines().filter(|line| line.starts_with('|')).collect()
    };
    let fixed = rows(section(contract, "## Fixed limits"));
    assert_eq!(rows(section(readme, "## Limits")), fixed);
    assert_eq!(section(readme, "### Known limits"), section(contract, "## Known limits"));
    let settings = rows(section(contract, "## Settings"));
    // The contract explains the default path below the table, the README above it.
    assert_eq!(rows(section(readme, "## Settings"))[3..], settings[3..]);

    let mib = |bytes: u64| format!("{} MiB", bytes / limits::MEBIBYTE);
    let kib = |bytes: u64| format!("{} KiB", bytes / limits::KIBIBYTE);
    let milliseconds = |duration: u64| format!("{duration} ms");
    let share = format!("1/{}", limits::STORE_SIZE_SHARE_SPARE);
    let expected = [
        ("Data waiting", mib(limits::QUEUE_SIZE_BYTES)),
        ("Data waiting", count(limits::QUEUE_ENTRIES_MAX)),
        ("Piece of output", kib(limits::SEGMENT_SIZE_BYTES_MAX)),
        ("Piece of output", milliseconds(limits::SEGMENT_GROUPING_US_MAX / 1000)),
        ("Segments with exact", count(limits::SEGMENTS_TIMED_MAX.into())),
        ("Unsaved output", mib(limits::COMMIT_SIZE_BYTES_MAX)),
        ("Unsaved output", count(limits::COMMIT_ENTRIES_MAX)),
        ("Unsaved output", milliseconds(limits::COMMIT_INTERVAL_MS_MAX)),
        ("Unsaved last part", milliseconds(limits::LAST_PART_INTERVAL_MS_MAX)),
        ("Database memory", mib(limits::DATABASE_MEMORY_BYTES_MAX)),
        ("Database memory", mib(limits::DATABASE_CACHE_KIB * limits::KIBIBYTE)),
        ("Environment variables", mib(limits::ENVIRONMENT_SIZE_BYTES_MAX)),
        ("Environment variables", count(limits::ENVIRONMENT_ENTRIES_MAX)),
        ("Waiting for another", format!("{} seconds", limits::LOCK_WAIT_MS_MAX / 1000)),
        ("Attempts to mark", limits::MARK_ATTEMPTS_MAX.to_string()),
        ("Attempts to mark", format!("{} second", limits::MARK_PAUSE_MS_FIRST / 1000)),
        ("Write-ahead log |", mib(limits::LOG_SIZE_BYTES_IDLE_MAX)),
        ("Write-ahead log |", milliseconds(limits::LOG_MERGE_MS_PER_MIB)),
        ("Write-ahead log |", mib(limits::LOG_SIZE_BYTES_EASY_MAX)),
        ("Write-ahead log that", mib(limits::LOG_SIZE_BYTES_BUSY_MAX)),
        ("Room set aside", share),
        ("Room set aside", mib(limits::LOG_SIZE_BYTES_BUSY_MAX)),
        ("Room set aside", mib(limits::FREE_SIZE_BYTES_MAX)),
        ("Runs deleted", count(limits::DELETED_RUNS_MAX.into())),
        ("Runs deleted", count(limits::SKIPPED_RUNS_MAX.into())),
        ("Output still accepted", mib(limits::LEFTOVER_SIZE_BYTES_MAX)),
        ("Check for changed", milliseconds(limits::TERMINAL_CHECK_INTERVAL_MS)),
        ("Time in which a WINCH", milliseconds(limits::WINDOW_SIZE_NEWS_MS_MAX)),
        ("Keys passed", kib(limits::KEYS_SIZE_BYTES_MAX)),
        ("Keys passed", milliseconds(limits::KEYS_DELAY_MS)),
        ("Write to a terminal", format!("{} bytes", limits::TERMINAL_WRITE_SIZE_BYTES_MAX)),
        ("Message on stderr", kib(limits::size(limits::MESSAGE_SIZE_BYTES_MAX))),
        ("Message on stderr", format!("{} second", limits::MESSAGE_WAIT_MS_MAX / 1000)),
        ("Functions after a fault", kib(limits::size(limits::FAULT_TRACE_SIZE_BYTES_MAX))),
        ("Interrupted or", format!("{} attempts", limits::INTERRUPTIONS_MAX)),
        ("Submodules", count(limits::SUBMODULES_MAX)),
        ("Submodules", kib(limits::SUBMODULE_PATHS_SIZE_BYTES_MAX)),
        ("Changed files with a filter", count(limits::DOUBTFUL_FILES_MAX)),
        ("Different filters", count(limits::FILTERS_MAX)),
        ("Memory for Git", format!("{} GiB", limits::GIT_MEMORY_BYTES_MAX >> 30)),
    ];
    for (name, value) in &expected {
        let row = fixed.iter().find(|row| row.starts_with(&format!("| {name}")));
        let row = row.unwrap_or_else(|| panic!("no row about {name}"));
        assert!(row.contains(value), "{value} is missing in: {row}");
    }
    for row in &fixed[2..] {
        let is_checked = expected.iter().any(|(name, _)| row.starts_with(&format!("| {name}")));
        assert!(is_checked, "no check for: {row}");
    }
}

/// Goal: the settings have the documented defaults and ranges. Method: look for the values of the
/// constants in the table.
#[test]
fn settings_are_documented_as_they_are() {
    let contract = include_str!("../specs/001-command-capture/contracts/cli.md");
    for (name, default, range) in [
        (
            "STORE_SIZE_MIB_MAX",
            limits::STORE_SIZE_MIB_DEFAULT.to_string(),
            format!("2 × (first + last part) + {}", limits::STORE_SIZE_MIB_SPARE),
        ),
        (
            "HEAD_SIZE_MIB_MAX",
            limits::HEAD_SIZE_MIB_DEFAULT.to_string(),
            format!("0 to {}", limits::HEAD_SIZE_MIB_MAX),
        ),
        (
            "TAIL_SIZE_MIB_MAX",
            limits::TAIL_SIZE_MIB_DEFAULT.to_string(),
            format!("0 to {}", limits::TAIL_SIZE_MIB_MAX),
        ),
        (
            "STORAGE_WAIT_MS_MAX",
            limits::STORAGE_WAIT_MS_DEFAULT.to_string(),
            format!("{} to {}", limits::STORAGE_WAIT_MS_MIN, limits::STORAGE_WAIT_MS_MAX),
        ),
        (
            "OUTPUT_WAIT_MS_MAX",
            "not set: no limit".to_owned(),
            format!("0 to {}", limits::OUTPUT_WAIT_MS_MAX),
        ),
        (
            "GIT_WAIT_MS_MAX",
            limits::GIT_WAIT_MS_DEFAULT.to_string(),
            format!("0 to {}", limits::GIT_WAIT_MS_MAX),
        ),
    ] {
        let start = format!("| `LOGRUN_{name}` | {default} | ");
        let row = contract.lines().find(|line| line.starts_with(&start));
        let row = row.unwrap_or_else(|| panic!("no row starts with {start}"));
        assert!(row.contains(&range), "{range} is missing in: {row}");
        let help = logrun::invocation::HELP;
        assert!(help.contains(&format!("  LOGRUN_{name} ")), "{name} is missing in the help");
    }
}

/// Runs the tool in a repository, without its usual time limit.
fn git_record(repository: &Repository<'_>) -> GitRecord {
    let output = run(repository.logrun(&["true"]).env("LOGRUN_GIT_WAIT_MS_MAX", "10000"));
    assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
    repository.place.last_git_record()
}

/// Goal: up to 1,000 submodules with 256 KiB of paths are examined. With more, `modified` is unknown,
/// unless another change is known. Method: enter submodules into the index that have not been
/// downloaded, just as many as allowed and one more, and with paths just as long and one byte more.
#[test]
fn submodules_have_limits() {
    let place = Place::in_memory("submodules");
    let count = usize::try_from(limits::SUBMODULES_MAX).unwrap();
    let size = usize::try_from(limits::SUBMODULE_PATHS_SIZE_BYTES_MAX).unwrap();
    let few: Vec<String> = (0..count).map(|number| format!("m{number}")).collect();
    let many: Vec<String> = (0..=count).map(|number| format!("m{number}")).collect();
    // Each path has 512 bytes, and no part of it is longer than a file name may be.
    let long = |number: usize| format!("{number:0>200}/{0:0>200}/{0:0>110}", 0);
    let long: Vec<String> = (0..size / 512).map(long).collect();
    let mut longer = long.clone();
    longer[0].push('x');
    for (name, paths, is_known) in
        [("few", few, true), ("many", many, false), ("long", long, true), ("longer", longer, false)]
    {
        let repository = Repository::new(&place, name);
        repository.write(".gitmodules", "");
        let id = "1".repeat(40);
        let entries: Vec<String> =
            paths.iter().map(|path| format!("160000 {id} 0\t{path}\n")).collect();
        let mut command = repository.command("git");
        command.args(["update-index", "--index-info"]);
        let output = run_with_input(&mut command, Some(entries.concat().as_bytes()));
        assert!(output.status.success(), "{output:?}");
        for path in &paths {
            std::fs::create_dir_all(repository.directory.join(path)).unwrap();
        }
        repository.git(&["add", ".gitmodules"]);
        repository.git(&["commit", "--quiet", "--message", "submodules"]);
        let record = git_record(&repository);
        assert_eq!(record.modified, is_known.then_some(false), "{name}: {record:?}");
        let problem = (!is_known).then_some("there are too many submodules");
        assert_eq!(record.problem.as_deref(), problem, "{name}");
        repository.write("a", "changed\n");
        let record = git_record(&repository);
        assert_eq!((record.modified, record.problem), (Some(true), None), "{name}");
    }
}

/// A repository with files that a filter treats. Their content has changed, but not its length, so
/// that nobody but the filter could tell whether that matters. The same has happened to one more
/// file, but it has no filter.
fn with_doubtful_files<'a>(place: &'a Place, files: u64, filters: u64) -> Repository<'a> {
    let repository = Repository::empty(place, &format!("filters-{files}-{filters}"));
    repository.write("other", "one\n");
    repository.write(".gitattributes", "*.f filter=f1\n");
    let write_all = |content| {
        for number in 1..=files {
            repository.write(&format!("{number}.f"), content);
        }
    };
    write_all("text\n");
    repository.commit("files");
    write_all("TEXT\n");
    repository.write("other", "two\n");
    let setting = |number| format!("[filter \"f{number}\"]\n\tclean = cat\n");
    let settings: String = (1..=filters).map(setting).collect();
    let path = repository.directory.join(".git/config");
    let before = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, before + &settings).unwrap();
    repository
}

/// Goal: up to 100 changed files are examined one by one if a filter is involved, and up to 100
/// filters. With more, `modified` is unknown. Method: as many as allowed and one more. The real
/// change is found only if all of them are examined.
#[test]
fn filters_have_limits() {
    let place = Place::in_memory("filters");
    let (files_max, filters_max) = (limits::DOUBTFUL_FILES_MAX, limits::FILTERS_MAX);
    for (files, filters, is_known) in [
        (files_max - 1, 1, true),
        (files_max, 1, false),
        (1, filters_max, true),
        (1, filters_max + 1, false),
    ] {
        let record = git_record(&with_doubtful_files(&place, files, filters));
        let title = format!("{files} and one more file, {filters} filters: {record:?}");
        assert_eq!(record.modified, is_known.then_some(true), "{title}");
        let problem = (!is_known).then_some("an external program is needed");
        assert_eq!(record.problem.as_deref(), problem, "{title}");
        assert!(record.commit.is_some(), "{title}");
    }
}

/// Goal: 004/FR-011: neither Git nor its answers can use up the memory. Method: a `git` that asks
/// for almost 1 GiB and for a bit more, and one whose answer has 80 MiB. The system reports the
/// most that one of the processes below the tool, or the tool itself, has used.
#[test]
fn memory_for_git_has_a_limit() {
    const MEASURE: &str = "import resource, subprocess, sys
subprocess.run(sys.argv[1:], check=True)
print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)";
    let place = Place::new("git-memory");
    let repository = Repository::new(&place, "repository");
    let commit = repository.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let limit_mib = limits::GIT_MEMORY_BYTES_MAX / limits::MEBIBYTE;
    let entry = format!("1 .M N... 100644 100644 100644 {commit} {commit} {}\\0", "x".repeat(900));
    for (work, modified) in [
        // Memory that is not used does not count for the measurement, but for the limit.
        (format!("mmap.mmap(-1, {} << 20, flags=mmap.MAP_PRIVATE)", limit_mib - 64), Some(false)),
        (format!("mmap.mmap(-1, {} << 20, flags=mmap.MAP_PRIVATE)", limit_mib + 1), None),
        (format!("[write(b'{entry}' * 256) for _ in range(320)]"), Some(true)),
        ("[write(b'x' * (1 << 20)) for _ in range(80)]".to_owned(), None),
    ] {
        let script = format!(
            "#!/usr/bin/env python3
import mmap, sys
write = sys.stdout.buffer.write
if 'rev-parse' in sys.argv:
    print('{commit}')
else:
    write(b'# branch.oid {commit}\\0')
    {work}
"
        );
        let programs = place.directory.join("programs");
        std::fs::create_dir_all(&programs).unwrap();
        std::fs::write(programs.join("git"), script).unwrap();
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(programs.join("git"), executable).unwrap();
        let mut command = repository.command("python3");
        command.args(["-c", MEASURE, common::LOGRUN, "true"]);
        command.env("LOGRUN_GIT_WAIT_MS_MAX", "10000");
        let path = format!("{}:{}", programs.display(), std::env::var("PATH").unwrap());
        let output = run(command.env("PATH", path));
        let record = place.last_git_record();
        let title = work.chars().take(40).collect::<String>();
        assert_eq!(record.modified, modified, "{title}: {record:?} {output:?}");
        let problem = modified.is_none().then_some("git failed");
        assert_eq!(record.problem.as_deref(), problem, "{title}");
        assert_eq!(record.commit.as_ref(), Some(&commit), "{title}");
        let peak_kib: u64 = text(&output.stdout).trim().parse().unwrap();
        assert!(peak_kib < 64 * 1024, "{title}: {peak_kib} KiB");
    }
}
