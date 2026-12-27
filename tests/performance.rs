//! Measures the success criteria about speed, memory and size (SC-002 to SC-005 and SC-009). Takes
//! about a minute and up to 3 GB of disk space, so it only runs when asked for:
//!
//! `cargo test --release --test performance -- --ignored --test-threads=1 --nocapture`

mod common;

use common::{Place, run, wait_until};
use logrun::limits::{self, MEBIBYTE};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const GIGABYTE: u64 = 1_000_000_000;

/// Middle and largest value of some measurements.
fn summary(mut values: Vec<Duration>) -> (Duration, Duration) {
    if cfg!(debug_assertions) {
        println!("NOTE: this is not a release build");
    }
    values.sort_unstable();
    (values[values.len() / 2], values[values.len() - 1])
}

fn time(command: &mut Command) -> Duration {
    let started = Instant::now();
    let status = command.status().unwrap();
    let duration = started.elapsed();
    assert!(status.success(), "{command:?}");
    duration
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Goal: SC-002: 100 runs that start at the same moment are all recorded, 20 times out of 20.
/// Method: start 100 runs without waiting in between, each time with a new store, and count the
/// complete records and the bytes.
#[test]
#[ignore = "measures a release build"]
fn a_hundred_runs_at_once_are_recorded_every_time() {
    let mut durations = Vec::new();
    for round in 0..20 {
        let place = Place::new(&format!("at-once-{round}"));
        let started = Instant::now();
        let children: Vec<Child> = (0..100)
            .map(|number: u32| {
                let mut command = place.logrun(&["echo", &number.to_string()]);
                command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap()
            })
            .collect();
        for child in children {
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.code(), Some(0));
            assert!(output.stderr.is_empty(), "{output:?}");
        }
        durations.push(started.elapsed());
        let complete = "SELECT count(*) FROM runs WHERE recording = 'complete'";
        assert_eq!(place.number(complete), 100, "round {round}");
        assert_eq!(place.number("SELECT count(*) FROM runs"), 100, "round {round}");
        assert_eq!(place.number("SELECT sum(length(bytes)) FROM run_output"), 290);
    }
    let (median, slowest) = summary(durations);
    println!(
        "SC-002: 20 rounds of 100 runs, median {:.0} ms, slowest {:.0} ms",
        milliseconds(median),
        milliseconds(slowest)
    );
}

/// Goal: SC-003: output appears within 50 ms. Method: send single lines through `cat`, with and
/// without the tool, and measure how long each takes to come back. That includes the way in.
#[test]
#[ignore = "measures a release build"]
fn output_appears_at_once() {
    let place = Place::new("latency");
    let mut slowest = Duration::ZERO;
    for (name, mut command) in [
        ("direct", place.command("cat")),
        ("first run", place.logrun(&["cat"])),
        ("second run", place.logrun(&["cat"])),
    ] {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let mut durations = Vec::new();
        for _ in 0..300 {
            let started = Instant::now();
            stdin.write_all(b"a line of output\n").unwrap();
            let mut line = [0; 17];
            stdout.read_exact(&mut line).unwrap();
            durations.push(started.elapsed());
            // Commits happen every 250 ms, so that some of them fall between two lines.
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(stdin);
        assert!(child.wait().unwrap().success());
        // The first line also waits for the start of the program and, if this is the first run ever,
        // until the new store is safely on disk.
        let first = durations.remove(0);
        let (median, largest) = summary(durations);
        println!(
            "SC-003: {name}: median {:.3} ms, slowest {:.3} ms, first {:.3} ms",
            milliseconds(median),
            milliseconds(largest),
            milliseconds(first)
        );
        slowest = largest.max(first);
    }
    assert!(slowest < Duration::from_millis(50), "{slowest:?}");
}

/// Goal: SC-004: a short command takes less than 25 ms longer. Method: run `true` in turns with and
/// without the tool, and compare the medians.
#[test]
#[ignore = "measures a release build"]
fn short_commands_stay_short() {
    let place = Place::new("short");
    let (mut direct, mut recorded) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        direct.push(time(&mut place.command("true")));
        recorded.push(time(&mut place.logrun(&["true"])));
    }
    let ((direct, _), (recorded, slowest)) = (summary(direct), summary(recorded));
    println!(
        "SC-004: short command: {:.2} ms, recorded {:.2} ms (slowest {:.2} ms)",
        milliseconds(direct),
        milliseconds(recorded),
        milliseconds(slowest)
    );
    assert!(recorded < direct + Duration::from_millis(25));
}

/// Goal: SC-004: a command that prints 1 GB takes at most 25% or 150 ms longer than when its output
/// passes through a plain pipe. Method: run it in turns with the tool and with `cat`, and compare
/// the medians. Do the same with the output going on to another program.
#[test]
#[ignore = "measures a release build"]
fn long_output_is_not_held_up() {
    let place = Place::new("long");
    let command = format!("head -c {GIGABYTE} /dev/zero");
    for (name, target) in [("to a file", "> /dev/null"), ("to a program", "| cat > /dev/null")] {
        let plain = format!("{command} | cat {target}");
        let recorded = format!("{} {command} {target}", common::LOGRUN);
        let (mut plain_times, mut recorded_times) = (Vec::new(), Vec::new());
        for _ in 0..15 {
            plain_times.push(time(place.command("sh").args(["-c", &plain])));
            recorded_times.push(time(place.command("sh").args(["-c", &recorded])));
        }
        let ((plain, _), (recorded, slowest)) = (summary(plain_times), summary(recorded_times));
        println!(
            "SC-004: 1 GB {name}: {:.0} ms, recorded {:.0} ms (slowest {:.0} ms)",
            milliseconds(plain),
            milliseconds(recorded),
            milliseconds(slowest)
        );
        let allowed = (plain / 4).max(Duration::from_millis(150));
        assert!(recorded <= plain + allowed, "{name}: at most {allowed:?} longer");
    }
}

/// Goal: SC-005: memory stays below 64 MiB for 10 GB of output. Method: ask the system for the
/// largest amount that the tool has used so far, until it ends. Do it with the default settings and
/// with the largest last part.
#[test]
#[ignore = "measures a release build"]
fn memory_does_not_grow_with_the_output() {
    let place = Place::new("memory");
    for tail_mib in ["1", "16"] {
        let size = (10 * GIGABYTE).to_string();
        let mut command = place.logrun(&["head", "-c", &size, "/dev/zero"]);
        command.env("LOGRUN_TAIL_SIZE_MIB_MAX", tail_mib);
        let mut child = command.stdout(Stdio::null()).spawn().unwrap();
        let path = format!("/proc/{}/status", child.id());
        let mut peak_kib = 0;
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(60));
            let status = std::fs::read_to_string(&path).unwrap_or_default();
            let peak = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
            let peak = peak.map(|peak| peak.trim_end_matches("kB").trim().parse::<u64>().unwrap());
            peak_kib = peak.unwrap_or(0).max(peak_kib);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(child.wait().unwrap().success());
        println!(
            "SC-005: 10 GB with a last part of {tail_mib} MiB: at most {:.1} MiB in {:.1} s",
            f64::from(u32::try_from(peak_kib).unwrap()) / 1024.0,
            started.elapsed().as_secs_f64()
        );
        assert!(peak_kib > 0);
        assert!(peak_kib < 64 * 1024, "{peak_kib} KiB");
        let record = place.records().pop().unwrap();
        assert_eq!(record.recording, "cut");
    }
}

/// Goal: SC-009: the store stays within 1 GiB while 5 GiB are recorded, and only the oldest runs
/// go. Method: record 80 runs of 64 MiB each, and look at the files after each run. The runs may
/// wait for the disk as long as they need. By default, a run on a very slow disk leaves cleaning up
/// to the next one, and the store is too large until then.
#[test]
#[ignore = "measures a release build"]
fn the_store_keeps_to_its_limit() {
    const RUNS: i64 = 80;
    let place = Place::new("size-limit");
    let size = 64 * MEBIBYTE;
    let store_size_max = 1024 * MEBIBYTE;
    let store_size = || -> u64 {
        let files = std::fs::read_dir(place.store_path().parent().unwrap()).unwrap();
        files.map(|file| file.unwrap().metadata().unwrap().len()).sum()
    };
    let mut largest = 0;
    let mut durations = Vec::new();
    for _ in 0..RUNS {
        let mut command = place.logrun(&["head", "-c", &size.to_string(), "/dev/zero"]);
        command.env("LOGRUN_STORE_SIZE_MIB_MAX", "1024").stdout(Stdio::null());
        command.env("LOGRUN_STORAGE_WAIT_MS_MAX", limits::STORAGE_WAIT_MS_MAX.to_string());
        durations.push(time(&mut command));
        largest = largest.max(store_size());
        assert!(largest <= store_size_max, "{largest} bytes");
    }
    let (median, slowest) = summary(durations);
    let kept = place.number("SELECT count(*) FROM runs");
    println!(
        "SC-009: {RUNS} runs of 64 MiB: at most {} MiB, {kept} runs kept, median {:.0} ms, \
         slowest {:.0} ms",
        largest.div_ceil(MEBIBYTE),
        milliseconds(median),
        milliseconds(slowest)
    );
    // No gaps: only the oldest are missing, and no more of them than necessary.
    assert_eq!(place.number("SELECT max(run_id) FROM runs"), RUNS);
    assert_eq!(place.number("SELECT min(run_id) FROM runs"), RUNS - kept + 1);
    assert!(kept >= 11, "only {kept} runs are left");
    let complete = "SELECT count(*) FROM runs WHERE recording = 'complete'";
    assert_eq!(place.number(complete), kept);
    let bytes = i64::try_from(size).unwrap() * kept;
    assert_eq!(place.number("SELECT sum(length(bytes)) FROM run_output"), bytes);
}

/// Goal: the tool is as fast when many runs share the store. Method: let eight runs print 200 MB
/// each at the same time, and check that all are recorded without a warning.
#[test]
#[ignore = "measures a release build"]
fn parallel_runs_share_the_store() {
    let place = Place::new("parallel");
    let started = Instant::now();
    let mut children: Vec<Child> = (0..8)
        .map(|_| {
            let mut command = place.logrun(&["head", "-c", "200000000", "/dev/zero"]);
            command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap()
        })
        .collect();
    for child in &mut children {
        wait_until("the end of a run", || child.try_wait().unwrap().is_some());
        let mut messages = String::new();
        child.stderr.take().unwrap().read_to_string(&mut messages).unwrap();
        assert_eq!(messages, "");
    }
    println!("Eight runs of 200 MB at once: {:.0} ms", milliseconds(started.elapsed()));
    assert_eq!(place.number("SELECT count(*) FROM runs WHERE recording = 'cut'"), 8);
    // The store still works for others.
    assert!(run(&mut place.logrun(&["true"])).stderr.is_empty());
}
