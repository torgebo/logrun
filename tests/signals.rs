//! Story 2: interrupting, stopping and killing work as without the tool, and records say how the
//! command ended (R6).

mod common;

use common::{ALL_SHOWN, Heard, LOGRUN, Listener, Place, Repository, SIGNALS_SCRIPT};
use common::{UnseenSender, User, for_each_at_once, hearing_until};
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

/// All signals that a program can receive.
fn catchable() -> Vec<i32> {
    (1..=64).filter(|signal| ![libc::SIGKILL, libc::SIGSTOP].contains(signal)).collect()
}

/// The signals to send one after the other, and the one that shows that nothing else arrives.
fn all_with_markers() -> [(Vec<i32>, i32); 2] {
    let (all, last) = (catchable(), 64);
    [(all.into_iter().filter(|signal| *signal != last).collect(), last), (vec![last], 63)]
}

/// Goal: the tests of signals can see and send every one. Method: without the tool, send each
/// signal to a command that reports them: from this process, from a sender that cannot be seen, and
/// after all signals have been ignored.
#[test]
fn listeners_report_every_signal() {
    let place = Place::new("listeners");
    let mut unseen = UnseenSender::start(&place);
    for (signals, marker) in all_with_markers() {
        let words = hearing_until(marker);
        let mut listener = Listener::start(place.command(&words[0]).args(&words[1..]));
        assert_eq!(listener.process, listener.target());
        listener.assert_hears(&signals, marker, |process, signal| {
            send_signal(process, signal).unwrap();
        });
        let mut ignoring = place.command("perl");
        ignoring.args([SIGNALS_SCRIPT, "ignore"]).args(&words);
        let mut listener = Listener::start(&mut ignoring);
        listener.assert_hears(&signals, marker, |process, signal| unseen.send(process, signal));
    }
    let own = std::process::id().cast_signed();
    let words = hearing_until(64);
    let mut listener = Listener::start(place.command(&words[0]).args(&words[1..]));
    send_signal(listener.process, libc::SIGINT).unwrap();
    assert_eq!(listener.next(), Some(Heard { number: libc::SIGINT, reason: 0, sender: own }));
    unseen.send(listener.process, libc::SIGINT);
    assert_eq!(listener.next(), Some(Heard { number: libc::SIGINT, reason: -1, sender: 0 }));
}

/// Goal: 008/FR-002: a signal from outside a container reaches the command once, although the tool
/// cannot see its sender. This includes those that a terminal sends to all programs itself. Method:
/// send the usual signals with the process number 0 to the tool alone.
#[test]
fn signals_from_outside_a_container_are_passed_on() {
    let place = Place::new("from-outside");
    let mut unseen = UnseenSender::start(&place);
    let mut signals: Vec<i32> = SIGNALS.iter().map(|(signal, _)| *signal).collect();
    signals.extend([libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU]);
    let marker = libc::SIGXFSZ;
    for signal in signals {
        let mut listener = Listener::start(&mut place.logrun(&hearing_until(marker)));
        listener.assert_hears(&[signal], marker, |tool, signal| unseen.send(tool, signal));
    }
}

/// Goal: 008/FR-001, FR-003 and SC-001: each signal that is sent to the tool alone reaches the
/// command exactly once, and does not end the tool. Method: send all of them one after the other,
/// in 10 runs from this process and in 10 from a sender that the tool cannot see.
#[test]
fn every_signal_reaches_the_command_once() {
    let place = Place::new("every-once");
    let trials: Vec<usize> = (0..20).collect();
    for_each_at_once(&trials, |trial| {
        let mut unseen = UnseenSender::start(&place);
        for (signals, marker) in all_with_markers() {
            let mut listener = Listener::start(&mut place.logrun(&hearing_until(marker)));
            listener.assert_hears(&signals, marker, |tool, signal| match trial % 2 {
                0 => send_signal(tool, signal).unwrap(),
                _ => unseen.send(tool, signal),
            });
        }
    });
    let complete = "SELECT count(*) FROM runs WHERE recording = 'complete' AND exit_code = 0";
    assert_eq!(place.number(complete), 40);
}

/// Goal: 008/FR-009: signals that were ignored when the tool started reach a command that expects
/// them, as in a direct run. Method: the same with all signals ignored.
#[test]
fn ignored_signals_reach_a_command_that_expects_them() {
    let place = Place::new("ignored-once");
    for (signals, marker) in all_with_markers() {
        let mut command = place.command("perl");
        command.args([SIGNALS_SCRIPT, "ignore", LOGRUN]).args(hearing_until(marker));
        let mut listener = Listener::start(&mut command);
        listener.assert_hears(&signals, marker, |tool, signal| {
            send_signal(tool, signal).unwrap();
        });
    }
}

/// Goal: signals that arrive at almost the same time are all passed on, and real-time signals as
/// often as they were sent. Method: send several to a running tool and to one that cannot react.
#[test]
fn many_signals_at_once_all_arrive() {
    let place = Place::new("at-once");
    let signals = [1, 2, 3, 6, 10, 15, 24, 33, 40, 40, 40, 50, 62];
    for is_stopped in [false, true] {
        let mut listener = Listener::start(&mut place.logrun(&hearing_until(64)));
        let tool = listener.target();
        if is_stopped {
            send_signal(tool, libc::SIGSTOP).unwrap();
            wait_until("the tool to stop", || process_state(tool) == Some('T'));
        }
        for signal in signals {
            send_signal(tool, signal).unwrap();
        }
        if is_stopped {
            send_signal(tool, libc::SIGCONT).unwrap();
        }
        let mut arrived = Vec::new();
        while arrived.len() < signals.len() {
            let heard = listener.next().expect("more signals").number;
            // The command may be told that the tool was continued.
            arrived.extend(Some(heard).filter(|number| *number != libc::SIGCONT));
        }
        arrived.sort_unstable();
        assert_eq!(arrived, signals, "stopped: {is_stopped}");
        listener.assert_hears(&[], 64, |tool, marker| send_signal(tool, marker).unwrap());
    }
}

/// What a signal has done to a program.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Effect {
    Killed(i32),
    Stopped,
    None,
}

/// Goal: 008/FR-005 and SC-002: the caller sees the same as in a direct run, nothing is left, and
/// the record names the signal. Method: send each signal to `sleep`, directly and through the tool.
/// A limit of one byte keeps the system from creating crash dumps, see above.
#[test]
fn every_signal_has_the_same_effect_as_in_a_direct_run() {
    let base = Place::new("same-effect");
    require("prlimit");
    let words = ["sh", "-c", "prlimit --core=1 --pid $$; echo $$; exec sleep 60"];
    for_each_at_once(&catchable(), |signal| {
        let signal = *signal;
        let place = Place { directory: base.directory.join(signal.to_string()) };
        std::fs::create_dir(&place.directory).unwrap();
        let effect_on = |command: &mut Command, expected: Option<Effect>| {
            let (mut child, process) = start(command);
            wait_for_sleep(process);
            let target = child.id().cast_signed();
            send_signal(target, signal).unwrap();
            if !HARMLESS.contains(&signal) {
                return Effect::Killed(wait(&mut child).signal().unwrap());
            }
            let has_stopped = || [target, process].map(process_state) == [Some('T'); 2];
            if expected == Some(Effect::Stopped) {
                wait_until("tool and command to stop", has_stopped);
            }
            std::thread::sleep(Duration::from_millis(200));
            let effect = if has_stopped() { Effect::Stopped } else { Effect::None };
            send_signal(target, libc::SIGCONT).unwrap();
            send_signal(target, libc::SIGTERM).unwrap();
            assert_eq!(wait(&mut child).signal(), Some(libc::SIGTERM), "after signal {signal}");
            effect
        };
        let direct = effect_on(place.command(words[0]).args(&words[1..]), None);
        let effect = effect_on(&mut place.logrun(&words), Some(direct));
        assert_eq!(effect, direct, "signal {signal}");
        let end = if let Effect::Killed(signal) = direct { signal } else { libc::SIGTERM };
        place.record().assert_killed(end.into(), signal_name(end));
        assert_eq!(place.record().recording, "complete");
        assert_eq!(processes_in(&place.directory), [0; 0], "signal {signal}");
    });
}

/// The process with this name that a test has started in its folder.
fn process_named(place: &Place, wanted: &str) -> i32 {
    let mut found = None;
    let name = |process: i32| std::fs::read_to_string(format!("/proc/{process}/comm"));
    wait_until("a process", || {
        let mut processes = processes_in(&place.directory).into_iter();
        let is_wanted = |process: &i32| name(*process).is_ok_and(|name| name.trim() == wanted);
        found = processes.find(is_wanted);
        found.is_some()
    });
    found.unwrap()
}

/// Goal: 008/FR-008: after the end of the command, HUP, INT, QUIT, TERM and ABRT end the wait for
/// output of others, and no signal ends the tool in another way. Those that were ignored at the
/// start change nothing. Method: leave a process behind that holds the output open, and send each
/// signal. The five that end the wait are sent once more with all signals ignored.
#[test]
fn signals_after_the_end_of_the_command() {
    const ENDING: [i32; 5] =
        [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGABRT, libc::SIGTERM];
    let base = Place::new("after-end");
    require("bash");
    let script = "echo $$; sleep 60 & exit 6";
    let ignored = ENDING.map(|signal| (signal, true));
    let cases: Vec<_> = catchable().into_iter().map(|signal| (signal, false)).collect();
    for_each_at_once(&[&cases[..], &ignored].concat(), |(signal, is_ignored)| {
        let name = format!("{signal}-{is_ignored}");
        let place = Place { directory: base.directory.join(&name) };
        std::fs::create_dir(&place.directory).unwrap();
        let mut command = place.logrun(&["bash", "-c", script]);
        if *is_ignored {
            command = place.command("perl");
            command.args([SIGNALS_SCRIPT, "ignore", LOGRUN, "bash", "-c", script]);
        }
        let (mut tool, process) = start(&mut command);
        wait_until("the end of the command", || !exists(process));
        std::thread::sleep(Duration::from_millis(50));
        send_signal(tool.id().cast_signed(), *signal).unwrap();
        let background = process_named(&place, "sleep");
        if *is_ignored || !ENDING.contains(signal) {
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(tool.try_wait().unwrap(), None, "{name}");
            // Some of the signals may have suspended it.
            send_signal(tool.id().cast_signed(), libc::SIGCONT).unwrap();
            send_signal(background, libc::SIGKILL).unwrap();
        }
        assert_eq!(wait(&mut tool).code(), Some(6), "{name}");
        place.record().assert_exited(6);
        assert_eq!(place.record().recording, "complete", "{name}");
        // Has ended already if the signal had no effect.
        let _ = send_signal(background, libc::SIGKILL);
    });
}

/// Goal: a second ABRT after the end of the command also stops waiting for a reader that has
/// stopped reading. Method: a command writes more than fits into the pipe that nobody reads.
#[test]
fn a_second_abort_ends_the_wait_for_a_reader() {
    let place = Place::new("second-abort");
    let script = "echo $$; head -c 100000 /dev/zero; exit 6";
    let (mut tool, command) = start(&mut place.logrun(&["sh", "-c", script]));
    wait_until("the end of the command", || !exists(command));
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(tool.try_wait().unwrap(), None);
        send_signal(tool.id().cast_signed(), libc::SIGABRT).unwrap();
    }
    assert_eq!(wait(&mut tool).code(), Some(6));
    place.record().assert_exited(6);
}

/// Goal: after the end of the command, the tool can still be suspended. Method: in a shell, leave a
/// process behind, send each stopping signal to the tool alone, and continue it with `fg`.
#[test]
fn a_waiting_tool_can_be_suspended() {
    let base = Place::new("suspended-late");
    let signals = [libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU];
    for_each_at_once(&signals, |signal| {
        let place = Place { directory: base.directory.join(signal.to_string()) };
        std::fs::create_dir(&place.directory).unwrap();
        let mut user = User::start_in_shell(&place, "sh -c 'sleep 60 & echo over.; exit 4'");
        // The first time, the shell shows the words as they were typed.
        user.wait_for("over.\r\n");
        let tool = process_named(&place, "logrun");
        let parent = |process: i32| -> Option<i32> {
            let stat = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
            stat.rsplit(") ").next()?.split(' ').nth(1)?.parse().ok()
        };
        wait_until("the end of the command", || {
            !processes_in(&place.directory).into_iter().any(|process| parent(process) == Some(tool))
        });
        std::thread::sleep(Duration::from_millis(100));
        user.screen.clear();
        send_signal(tool, *signal).unwrap();
        user.wait_for("Stopped");
        user.wait_for(&format!("<{}>", 128 + signal));
        user.screen.clear();
        user.press(b"fg\n");
        send_signal(process_named(&place, "sleep"), libc::SIGKILL).unwrap();
        user.wait_for("<4>");
        place.record().assert_exited(4);
    });
}

/// Goal: SIGABRT and a real-time signal are never lost either, no matter how early they arrive.
/// Method: as for SIGTERM above, without crash dumps, which can take seconds.
#[test]
fn early_signals_of_other_kinds_are_not_lost() {
    let place = Place::new("early-others");
    run(&mut place.logrun(&["true"]));
    let script = "prlimit --core=1 --pid $$; echo $$; exec \"$@\"";
    let cases: Vec<(i32, u64)> =
        [libc::SIGABRT, 40].iter().flat_map(|signal| (0..40).map(|n| (*signal, n))).collect();
    require("prlimit");
    for_each_at_once(&cases, |(signal, number)| {
        let mut command = place.command("sh");
        command.args(["-c", script, "sh", LOGRUN, "sleep", "20"]);
        let (mut tool, _) = start(command.env("LOGRUN_GIT_WAIT_MS_MAX", "0"));
        std::thread::sleep(Duration::from_micros(number * 200));
        send_signal(tool.id().cast_signed(), *signal).unwrap();
        assert_eq!(wait(&mut tool).signal(), Some(*signal), "attempt {number}");
    });
    let killed = place.number("SELECT count(*) FROM runs WHERE signal_number IN (6, 40)");
    assert!(killed > 5, "{killed}");
    assert_eq!(processes_in(&place.directory), [0; 0]);
}

/// Goal: 008/R4 and R5: the main thread blocks exactly the signals that are read from a descriptor,
/// also after the command has been started, and the storage thread receives none. Method: look at
/// both threads, with the usual signals and with 32 to 34 and all others ignored at the start.
#[test]
fn threads_block_what_they_do_not_handle() {
    const ALL: u64 = !(1 << (libc::SIGKILL - 1) | 1 << (libc::SIGSTOP - 1));
    const CHILD: u64 = 1 << (libc::SIGCHLD - 1);
    let place = Place::in_memory("threads");
    let faults = [libc::SIGILL, libc::SIGTRAP, libc::SIGABRT, libc::SIGBUS, libc::SIGFPE];
    let faults = faults.iter().chain(&[libc::SIGSEGV, libc::SIGSYS]);
    let faults = faults.fold(0_u64, |mask, signal| mask | 1 << (signal - 1));
    let hear = hearing_until(libc::SIGTERM);
    for (prefix, expected) in [(&[][..], faults), (&["ignore"], ALL & !CHILD)] {
        let mut command = place.logrun(&hear);
        if !prefix.is_empty() {
            command = place.command("perl");
            command.arg(SIGNALS_SCRIPT).args(prefix).arg(LOGRUN).args(&hear);
        }
        let mut listener = Listener::start(&mut command);
        wait_until("the start of the recording", || place.store_path().exists());
        let tool = listener.target();
        let blocked_by = |thread: i32| {
            let path = format!("/proc/{tool}/task/{thread}/status");
            let status = std::fs::read_to_string(path).unwrap();
            let line = status.lines().find_map(|line| line.strip_prefix("SigBlk:")).unwrap();
            u64::from_str_radix(line.trim(), 16).unwrap()
        };
        let threads: Vec<i32> = std::fs::read_dir(format!("/proc/{tool}/task"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_str().unwrap().parse().unwrap())
            .collect();
        assert_eq!(threads.len(), 2, "{threads:?}");
        for thread in threads {
            let expected = if thread == tool { expected } else { ALL };
            assert_eq!(blocked_by(thread), expected, "{prefix:?}: {:x}", blocked_by(thread));
        }
        listener.assert_hears(&[], libc::SIGTERM, |tool, marker| {
            send_signal(tool, marker).unwrap();
        });
    }
}

/// Goal: 008 story 3, scenario 2: SIGCONT that is sent to the tool alone continues a command that is
/// stopped, and arrives once. Method: stop the command, wait until the tool has stopped too, and
/// send the signal to the tool.
#[test]
fn a_stopped_command_is_continued_and_told_once() {
    let place = Place::new("continued-alone");
    let mut listener = Listener::start(&mut place.logrun(&hearing_until(64)));
    let (tool, command) = (listener.target(), listener.process);
    for _ in 0..5 {
        send_signal(command, libc::SIGSTOP).unwrap();
        wait_until("the tool to stop", || process_state(tool) == Some('T'));
        assert_eq!(process_state(command), Some('T'));
        send_signal(tool, libc::SIGCONT).unwrap();
        assert_eq!(listener.next().map(|heard| heard.number), Some(libc::SIGCONT));
    }
    listener.assert_hears(&[], 64, |tool, marker| send_signal(tool, marker).unwrap());
}
