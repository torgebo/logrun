//! Story 2: interrupting, stopping and killing work as without the tool, and records say how the
//! command ended (R6).

mod common;

use common::{ALL_SHOWN, LOGRUN, Place, Repository, User};
use common::{exists, processes_in, require, run, text, wait, wait_until};
use logrun::platform::command::send_signal;
use logrun::platform::database::Access;
use logrun::platform::system::signal_name;
use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SIGNALS: [(i32, &str); 7] = [
    (libc::SIGHUP, "SIGHUP"),
    (libc::SIGINT, "SIGINT"),
    (libc::SIGQUIT, "SIGQUIT"),
    (libc::SIGTERM, "SIGTERM"),
    (libc::SIGUSR1, "SIGUSR1"),
    (libc::SIGUSR2, "SIGUSR2"),
    (libc::SIGALRM, "SIGALRM"),
];

/// Starts a command that prints its process ID first, and returns that.
fn start(command: &mut Command) -> (Child, i32) {
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut line = Vec::new();
    let mut byte = [0; 1];
    let stdout = child.stdout.as_mut().unwrap();
    while byte != *b"\n" {
        stdout.read_exact(&mut byte).unwrap();
        line.push(byte[0]);
    }
    let process = text(&line).trim().parse().unwrap();
    (child, process)
}

/// Waits until a shell has replaced itself with `sleep`. Before that, signals can get lost: `bash` and
/// the shell of Alpine ignore SIGQUIT, and start the program without this setting.
fn wait_for_sleep(process: i32) {
    let name = || std::fs::read_to_string(format!("/proc/{process}/comm"));
    wait_until("the shell to become `sleep`", || name().is_ok_and(|name| name == "sleep\n"));
}

fn process_state(process: i32) -> Option<char> {
    let status = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    status.rsplit(") ").next()?.chars().next()
}

/// Goal: scenarios 2 and 4: a signal sent to the tool ends the command, the tool ends by the same
/// signal, and the record names it. No crash dump of the tool is left. Method: send each signal to
/// the tool alone, while the command waits.
#[test]
fn signals_from_other_processes_are_passed_on() {
    let place = Place::new("passed-on");
    for (signal, name) in SIGNALS {
        let script = "ulimit -c 0; echo $$; exec sleep 60";
        let (mut tool, command) = start(&mut place.logrun(&["sh", "-c", script]));
        wait_for_sleep(command);
        send_signal(tool.id().cast_signed(), signal).unwrap();
        let status = wait(&mut tool);
        assert_eq!(status.signal(), Some(signal), "{name}");
        assert!(!status.core_dumped(), "{name}");
        assert!(!exists(command), "{name}");
        place.records().pop().unwrap().assert_killed(i64::from(signal), name);
    }
}

/// Goal: a command that handles a signal decides itself how it ends. Method: send SIGTERM to a tool
/// whose command cleans up and returns 7.
#[test]
fn commands_can_handle_signals() {
    let place = Place::new("handled");
    let script = "trap 'echo cleaning; exit 7' TERM; echo $$; while :; do sleep 0.01; done";
    require("bash");
    let (mut tool, _) = start(&mut place.logrun(&["bash", "-c", script]));
    send_signal(tool.id().cast_signed(), libc::SIGTERM).unwrap();
    assert_eq!(wait(&mut tool).code(), Some(7));
    let record = place.record();
    record.assert_exited(7);
    assert!(text(&place.output(1, 1)).ends_with("cleaning\n"));
}

/// Goal: signals that were ignored before the start stay ignored, as with `nohup`. Method: ignore
/// SIGHUP, send it to both processes and see both go on.
#[test]
fn ignored_signals_stay_ignored() {
    let place = Place::in_memory("ignored");
    let script = format!("trap '' HUP; exec {LOGRUN} sh -c 'echo $$; sleep 1; exit 5'");
    let (mut tool, command) = start(place.command("sh").args(["-c", &script]));
    send_signal(tool.id().cast_signed(), libc::SIGHUP).unwrap();
    send_signal(command, libc::SIGHUP).unwrap();
    assert_eq!(wait(&mut tool).code(), Some(5));
    place.record().assert_exited(5);
}

/// Goal: a timer that was set before the tool was started ends the command, as in a direct run.
/// Method: use the usual one-line replacement for `timeout`.
#[test]
fn timers_from_before_the_start_end_the_command() {
    let place = Place::new("timer");
    let script = "alarm 1; exec @ARGV or die";
    let mut command = place.command("perl");
    let output = run(command.args(["-e", script, LOGRUN, "sleep", "60"]));
    assert_eq!(output.status.signal(), Some(libc::SIGALRM), "{output:?}");
    place.record().assert_killed(14, "SIGALRM");
}

/// Goal: a signal is never lost, no matter how early it arrives. Method: send SIGTERM at different
/// moments right after the start, until several signals have come before and after the command's
/// start. Looking up Git information would take most of this time, so it has a test of its own.
#[test]
fn early_signals_are_not_lost() {
    let place = Place::new("early");
    run(&mut place.logrun(&["true"]));
    for number in 0..60_u32 {
        let mut command = place.logrun(&["sleep", "20"]);
        let mut tool = command.env("LOGRUN_GIT_WAIT_MS_MAX", "0").spawn().unwrap();
        std::thread::sleep(Duration::from_micros(u64::from(number) * 100));
        send_signal(tool.id().cast_signed(), libc::SIGTERM).unwrap();
        let start = Instant::now();
        let status = wait(&mut tool);
        assert_eq!(status.signal(), Some(libc::SIGTERM), "attempt {number}");
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    let killed = place.number("SELECT count(*) FROM runs WHERE signal_name = 'SIGTERM'");
    assert!(killed > 5, "{killed}");
    let others = "SELECT count(*) FROM runs WHERE recording != 'complete'
        OR (outcome = 'exited' AND run_id > 1)";
    assert_eq!(place.number(others), 0);
}

/// Goal: scenario 1: Ctrl-C interrupts the command once, and a loop in the shell stops too.
/// Method: press it during a loop, and count how often the command noticed it.
#[test]
fn an_interrupt_key_ends_the_whole_loop() {
    let place = Place::new("interrupt");
    let command = "trap 'echo caught; trap - INT; kill -INT $$' INT; echo ready; \
        while :; do sleep 0.01; done";
    let script = format!("for i in 1 2 3; do {LOGRUN} bash -c \"$0\"; done; echo not reached");
    require("bash");
    let arguments = ["bash", "-c", &script, command];
    let mut user = User::start(&place, &arguments, ALL_SHOWN);
    user.wait_for("ready");
    user.press(b"\x03");
    let status = user.end();
    assert_eq!(status.signal(), Some(libc::SIGINT), "{}", user.screen_text());
    assert_eq!(user.screen_text().matches("ready").count(), 1);
    assert_eq!(user.screen_text().matches("caught").count(), 1);
    assert!(!user.shows("not reached"));
    place.record().assert_killed(2, "SIGINT");
}

/// Goal: scenario 3: when the reader of a pipeline is gone, the command's next write fails, and
/// the pipeline ends at once. Method: read a line of a command that writes slowly, and then only
/// close the pipe.
#[test]
fn a_closed_pipeline_ends_the_command() {
    let place = Place::new("pipeline");
    let script = "echo $$; while :; do echo line; sleep 0.02; done";
    require("bash");
    let (mut tool, command) = start(&mut place.logrun(&["bash", "-c", script]));
    let start = Instant::now();
    drop(tool.stdout.take());
    assert_eq!(wait(&mut tool).signal(), Some(libc::SIGPIPE));
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(!exists(command));
    place.record().assert_killed(13, "SIGPIPE");
}

/// Goal: losing one reader leaves the other stream alone. Method: close stdout, let the command write
/// there until that fails, and go on reading stderr. Processes that other tests are starting at this
/// moment can keep the pipe open a little longer, so the command tries for up to 10 seconds.
#[test]
fn the_other_stream_goes_on() {
    let place = Place::new("other-stream");
    let script = "trap '' PIPE; echo $$; for i in {1..1000}; do echo x || break; sleep 0.01; done \
        2>/dev/null; echo $((i < 1000)) >&2";
    require("bash");
    let (mut tool, _) = start(&mut place.logrun(&["bash", "-c", script]));
    drop(tool.stdout.take());
    let output = tool.wait_with_output().unwrap();
    assert_eq!(text(&output.stderr), "1\n");
    assert_eq!(output.status.code(), Some(0));
}

/// Goal: scenario 5: Ctrl-Z suspends command and tool together, the output so far is stored, and
/// `fg` continues both. Method: do that in a shell, with a command that counts.
#[test]
fn a_run_can_be_suspended_and_resumed() {
    let place = Place::in_memory("suspend");
    let command =
        "bash -c 'echo pid=$$.; for i in {1..300}; do echo n$i; sleep 0.01; done; exit 4'";
    let mut user = User::start_in_shell(&place, command);
    user.wait_for("n5");
    let screen = user.screen_text();
    let process = screen.rsplit("pid=").next().unwrap().split('.').next().unwrap();
    let process: i32 = process.parse().unwrap();
    user.press(b"\x1a");
    user.wait_for("Stopped");
    user.wait_for("<148>");
    assert_eq!(process_state(process), Some('T'));
    let before = user.screen.len();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!user.look(Duration::from_millis(100)), "{}", user.screen_text());
    assert_eq!(user.screen.len(), before);
    // Nobody can tell what is on its way to a stopped tool, so everything has to be stored now.
    let stored = text(&place.output(1, 1));
    let shown = user.screen_text();
    let last = stored.trim_end().rsplit('\n').next().unwrap();
    assert!(shown.contains(last), "{last}");
    assert_eq!(place.record().recording, "unfinished");
    user.screen.clear();
    user.press(b"fg\n");
    user.wait_for("n300");
    user.wait_for("<4>");
    user.press(b"exit\n");
    user.end();
    let record = place.record();
    record.assert_exited(4);
    assert_eq!(text(&place.output(1, 1)).matches('n').count(), 300);
}

/// Goal: a suspended full-screen program can be used again afterwards, and the shell gets a usable
/// terminal in between. Method: suspend and resume `less` in a shell.
#[test]
fn full_screen_programs_can_be_suspended() {
    let place = Place::new("suspend-less");
    require("less");
    let mut user = User::start_in_shell(&place, "less /etc/services");
    user.wait_for("tcp");
    user.wait_for_calm();
    assert!(user.modes().delivers_single_keys());
    user.press(b"\x1a");
    user.wait_for("Stopped");
    user.screen.clear();
    user.press(b"echo $((40 + 2))\n");
    user.wait_for("42");
    user.screen.clear();
    user.press(b"fg\n");
    user.wait_for("tcp");
    user.wait_for_calm();
    assert!(user.modes().delivers_single_keys());
    user.screen.clear();
    user.press(b"q");
    user.wait_for("<0>");
    user.press(b"exit\n");
    user.end();
    place.record().assert_exited(0);
}

/// Goal: a run in the background does not touch the terminal. Method: start one that changes the
/// modes of its terminal, while a foreground program is waiting, and look at the real terminal.
#[test]
fn background_runs_leave_the_terminal_alone() {
    let place = Place::in_memory("background");
    let command =
        "sh -c 'stty -echo -icanon <&2; echo chan''ged; sleep 0.3' & sleep 0.2; echo mid''dle;
        sleep 0.4; echo la''st";
    let mut user = User::start_in_shell(&place, &command.replace('\n', ""));
    user.wait_for("changed");
    user.wait_for("middle");
    assert!(!user.modes().delivers_single_keys(), "{}", user.screen_text());
    user.wait_for("last");
    user.press(b"exit\n");
    user.end();
    place.record().assert_exited(0);
}

/// Goal: once the command has ended, a signal ends the wait for processes that hold its output
/// open, and the status stays that of the command. Method: leave a process behind and send each of
/// the four signals.
#[test]
fn a_signal_ends_the_wait_for_background_processes() {
    let place = Place::new("wait-signal");
    for (signal, name) in &SIGNALS[..4] {
        let script = "echo $$; sleep 60 & echo $! >&2; echo last; exit 6";
        require("bash");
        let mut command = place.logrun(&["bash", "-c", script]);
        let (mut tool, process) = start(&mut command);
        wait_until("the end of the command", || !exists(process));
        std::thread::sleep(Duration::from_millis(50));
        assert!(tool.try_wait().unwrap().is_none(), "{name}");
        send_signal(tool.id().cast_signed(), *signal).unwrap();
        // Its output stays open, so only the status can be waited for.
        assert_eq!(wait(&mut tool).code(), Some(6), "{name}");
        let record = place.records().pop().unwrap();
        record.assert_exited(6);
        assert!(text(&place.output(record.run_id, 1)).ends_with("last\n"));
        let background = text(&place.output(record.run_id, 2)).trim().parse().unwrap();
        send_signal(background, libc::SIGKILL).unwrap();
    }
}

/// Goal: a command killed with SIGKILL is recorded, and so is the tool's own end. Method: kill the
/// command, not the tool.
#[test]
fn a_killed_command_is_recorded() {
    let place = Place::new("killed");
    let (mut tool, command) = start(&mut place.logrun(&["sh", "-c", "echo $$; exec sleep 60"]));
    send_signal(command, libc::SIGKILL).unwrap();
    assert_eq!(wait(&mut tool).signal(), Some(libc::SIGKILL));
    place.record().assert_killed(9, "SIGKILL");
}

/// Goal: the end of the command is noticed even if it was killed while both were suspended. Method:
/// stop the command, wait until the tool has stopped too, kill the command and continue the tool.
#[test]
fn killing_a_suspended_command_ends_the_run() {
    let place = Place::new("killed-suspended");
    let (mut tool, command) = start(&mut place.logrun(&["sh", "-c", "echo $$; exec sleep 60"]));
    let tool_process = tool.id().cast_signed();
    send_signal(command, libc::SIGSTOP).unwrap();
    wait_until("the tool to stop", || process_state(tool_process) == Some('T'));
    send_signal(command, libc::SIGKILL).unwrap();
    wait_until("the command to end", || process_state(command) == Some('Z'));
    send_signal(tool_process, libc::SIGCONT).unwrap();
    assert_eq!(wait(&mut tool).signal(), Some(libc::SIGKILL));
    place.record().assert_killed(9, "SIGKILL");
}

/// Goal: the tool is not left suspended when the command is killed while both are being suspended.
/// Method: lock the store, so that the tool cannot finish preparing for that, stop the command and
/// kill it. Then unlock the store.
#[test]
fn killing_a_stopping_command_ends_the_run() {
    let place = Place::new("killed-stopping");
    let (mut tool, command) = start(&mut place.logrun(&["sh", "-c", "echo $$; exec sleep 60"]));
    let database = place.database(Access::ReadAndWrite);
    database.begin().unwrap();
    send_signal(command, libc::SIGSTOP).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_ne!(process_state(tool.id().cast_signed()), Some('T'), "the store is still locked");
    send_signal(command, libc::SIGKILL).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    database.roll_back().unwrap();
    assert_eq!(wait(&mut tool).signal(), Some(libc::SIGKILL));
    place.record().assert_killed(9, "SIGKILL");
}

/// Goal: a crash of the command leaves only the command's crash dump. Method: let a command crash,
/// and look at the status of the tool. The command is a copy of the shell, because some systems
/// keep a report about every crash of an installed program. The copy has the usual name, because a
/// program that stands for many commands chooses among them by its name.
#[test]
fn a_crash_is_passed_on_without_a_second_dump() {
    let place = Place::new("crash");
    let shell = place.directory.join("sh");
    // Copied by a program of its own: a file that this process has open for writing cannot be run.
    assert!(place.command("cp").arg("/bin/sh").arg(&shell).status().unwrap().success());
    let script = "ulimit -c 0; kill -SEGV $$";
    let output = run(&mut place.logrun(&[shell.to_str().unwrap(), "-c", script]));
    assert_eq!(output.status.signal(), Some(libc::SIGSEGV));
    assert!(!output.status.core_dumped());
    place.record().assert_killed(11, "SIGSEGV");
}

/// Signals that leave a program running or only suspend it, unless it asks for something else.
const HARMLESS: [i32; 8] = [
    libc::SIGCHLD,
    libc::SIGCONT,
    libc::SIGSTOP,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
    libc::SIGURG,
    libc::SIGWINCH,
];

/// Goal: 001/FR-004 for every signal that ends programs, also for those that a C library reserves
/// for itself (32 and 33 in glibc, 32 to 34 in musl): the tool ends as the command does, without a
/// crash dump, and the record names the signal. Method: send each of them from outside to `sleep`,
/// which treats none of them in its own way, in a direct run and through the tool. A limit of one
/// byte keeps the system from creating dumps of the command, which can take seconds each. A limit
/// of 0 would have no effect where a program collects them.
#[test]
fn every_signal_ends_the_tool_like_the_command() {
    let place = Place::new("every-signal");
    require("sleep");
    require("prlimit");
    let arguments = ["sh", "-c", "prlimit --core=1 --pid $$; echo $$; exec sleep 60"];
    let mut signals_tested = 0;
    for signal in (1..=64).filter(|signal| !HARMLESS.contains(signal)) {
        let mut direct = place.command(arguments[0]);
        direct.args(&arguments[1..]);
        let ends_by = |command: &mut Command| {
            let (mut child, process) = start(command);
            wait_for_sleep(process);
            send_signal(process, signal).unwrap();
            wait(&mut child)
        };
        assert_eq!(ends_by(&mut direct).signal(), Some(signal), "in a direct run");
        let status = ends_by(&mut place.logrun(&arguments));
        assert_eq!(status.signal(), Some(signal), "through the tool: {status}");
        assert!(!status.core_dumped(), "signal {signal}");
        let record = place.records().pop().unwrap();
        record.assert_killed(i64::from(signal), signal_name(signal));
        assert_eq!(record.recording, "complete", "signal {signal}");
        signals_tested += 1;
    }
    assert_eq!(signals_tested, 56);
    assert_eq!(place.records().len(), signals_tested);
}

/// Goal: signals that were blocked when the tool started are blocked for the command too, also if a
/// C library reserves them. Method: block some with a direct system call, and let the command show
/// its blocked signals: directly, through the tool, and through a tool that replaces itself with
/// the command, because a pipe cannot be created before or after the tool has changed its signals.
#[test]
fn blocked_signals_stay_blocked() {
    const BLOCK: &str = "import ctypes, os, sys
number = {'x86_64': 14, 'aarch64': 135}[os.uname().machine]
mask = ctypes.c_uint64(sum(1 << (signal - 1) for signal in (32, 33, 34, 40)))
call = ctypes.CDLL(None).syscall
block, size = 0, ctypes.c_size_t(8)
assert call(ctypes.c_long(number), block, ctypes.byref(mask), None, size) == 0
os.execvp(sys.argv[1], sys.argv[1:])";
    let place = Place::new("blocked");
    let repository = Repository::new(&place, "repository");
    let command = ["grep", "SigBlk", "/proc/self/status"];
    let start_blocked = |arguments: &[&str]| {
        let mut python = repository.command("python3");
        python.args(["-c", BLOCK]).args(arguments);
        python
    };
    let expected = "SigBlk:\t0000008380000000\n";
    let direct = run(&mut start_blocked(&command));
    assert_eq!(text(&direct.stdout), expected, "{direct:?}");
    let through_tool = [&[LOGRUN], &command[..]].concat();
    let output = run(&mut start_blocked(&through_tool));
    assert_eq!(text(&output.stdout), expected, "{output:?}");
    assert_eq!(text(&output.stderr), "");
    place.record().assert_exited(0);
    if cfg!(feature = "fault_injection") {
        for fault in ["pipe:1:24", "pipe:2:24"] {
            let mut command = start_blocked(&through_tool);
            command.env("LOGRUN_GIT_WAIT_MS_MAX", "0");
            let output = run(command.env("LOGRUN_FAULT", fault));
            assert_eq!(text(&output.stdout), expected, "{fault}");
            assert!(text(&output.stderr).contains("output cannot be captured"), "{fault}");
        }
    }
}

/// Waits until the lookup of Git information hangs. The tool, the helper and Git are in the folder.
fn wait_for_lookup(repository: &Repository<'_>) {
    let is_git = |process: &i32| {
        let name = std::fs::read_to_string(format!("/proc/{process}/comm"));
        name.is_ok_and(|name| name == "git\n")
    };
    wait_until("the start of Git", || processes_in(&repository.directory).iter().any(is_git));
}

fn wait_for_end_of_lookup(repository: &Repository<'_>) {
    wait_until("the end of all processes", || processes_in(&repository.directory).is_empty());
}

/// Goal: while the tool looks up Git information, signals end it as they would have ended the
/// command: by the same signal, without starting the command, without a record, and with nothing left
/// behind (004/FR-007). Method: let Git wait forever, and send each signal to the tool alone.
#[test]
fn signals_end_the_lookup() {
    let place = Place::in_memory("lookup-ended");
    let repository = Repository::new(&place, "repository");
    repository.block(".git/config");
    for (signal, name) in SIGNALS {
        let mut command = repository.logrun(&["touch", "started"]);
        command.env("LOGRUN_GIT_WAIT_MS_MAX", "10000").stderr(Stdio::piped());
        let mut tool = command.spawn().unwrap();
        wait_for_lookup(&repository);
        send_signal(tool.id().cast_signed(), signal).unwrap();
        assert_eq!(wait(&mut tool).signal(), Some(signal), "{name}");
        assert!(tool.wait_with_output().unwrap().stderr.is_empty(), "{name}");
        wait_for_end_of_lookup(&repository);
        assert!(!repository.directory.join("started").exists(), "{name}");
        assert!(!place.store_path().exists(), "{name}: there is a store");
    }
}

/// Goal: the same with the keys of a terminal. Ctrl-C ends the lookup. Ctrl-Z suspends it, and after
/// `fg`, the run goes on. Method: press them in a shell while Git waits forever.
#[test]
fn keys_reach_the_lookup() {
    let place = Place::in_memory("lookup-keys");
    let repository = Repository::new(&place, "repository");
    repository.block(".git/config");
    let folder = repository.directory.to_str().unwrap();
    let mut user = User::start_in_shell(&place, "--version");
    let shell = user.process();
    // The shell waits for the tool alone. The helper and Git end or stop at almost the same time.
    let others = || {
        let mut processes = processes_in(&repository.directory);
        processes.retain(|process| *process != shell);
        processes
    };
    user.wait_for("<0>");
    user.press(format!("cd '{folder}'; export LOGRUN_GIT_WAIT_MS_MAX=2000\n").as_bytes());
    user.screen.clear();
    user.press(format!("{LOGRUN} echo sta''rted\n").as_bytes());
    wait_for_lookup(&repository);
    user.press(b"\x03");
    user.wait_for("<130>");
    assert!(!user.shows("started"), "{}", user.screen_text());
    assert!(!place.store_path().exists());
    wait_until("the end of the first lookup", || others().is_empty());
    user.screen.clear();
    user.press(format!("{LOGRUN} echo sta''rted\n").as_bytes());
    wait_for_lookup(&repository);
    user.press(b"\x1a");
    user.wait_for("Stopped");
    user.wait_for("<148>");
    let suspended = others();
    assert!(suspended.len() >= 3, "the tool, the helper and Git");
    let is_stopped = |process: &i32| process_state(*process) == Some('T');
    wait_until("all of them to stop", || suspended.iter().all(is_stopped));
    user.screen.clear();
    user.press(b"fg\n");
    user.wait_for("started");
    user.wait_for("<0>");
    user.press(b"exit\n");
    user.end();
    wait_for_end_of_lookup(&repository);
    place.record().assert_exited(0);
    assert_eq!(place.last_git_record().problem.as_deref(), Some("the time limit was reached"));
}

/// Goal: the lookup also works if the end of processes is ignored when the tool starts, and changes
/// nothing for the command, which finds the default then (a known limit). Method: ignore SIGCHLD, and
/// compare a run with the lookup to one without.
#[test]
fn an_ignored_end_of_processes_is_no_obstacle() {
    const IGNORE: &str = "import os, signal, sys
signal.signal(signal.SIGCHLD, signal.SIG_IGN)
os.execvp(sys.argv[1], sys.argv[1:])";
    let place = Place::new("lookup-ignored");
    let repository = Repository::new(&place, "repository");
    let command = ["grep", "SigIgn", "/proc/self/status"];
    let start = |limit_ms: &str| {
        let mut python = repository.command("python3");
        python.args(["-c", IGNORE, LOGRUN]).args(command);
        run(python.env("LOGRUN_GIT_WAIT_MS_MAX", limit_ms))
    };
    let (without, output) = (start("0"), start("10000"));
    assert!(text(&without.stdout).starts_with("SigIgn:"), "{without:?}");
    assert_eq!((output.status, &output.stdout), (without.status, &without.stdout));
    assert_eq!(text(&output.stderr), "");
    let record = place.last_git_record();
    assert_eq!((record.lookup.as_str(), record.modified), ("complete", Some(false)));
}
