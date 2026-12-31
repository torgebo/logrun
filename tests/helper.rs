//! The helper process and the programs that run in it (004/R3 and R5). Like the tool itself, this
//! is a program with a single thread, because a copy of a process has only one of its threads.
//! The usual test harness starts more, so this file goes through its checks itself:
//!
//! `cargo test --test helper [-- part of a name]`

mod common;

use common::{Place, exists, run, text, wait_until};
use logrun::limits;
use logrun::platform::descriptors::write;
use logrun::platform::fault;
use logrun::platform::helper::{
    Answer, MESSAGE_SIZE_BYTES, Message, Messenger, Output, ProgramEnd, ProgramProblem, ask,
    run_program,
};
use logrun::report::stop_on_failed_assertions;
use std::ffi::{CStr, CString};
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// Enough for everything that is not supposed to hang.
const LONG: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(100);

/// The end of the messages in the helper, see `platform::helper`.
const MESSAGES: i32 = 3;

const CHECKS: [(&str, fn()); 15] = [
    ("answers_arrive", answers_arrive),
    ("the_last_message_counts", the_last_message_counts),
    ("the_end_without_an_answer_is_noticed", the_end_without_an_answer_is_noticed),
    ("a_message_without_its_end_does_not_count", a_message_without_its_end_does_not_count),
    ("the_helper_has_no_files_of_the_tool", the_helper_has_no_files_of_the_tool),
    ("a_failed_step_is_reported", a_failed_step_is_reported),
    ("signals_stay_as_they_were", signals_stay_as_they_were),
    ("the_helper_ends_with_the_tool", the_helper_ends_with_the_tool),
    ("both_outputs_arrive_whole", both_outputs_arrive_whole),
    ("the_end_of_a_program_is_reported", the_end_of_a_program_is_reported),
    ("programs_get_exactly_their_surroundings", programs_get_exactly_their_surroundings),
    ("a_program_ends_with_the_helper", a_program_ends_with_the_helper),
    ("programs_cannot_start_others", programs_cannot_start_others),
    ("nothing_runs_without_the_rule", nothing_runs_without_the_rule),
    ("memory_is_limited", memory_is_limited),
];

fn main() {
    fault::initialize();
    stop_on_failed_assertions();
    let words: Vec<String> = std::env::args().skip(1).filter(|word| word != "--quiet").collect();
    if let Some((role, rest)) = words.first().and_then(|word| word.split_once('=')) {
        return act(role, rest);
    }
    let mut count = 0;
    for (name, check) in CHECKS {
        if words.iter().all(|word| name.contains(word.as_str())) {
            // If the check fails, its name is the last one without a result.
            print!("check {name} ... ");
            std::io::stdout().flush().unwrap();
            check();
            println!("ok");
            count += 1;
        }
    }
    println!("all {count} checks passed");
}

/// This program again, for checks that need a process of their own.
fn myself(role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.arg(role).env_remove("LOGRUN_FAULT");
    command
}

/// What this program does when a check has started it.
fn act(role: &str, rest: &str) {
    match role {
        "fail" => {
            let answer = ask(LONG, |_, _| assert_eq!(rest, "", "a fault in the helper"));
            assert_eq!(answer, Ok(Answer { last: None, is_late: false }));
        }
        "files" => {
            let is_ready = ask_about_files(Path::new(rest));
            println!("{}", if is_ready { "ready" } else { "failed" });
        }
        "signals" => {
            let own = signals();
            let answer = ask(LONG, |messenger, prepared| {
                assert_eq!(prepared, Ok(()));
                messenger.send(&message(&signals()));
            });
            println!("{own} {}", content(&answer.unwrap().last.unwrap()));
        }
        "hang" => {
            let answer = ask(LONG, |_, _| {
                std::fs::write(rest, std::process::id().to_string()).unwrap();
                std::thread::sleep(LONG);
            });
            panic!("the tool has not been killed: {answer:?}");
        }
        "start" => println!("{}", run_script(&format!("echo > {rest}"))),
        _ => panic!("unknown role {role}"),
    }
}

fn message(content: &str) -> Message {
    let mut message = [0; MESSAGE_SIZE_BYTES];
    message[..content.len()].copy_from_slice(content.as_bytes());
    message
}

fn content(message: &Message) -> &str {
    CStr::from_bytes_until_nul(message).unwrap().to_str().unwrap()
}

/// Asks a helper for one short text.
fn ask_for(work: impl FnOnce(&Messenger) -> String) -> String {
    let answer = ask(LONG, |messenger, prepared| {
        assert_eq!(prepared, Ok(()));
        let answer = work(messenger);
        messenger.send(&message(&answer));
    });
    let answer = answer.unwrap();
    assert!(!answer.is_late);
    content(&answer.last.expect("the helper has answered")).to_owned()
}

/// Goal: the normal case. Method: let the helper send a full message, and see that it is another
/// process, which has ended afterwards.
fn answers_arrive() {
    let full = "x".repeat(MESSAGE_SIZE_BYTES - 1);
    assert_eq!(ask_for(|_| full.clone()), full);
    let process: i32 = ask_for(|_| std::process::id().to_string()).parse().unwrap();
    assert_ne!(process, std::process::id().cast_signed());
    assert!(!exists(process));
}

/// Goal: what is known when the time is up counts, and the wait ends then. Method: let the helper
/// send two messages and then hang.
fn the_last_message_counts() {
    let started = Instant::now();
    let answer = ask(SHORT, |messenger, _| {
        messenger.send(&message("first"));
        messenger.send(&message(&std::process::id().to_string()));
        std::thread::sleep(LONG);
    });
    let duration = started.elapsed();
    let answer = answer.unwrap();
    assert!(answer.is_late);
    let process: i32 = content(&answer.last.unwrap()).parse().unwrap();
    assert!(duration >= SHORT);
    // The exact limit of 10 ms is measured in `tests/performance.rs`.
    assert!(duration < SHORT + Duration::from_millis(100), "{duration:?}");
    wait_until("the end of the helper", || !exists(process) || is_zombie(process));
}

fn is_zombie(process: i32) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{process}/stat")).unwrap_or_default();
    status.contains(") Z ")
}

/// Goal: a helper that ends without an answer is told apart from a slow one, and a failed assertion
/// in it shows nothing to the user. Method: end it normally, by a signal, and by an assertion.
fn the_end_without_an_answer_is_noticed() {
    let nothing = Ok(Answer { last: None, is_late: false });
    assert_eq!(ask(LONG, |_, _| {}), nothing);
    let killed = ask(LONG, |_, _| {
        let script = format!("kill -KILL {}", std::process::id());
        let status = Command::new("sh").args(["-c", &script]).status();
        panic!("still running: {status:?}");
    });
    assert_eq!(killed, nothing);
    let output = run(&mut myself("fail=x"));
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!((text(&output.stdout), text(&output.stderr)), (String::new(), String::new()));
}

/// Goal: half a message is never taken for a whole one. Method: let the helper write a message and
/// a part of another one, without and with a pause between the parts of a third one.
fn a_message_without_its_end_does_not_count() {
    let part = &message("second")[..MESSAGE_SIZE_BYTES - 1];
    let answer = ask(LONG, |messenger, _| {
        messenger.send(&message("first"));
        assert_eq!(write(MESSAGES, part), Ok(limits::size(part.len())));
    });
    assert_eq!(answer, Ok(Answer { last: Some(message("first")), is_late: false }));
    let answer = ask(LONG, |_, _| {
        assert_eq!(write(MESSAGES, part), Ok(limits::size(part.len())));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(write(MESSAGES, &[0]), Ok(1));
    });
    assert_eq!(answer, Ok(Answer { last: Some(message("second")), is_late: false }));
}

/// Writes the open files of a helper to a file. Returns false if it could not be prepared.
fn ask_about_files(target: &Path) -> bool {
    let mut is_ready = false;
    let answer = ask(LONG, |messenger, prepared| {
        if prepared.is_ok() {
            let entries = std::fs::read_dir("/proc/self/fd").unwrap();
            // The descriptor for reading this list is gone when its target is looked up.
            let mut files: Vec<String> = entries
                .filter_map(|entry| {
                    let entry = entry.unwrap();
                    let file = std::fs::read_link(entry.path()).ok()?;
                    let file = file.to_string_lossy().into_owned();
                    let kind = if file.starts_with("pipe:") { "pipe" } else { &file };
                    let is_list = file.starts_with("/proc/");
                    (!is_list).then(|| format!("{} {kind}", entry.file_name().display()))
                })
                .collect();
            files.sort();
            std::fs::write(target, files.join("\n")).unwrap();
        }
        messenger.send(&message(if prepared.is_ok() { "ready" } else { "failed" }));
    });
    if let Ok(Answer { last: Some(last), .. }) = answer {
        is_ready = content(&last) == "ready";
    }
    is_ready
}

const FILES_OF_THE_HELPER: &str = "0 /dev/null\n1 /dev/null\n2 /dev/null\n3 pipe";

/// Goal: a helper that hangs holds no file, pipe or lock of the user open. Method: open some files,
/// which the helper must not have, and let it list its own.
fn the_helper_has_no_files_of_the_tool() {
    let place = Place::new("helper-files");
    let list = place.directory.join("list");
    let open: Vec<_> = (0..20).map(|_| std::fs::File::open("/etc/passwd").unwrap()).collect();
    assert!(ask_about_files(&list));
    assert_eq!(std::fs::read_to_string(&list).unwrap(), FILES_OF_THE_HELPER);
    drop(open);
}

/// Goal: if a step of the preparation fails, the helper reports that. Only closing all files at
/// once may fail, as it does before Linux 5.9, because there is another way. Method: let each call
/// fail in turn, with a file that the helper must not have.
fn a_failed_step_is_reported() {
    if !cfg!(feature = "fault_injection") {
        return;
    }
    let place = Place::new("helper-steps");
    let list = place.directory.join("list");
    let outcome = |fault: &str| {
        let script = "exec 9</etc/passwd; exec \"$@\"";
        let mut command = place.command("sh");
        command.args(["-c", script, "sh"]).arg(std::env::current_exe().unwrap());
        let output =
            run(command.arg(format!("files={}", list.display())).env("LOGRUN_FAULT", fault));
        assert_eq!(text(&output.stderr), "", "{fault}");
        text(&output.stdout).trim_end().to_owned()
    };
    // The end with the parent, three standard streams and the place of the messages. Resetting
    // SIGCHLD cannot fail (008/R11).
    for number in 1..=5 {
        assert_eq!(outcome(&format!("control:{number}:1")), "failed", "call {number}");
    }
    for fault in ["open:1:2", "pipe:1:24", "fork:1:11"] {
        assert_eq!(outcome(fault), "failed", "{fault}");
    }
    for fault in ["control:6:38", "control:6:1", "control:99:1"] {
        std::fs::write(&list, "").unwrap();
        assert_eq!(outcome(fault), "ready", "{fault}");
        assert_eq!(std::fs::read_to_string(&list).unwrap(), FILES_OF_THE_HELPER, "{fault}");
    }
}

/// Blocked and ignored signals of this process.
fn signals() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let value = |name| status.lines().find_map(|line| line.strip_prefix(name)).unwrap().trim();
    format!("{} {}", value("SigBlk:"), value("SigIgn:"))
}

/// Goal: the helper reacts to signals like the tool, but can always wait for its own programs.
/// Method: ignore SIGUSR1 and SIGCHLD before the start, and compare both processes. In the tool,
/// nobody can wait for the helper then, which is no fault.
fn signals_stay_as_they_were() {
    let program = std::env::current_exe().unwrap();
    let script = "trap '' USR1 CHLD; exec \"$0\" signals=";
    let output = run(Command::new("bash").args(["-c", script]).arg(program));
    let output = text(&output.stdout);
    let fields: Vec<u64> =
        output.split_whitespace().map(|mask| u64::from_str_radix(mask, 16).unwrap()).collect();
    let [own_blocked, own_ignored, blocked, ignored] = fields[..] else { panic!("{output}") };
    let bit = |signal: i32| 1_u64 << (signal - 1);
    assert_eq!(own_ignored & (bit(libc::SIGUSR1) | bit(libc::SIGCHLD)), 0x1_0200, "{output}");
    assert_eq!(ignored, own_ignored & !bit(libc::SIGCHLD), "{output}");
    assert_eq!(blocked, own_blocked, "{output}");
}

/// Goal: no helper is left if the tool is killed. Method: kill a process whose helper hangs.
fn the_helper_ends_with_the_tool() {
    let place = Place::new("helper-end");
    let file = place.directory.join("process");
    let mut tool = myself(&format!("hang={}", file.display())).spawn().unwrap();
    let process = || std::fs::read_to_string(&file).unwrap_or_default().parse::<i32>();
    wait_until("the start of the helper", || process().is_ok());
    let process = process().unwrap();
    assert!(exists(process));
    tool.kill().unwrap();
    tool.wait().unwrap();
    wait_until("the end of the helper", || !exists(process) || is_zombie(process));
}

/// Runs a program inside a helper, and passes on what `describe` makes of the result.
fn run_in_helper(
    path: &CStr,
    arguments: &[&CStr],
    environment: &[CString],
    describe: impl FnOnce(Result<ProgramEnd, ProgramProblem>, [Vec<u8>; 2]) -> String,
) -> String {
    ask_for(|_| {
        let mut outputs = [Vec::new(), Vec::new()];
        let end = run_program(path, arguments, environment, &mut |output, bytes| {
            assert!(!bytes.is_empty());
            outputs[usize::from(output == Output::Errors)].extend_from_slice(bytes);
        });
        describe(end, outputs)
    })
}

fn run_script(script: &str) -> String {
    let script = CString::new(script).unwrap();
    run_in_helper(c"/bin/sh", &[c"sh", c"-c", &script], &[], |end, outputs| {
        format!("{end:?} {} {}", text(&outputs[0]).trim(), text(&outputs[1]).trim())
    })
}

/// Goal: the size of the output does not matter, and neither output holds up the other. Method: let
/// Python write 1 MB to each, in parts of different sizes and in turns.
fn both_outputs_arrive_whole() {
    let script = c"import os
for size in [1, 99_999, 700_000, 200_000]:
    for output, byte in ((1, b'a'), (2, b'b')):
        rest = byte * size
        while rest: rest = rest[os.write(output, rest):]";
    let python = program("python3");
    let expected = |bytes: &[u8], byte: u8| {
        bytes.len() == 1_000_000 && bytes.iter().all(|found| *found == byte)
    };
    let answer = run_in_helper(&python, &[c"python3", c"-c", script], &[], |end, outputs| {
        let is_whole = expected(&outputs[0], b'a') && expected(&outputs[1], b'b');
        format!("{end:?} {is_whole}")
    });
    assert_eq!(answer, "Ok(Exited(0)) true");
}

/// Full path of a program.
fn program(name: &str) -> CString {
    common::require(name);
    let folders = std::env::var_os("PATH").unwrap();
    let path = std::env::split_paths(&folders).map(|folder| folder.join(name));
    let path = path.into_iter().find(|path| path.is_file()).unwrap();
    CString::new(path.as_os_str().as_bytes()).unwrap()
}

/// Goal: the end of a program is reported as it was. Method: end a shell with and without output,
/// with different statuses and by a signal, and name files that cannot be run.
fn the_end_of_a_program_is_reported() {
    assert_eq!(run_script("exit 0"), "Ok(Exited(0))  ");
    assert_eq!(run_script("echo a; echo b >&2; exit 128"), "Ok(Exited(128)) a b");
    assert_eq!(run_script("exec >&- 2>&-; exit 255"), "Ok(Exited(255))  ");
    assert_eq!(run_script("kill -SEGV $$"), "Ok(Killed(11))  ");
    let start = |path: &CStr| run_in_helper(path, &[c"x"], &[], |end, _| format!("{end:?}"));
    assert_eq!(start(c"/nonexistent"), "Err(NotExecutable(SystemError(2)))");
    assert_eq!(start(c"/etc/passwd"), "Err(NotExecutable(SystemError(13)))");
}

/// Goal: a program gets the given environment, an empty input, and no other files. Method: let a
/// shell show all of that.
fn programs_get_exactly_their_surroundings() {
    let environment = [c"A=1 2".to_owned(), c"B=".to_owned()];
    let describe = |end, outputs: [Vec<u8>; 2]| format!("{end:?} {}", text(&outputs[0]));
    let shown = run_in_helper(&program("env"), &[c"env"], &environment, describe);
    assert_eq!(shown, "Ok(Exited(0)) A=1 2\nB=\n");
    // `*` is replaced by the shell itself, which opens the folder for that as number 3.
    let script = "read line; echo $? $line; cd /proc/self/fd; echo *";
    assert_eq!(run_script(script), "Ok(Exited(0)) 1\n0 1 2 3 ");
}

/// Goal: no program is left when the time is up. Method: let a program in the helper hang, and look
/// for it after the helper has been killed.
fn a_program_ends_with_the_helper() {
    let place = Place::new("helper-program");
    let file = place.directory.join("process");
    let script = format!("echo $$ > {}; read line < fifo", file.display());
    let fifo = place.directory.join("fifo");
    assert!(place.command("mkfifo").arg(&fifo).status().unwrap().success());
    let script = CString::new(script.replace("fifo", fifo.to_str().unwrap())).unwrap();
    let answer = ask(Duration::from_millis(300), |_, _| {
        let end = run_program(c"/bin/sh", &[c"sh", c"-c", &script], &[], &mut |_, _| {});
        panic!("the program has ended: {end:?}");
    });
    assert_eq!(answer, Ok(Answer { last: None, is_late: true }));
    let process: i32 = std::fs::read_to_string(&file).unwrap().trim().parse().unwrap();
    wait_until("the end of the program", || !exists(process) || is_zombie(process));
}

/// Goal: 004/FR-010: whatever a program in the helper tries, it cannot start another one, but it
/// can use threads as Git does. Method: let a shell and Python try, in all ways that there are, and
/// Python directly with system calls. In a direct run, all of them work.
fn programs_cannot_start_others() {
    let place = Place::new("helper-rule");
    let trace = place.directory.join("trace");
    let script = format!("/bin/echo x > {0}; /bin/echo x >> {0}", trace.display());
    assert!(!run_script(&script).starts_with("Ok(Exited(0))"));
    assert_eq!(std::fs::read(&trace).unwrap(), b"", "the shell has only created the file");
    let python = program("python3");
    let attempts = CString::new(ATTEMPTS).unwrap();
    let shown = run_in_helper(&python, &[c"python3", c"-c", &attempts], &[], |end, outputs| {
        format!("{end:?} {} {}", text(&outputs[0]), text(&outputs[1]).len())
    });
    let calls = if cfg!(target_arch = "x86_64") { "1 38 1 1 1" } else { "1 38" };
    assert_eq!(shown, format!("Ok(Exited(0)) {calls} fork 1 run 1 thread\n 0"));
    let output = run(Command::new("python3").args(["-c", ATTEMPTS, "direct"]));
    assert_eq!(text(&output.stdout), "0 22 thread\n", "{output:?}");
}

/// Prints the error numbers of all ways to start a process, and a word for a thread. A direct run
/// leaves out what only works in a program that is made for it.
const ATTEMPTS: &str = "import ctypes, os, signal, subprocess, sys, threading
call = ctypes.CDLL(None, use_errno=True).syscall
clone, others = {'x86_64': (56, [57, 58, 0x40000039]), 'aarch64': (220, [])}[os.uname().machine]
found = []
def number(*values):
    ctypes.set_errno(0)
    process = call(*map(ctypes.c_long, values))
    if process == 0: os._exit(0)
    if process > 0: os.waitpid(process, 0)
    found.append(ctypes.get_errno())
def attempt(action):
    try: action()
    except OSError as error: found.extend([action.__name__, error.errno])
def fork():
    process = os.fork()
    os.waitpid(process, 0) if process else os._exit(0)
def run(): subprocess.run(['true'])
number(clone, signal.SIGCHLD, 0, 0, 0, 0)
number(435, 0, 0)
if len(sys.argv) == 1:
    for other in others: number(other)
attempt(fork)
attempt(run)
thread = threading.Thread(target=lambda: found.append('thread')); thread.start(); thread.join()
print(*found)";

/// Goal: without the rule against new processes, a program is not even started. Method: let each
/// step of its start fail in turn.
fn nothing_runs_without_the_rule() {
    if !cfg!(feature = "fault_injection") {
        return;
    }
    let place = Place::new("helper-no-rule");
    let trace = place.directory.join("trace");
    let start = |fault: &str| {
        let mut command = myself(&format!("start={}", trace.display()));
        let output = run(command.env("LOGRUN_FAULT", fault));
        assert_eq!(text(&output.stderr), "", "{fault}");
        text(&output.stdout)
    };
    for fault in ["rule:1:22", "rule:2:22", "fork:2:11", "pipe:2:24", "pipe:3:24", "pipe:4:24"] {
        let code = fault.rsplit(':').next().unwrap();
        assert_eq!(start(fault).trim(), format!("Err(System(SystemError({code})))"), "{fault}");
        assert!(!trace.exists(), "{fault}");
    }
    assert_eq!(start("rule:3:22").trim(), "Ok(Exited(0))");
    assert!(trace.exists());
}

/// Goal: a program cannot use up the memory of the computer. Method: let Python ask for a little
/// less and for more than the limit.
fn memory_is_limited() {
    let python = program("python3");
    let limit = limits::GIT_MEMORY_BYTES_MAX;
    for (size, expected) in [(limit / 10 * 9, "Ok(Exited(0))"), (limit, "Ok(Exited(1))")] {
        let script = CString::new(format!("bytearray({size})")).unwrap();
        let end =
            run_in_helper(&python, &[c"python3", c"-c", &script], &[], |end, _| format!("{end:?}"));
        assert_eq!(end, expected, "{size} bytes");
    }
}
