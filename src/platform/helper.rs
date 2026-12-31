//! A helper process: a copy of the tool that looks something up while the tool waits only for a
//! limited time. A process that waits for a disk cannot be ended, but nobody has to wait for it
//! (004/R5). The helper can run other programs, which cannot start further ones (004/R3).

use super::command::send_signal;
use super::descriptors::{Descriptor, ReadOutcome, pipe, read, write};
use super::fault::{self, Call};
use super::wait::{Interest, WaitSet, readiness_within};
use super::{SystemError, call, exit, system};
use crate::limits;
use std::ffi::{CStr, CString, c_char, c_int};
use std::os::fd::RawFd;
use std::time::{Duration, Instant};

/// All messages have the same size and are written at once, so none of them arrives in parts.
pub const MESSAGE_SIZE_BYTES: usize = 72;
pub type Message = [u8; MESSAGE_SIZE_BYTES];
const _: () = assert!(limits::size(MESSAGE_SIZE_BYTES) <= system::PIPE_WRITE_SIZE_BYTES_ATOMIC);

/// Where the helper writes its messages. It has no other files except the standard streams.
const MESSENGER: RawFd = 3;
/// While the end of the helper is only a moment away, looking again costs less than sleeping.
const CHECKS_WITHOUT_PAUSE: u32 = 20;
const PAUSE_BETWEEN_CHECKS: Duration = Duration::from_micros(50);

/// What the tool has heard from a helper.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Answer {
    /// The last complete message.
    pub last: Option<Message>,
    /// Whether the time was up before the helper ended.
    pub is_late: bool,
}

/// The helper's connection to the tool.
#[derive(Debug)]
pub struct Messenger {
    writer: Descriptor,
}

impl Messenger {
    /// Sends a message. It replaces the ones before it.
    pub fn send(&self, message: &Message) {
        assert!(self.writer.number() > libc::STDERR_FILENO);
        if let Ok(written) = write(self.writer.number(), message) {
            assert_eq!(written, limits::size(message.len()), "small writes are not split");
        }
        // After an error, the tool does not wait any more, or notices that the answer is missing.
    }
}

/// Starts a helper that does the given work, and collects its messages until it ends or the time is
/// up. The work gets an error if the helper could not be prepared, and must only report it then.
///
/// The tool must have a single thread, because the helper is a copy of the calling thread only.
/// The work must not use descriptors that were opened before, because the helper has closed them.
///
/// # Errors
///
/// Fails if the system does not allow another process or pipe.
pub fn ask(
    limit: Duration,
    work: impl FnOnce(&Messenger, Result<(), SystemError>),
) -> Result<Answer, SystemError> {
    assert!(!limit.is_zero(), "the helper is not started for nothing");
    assert!(limit <= Duration::from_millis(limits::GIT_WAIT_MS_MAX));
    let deadline = Instant::now() + limit;
    let (reader, writer) = pipe()?;
    let tool = std::process::id();
    let Some(process) = fork()? else {
        // Nothing of the tool is cleaned up here, because it all belongs to the tool.
        std::mem::forget(reader);
        let (messenger, prepared) = prepare(tool, writer);
        work(&messenger, prepared);
        exit(0);
    };
    drop(writer);
    let answer = collect(&reader, deadline);
    let has_ended = answer.is_ok_and(|answer| !answer.is_late);
    if !has_ended {
        // Its ID cannot belong to another process yet, because the helper still has the pipe. An
        // error means that it has ended by itself just now.
        let _ = send_signal(process, libc::SIGKILL);
    }
    wait_briefly(process);
    answer
}

/// Creates a copy of this process. Returns the ID of the copy, or `None` in the copy.
fn fork() -> Result<Option<libc::pid_t>, SystemError> {
    fault::check(Call::Fork).map_err(SystemError::new)?;
    // SAFETY: the caller has a single thread, so the copy can use everything as before.
    let process = unsafe { libc::fork() };
    if process == -1 {
        return Err(SystemError::last());
    }
    assert!(process >= 0);
    assert_ne!(process, 1, "this ID belongs to the first process");
    Ok((process > 0).then_some(process))
}

/// Separates the helper from the tool. The messenger works even if that fails.
fn prepare(tool: u32, writer: Descriptor) -> (Messenger, Result<(), SystemError>) {
    assert!(writer.number() > libc::STDERR_FILENO);
    match separate(tool, &writer) {
        Ok(()) => {
            // Its number has been closed, and the number for messages has taken its place.
            std::mem::forget(writer);
            (Messenger { writer: Descriptor::new(MESSENGER) }, Ok(()))
        }
        Err(error) => (Messenger { writer }, Err(error)),
    }
}

/// Without the files of the tool, a helper that hangs cannot keep a pipe or a lock of the user
/// open. Its signals stay as they were, apart from the one about the end of its own programs.
fn separate(tool: u32, writer: &Descriptor) -> Result<(), SystemError> {
    if !system::end_with_parent(tool)? {
        exit(0);
    }
    system::set_signal_action(libc::SIGCHLD, &system::DEFAULT_ACTION);
    // SAFETY: the path is a constant that ends with a zero.
    let null = call(Call::Open, || unsafe {
        libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) as isize
    })?;
    let null = Descriptor::from_result(null);
    assert!(null.number() > libc::STDERR_FILENO, "the standard streams are in use");
    for number in libc::STDIN_FILENO..=libc::STDERR_FILENO {
        replace(number, null.number(), 0)?;
    }
    if writer.number() != MESSENGER {
        replace(MESSENGER, writer.number(), libc::O_CLOEXEC)?;
    }
    std::mem::forget(null);
    system::close_from(MESSENGER + 1);
    Ok(())
}

/// Makes a number stand for another open file. What it stood for before is closed.
fn replace(number: RawFd, source: RawFd, flags: c_int) -> Result<(), SystemError> {
    assert!(number >= 0);
    assert_ne!(number, source);
    // SAFETY: the call takes only integers, and this process does not use the number otherwise.
    let result = call(Call::Control, || unsafe { libc::dup3(source, number, flags) as isize })?;
    assert_eq!(result, u64::from(number.unsigned_abs()));
    Ok(())
}

/// Reads messages until the helper has ended or the time is up.
fn collect(reader: &Descriptor, deadline: Instant) -> Result<Answer, SystemError> {
    assert!(reader.number() > libc::STDERR_FILENO);
    let mut last = None;
    let mut message: Message = [0; MESSAGE_SIZE_BYTES];
    let mut filled = 0;
    for _ in 0..limits::HELPER_READS_MAX {
        let rest = deadline.saturating_duration_since(Instant::now());
        if !readiness_within(reader.number(), Interest::Read, rest)?.readable {
            if rest.is_zero() {
                return Ok(Answer { last, is_late: true });
            }
            // The time is up in the next pass, or a signal has interrupted the wait.
            continue;
        }
        match read(reader.number(), &mut message[filled..])? {
            ReadOutcome::Data(length) => filled += limits::index(length),
            ReadOutcome::End => return Ok(Answer { last, is_late: false }),
            ReadOutcome::WouldBlock => {}
        }
        assert!(filled <= MESSAGE_SIZE_BYTES);
        if filled == MESSAGE_SIZE_BYTES {
            last = Some(message);
            filled = 0;
        }
    }
    Ok(Answer { last, is_late: true })
}

/// Waits a few milliseconds for the end of the helper, which is certain unless it waits for a disk.
/// Then it is left behind, and ends as soon as the disk answers.
fn wait_briefly(process: libc::pid_t) {
    assert!(process > 1);
    let deadline = Instant::now() + Duration::from_millis(limits::HELPER_END_WAIT_MS_MAX);
    for check in 0..limits::HELPER_END_CHECKS_MAX {
        // SAFETY: the status is not asked for.
        let result = call(Call::Control, || unsafe {
            libc::waitpid(process, std::ptr::null_mut(), libc::WNOHANG) as isize
        });
        // If SIGCHLD is ignored, the system reports that there is nothing to wait for.
        if result != Ok(0) {
            return;
        }
        if Instant::now() >= deadline {
            return;
        }
        if check < CHECKS_WITHOUT_PAUSE {
            std::thread::yield_now();
        } else {
            std::thread::sleep(PAUSE_BETWEEN_CHECKS);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Output {
    Text,
    Errors,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgramEnd {
    Exited(u8),
    Killed(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgramProblem {
    /// The system does not allow what is needed to run a program safely, so it was not started.
    System(SystemError),
    /// The file cannot be run.
    NotExecutable(SystemError),
}

/// Runs a program to its end, and hands over its output in the order and the pieces in which it
/// arrives. The program cannot start others and ends together with the helper. Only for use in a
/// helper: the wait has no limit of its own, because the tool ends the helper in time.
///
/// # Errors
///
/// Fails if the program cannot be started.
pub fn run_program(
    path: &CStr,
    arguments: &[&CStr],
    environment: &[CString],
    receive: &mut dyn FnMut(Output, &[u8]),
) -> Result<ProgramEnd, ProgramProblem> {
    assert!(!arguments.is_empty(), "a program gets at least its own name");
    assert!(path.to_bytes().starts_with(b"/"));
    let end = std::iter::once(std::ptr::null());
    let arguments: Vec<_> = arguments.iter().map(|text| text.as_ptr()).chain(end.clone()).collect();
    let environment: Vec<_> = environment.iter().map(|text| text.as_ptr()).chain(end).collect();
    let (process, outputs) = start_program(path, &arguments, &environment)?;
    let received = pass_on(&outputs, receive);
    if received.is_err() {
        let _ = send_signal(process, libc::SIGKILL);
    }
    let end = wait_for_end(process).map_err(ProgramProblem::System)?;
    received.map_err(ProgramProblem::System)?;
    Ok(end)
}

/// Starts a program and returns the ends of its outputs.
fn start_program(
    path: &CStr,
    arguments: &[*const c_char],
    environment: &[*const c_char],
) -> Result<(libc::pid_t, [Descriptor; 2]), ProgramProblem> {
    assert_eq!(arguments.last(), Some(&std::ptr::null()));
    assert_eq!(environment.last(), Some(&std::ptr::null()));
    let problem = ProgramProblem::System;
    let (text, text_writer) = pipe().map_err(problem)?;
    let (errors, errors_writer) = pipe().map_err(problem)?;
    // Closed by the system when the program starts, so its end means success.
    let (news, news_writer) = pipe().map_err(problem)?;
    let helper = std::process::id();
    let Some(process) = fork().map_err(problem)? else {
        let writers = [text_writer.number(), errors_writer.number()];
        let (step, error) = match prepare_program(helper, writers) {
            // SAFETY: the path ends with a zero, and both lists end with a null pointer.
            Ok(()) => (1, unsafe {
                libc::execve(path.as_ptr(), arguments.as_ptr(), environment.as_ptr());
                SystemError::last()
            }),
            Err(error) => (0, error),
        };
        // If this fails too, the helper sees a program that ends with this status.
        let _ = write(news_writer.number(), &[[step; 4], error.code().to_ne_bytes()].concat());
        exit(1);
    };
    drop((text_writer, errors_writer, news_writer));
    let mut report = [0; 8];
    match read(news.number(), &mut report) {
        Ok(ReadOutcome::End) => return Ok((process, [text, errors])),
        Ok(outcome) => assert_eq!(outcome, ReadOutcome::Data(8), "small writes are not split"),
        Err(error) => {
            let _ = send_signal(process, libc::SIGKILL);
            let _ = wait_for_end(process);
            return Err(problem(error));
        }
    }
    let _ = wait_for_end(process);
    let error =
        SystemError::new(c_int::from_ne_bytes([report[4], report[5], report[6], report[7]]));
    Err(if report[0] == 0 { problem(error) } else { ProgramProblem::NotExecutable(error) })
}

/// The last steps of a process before it becomes another program.
fn prepare_program(helper: u32, outputs: [RawFd; 2]) -> Result<(), SystemError> {
    if !system::end_with_parent(helper)? {
        exit(0);
    }
    for (number, output) in [libc::STDOUT_FILENO, libc::STDERR_FILENO].into_iter().zip(outputs) {
        assert!(output > libc::STDERR_FILENO);
        replace(number, output, 0)?;
    }
    system::limit_memory(limits::GIT_MEMORY_BYTES_MAX)?;
    system::forbid_new_processes()
}

/// Reads both outputs at the same time, so that a program never waits for one of them.
fn pass_on(
    outputs: &[Descriptor; 2],
    receive: &mut dyn FnMut(Output, &[u8]),
) -> Result<(), SystemError> {
    assert_ne!(outputs[0].number(), outputs[1].number());
    let mut buffer = vec![0; limits::index(limits::PROGRAM_READ_SIZE_BYTES)];
    let mut is_open = [true; 2];
    for _ in 0..limits::PROGRAM_READS_MAX {
        if is_open == [false; 2] {
            return Ok(());
        }
        let mut set = WaitSet::empty();
        let slots = [0, 1].map(|index: usize| {
            is_open[index].then(|| set.add(outputs[index].number(), Interest::Read))
        });
        set.wait(None)?;
        for (index, output) in [Output::Text, Output::Errors].into_iter().enumerate() {
            if !slots[index].is_some_and(|slot| set.readiness(slot).readable) {
                continue;
            }
            match read(outputs[index].number(), &mut buffer)? {
                ReadOutcome::Data(length) => receive(output, &buffer[..limits::index(length)]),
                ReadOutcome::End => is_open[index] = false,
                ReadOutcome::WouldBlock => {}
            }
        }
    }
    assert!(is_open.contains(&true));
    Err(SystemError::new(libc::EFBIG))
}

/// Waits for the end of a program in a helper.
fn wait_for_end(process: libc::pid_t) -> Result<ProgramEnd, SystemError> {
    assert!(process > 1);
    let mut status: c_int = 0;
    // SAFETY: the status is written to a valid place.
    let ended =
        call(Call::Control, || unsafe { libc::waitpid(process, &raw mut status, 0) as isize })?;
    assert_eq!(ended, u64::from(process.unsigned_abs()));
    if libc::WIFEXITED(status) {
        let code = u8::try_from(libc::WEXITSTATUS(status));
        assert!(code.is_ok(), "the system keeps 8 bits of an exit code");
        return Ok(ProgramEnd::Exited(code.unwrap_or(u8::MAX)));
    }
    assert!(libc::WIFSIGNALED(status), "only the end of the program is asked for");
    Ok(ProgramEnd::Killed(libc::WTERMSIG(status)))
}
