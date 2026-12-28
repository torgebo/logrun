//! The only connection between the main loop and the storage thread: a queue of fixed size for
//! output, a place for one request to finish and one to stop, and a queue for answers.
//!
//! The lock is only ever held to copy at most one segment, never during a database or system call
//! that can block. That is why the main loop may take it.

use crate::limits;
use crate::outcome::Outcome;
use crate::platform::SystemError;
use crate::platform::database::Supervisor;
use crate::platform::descriptors::{Descriptor, write};
use crate::report::Problem;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Part of a stream that a piece of output belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part {
    /// The beginning, which is stored as it arrives.
    First,
    /// The end, which replaces its own older data.
    Last,
}

/// Describes consecutive bytes of one stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Piece {
    /// Index of the stream: 0 for stdout, 1 for stderr.
    pub stream: usize,
    pub part: Part,
    /// Position of the first byte in its stream.
    pub offset: u64,
    /// Bytes that had arrived on both streams before this one.
    pub order: u64,
    /// When the first byte arrived, since the start of the run.
    pub arrived_us: u64,
    pub length: u64,
}

impl Piece {
    #[must_use]
    pub const fn end(&self) -> u64 {
        assert!(self.length > 0);
        assert!(self.stream < limits::STREAMS);
        self.offset + self.length
    }

    /// Whether `next` continues this piece closely enough to be stored in the same segment.
    #[must_use]
    pub const fn is_joined_by(&self, next: &Self) -> bool {
        assert!(next.length > 0);
        assert!(self.length > 0);
        let is_same_part =
            matches!((self.part, next.part), (Part::First, Part::First) | (Part::Last, Part::Last));
        let is_continued = self.stream == next.stream && self.end() == next.offset;
        let is_joinable = is_continued && is_same_part;
        if !is_joinable {
            return false;
        }
        let block = limits::SEGMENT_SIZE_BYTES_MAX;
        match self.part {
            Part::First => {
                assert!(next.arrived_us >= self.arrived_us, "output arrives in order");
                next.arrived_us - self.arrived_us <= limits::SEGMENT_GROUPING_US_MAX
            }
            Part::Last => self.offset / block == next.offset / block,
        }
    }

    /// The rest of the piece after its first `length` bytes.
    #[must_use]
    pub const fn without_first(&self, length: u64) -> Self {
        assert!(length > 0);
        assert!(length < self.length);
        Self {
            offset: self.offset + length,
            order: self.order + length,
            length: self.length - length,
            ..*self
        }
    }
}

/// Says that the last part of a stream has been queued completely.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LastPart {
    pub stream: usize,
    /// Everything stored between the first part and this position is outdated.
    pub start: u64,
    /// Size of the stream so far.
    pub end: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Entry {
    Output(Piece),
    LastPart(LastPart),
}

/// The end of a run, as the main loop saw it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Finish {
    pub outcome: Outcome,
    /// `None` if the command was not started.
    pub duration_us: Option<u64>,
    pub sizes: [u64; limits::STREAMS],
    pub gaps: [u64; limits::STREAMS],
}

/// Requests that take effect once all output queued before has been stored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request {
    /// Commit everything and stay away from the store until more output arrives.
    Flush,
    Finish(Finish),
}

/// What the storage thread should do next.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Work {
    /// Output or a request is waiting.
    Save,
    /// There was nothing to do for the given time.
    Idle,
    /// Recording has been given up.
    Stop,
}

/// Answers of the storage thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Notice {
    /// The record exists and has this ID.
    Recorded(u64),
    Flushed,
    /// The record is final.
    Finished,
    /// Cleaning up the store has ended.
    Maintained,
    Failed(Problem),
}

#[derive(Clone, Copy)]
struct Waiting {
    entry: Entry,
    since: Instant,
}

struct State {
    bytes: Box<[u8]>,
    /// Positions count all bytes ever written and read, and wrap around when used as an index.
    bytes_written: u64,
    bytes_read: u64,
    entries: Box<[Waiting]>,
    entries_written: u64,
    entries_read: u64,
    request: Option<Request>,
    /// The queue with a single place for the request to stop.
    stop_requested: bool,
    lock_awaited: bool,
    thread_started: bool,
    /// The command has been started, or cannot be.
    command_started: bool,
    /// The main loop has output for which there was no room.
    room_wanted: bool,
    notices: [Option<Notice>; limits::NOTICES_MAX],
    notices_written: u64,
    notices_read: u64,
}

pub struct Queue {
    state: Mutex<State>,
    changed: Condvar,
    /// Wakes the main loop. A pipe that is full has done so already.
    alarm: Descriptor,
}

impl Queue {
    /// Creates a queue. One byte written to `alarm` tells the main loop to look for news.
    ///
    /// # Errors
    ///
    /// Fails if the pipe cannot be set up.
    pub fn new(alarm: Descriptor) -> Result<Self, SystemError> {
        assert!(alarm.number() > 2, "standard streams are never used otherwise");
        alarm.set_nonblocking()?;
        let nothing = LastPart { stream: 0, start: 0, end: 0 };
        let waiting = Waiting { entry: Entry::LastPart(nothing), since: Instant::now() };
        let state = State {
            bytes: vec![0; limits::index(limits::QUEUE_SIZE_BYTES)].into_boxed_slice(),
            bytes_written: 0,
            bytes_read: 0,
            entries: vec![waiting; limits::index(limits::QUEUE_ENTRIES_MAX)].into_boxed_slice(),
            entries_written: 0,
            entries_read: 0,
            request: None,
            stop_requested: false,
            lock_awaited: false,
            thread_started: false,
            command_started: false,
            room_wanted: false,
            notices: [None; limits::NOTICES_MAX],
            notices_written: 0,
            notices_read: 0,
        };
        assert_eq!(limits::size(state.bytes.len()), limits::QUEUE_SIZE_BYTES);
        assert_eq!(limits::size(state.entries.len()), limits::QUEUE_ENTRIES_MAX);
        Ok(Self { state: Mutex::new(state), changed: Condvar::new(), alarm })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        let state = self.state.lock();
        assert!(state.is_ok(), "a thread that fails stops the whole tool");
        let state = state.unwrap_or_else(std::sync::PoisonError::into_inner);
        state.check();
        state
    }

    // Used by the main loop.

    /// Waits until the storage thread has started, so that it allocates nothing after startup.
    pub fn wait_for_thread(&self) {
        let limit = Duration::from_millis(limits::STORAGE_WAIT_MS_MAX);
        assert!(!limit.is_zero());
        let waited =
            self.changed.wait_timeout_while(self.lock(), limit, |state| !state.thread_started);
        assert!(waited.is_ok_and(|(state, _)| state.thread_started), "the thread starts in time");
    }

    /// Lets the storage thread open the store.
    pub fn announce_command(&self) {
        let mut state = self.lock();
        assert!(state.thread_started);
        assert!(!state.command_started, "a run has one command");
        state.command_started = true;
        self.changed.notify_all();
    }

    /// Adds output. Returns false if there is no room, and wakes the main loop once there is.
    #[must_use]
    pub fn push(&self, piece: Piece, bytes: &[u8]) -> bool {
        assert_eq!(piece.length, limits::size(bytes.len()));
        assert!(piece.length <= limits::SEGMENT_SIZE_BYTES_MAX);
        let mut state = self.lock();
        assert!(state.request.is_none(), "output comes before requests");
        assert!(!state.stop_requested, "nothing is queued after giving up");
        let room = limits::QUEUE_SIZE_BYTES - state.bytes_waiting();
        let is_added = room >= piece.length && state.extend_or_add(piece);
        if !is_added {
            state.room_wanted = true;
            return false;
        }
        state.copy_in(bytes);
        // The first entry starts the time after which the thread commits without being woken.
        let is_awaited = state.entries_waiting() == 1 || state.is_urgent();
        if is_awaited {
            self.changed.notify_one();
        }
        true
    }

    /// Adds the mark that the last part of a stream is complete.
    #[must_use]
    pub fn push_last_part(&self, last_part: LastPart) -> bool {
        assert!(last_part.start < last_part.end);
        assert!(last_part.stream < limits::STREAMS);
        let mut state = self.lock();
        assert!(state.request.is_none(), "output comes before requests");
        let added = state.add(Entry::LastPart(last_part));
        state.room_wanted |= !added;
        self.changed.notify_one();
        added
    }

    /// Adds a request. There is never more than one, because the main loop waits for the answer.
    pub fn push_request(&self, request: Request) {
        let mut state = self.lock();
        assert!(state.request.is_none(), "requests are answered one by one");
        assert!(!state.stop_requested, "nothing is asked for after giving up");
        state.request = Some(request);
        assert!(state.is_urgent());
        self.changed.notify_one();
    }

    /// Tells the storage thread to give up recording. It notices this even during a database call.
    pub fn request_stop(&self) {
        let mut state = self.lock();
        assert!(!state.stop_requested, "recording is given up once");
        state.stop_requested = true;
        // Nobody waits for these any more.
        state.request = None;
        state.room_wanted = false;
        assert!(state.stop_requested);
        self.changed.notify_one();
    }

    /// The next answer, if there is one.
    pub fn next_notice(&self) -> Option<Notice> {
        let mut state = self.lock();
        if state.notices_read == state.notices_written {
            return None;
        }
        let index = limits::index(state.notices_read) % limits::NOTICES_MAX;
        let notice = state.notices[index].take();
        assert!(notice.is_some());
        state.notices_read += 1;
        assert!(state.notices_read <= state.notices_written);
        notice
    }

    /// Whether the store is locked by another program at this moment.
    #[must_use]
    pub fn is_lock_awaited(&self) -> bool {
        self.lock().lock_awaited
    }

    // Used by the storage thread.

    pub fn announce_thread(&self) {
        let mut state = self.lock();
        assert!(!state.thread_started, "there is one storage thread");
        assert_eq!(state.notices_written, 0);
        state.thread_started = true;
        self.changed.notify_one();
    }

    /// Waits until the command has been started. Starting it needs free descriptors, and the store
    /// must not take the last ones. A program on a slow drive can take long to start, so in the end
    /// the store is opened in any case.
    pub fn wait_for_command(&self) {
        let limit = Duration::from_millis(limits::STORAGE_WAIT_MS_MAX);
        assert!(!limit.is_zero());
        let state = self.lock();
        assert!(state.thread_started);
        let waited = self.changed.wait_timeout_while(state, limit, |state| !state.command_started);
        assert!(waited.is_ok(), "a thread that fails stops the whole tool");
    }

    /// Waits until enough output has gathered, a request arrives or `pause` is over.
    #[must_use]
    pub fn wait_for_work(&self, pause: Duration) -> Work {
        assert!(pause <= Duration::from_millis(limits::STORAGE_PAUSE_MS_MAX));
        let started = Instant::now();
        let mut state = self.lock();
        // Every wake-up needs a change by the main loop, so this bound is never reached.
        for _ in 0..=2 * limits::QUEUE_ENTRIES_MAX {
            if state.stop_requested {
                return Work::Stop;
            }
            if state.is_urgent() {
                return Work::Save;
            }
            let has_output = state.entries_waiting() > 0;
            let (waited, limit) = match has_output {
                true => (state.front().since.elapsed(), limits::COMMIT_INTERVAL_MS_MAX),
                false => (started.elapsed(), 0),
            };
            let limit = if has_output { Duration::from_millis(limit) } else { pause };
            let Some(rest) = limit.checked_sub(waited).filter(|rest| !rest.is_zero()) else {
                return if has_output { Work::Save } else { Work::Idle };
            };
            let result = self.changed.wait_timeout(state, rest);
            assert!(result.is_ok(), "a thread that fails stops the whole tool");
            let (next, _) = result.unwrap_or_else(std::sync::PoisonError::into_inner);
            state = next;
        }
        if state.entries_waiting() > 0 { Work::Save } else { Work::Idle }
    }

    /// The oldest entry. It stays in the queue until it is taken.
    #[must_use]
    pub fn peek(&self) -> Option<Entry> {
        let state = self.lock();
        (state.entries_waiting() > 0).then(|| state.front().entry)
    }

    /// Moves the beginning of the oldest entry, which must be output, to `target`. The rest stays.
    pub fn take_bytes(&self, target: &mut [u8]) {
        let taken = limits::size(target.len());
        assert!(taken > 0);
        let mut state = self.lock();
        let entry = state.front().entry;
        assert!(matches!(entry, Entry::Output(_)), "marks have no bytes");
        let Entry::Output(piece) = entry else { return };
        assert!(taken <= piece.length);
        state.copy_out(target);
        if taken == piece.length {
            state.entries_read += 1;
        } else {
            state.front_mut().entry = Entry::Output(piece.without_first(taken));
        }
        self.offer_room(state);
    }

    /// Removes the oldest entry, which must be a mark.
    pub fn take_mark(&self) {
        let mut state = self.lock();
        assert!(matches!(state.front().entry, Entry::LastPart(_)));
        state.entries_read += 1;
        assert!(state.entries_read <= state.entries_written);
        self.offer_room(state);
    }

    /// Takes the request, if everything queued before it has been taken.
    #[must_use]
    pub fn take_request(&self) -> Option<Request> {
        let mut state = self.lock();
        if state.entries_waiting() > 0 {
            return None;
        }
        assert_eq!(state.bytes_waiting(), 0);
        state.request.take()
    }

    pub fn send(&self, notice: Notice) {
        let mut state = self.lock();
        let waiting = state.notices_written - state.notices_read;
        assert!(waiting < limits::size(limits::NOTICES_MAX), "each answer is sent once");
        let index = limits::index(state.notices_written) % limits::NOTICES_MAX;
        assert!(state.notices[index].is_none());
        state.notices[index] = Some(notice);
        state.notices_written += 1;
        drop(state);
        self.ring();
    }

    /// Drops all queued output, because recording has been given up.
    pub fn discard_output(&self) {
        let mut state = self.lock();
        state.entries_read = state.entries_written;
        state.bytes_read = state.bytes_written;
        assert_eq!(state.entries_waiting(), 0);
        assert_eq!(state.bytes_waiting(), 0);
        self.offer_room(state);
    }

    fn offer_room(&self, mut state: MutexGuard<'_, State>) {
        let has_bytes = limits::QUEUE_SIZE_BYTES - state.bytes_waiting();
        let has_entries = limits::QUEUE_ENTRIES_MAX - state.entries_waiting();
        // Waking the main loop for less would not allow it to continue.
        let has_room = has_bytes >= limits::SEGMENT_SIZE_BYTES_MAX && has_entries > 0;
        assert!(has_bytes <= limits::QUEUE_SIZE_BYTES);
        let is_awaited = state.room_wanted && has_room;
        if is_awaited {
            state.room_wanted = false;
            drop(state);
            self.ring();
        }
    }

    fn ring(&self) {
        let result = write(self.alarm.number(), &[1]);
        if let Err(error) = result {
            assert!(error.is_would_block(), "a full pipe wakes the main loop anyway");
        }
    }
}

impl Supervisor for Queue {
    fn is_stop_requested(&self) -> bool {
        self.lock().stop_requested
    }

    fn set_lock_awaited(&self, awaited: bool) {
        let mut state = self.lock();
        assert!(state.thread_started, "only the storage thread uses the database");
        state.lock_awaited = awaited;
    }
}

impl State {
    /// What is always true while no thread holds the lock.
    fn check(&self) {
        assert!(self.bytes_read <= self.bytes_written);
        assert!(self.bytes_written - self.bytes_read <= limits::QUEUE_SIZE_BYTES);
        assert!(self.entries_read <= self.entries_written);
        assert!(self.entries_written - self.entries_read <= limits::QUEUE_ENTRIES_MAX);
        assert!(self.notices_read <= self.notices_written);
        assert!(self.notices_written - self.notices_read <= limits::size(limits::NOTICES_MAX));
        if self.entries_written == self.entries_read {
            assert_eq!(self.bytes_written, self.bytes_read, "all bytes belong to an entry");
        }
        if self.stop_requested {
            assert!(self.request.is_none(), "nobody waits for an answer any more");
        }
    }

    fn bytes_waiting(&self) -> u64 {
        assert!(self.bytes_read <= self.bytes_written);
        self.bytes_written - self.bytes_read
    }

    fn entries_waiting(&self) -> u64 {
        assert!(self.entries_read <= self.entries_written);
        self.entries_written - self.entries_read
    }

    fn front(&self) -> &Waiting {
        assert!(self.entries_waiting() > 0);
        &self.entries[limits::index(self.entries_read % limits::QUEUE_ENTRIES_MAX)]
    }

    fn front_mut(&mut self) -> &mut Waiting {
        assert!(self.entries_waiting() > 0);
        &mut self.entries[limits::index(self.entries_read % limits::QUEUE_ENTRIES_MAX)]
    }

    /// Whether the storage thread should not wait for more output.
    fn is_urgent(&self) -> bool {
        let is_large = self.bytes_waiting() >= limits::COMMIT_SIZE_BYTES_MAX;
        let is_long = self.entries_waiting() >= limits::COMMIT_ENTRIES_MAX;
        // The last part is saved as soon as it is complete, because it has been waiting already.
        let has_mark = self.newest().is_some_and(|entry| matches!(entry, Entry::LastPart(_)));
        is_large || is_long || has_mark || self.request.is_some()
    }

    fn newest(&self) -> Option<Entry> {
        if self.entries_waiting() == 0 {
            return None;
        }
        assert!(self.entries_written > 0);
        let index = limits::index((self.entries_written - 1) % limits::QUEUE_ENTRIES_MAX);
        assert!(index < self.entries.len());
        Some(self.entries[index].entry)
    }

    /// Joins a piece to the newest entry if both belong together, and adds it otherwise.
    fn extend_or_add(&mut self, piece: Piece) -> bool {
        assert!(piece.length > 0);
        assert!(piece.length <= limits::SEGMENT_SIZE_BYTES_MAX);
        let newest = match self.newest() {
            Some(Entry::Output(newest)) => Some(newest),
            _ => None,
        };
        let longest = limits::SEGMENT_SIZE_BYTES_MAX - piece.length;
        let is_joined = |newest: &Piece| newest.length <= longest && newest.is_joined_by(&piece);
        if let Some(mut newest) = newest.filter(is_joined) {
            newest.length += piece.length;
            let index = limits::index((self.entries_written - 1) % limits::QUEUE_ENTRIES_MAX);
            self.entries[index].entry = Entry::Output(newest);
            assert_eq!(newest.end(), piece.end());
            return true;
        }
        self.add(Entry::Output(piece))
    }

    fn add(&mut self, entry: Entry) -> bool {
        assert!(self.entries_waiting() <= limits::QUEUE_ENTRIES_MAX);
        if self.entries_waiting() == limits::QUEUE_ENTRIES_MAX {
            return false;
        }
        let index = limits::index(self.entries_written % limits::QUEUE_ENTRIES_MAX);
        self.entries[index] = Waiting { entry, since: Instant::now() };
        self.entries_written += 1;
        assert!(self.entries_waiting() > 0);
        true
    }

    fn copy_in(&mut self, bytes: &[u8]) {
        let length = limits::size(bytes.len());
        assert!(length > 0);
        assert!(self.bytes_waiting() + length <= limits::QUEUE_SIZE_BYTES);
        let start = limits::index(self.bytes_written % limits::QUEUE_SIZE_BYTES);
        let until_end = bytes.len().min(self.bytes.len() - start);
        self.bytes[start..start + until_end].copy_from_slice(&bytes[..until_end]);
        self.bytes[..bytes.len() - until_end].copy_from_slice(&bytes[until_end..]);
        self.bytes_written += length;
        assert!(self.bytes_waiting() >= length);
    }

    fn copy_out(&mut self, target: &mut [u8]) {
        let length = limits::size(target.len());
        assert!(length > 0);
        assert!(length <= self.bytes_waiting());
        let start = limits::index(self.bytes_read % limits::QUEUE_SIZE_BYTES);
        let until_end = target.len().min(self.bytes.len() - start);
        let (head, tail) = target.split_at_mut(until_end);
        head.copy_from_slice(&self.bytes[start..start + until_end]);
        tail.copy_from_slice(&self.bytes[..tail.len()]);
        self.bytes_read += length;
        assert!(self.bytes_read <= self.bytes_written);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::descriptors::pipe;

    const SEGMENT: u64 = limits::SEGMENT_SIZE_BYTES_MAX;

    fn queue() -> (Queue, Descriptor) {
        let (reader, writer) = pipe().unwrap();
        reader.set_nonblocking().unwrap();
        (Queue::new(writer).unwrap(), reader)
    }

    fn piece(offset: u64, length: u64, arrived_us: u64) -> Piece {
        Piece { stream: 0, part: Part::First, offset, order: offset, arrived_us, length }
    }

    /// Goal: the queue takes exactly its size in bytes. Method: fill it with segments, add one
    /// byte too many, and make room again.
    #[test]
    fn the_queue_holds_8_mib() {
        let (queue, alarm) = queue();
        let segment = vec![1; limits::index(SEGMENT)];
        let count = limits::QUEUE_SIZE_BYTES / SEGMENT;
        for index in 0..count {
            assert!(queue.push(piece(index * SEGMENT, SEGMENT, 0), &segment));
        }
        assert!(!queue.push(piece(count * SEGMENT, 1, 0), &[2]));
        let mut target = vec![0; limits::index(SEGMENT)];
        queue.take_bytes(&mut target);
        assert_eq!(target, segment);
        let mut buffer = [0; 8];
        let news = crate::platform::descriptors::read(alarm.number(), &mut buffer);
        assert_eq!(news, Ok(crate::platform::descriptors::ReadOutcome::Data(1)));
        assert!(queue.push(piece(count * SEGMENT, 1, 0), &[2]));
    }

    /// Goal: the queue takes exactly 4,096 entries. Method: add single bytes that cannot be
    /// joined, because they arrive too far apart.
    #[test]
    fn the_queue_holds_4096_entries() {
        let (queue, _alarm) = queue();
        let apart = limits::SEGMENT_GROUPING_US_MAX + 1;
        for index in 0..limits::QUEUE_ENTRIES_MAX {
            assert!(queue.push(piece(index, 1, index * apart), &[7]), "entry {index}");
        }
        let next = limits::QUEUE_ENTRIES_MAX;
        assert!(!queue.push(piece(next, 1, next * apart), &[7]));
        assert!(!queue.push_last_part(LastPart { stream: 0, start: 0, end: 1 }));
        queue.take_bytes(&mut [0]);
        assert!(queue.push(piece(next, 1, next * apart), &[7]));
    }

    /// Goal: output that arrives within 10 ms becomes one entry of at most one segment. Method:
    /// push pieces just within and just beyond both limits.
    #[test]
    fn close_pieces_are_joined() {
        let (queue, _alarm) = queue();
        let segment = vec![1; limits::index(SEGMENT)];
        assert!(queue.push(piece(0, 1, 0), &[1]));
        assert!(queue.push(piece(1, SEGMENT - 1, 10_000), &segment[1..]));
        assert_eq!(queue.peek(), Some(Entry::Output(piece(0, SEGMENT, 0))));
        assert!(queue.push(piece(SEGMENT, 1, 10_000), &[1]));
        assert!(queue.push(piece(SEGMENT + 1, 1, 20_001), &[1]));
        queue.take_bytes(&mut vec![0; limits::index(SEGMENT)]);
        assert_eq!(queue.peek(), Some(Entry::Output(piece(SEGMENT, 1, 10_000))));
        queue.take_bytes(&mut [0]);
        assert_eq!(queue.peek(), Some(Entry::Output(piece(SEGMENT + 1, 1, 20_001))));
    }

    /// Goal: bytes keep their order when the storage wraps around. Method: push and take pieces of
    /// an odd size until the queue has been filled several times.
    #[test]
    fn bytes_survive_wrapping_around() {
        let (queue, _alarm) = queue();
        let length = SEGMENT - 13;
        for round in 0..3 * limits::QUEUE_SIZE_BYTES / SEGMENT {
            let bytes: Vec<u8> = (0..length).map(|index| (index * 7 + round) as u8).collect();
            assert!(queue.push(piece(round * length, length, round * 20_000), &bytes));
            let mut target = vec![0; bytes.len()];
            let (first, second) = target.split_at_mut(1000);
            queue.take_bytes(first);
            queue.take_bytes(second);
            assert_eq!(target, bytes);
        }
        assert_eq!(queue.peek(), None);
    }

    /// Goal: requests wait for the output before them, and stopping goes first. Method: queue
    /// output and a request, and watch what the storage thread is told.
    #[test]
    fn requests_come_after_output_and_stopping_comes_first() {
        let (queue, _alarm) = queue();
        let pause = Duration::from_millis(1);
        assert_eq!(queue.wait_for_work(pause), Work::Idle);
        assert!(queue.push(piece(0, 1, 0), &[1]));
        queue.push_request(Request::Flush);
        assert_eq!(queue.wait_for_work(pause), Work::Save);
        assert_eq!(queue.take_request(), None);
        queue.take_bytes(&mut [0]);
        assert_eq!(queue.take_request(), Some(Request::Flush));
        assert!(!queue.is_stop_requested());
        queue.request_stop();
        assert_eq!(queue.wait_for_work(pause), Work::Stop);
    }

    /// Goal: small output waits for company, but never longer than 250 ms. Method: measure how
    /// long the storage thread waits after one byte.
    #[test]
    fn output_is_saved_after_250_ms() {
        let (queue, _alarm) = queue();
        let started = Instant::now();
        assert!(queue.push(piece(0, 1, 0), &[1]));
        assert_eq!(queue.wait_for_work(Duration::from_millis(1)), Work::Save);
        assert!(started.elapsed() >= Duration::from_millis(limits::COMMIT_INTERVAL_MS_MAX));
        let segment = vec![1; limits::index(SEGMENT)];
        for index in 0..limits::COMMIT_SIZE_BYTES_MAX / SEGMENT {
            assert!(queue.push(piece(1 + index * SEGMENT, SEGMENT, 20_000), &segment));
        }
        let started = Instant::now();
        assert_eq!(queue.wait_for_work(Duration::from_millis(1)), Work::Save);
        assert!(started.elapsed() < Duration::from_millis(limits::COMMIT_INTERVAL_MS_MAX / 2));
    }

    /// Goal: output is saved at 1 MiB or 2,048 entries, and not before. Method: queue one byte or
    /// entry less than that, and then the missing one.
    #[test]
    fn output_is_saved_after_1_mib_or_2048_entries() {
        let (queue, _alarm) = queue();
        let segment = vec![1; limits::index(SEGMENT)];
        let last = limits::COMMIT_SIZE_BYTES_MAX / SEGMENT - 1;
        for index in 0..last {
            assert!(queue.push(piece(index * SEGMENT, SEGMENT, 0), &segment));
        }
        assert!(queue.push(piece(last * SEGMENT, SEGMENT - 1, 0), &segment[1..]));
        assert!(!queue.lock().is_urgent());
        assert!(queue.push(piece((last + 1) * SEGMENT - 1, 1, 0), &[1]));
        assert!(queue.lock().is_urgent());

        let (queue, _alarm) = self::queue();
        let apart = limits::SEGMENT_GROUPING_US_MAX + 1;
        for index in 1..limits::COMMIT_ENTRIES_MAX {
            assert!(queue.push(piece(index, 1, index * apart), &[7]));
        }
        assert!(!queue.lock().is_urgent());
        let next = limits::COMMIT_ENTRIES_MAX;
        assert!(queue.push(piece(next, 1, next * apart), &[7]));
        assert!(queue.lock().is_urgent());
    }

    /// Goal: answers arrive in order. Method: send and read several.
    #[test]
    fn notices_arrive_in_order() {
        let (queue, _alarm) = queue();
        queue.send(Notice::Recorded(7));
        queue.send(Notice::Finished);
        assert_eq!(queue.next_notice(), Some(Notice::Recorded(7)));
        assert_eq!(queue.next_notice(), Some(Notice::Finished));
        assert_eq!(queue.next_notice(), None);
    }
}
