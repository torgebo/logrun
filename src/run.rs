//! One run of the tool. A single loop owns all state: it forwards output, passes on signals and
//! hands output to the storage thread, and it never blocks except to wait for the next event.

use crate::environment::Environment;
use crate::git::{self, GitInformation, Lookup};
use crate::invocation::{self, Invocation};
use crate::limits;
use crate::outcome::{Ending, Outcome, STATUS_MISTAKE, StartError, status_of_signal};
use crate::platform::command::{Change, Child, Program, environment};
use crate::platform::database::Monitor;
use crate::platform::descriptors::{Descriptor, ReadOutcome, pipe, read, reserve_standard};
use crate::platform::fault::{self, Call};
use crate::platform::signals::{Sender, SignalEvent, Signals, end_by, stop_by};
use crate::platform::terminal::{ControllingTerminal, TerminalLink, is_terminal};
use crate::platform::wait::{Interest, Slot, WaitSet};
use crate::platform::{SystemError, allocator, exit};
use crate::queue::{Finish, Notice, Queue, Request};
use crate::recorder::{self, Buffers, Setup};
use crate::report::{self, Printable, Problem, message};
use crate::settings::Settings;
use crate::store::{RunStart, StoreFiles};
use crate::stream::{Arrival, Stream};
use std::ffi::CStr;
use std::os::fd::RawFd;
use std::os::unix::ffi::OsStringExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const STREAM_NAMES: [&str; limits::STREAMS] = ["stdout", "stderr"];

/// Runs the tool with its arguments, including its own name, and ends the process.
pub fn main(arguments: &'static [&'static CStr]) -> ! {
    fault::initialize();
    report::stop_on_failed_assertions();
    let was_closed = reserve_standard();
    let mistake = |text: std::fmt::Arguments<'_>| -> ! {
        message(text);
        exit(STATUS_MISTAKE)
    };
    let invocation = invocation::parse(arguments.get(1..).unwrap_or_default());
    let (command, is_without_git, is_with_environment) = match invocation {
        Ok(Invocation::Run { command, is_without_git, is_with_environment }) => {
            (command, is_without_git, is_with_environment)
        }
        Ok(Invocation::Help) => print(invocation::HELP),
        Ok(Invocation::Version) => {
            print(concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"), "\n"))
        }
        Err(error) => mistake(format_args!("{error}")),
    };
    let settings = match Settings::read(&|name| std::env::var_os(name)) {
        Ok(settings) => settings,
        Err(error) => mistake(format_args!("{error}")),
    };
    assert!(!command.is_empty());
    let directories = std::env::var_os("PATH").map(OsStringExt::into_vec);
    let program = Program::find(command, directories.as_deref());
    // The signal handlers are not installed yet. A signal during the lookup ends the tool, as it
    // would have ended the command. Afterwards, it would be taken for one that the command has
    // received as well (004/R5).
    let git = git::look_up(match (&was_closed, is_without_git) {
        (Ok(_), false) => settings.git_wait_ms_max,
        // There will be no record, or the user wants none of this in it.
        _ => 0,
    });
    if is_without_git {
        assert_eq!(git.lookup, Lookup::Off, "nobody has looked");
    }
    let ready = was_closed.and_then(|was_closed| Ok((was_closed, Signals::install()?)));
    let (was_closed, signals) = match ready {
        Ok(ready) => ready,
        Err(error) => run_unrecorded(command[0], &program, None, error),
    };
    let mut start = describe(command, &program, git);
    if is_with_environment {
        // The command receives the same list in a moment, and nothing changes it before.
        start.environment = Some(Environment::new(environment()));
    }
    let started = prepare(start, &settings, was_closed)
        .and_then(|prepared| Ok((start_command(&program, &signals, &prepared)?, prepared)));
    match started {
        Ok((start, prepared)) => {
            let mut run = Run::new(start, &settings, signals, prepared);
            run.work();
            run.end(command[0])
        }
        Err(error) => run_unrecorded(command[0], &program, Some(signals), error),
    }
}

/// Prints a text that the user asked for and ends the tool.
fn print(text: &str) -> ! {
    assert!(text.ends_with('\n'));
    let is_written = report::write_to_stdout(text.as_bytes());
    assert!(!text.is_empty());
    exit(if is_written { 0 } else { STATUS_MISTAKE })
}

/// Runs the command in place of the tool, because its output cannot be captured (R9).
fn run_unrecorded(
    name: &CStr,
    program: &Result<Program, StartError>,
    signals: Option<Signals>,
    error: SystemError,
) -> ! {
    message(format_args!("warning: run not recorded: output cannot be captured: {error}"));
    if let Some(signals) = signals {
        signals.restore();
    }
    let error = match program {
        Ok(program) => StartError::NotExecutable(program.replace_tool()),
        Err(error) => *error,
    };
    message(format_args!("{}: {error}", Printable(name.to_bytes())));
    assert!(error.status() > STATUS_MISTAKE);
    exit(error.status())
}

/// Adds up the time during which only storage held the run up (FR-022).
struct Stopwatch {
    limit: Duration,
    used: Duration,
    running_since: Option<Instant>,
}

impl Stopwatch {
    fn set_running(&mut self, is_running: bool, now: Instant) {
        if let Some(since) = self.running_since {
            assert!(now >= since);
            self.used += now - since;
        }
        assert!(self.limit > Duration::ZERO);
        self.running_since = is_running.then_some(now);
        assert_eq!(self.running_since.is_some(), is_running);
    }

    /// Time left, if the stopwatch is running.
    fn rest(&self, now: Instant) -> Option<Duration> {
        let since = self.running_since?;
        assert!(self.limit > Duration::ZERO);
        assert!(now >= since);
        Some(self.limit.saturating_sub(self.used + (now - since)))
    }
}

/// How far recording has come, as far as the main loop knows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    /// The record does not exist yet, and no output may be forwarded.
    Starting,
    Recording,
    /// The end of the run has been queued, possibly before the record exists.
    Finishing,
    /// The record is final, and the store is being cleaned up.
    Tidying,
    /// Nothing is left to wait for, whether the run was recorded or not.
    Over,
}

struct Storage {
    queue: &'static Queue,
    alarm: Descriptor,
    phase: Phase,
    stopwatch: Stopwatch,
    run_id: Option<u64>,
    problem: Option<Problem>,
}

impl Storage {
    fn start(
        setup: impl FnOnce(&'static Queue) -> Setup,
        limit: Duration,
    ) -> Result<Self, SystemError> {
        let (alarm, ring) = pipe()?;
        alarm.set_nonblocking()?;
        // Both threads use the queue until the process ends, so it is never freed.
        let queue: &'static Queue = Box::leak(Box::new(Queue::new(ring)?));
        recorder::start(setup(queue))?;
        let stopwatch = Stopwatch { limit, used: Duration::ZERO, running_since: None };
        assert!(limit > Duration::ZERO);
        let (phase, run_id, problem) = (Phase::Starting, None, None);
        let storage = Self { queue, alarm, phase, stopwatch, run_id, problem };
        storage.check();
        Ok(storage)
    }

    /// What is always true between two calls.
    fn check(&self) {
        assert!(self.alarm.number() > 2);
        match self.phase {
            Phase::Starting => assert!(self.run_id.is_none()),
            Phase::Recording | Phase::Tidying => assert!(self.run_id.is_some()),
            // The run may have ended before its record was created.
            Phase::Finishing | Phase::Over => {}
        }
        if self.problem.is_some() {
            assert_eq!(self.phase, Phase::Over, "recording ends with the first problem");
        }
        if self.phase == Phase::Over {
            let is_explained = self.problem.is_some() || self.run_id.is_some();
            assert!(is_explained, "recording ends with a record or a problem");
        }
        assert_ne!(self.run_id, Some(0), "run IDs start at 1");
    }

    fn is_active(&self) -> bool {
        self.check();
        self.phase != Phase::Over
    }

    /// Takes the answers of the storage thread. Returns whether a flush has ended.
    fn read_notices(&mut self) -> bool {
        let mut buffer = [0; 64];
        // One read is enough, because the answers themselves are in the queue.
        let news = read(self.alarm.number(), &mut buffer);
        assert!(news != Ok(ReadOutcome::End), "the storage thread keeps its end open");
        let mut is_flushed = false;
        for _ in 0..limits::NOTICES_MAX {
            let Some(notice) = self.queue.next_notice() else {
                break;
            };
            match notice {
                Notice::Recorded(run_id) => {
                    assert!(self.run_id.is_none(), "a run has one record");
                    assert!(self.phase != Phase::Tidying);
                    self.run_id = Some(run_id);
                    if self.phase == Phase::Starting {
                        self.phase = Phase::Recording;
                    }
                }
                Notice::Flushed => is_flushed = true,
                Notice::Finished if self.phase == Phase::Finishing => self.phase = Phase::Tidying,
                Notice::Finished | Notice::Maintained => self.phase = Phase::Over,
                Notice::Failed(problem) => self.fail(problem),
            }
        }
        self.check();
        is_flushed
    }

    fn fail(&mut self, problem: Problem) {
        self.phase = Phase::Over;
        self.problem.get_or_insert(problem);
        self.check();
    }

    /// Runs the stopwatch while the run waits for storage, and gives up when the time is used up.
    fn limit_waiting(&mut self, is_awaited: bool, now: Instant) {
        let is_running = is_awaited && self.is_active();
        self.stopwatch.set_running(is_running, now);
        if self.stopwatch.rest(now) != Some(Duration::ZERO) {
            return;
        }
        let limit_ms = u64::try_from(self.stopwatch.limit.as_millis()).unwrap_or(u64::MAX);
        assert!(is_running, "a stopwatch that stands still has no end");
        assert!(limit_ms >= limits::STORAGE_WAIT_MS_MIN);
        assert!(limit_ms <= limits::STORAGE_WAIT_MS_MAX);
        let was_final = self.phase == Phase::Tidying;
        let is_locked = self.queue.is_lock_awaited();
        self.queue.request_stop();
        self.stopwatch.set_running(false, now);
        if was_final {
            // The record is complete. The next run continues with the cleaning.
            self.phase = Phase::Over;
        } else if is_locked {
            self.fail(Problem::Locked(limit_ms));
        } else {
            self.fail(Problem::TooSlow(limit_ms));
        }
    }
}

/// Whether news of a window size that arrive this long after the system's own only repeat them.
fn is_repetition(delay: Duration) -> bool {
    const { assert!(limits::WINDOW_SIZE_NEWS_MS_MAX > limits::TERMINAL_CHECK_INTERVAL_MS) };
    delay <= Duration::from_millis(limits::WINDOW_SIZE_NEWS_MS_MAX)
}

/// Progress of suspending the tool together with the command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Suspension {
    /// Output that has arrived already is still being forwarded. Holds the signal.
    Forwarding(i32),
    /// The storage thread is finishing its transaction.
    Flushing(i32),
    /// The command was continued before the tool was suspended.
    Cancelled,
}

struct Run {
    started: Instant,
    signals: Signals,
    terminal: ControllingTerminal,
    streams: [Stream; limits::STREAMS],
    storage: Storage,
    /// `None` once the command has ended.
    child: Option<Child>,
    is_stopped: bool,
    /// Whether the command has been continued since the loop last began to take signals.
    was_continued: bool,
    outcome: Option<Outcome>,
    duration_us: Option<u64>,
    output_wait: Option<Duration>,
    /// When waiting for output of background processes ends.
    output_deadline: Option<Instant>,
    /// Size of each stream when that wait ended.
    leftover_from: Option<[u64; limits::STREAMS]>,
    suspension: Option<Suspension>,
    terminal_checked: Instant,
    /// Whether the command still has to be told about a new window size.
    is_size_news: bool,
    /// When the system last announced a new window size.
    size_announced: Option<Instant>,
    /// When keys that the user has pressed may be passed on.
    keys_due: Option<Instant>,
    wait_set: WaitSet,
    failed_waits: u32,
    /// Bytes that have arrived on both streams.
    order: u64,
}

/// Where the events of one pass come from.
#[derive(Default)]
struct Slots {
    signals: [Option<Slot>; 2],
    notices: Option<Slot>,
    keys: Option<Slot>,
    sources: [Option<Slot>; limits::STREAMS],
    sinks: [Option<Slot>; limits::STREAMS],
}

/// What can fail before the command starts. Without it, the output cannot be captured.
struct Prepared {
    streams: [Stream; limits::STREAMS],
    /// The command's ends of the streams.
    ends: [Option<Descriptor>; limits::STREAMS],
    storage: Storage,
}

/// Connects one output of the command. Returns the stream and the command's end.
fn connect(
    index: usize,
    was_closed: bool,
    settings: &Settings,
) -> Result<(Stream, Option<Descriptor>), SystemError> {
    assert!(index < limits::STREAMS);
    let number: RawFd = if index == 0 { 1 } else { 2 };
    let new = |source, link| {
        let (head, tail) = (settings.head_size_bytes_max, settings.tail_size_bytes_max);
        Stream::new(index, source, link, head, tail)
    };
    if was_closed {
        return Ok((new(None, None), None));
    }
    if is_terminal(number) {
        let (link, terminal) = TerminalLink::create(number)?;
        assert_eq!(link.controller(), terminal.controller.number());
        return Ok((new(Some(terminal.controller), Some(link)), Some(terminal.device)));
    }
    let (reader, writer) = pipe()?;
    reader.set_nonblocking()?;
    assert!(writer.number() > 2);
    Ok((new(Some(reader), None), Some(writer)))
}

fn describe(
    command: &'static [&'static CStr],
    program: &Result<Program, StartError>,
    git: GitInformation,
) -> RunStart {
    assert!(!command.is_empty());
    let directory = std::env::current_dir().ok().map(|path| path.into_os_string().into_vec());
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    assert!(directory.as_ref().is_none_or(|directory| directory.starts_with(b"/")));
    RunStart {
        command,
        program_path: program.as_ref().ok().map(|program| program.full_path(directory.as_deref())),
        working_directory: directory,
        started_at_us: i64::try_from(since_epoch.as_micros()).unwrap_or(i64::MAX),
        git,
        environment: None,
    }
}

/// Connects both streams and starts recording.
fn prepare(
    start: RunStart,
    settings: &Settings,
    was_closed: [bool; 3],
) -> Result<Prepared, SystemError> {
    assert!(!start.command.is_empty());
    let (stdout, stdout_end) = connect(0, was_closed[1], settings)?;
    let (stderr, stderr_end) = connect(1, was_closed[2], settings)?;
    let setup = |queue| Setup {
        queue,
        monitor: Box::leak(Box::new(Monitor::new(queue))),
        files: settings.store_path.as_deref().map(StoreFiles::new),
        start,
        head_size_bytes_max: settings.head_size_bytes_max,
        tail_size_bytes_max: settings.tail_size_bytes_max,
        store_size_bytes_max: settings.store_size_bytes_max,
        buffers: Buffers::allocate(),
    };
    let storage = Storage::start(setup, Duration::from_millis(settings.storage_wait_ms_max))?;
    assert_eq!(storage.phase, Phase::Starting);
    Ok(Prepared { streams: [stdout, stderr], ends: [stdout_end, stderr_end], storage })
}

/// When the command was started, and whether that worked.
struct Start {
    at: Instant,
    result: Result<Child, StartError>,
}

/// Starts the command, and lets the storage thread open the store.
///
/// Fails if there are too few descriptors to start another process. The store has not been opened
/// yet, so that the command can still take the place of the tool.
fn start_command(
    program: &Result<Program, StartError>,
    signals: &Signals,
    prepared: &Prepared,
) -> Result<Start, SystemError> {
    assert_eq!(prepared.storage.phase, Phase::Starting);
    let ends = prepared.ends.each_ref().map(|end| end.as_ref().map(Descriptor::number));
    assert!(ends.iter().flatten().all(|end| *end > libc::STDERR_FILENO));
    let at = Instant::now();
    let result = match program {
        Ok(program) => match program.start(ends, &signals.original_mask()) {
            Err(error) if error.is_out_of_descriptors() => return Err(error),
            result => result.map_err(StartError::NotExecutable),
        },
        Err(error) => Err(*error),
    };
    signals.repeat_mask();
    prepared.storage.queue.announce_command();
    Ok(Start { at, result })
}

impl Run {
    /// What is always true between two events.
    fn check(&self) {
        assert!(self.child.is_some() != self.outcome.is_some(), "the command runs or has ended");
        assert!(self.failed_waits < limits::INTERRUPTIONS_MAX);
        assert_eq!(self.order, self.streams[0].size() + self.streams[1].size());
        if self.child.is_none() {
            assert!(!self.is_stopped, "only a running command can be stopped");
        }
        if self.child.is_some() {
            assert!(self.duration_us.is_none());
            assert!(self.output_deadline.is_none(), "only the output of others is limited");
            assert!(self.leftover_from.is_none(), "only the output of others is limited");
        }
        if self.is_output_over() {
            assert!(self.streams.iter().all(|stream| stream.link.is_none()));
        }
    }

    /// Takes over from the start of the command. Afterwards, no memory may be allocated any more.
    fn new(start: Start, settings: &Settings, signals: Signals, prepared: Prepared) -> Self {
        let Prepared { streams, ends, storage } = prepared;
        let started = start.at;
        let (child, outcome) = match start.result {
            Ok(child) => (Some(child), None),
            Err(error) => (None, Some(Outcome::NotStarted(error))),
        };
        assert_eq!(storage.phase, Phase::Starting);
        let run = Self {
            started,
            terminal: ControllingTerminal::open(),
            streams,
            storage,
            child,
            is_stopped: false,
            was_continued: false,
            outcome,
            duration_us: None,
            output_wait: settings.output_wait_ms_max.map(Duration::from_millis),
            output_deadline: None,
            leftover_from: None,
            suspension: None,
            terminal_checked: started,
            is_size_news: false,
            size_announced: None,
            keys_due: None,
            wait_set: WaitSet::empty(),
            failed_waits: 0,
            order: 0,
            signals,
        };
        // Only the command holds these now, so that closing them ends the output.
        drop(ends);
        run.check();
        allocator::GUARD.lock();
        run
    }

    fn now_us(&self) -> u64 {
        let now = u64::try_from(self.started.elapsed().as_micros());
        assert!(now.is_ok(), "a run takes less than 500,000 years");
        now.unwrap_or(u64::MAX)
    }

    /// The main loop. It has no bound, because the command has none, but each pass does.
    fn work(&mut self) {
        let mut slots = Slots::default();
        let mut has_moved = false;
        let mut passes: u32 = 0;
        while !self.is_over() {
            report::check_injected_assertion();
            if fault::check(Call::Allocation).is_err() {
                drop(std::hint::black_box(Box::new(self.failed_waits)));
            }
            // While output is flowing, trying to read more is quicker than asking first.
            passes = if has_moved { passes + 1 } else { limits::PASSES_WITHOUT_WAIT_MAX };
            if passes < limits::PASSES_WITHOUT_WAIT_MAX {
                slots = Slots { sources: slots.sources, ..Slots::default() };
            } else {
                passes = 0;
                slots = self.wait();
            }
            if slots.signals.iter().any(|slot| self.is_ready(*slot)) {
                self.take_signals();
            }
            has_moved = self.move_output(&slots);
            self.follow_terminals();
            self.pass_keys(slots.keys);
            self.end_waiting_for_output();
            let is_flushed = self.is_ready(slots.notices) && self.storage.read_notices();
            self.continue_suspension(has_moved, is_flushed);
            // Comes last, because no event announces the end of a suspension.
            self.queue_output();
            let is_awaited = self.is_storage_awaited();
            self.storage.limit_waiting(is_awaited, Instant::now());
            self.check();
        }
        assert!(self.outcome.is_some());
        assert!(self.streams.iter().all(Stream::is_over));
    }

    /// Whether the last wait has found an event at a slot.
    fn is_ready(&self, slot: Option<Slot>) -> bool {
        slot.is_some_and(|slot| {
            let readiness = self.wait_set.readiness(slot);
            readiness.readable || readiness.writable
        })
    }

    fn is_over(&self) -> bool {
        self.is_output_over() && !self.storage.is_active()
    }

    /// Whether the command has ended and all of its output has been forwarded.
    fn is_output_over(&self) -> bool {
        assert!(self.child.is_some() != self.outcome.is_some());
        self.child.is_none() && self.streams.iter().all(Stream::is_over)
    }

    /// Whether output is stored at the moment. After giving up, it is only forwarded.
    fn is_recorded(&self) -> bool {
        matches!(self.storage.phase, Phase::Starting | Phase::Recording)
    }

    /// Waits for the next event.
    fn wait(&mut self) -> Slots {
        let timeout = self.timeout(Instant::now());
        let is_recorded = self.is_recorded();
        let may_forward = self.storage.phase != Phase::Starting;
        let is_flushing = matches!(self.suspension, Some(Suspension::Flushing(_)));
        if is_recorded {
            assert!(self.storage.is_active());
        }
        let mut slots = Slots::default();
        self.wait_set.clear();
        let mut add = |number| Some(self.wait_set.add(number, Interest::Read));
        slots.signals = self.signals.numbers().map(&mut add);
        slots.notices = Some(self.wait_set.add(self.storage.alarm.number(), Interest::Read));
        for (index, stream) in self.streams.iter().enumerate() {
            let source = stream.source_to_read(is_recorded).filter(|_| !is_flushing);
            slots.sources[index] = source.map(|source| self.wait_set.add(source, Interest::Read));
            let is_waiting = may_forward && stream.has_output_to_forward();
            let interest = if is_waiting { Interest::Write } else { Interest::Closing };
            slots.sinks[index] =
                stream.sink_to_watch().map(|sink| self.wait_set.add(sink, interest));
        }
        let keys = self.keys_to_wait_for();
        slots.keys = keys.map(|(descriptor, interest)| self.wait_set.add(descriptor, interest));
        match self.wait_set.wait(timeout) {
            Ok(()) => {
                self.failed_waits = 0;
                slots
            }
            Err(error) => {
                // The system may be short of memory for a moment. Nothing counts as ready.
                self.failed_waits += 1;
                assert!(error.code() != libc::EBADF, "all descriptors are open");
                assert!(self.failed_waits < limits::INTERRUPTIONS_MAX, "cannot wait: {error}");
                std::thread::sleep(Duration::from_millis(1));
                Slots::default()
            }
        }
    }

    /// Time until something has to be done even without an event.
    fn timeout(&self, now: Instant) -> Option<Duration> {
        assert!(now >= self.terminal_checked);
        let mut timeout = self.storage.stopwatch.rest(now);
        let mut limit = |rest: Duration| {
            timeout = Some(timeout.map_or(rest, |timeout| timeout.min(rest)));
        };
        if self.streams.iter().any(|stream| stream.link.is_some()) {
            let interval = Duration::from_millis(limits::TERMINAL_CHECK_INTERVAL_MS);
            limit(interval.saturating_sub(now - self.terminal_checked));
        }
        if let Some(deadline) = self.output_deadline.filter(|_| self.leftover_from.is_none()) {
            limit(deadline.saturating_duration_since(now));
        }
        if self.leftover_from.is_some_and(|_| self.streams.iter().any(Stream::is_open)) {
            limit(Duration::from_millis(1));
        }
        if matches!(self.suspension, Some(Suspension::Forwarding(_))) {
            limit(Duration::ZERO);
        }
        if let Some(due) = self.keys_due {
            limit(due.saturating_duration_since(now));
        }
        if self.is_recorded() {
            let now_us = self.now_us();
            for due_us in self.streams.iter().filter_map(Stream::last_part_due_us) {
                limit(Duration::from_micros(due_us.saturating_sub(now_us)));
            }
        }
        assert!(timeout.is_none_or(|timeout| timeout <= Duration::from_secs(24 * 60 * 60)));
        timeout
    }

    /// The stream through whose terminal a full-screen program may read the keyboard.
    fn stream_for_keys(&self) -> Option<usize> {
        [1, 0]
            .into_iter()
            .find(|index| self.streams[*index].link.as_ref().is_some_and(TerminalLink::wants_keys))
    }

    /// Where to wait for the keyboard, if a full-screen program may read it through its output.
    fn keys_to_wait_for(&self) -> Option<(RawFd, Interest)> {
        let index = self.stream_for_keys()?;
        assert!(self.streams[index].is_open());
        let link = self.streams[index].link.as_ref()?;
        if link.has_keys() {
            return Some((link.controller(), Interest::Write));
        }
        if self.keys_due.is_some() {
            return None;
        }
        if !self.terminal.is_in_foreground() {
            return None;
        }
        let keyboard = link.keyboard()?;
        assert!(keyboard > 2);
        Some((keyboard, Interest::Read))
    }

    fn take_signals(&mut self) {
        self.was_continued = false;
        for _ in 0..limits::SIGNALS_PER_PASS_MAX {
            match self.signals.next() {
                Ok(Some(event)) => self.take_signal(event),
                Ok(None) => break,
                Err(error) => {
                    report::stop(format_args!("signals cannot be received: {error}"));
                }
            }
        }
        self.check();
    }

    fn take_signal(&mut self, event: SignalEvent) {
        assert!(event.number > 0);
        if event.is_own_fault() {
            // The kernel ends the tool by itself for almost all of them.
            report::stop(format_args!("the system reports a fault: signal {}", event.number));
        }
        match event.number {
            libc::SIGCHLD | libc::SIGCONT => self.follow_command(),
            libc::SIGWINCH => {
                if event.sender == Sender::System {
                    self.size_announced = Some(Instant::now());
                }
                self.follow_window_size();
            }
            _ => {}
        }
        if self.child.is_some() {
            self.pass_on(event);
        } else {
            self.take_late_signal(event.number);
        }
    }

    /// Sends a signal to the command, unless the command has it already.
    fn pass_on(&self, event: SignalEvent) {
        assert!(self.outcome.is_none());
        assert!(self.child.is_some());
        let Some(child) = &self.child else { return };
        let is_known = match event.number {
            // Whoever continued only the tool has not reached the command.
            libc::SIGCONT if self.is_stopped => false,
            // Whoever continued the whole group has.
            libc::SIGCONT if self.was_continued => true,
            libc::SIGWINCH if self.is_size_known() => true,
            _ => event.has_reached(child.id()),
        };
        if !is_known {
            ignore_unreachable(child.send(event.number));
        }
    }

    /// Whether the system has just told the command about a new window size. Another run around
    /// this one then repeats the news, and that looks like a message from another process.
    fn is_size_known(&self) -> bool {
        let is_recent = self.size_announced.is_some_and(|at| is_repetition(at.elapsed()));
        is_recent && self.terminal.is_in_foreground()
    }

    /// Reacts to a signal after the command has ended, while output of others may still arrive.
    fn take_late_signal(&mut self, signal: i32) {
        assert!(self.child.is_none());
        assert!(!self.is_stopped);
        match signal {
            _ if self.signals.was_ignored(signal) => {}
            libc::SIGHUP | libc::SIGINT | libc::SIGQUIT | libc::SIGTERM | libc::SIGABRT => {
                self.stop_waiting_for_output();
            }
            libc::SIGTSTP | libc::SIGTTIN | libc::SIGTTOU => self.suspend(signal),
            _ => {}
        }
    }

    /// Asks the system what happened to the command.
    fn follow_command(&mut self) {
        for _ in 0..limits::SIGNALS_PER_PASS_MAX {
            let Some(child) = &self.child else { return };
            let change = match child.next_change() {
                Ok(Some(change)) => change,
                Ok(None) => return,
                Err(error) => report::stop(format_args!("the command is lost: {error}")),
            };
            match change {
                Change::Stopped(signal) => {
                    self.is_stopped = true;
                    self.suspend(signal);
                }
                Change::Continued => {
                    self.was_continued = true;
                    self.is_stopped = false;
                    self.cancel_suspension();
                }
                Change::Exited(_) | Change::Killed(_) => {
                    assert!(self.outcome.is_none());
                    self.duration_us = Some(self.now_us());
                    self.outcome = Outcome::from_change(change);
                    self.child = None;
                    self.is_stopped = false;
                    // Killing a stopped command ends it without continuing it first.
                    self.cancel_suspension();
                    self.output_deadline = self.output_wait.map(|wait| Instant::now() + wait);
                    // The command may have restored the terminal just before it ended.
                    self.follow_modes();
                    self.check();
                }
            }
        }
    }

    /// Reads and forwards. Returns whether anything has moved.
    fn move_output(&mut self, slots: &Slots) -> bool {
        let mut has_moved = false;
        for index in 0..limits::STREAMS {
            has_moved |= self.read_output(index, slots.sources[index]);
            let is_closed = |slot: Slot| self.wait_set.readiness(slot).closed;
            if slots.sinks[index].is_some_and(is_closed) {
                self.streams[index].lose_reader();
            }
        }
        // The record comes first, so that no output can be seen that nobody can look up later.
        if self.storage.phase != Phase::Starting {
            for stream in &mut self.streams {
                has_moved |= stream.forward();
            }
        }
        has_moved
    }

    /// Reads one chunk of a stream if there is one. Returns whether anything has changed.
    fn read_output(&mut self, index: usize, slot: Option<Slot>) -> bool {
        assert!(index < limits::STREAMS);
        let is_ready = self.is_ready(slot);
        // Leftover output is read until there is no more, without waiting for an event.
        let is_leftover = self.leftover_from.is_some();
        let has_reason = is_ready || is_leftover;
        if !has_reason {
            return false;
        }
        if self.streams[index].source_to_read(self.is_recorded()).is_none() {
            return false;
        }
        let now_us = self.now_us();
        let arrival = self.streams[index].read(now_us, &mut self.order);
        // The terminal takes on new modes before the output that depends on them is shown, and
        // before the command's terminal is closed.
        self.follow_modes();
        match arrival {
            Ok(Arrival::Output) => return true,
            Ok(Arrival::Nothing) if !is_leftover => return false,
            Ok(Arrival::Nothing | Arrival::End) => {}
            Err(error) => message(format_args!("cannot read {}: {error}", STREAM_NAMES[index])),
        }
        self.streams[index].close_source();
        assert!(!self.streams[index].is_open());
        self.check();
        true
    }

    /// Copies changed terminal modes from the command to the user's terminal.
    fn follow_modes(&mut self) {
        let terminal = &self.terminal;
        for link in self.streams.iter_mut().filter_map(|stream| stream.link.as_mut()) {
            try_again_later(link.follow_modes(|| terminal.is_in_foreground()));
        }
    }

    fn follow_window_size(&mut self) {
        let mut has_changed = false;
        for link in self.streams.iter_mut().filter_map(|stream| stream.link.as_mut()) {
            match link.follow_size() {
                Ok(is_new) => has_changed |= is_new,
                Err(error) => try_again_later(Err(error)),
            }
        }
        if has_changed {
            // The kernel has just sent the same signal, too early for the new size. A program that
            // is still busy with that one could miss another, so the news waits for the next check.
            self.is_size_news = true;
            self.terminal_checked = Instant::now();
        }
    }

    /// Looks regularly for changes that no event announces.
    fn follow_terminals(&mut self) {
        if self.streams.iter().all(|stream| stream.link.is_none()) {
            return;
        }
        let now = Instant::now();
        assert!(now >= self.terminal_checked);
        let interval = Duration::from_millis(limits::TERMINAL_CHECK_INTERVAL_MS);
        if now - self.terminal_checked >= interval {
            self.terminal_checked = now;
            self.follow_modes();
            let is_due = self.is_size_news && self.terminal.is_in_foreground();
            if is_due {
                self.is_size_news = false;
                self.terminal.announce_size();
            }
            self.follow_window_size();
        }
    }

    /// Passes keys to a program that reads them from an output terminal. The program gets the
    /// first chance to take them: some, such as `more`, are only woken by a key that is still
    /// waiting at stdin, and others read stdin after all.
    fn pass_keys(&mut self, slot: Option<Slot>) {
        let is_ready = self.is_ready(slot);
        let now = Instant::now();
        let index = self.stream_for_keys().filter(|_| self.terminal.is_in_foreground());
        let Some(link) = index.and_then(|index| self.streams[index].link.as_mut()) else {
            self.keys_due = None;
            return;
        };
        let is_new = is_ready && !link.has_keys();
        // Without new keys, the terminal is ready to take the rest of those from before.
        let is_due = is_ready || self.keys_due.is_some_and(|due| now >= due);
        if is_new {
            assert!(self.keys_due.is_none(), "keys are not waited for while some are due");
            self.keys_due = Some(now + Duration::from_millis(limits::KEYS_DELAY_MS));
        } else if is_due {
            self.keys_due = None;
            try_again_later(link.pass_keys());
        }
    }

    /// Ends the wait for processes that still hold the output open. What they and the command
    /// have written already is still forwarded.
    fn stop_waiting_for_output(&mut self) {
        assert!(self.child.is_none());
        if self.leftover_from.is_none() {
            self.leftover_from = Some(self.streams.each_ref().map(Stream::size));
            return;
        }
        // Asked for a second time: do not wait for a reader that has stopped reading either.
        for stream in &mut self.streams {
            stream.close_sink();
        }
        assert!(self.is_output_over());
    }

    fn end_waiting_for_output(&mut self) {
        if self.child.is_some() {
            return;
        }
        if let Some(sizes) = self.leftover_from {
            for (stream, size) in self.streams.iter_mut().zip(sizes) {
                assert!(stream.size() >= size, "streams only grow");
                // Somebody who keeps writing must not keep the tool from ending.
                if stream.size() - size > limits::LEFTOVER_SIZE_BYTES_MAX {
                    stream.close_source();
                }
            }
        } else if self.output_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            self.stop_waiting_for_output();
        }
    }

    /// Hands output to the storage thread, and tells it about the end of the run.
    fn queue_output(&mut self) {
        let is_busy =
            matches!(self.suspension, Some(Suspension::Flushing(_) | Suspension::Cancelled));
        let is_open = self.is_recorded() && !is_busy;
        if !is_open {
            return;
        }
        let is_over = self.is_output_over();
        let now_us = self.now_us();
        let mut is_queued = true;
        for stream in &mut self.streams {
            is_queued &= stream.queue_first_part(self.storage.queue)
                && stream.queue_last_part(self.storage.queue, now_us, is_over);
        }
        // A saving that was under way when the output ended is followed by a final one.
        let is_final = self.streams.iter().all(|stream| stream.last_part_due_us().is_none());
        let is_complete = is_over && is_queued && is_final;
        // A suspended tool must not hold a lock, so that has to be over before the end is stored.
        let Some(outcome) = self.outcome.filter(|_| is_complete && self.suspension.is_none())
        else {
            return;
        };
        assert_eq!(self.storage.run_id.is_none(), self.storage.phase == Phase::Starting);
        assert!(self.streams.iter().all(Stream::is_over));
        self.storage.queue.push_request(Request::Finish(Finish {
            outcome,
            duration_us: self.duration_us,
            sizes: self.streams.each_ref().map(Stream::size),
            gaps: self.streams.each_ref().map(Stream::gap),
        }));
        // Also if the record does not exist yet: there is no output left that waits for it.
        self.storage.phase = Phase::Finishing;
    }

    /// Whether the run would continue at once if storage were infinitely fast.
    fn is_storage_awaited(&self) -> bool {
        self.storage.check();
        if matches!(self.suspension, Some(Suspension::Flushing(_))) {
            return true;
        }
        match self.storage.phase {
            Phase::Starting | Phase::Recording if self.is_output_over() => true,
            Phase::Starting => self.streams.iter().any(Stream::has_output_to_forward),
            Phase::Recording => self
                .streams
                .iter()
                .any(|stream| !stream.has_output_to_forward() && stream.waits_for_queue()),
            Phase::Finishing | Phase::Tidying => true,
            Phase::Over => false,
        }
    }

    /// Begins to suspend the tool, because the command has stopped (R6).
    fn suspend(&mut self, signal: i32) {
        assert!(signal > 0);
        if self.storage.phase == Phase::Finishing {
            return;
        }
        if self.suspension.is_none() {
            self.suspension = Some(Suspension::Forwarding(signal));
        }
        assert!(self.suspension.is_some());
    }

    /// The command does not stop any more, so the tool must not be suspended either.
    fn cancel_suspension(&mut self) {
        self.suspension = match self.suspension {
            Some(Suspension::Flushing(_) | Suspension::Cancelled) => Some(Suspension::Cancelled),
            Some(Suspension::Forwarding(_)) | None => None,
        };
        assert!(!self.is_stopped);
        assert!(!matches!(self.suspension, Some(Suspension::Forwarding(_))));
    }

    fn continue_suspension(&mut self, has_moved: bool, is_flushed: bool) {
        let is_active = self.is_recorded();
        let is_flushing = is_active && !is_flushed;
        self.suspension = match self.suspension {
            None => return,
            Some(Suspension::Forwarding(signal)) if has_moved => {
                Some(Suspension::Forwarding(signal))
            }
            Some(Suspension::Forwarding(signal)) if is_active => {
                self.storage.queue.push_request(Request::Flush);
                Some(Suspension::Flushing(signal))
            }
            Some(Suspension::Flushing(signal)) if is_flushing => Some(Suspension::Flushing(signal)),
            Some(Suspension::Forwarding(signal) | Suspension::Flushing(signal)) => {
                self.stop_together(signal);
                None
            }
            Some(Suspension::Cancelled) if is_flushing => Some(Suspension::Cancelled),
            Some(Suspension::Cancelled) => None,
        };
    }

    /// Suspends the tool and returns when it is continued.
    fn stop_together(&mut self, signal: i32) {
        assert!(signal > 0);
        assert!(self.storage.phase != Phase::Finishing, "the store must not stay locked");
        self.keys_due = None;
        // Being suspended is no waiting for storage.
        self.storage.stopwatch.set_running(false, Instant::now());
        self.follow_modes();
        let result = stop_by(signal);
        assert!(result.is_ok(), "the signal can be received");
        assert!(self.storage.stopwatch.running_since.is_none());
        // The command may have been continued or killed in the meantime.
        self.follow_command();
        if self.is_stopped {
            // Whoever continued the tool has not reached the command.
            assert!(self.child.is_some());
            if let Some(child) = &self.child {
                ignore_unreachable(child.send(libc::SIGCONT));
            }
        }
        self.is_stopped = false;
        if self.terminal.is_in_foreground() {
            // The shell has used the terminal in the meantime.
            for link in self.streams.iter().filter_map(|stream| stream.link.as_ref()) {
                try_again_later(link.apply_modes());
            }
        }
        self.follow_window_size();
    }

    /// Reports problems and ends the tool the way the command ended.
    fn end(mut self, name: &CStr) -> ! {
        // The record may have been created while recording was given up.
        self.storage.read_notices();
        for (stream, name) in self.streams.iter().zip(STREAM_NAMES) {
            if let Some(error) = stream.sink_error() {
                message(format_args!("cannot write to {name}: {error}"));
            }
        }
        if let Some(Outcome::NotStarted(error)) = self.outcome {
            message(format_args!("{}: {error}", Printable(name.to_bytes())));
        }
        match (self.storage.problem, self.storage.run_id) {
            (Some(problem), Some(run_id)) => {
                message(format_args!("warning: record {run_id} is incomplete: {problem}"));
            }
            (Some(problem), None) => message(format_args!("warning: run not recorded: {problem}")),
            (None, run_id) => assert!(run_id.is_some(), "without a problem there is a record"),
        }
        assert!(self.outcome.is_some());
        assert_eq!(self.storage.phase, Phase::Over);
        match self.outcome.map(Outcome::ending) {
            Some(Ending::Status(status)) => exit(status),
            Some(Ending::Signal(signal)) => {
                end_by(signal);
                exit(status_of_signal(signal))
            }
            None => exit(STATUS_MISTAKE),
        }
    }
}

/// Accepts that a terminal could not be used at this moment, because the tool has just lost the
/// foreground or the terminal has gone away. The next check in 50 ms tries again, and a terminal
/// that is gone ends its output stream.
fn try_again_later(result: Result<(), SystemError>) {
    if let Err(error) = result {
        assert!(error.code() != libc::EBADF, "the terminal is open");
        assert!(error.code() != libc::EINVAL, "the request is valid");
    }
}

/// Accepts that a signal could not be passed on: the command has ended at this moment, or it runs
/// as another user, who may not be signalled.
fn ignore_unreachable(result: Result<(), SystemError>) {
    if let Err(error) = result {
        assert!(error.code() != libc::EINVAL, "the signal exists");
        assert!(matches!(error.code(), libc::ESRCH | libc::EPERM));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: 008/R8: a request is not taken for a repetition once the time for that is over.
    /// Method: ask just below, at and just above the limit.
    #[test]
    fn news_of_a_window_size_get_old() {
        assert_eq!(limits::WINDOW_SIZE_NEWS_MS_MAX, 150);
        for (delay_ms, expected) in [(0, true), (149, true), (150, true), (151, false)] {
            assert_eq!(is_repetition(Duration::from_millis(delay_ms)), expected, "{delay_ms} ms");
        }
    }
}
