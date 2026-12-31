//! The storage thread: turns queued output into segments, commits them, and gives up when storage
//! fails or takes too long (R7, R9, R12).

use crate::limits;
use crate::platform::SystemError;
use crate::platform::database::{ErrorGroup, Monitor, Supervisor};
use crate::platform::fault::{self, Call};
use crate::platform::signals::{block_all, with_all_blocked};
use crate::queue::{Entry, Finish, LastPart, Notice, Part, Piece, Queue, Request, Work};
use crate::report::Problem;
use crate::store::{Recording, Row, RunStart, Store, StoreFiles};
use std::time::{Duration, Instant};

/// Everything the storage thread needs, prepared during startup.
pub struct Setup {
    pub queue: &'static Queue,
    pub monitor: &'static Monitor,
    /// `None` if there is no place for a store.
    pub files: Option<StoreFiles>,
    pub start: RunStart,
    pub head_size_bytes_max: u64,
    pub tail_size_bytes_max: u64,
    pub store_size_bytes_max: Option<u64>,
    pub buffers: Buffers,
}

/// Memory for one unfinished segment per stream.
pub struct Buffers([Segment; limits::STREAMS]);

impl Buffers {
    #[must_use]
    pub fn allocate() -> Self {
        Self([Segment::allocate(), Segment::allocate()])
    }
}

/// The newest output of one stream, which is still growing.
struct Segment {
    /// Describes the bytes gathered so far. `None` if there are none.
    piece: Option<Piece>,
    /// How many of the bytes the store has already.
    saved: u64,
    /// Since when there are bytes that the store does not have.
    unsaved_since: Instant,
    bytes: Box<[u8]>,
}

impl Segment {
    fn allocate() -> Self {
        let bytes = vec![0; limits::index(limits::SEGMENT_SIZE_BYTES_MAX)].into_boxed_slice();
        assert_eq!(limits::size(bytes.len()), limits::SEGMENT_SIZE_BYTES_MAX);
        Self { piece: None, saved: 0, unsaved_since: Instant::now(), bytes }
    }

    fn has_unsaved_bytes(&self) -> bool {
        let length = self.piece.map_or(0, |piece| piece.length);
        assert!(length <= limits::SEGMENT_SIZE_BYTES_MAX);
        assert!(self.saved <= length);
        self.saved < length
    }

    /// How many bytes of a piece fit in here. With `is_timed`, output that arrives later than
    /// 10 ms after the first byte belongs in another segment.
    fn room_for(&self, piece: &Piece, is_timed: bool) -> u64 {
        assert!(piece.length > 0);
        let Some(own) = self.piece else { return 0 };
        let next = match is_timed {
            true => *piece,
            false => Piece { arrived_us: own.arrived_us, ..*piece },
        };
        if !own.is_joined_by(&next) {
            return 0;
        }
        assert!(own.length <= limits::SEGMENT_SIZE_BYTES_MAX);
        piece.length.min(limits::SEGMENT_SIZE_BYTES_MAX - own.length)
    }
}

/// What the store has of one stream.
#[derive(Clone, Copy, Default)]
struct Progress {
    /// End of the first part so far.
    first_end: u64,
    last_part: Option<LastPart>,
}

impl Progress {
    fn size(&self) -> u64 {
        let size = self.last_part.map_or(self.first_end, |last| last.end);
        assert!(size >= self.first_end);
        assert!(size <= i64::MAX as u64);
        size
    }

    fn gap(&self) -> u64 {
        if let Some(last_part) = &self.last_part {
            assert!(last_part.start >= self.first_end, "the parts do not overlap");
        }
        let gap = self.last_part.map_or(0, |last| last.start - self.first_end);
        assert!(gap <= self.size());
        gap
    }
}

/// Starts the storage thread. It answers through the queue.
///
/// # Errors
///
/// Fails if the system cannot start another thread.
pub fn start(setup: Setup) -> Result<(), SystemError> {
    fault::check(Call::Thread).map_err(SystemError::new)?;
    let queue = setup.queue;
    let builder = std::thread::Builder::new()
        .name("storage".to_owned())
        .stack_size(limits::index(limits::STORAGE_STACK_BYTES));
    let work = move || {
        block_all();
        record(setup);
    };
    let result = with_all_blocked(|| builder.spawn(work));
    match result {
        Ok(_) => {
            queue.wait_for_thread();
            Ok(())
        }
        Err(error) => {
            let code = error.raw_os_error();
            assert!(code.is_some(), "the error comes from the system");
            assert!(code != Some(libc::EINVAL), "the size of the stack is valid");
            Err(SystemError::new(code.unwrap_or(libc::EAGAIN)))
        }
    }
}

struct Recorder {
    queue: &'static Queue,
    monitor: &'static Monitor,
    store: Option<Store>,
    run_id: Option<u64>,
    finish: Option<Finish>,
    segments: [Segment; limits::STREAMS],
    progress: [Progress; limits::STREAMS],
    segments_timed: u32,
    head_size_bytes_max: u64,
    tail_size_bytes_max: u64,
    started: Instant,
    /// Merging the log is not worth another try until more output has been saved.
    is_merged: bool,
}

/// Body of the storage thread. It must not allocate memory, because startup may be over.
fn record(setup: Setup) {
    let queue = setup.queue;
    queue.announce_thread();
    queue.wait_for_command();
    let store_size_bytes_max = setup.store_size_bytes_max;
    let mut recorder = Recorder {
        queue,
        monitor: setup.monitor,
        store: None,
        run_id: None,
        finish: None,
        segments: setup.buffers.0,
        progress: [Progress::default(); limits::STREAMS],
        segments_timed: 0,
        head_size_bytes_max: setup.head_size_bytes_max,
        tail_size_bytes_max: setup.tail_size_bytes_max,
        started: Instant::now(),
        is_merged: false,
    };
    let result = recorder.begin(setup.files, setup.start).and_then(|()| recorder.work());
    if let Err(problem) = result {
        return recorder.give_up(problem);
    }
    queue.send(Notice::Finished);
    if let Err(problem) = recorder.tidy(store_size_bytes_max) {
        return recorder.give_up(problem);
    }
    recorder.check();
    assert!(recorder.finish.is_some());
    queue.send(Notice::Maintained);
}

impl Recorder {
    /// What is always true between two passes.
    fn check(&self) {
        if self.run_id.is_some() {
            assert!(self.store.is_some(), "the record is in the store");
        }
        if self.finish.is_some() {
            assert!(self.run_id.is_some(), "only a record can be completed");
        }
        for (stream, segment) in self.segments.iter().enumerate() {
            if let Some(piece) = &segment.piece {
                assert_eq!(piece.stream, stream);
                assert!(piece.length >= segment.saved);
            }
        }
        for progress in &self.progress {
            assert!(progress.first_end <= self.head_size_bytes_max);
            if progress.last_part.is_some() {
                assert_eq!(progress.first_end, self.head_size_bytes_max);
                assert!(self.tail_size_bytes_max > 0);
            }
        }
    }

    /// Opens the store and creates the record. Then nobody needs the facts about the start any
    /// more, of which the environment can be large. Their memory is given back.
    fn begin(&mut self, files: Option<StoreFiles>, start: RunStart) -> Result<(), Problem> {
        assert!(self.run_id.is_none());
        let Some(files) = files else {
            return Err(Problem::NoLocation);
        };
        let store = self.store.insert(Store::open(files, self.monitor)?);
        let run_id = store.create_run(&start)?;
        drop(start);
        assert!(run_id > 0);
        self.run_id = Some(run_id);
        self.check();
        self.queue.send(Notice::Recorded(run_id));
        Ok(())
    }

    /// Saves output until the record is complete. The number of passes has no bound, because the
    /// command has no time limit, but the work and the wait in each pass do.
    fn work(&mut self) -> Result<(), Problem> {
        assert!(self.run_id.is_some());
        assert!(self.finish.is_none());
        loop {
            self.check();
            let pause = self.merge_log_if_worthwhile()?;
            match self.queue.wait_for_work(pause) {
                Work::Stop => return Err(Problem::TooSlow(0)),
                Work::Save => {
                    self.save()?;
                    if self.finish.is_some() {
                        return Ok(());
                    }
                }
                Work::Idle => {}
            }
        }
    }

    /// Merges a large log while no output is waiting. The end of the command would have to wait for
    /// that, so a run only does it once it has lasted long enough to make another pause likely.
    /// Returns when to look again.
    fn merge_log_if_worthwhile(&mut self) -> Result<Duration, Problem> {
        let longest = Duration::from_millis(limits::STORAGE_PAUSE_MS_MAX);
        let size = self.store().log_size_bytes();
        let is_needed = !self.is_merged && size > limits::LOG_SIZE_BYTES_IDLE_MAX;
        if !is_needed {
            return Ok(longest);
        }
        let rest = time_until_merging(size, self.started.elapsed());
        if !rest.is_zero() {
            return Ok(rest.min(longest));
        }
        if self.queue.peek().is_none() {
            self.store().merge_log()?;
            self.is_merged = true;
        }
        Ok(longest)
    }

    fn store(&mut self) -> &mut Store {
        assert!(self.run_id.is_some());
        assert!(self.store.is_some(), "the store is open while there is a record");
        match &mut self.store {
            Some(store) => store,
            None => crate::report::stop(format_args!("the store is not open")),
        }
    }

    fn run_id(&self) -> u64 {
        assert!(self.run_id.is_some(), "the record exists");
        assert_ne!(self.run_id, Some(0), "run IDs start at 1");
        self.run_id.unwrap_or(0)
    }

    /// Saves queued output, and answers a request, in one transaction of limited size.
    fn save(&mut self) -> Result<(), Problem> {
        self.store().begin()?;
        self.is_merged = false;
        assert!(self.finish.is_none(), "a final record does not change");
        let mut taken = 0;
        for _ in 0..2 * limits::QUEUE_ENTRIES_MAX {
            if taken >= limits::COMMIT_SIZE_BYTES_MAX {
                break;
            }
            match self.queue.peek() {
                None => break,
                Some(Entry::Output(piece)) => taken += self.add(&piece)?,
                Some(Entry::LastPart(last_part)) => {
                    self.queue.take_mark();
                    self.complete_last_part(last_part)?;
                }
            }
        }
        assert!(taken < limits::COMMIT_SIZE_BYTES_MAX + limits::SEGMENT_SIZE_BYTES_MAX);
        let is_drained = self.queue.peek().is_none();
        self.save_growing_segments(is_drained)?;
        let request = if is_drained { self.queue.take_request() } else { None };
        match request {
            Some(Request::Finish(finish)) => self.complete(&finish)?,
            _ => self.save_sizes()?,
        }
        self.store().commit()?;
        if request == Some(Request::Flush) {
            // The tool is about to be suspended and must not hold any lock then.
            self.is_merged = true;
            self.queue.send(Notice::Flushed);
        }
        Ok(())
    }

    /// Moves queued output into the segment of its stream. Returns how much was taken.
    fn add(&mut self, piece: &Piece) -> Result<u64, Problem> {
        assert!(piece.stream < limits::STREAMS);
        let is_timed = self.segments_timed < limits::SEGMENTS_TIMED_MAX;
        if self.segments[piece.stream].room_for(piece, is_timed) == 0 {
            self.save_segment(piece.stream)?;
            self.start_segment(piece);
            return Ok(piece.length);
        }
        let segment = &mut self.segments[piece.stream];
        let taken = segment.room_for(piece, is_timed);
        assert!(taken > 0);
        assert!(segment.piece.is_some());
        let mut own = segment.piece.unwrap_or(*piece);
        let start = limits::index(own.length);
        let end = limits::index(own.length + taken);
        self.queue.take_bytes(&mut segment.bytes[start..end]);
        if !segment.has_unsaved_bytes() {
            segment.unsaved_since = Instant::now();
        }
        own.length += taken;
        segment.piece = Some(own);
        self.advance(&own);
        Ok(taken)
    }

    fn start_segment(&mut self, piece: &Piece) {
        assert!(piece.length <= limits::SEGMENT_SIZE_BYTES_MAX);
        let segment = &mut self.segments[piece.stream];
        assert!(!segment.has_unsaved_bytes());
        if piece.part == Part::First {
            self.segments_timed = self.segments_timed.saturating_add(1);
        } else {
            let position = piece.offset % limits::SEGMENT_SIZE_BYTES_MAX;
            assert_eq!(position, 0, "segments of the last part start at fixed positions");
        }
        self.queue.take_bytes(&mut segment.bytes[..limits::index(piece.length)]);
        segment.piece = Some(*piece);
        segment.saved = 0;
        segment.unsaved_since = Instant::now();
        self.advance(piece);
    }

    /// Notes how far the first part reaches.
    fn advance(&mut self, piece: &Piece) {
        let progress = &mut self.progress[piece.stream];
        if piece.part == Part::First {
            assert!(progress.last_part.is_none(), "the first part comes first");
            assert!(piece.end() > progress.first_end, "output arrives in order");
            assert!(piece.end() <= self.head_size_bytes_max);
            progress.first_end = piece.end();
        }
    }

    /// Writes the segment of a stream to the store, unless the store has all of it.
    fn save_segment(&mut self, stream: usize) -> Result<(), Problem> {
        assert!(stream < limits::STREAMS);
        let run_id = self.run_id();
        let segment = &mut self.segments[stream];
        let Some(piece) = segment.piece.filter(|_| segment.has_unsaved_bytes()) else {
            return Ok(());
        };
        assert_eq!(piece.stream, stream);
        let Some(store) = &mut self.store else {
            return Err(Problem::Altered);
        };
        store.save_row(
            run_id,
            &Row {
                stream,
                offset: piece.offset,
                order: piece.order,
                arrived_us: piece.arrived_us,
                bytes: &segment.bytes[..limits::index(piece.length)],
            },
        )?;
        segment.saved = piece.length;
        assert!(!segment.has_unsaved_bytes());
        Ok(())
    }

    /// Saves segments that may still grow: all of them if the queue is empty, and otherwise those
    /// that have waited long enough. They are replaced when they have grown.
    fn save_growing_segments(&mut self, is_drained: bool) -> Result<(), Problem> {
        let limit = Duration::from_millis(limits::COMMIT_INTERVAL_MS_MAX);
        for stream in 0..limits::STREAMS {
            let is_old = self.segments[stream].unsaved_since.elapsed() >= limit;
            let is_due = is_drained || is_old;
            if is_due {
                self.save_segment(stream)?;
                assert!(!self.segments[stream].has_unsaved_bytes());
            }
        }
        Ok(())
    }

    /// Deletes what the last part has left behind.
    fn complete_last_part(&mut self, last_part: LastPart) -> Result<(), Problem> {
        let head = self.head_size_bytes_max;
        assert!(last_part.start >= head);
        assert_eq!(self.progress[last_part.stream].first_end, head);
        self.save_segment(last_part.stream)?;
        let run_id = self.run_id();
        self.store().delete_rows(run_id, last_part.stream, head..last_part.start)?;
        self.progress[last_part.stream].last_part = Some(last_part);
        assert_eq!(self.progress[last_part.stream].size(), last_part.end);
        Ok(())
    }

    fn save_sizes(&mut self) -> Result<(), Problem> {
        let run_id = self.run_id();
        let sizes = self.progress.map(|progress| progress.size());
        let gaps = self.progress.map(|progress| progress.gap());
        assert!(gaps[0] <= sizes[0]);
        assert!(gaps[1] <= sizes[1]);
        self.store().save_sizes(run_id, sizes, gaps)
    }

    /// Makes the record final, within the open transaction.
    fn complete(&mut self, finish: &Finish) -> Result<(), Problem> {
        assert!(self.finish.is_none());
        self.finish = Some(*finish);
        let run_id = self.run_id();
        for stream in 0..limits::STREAMS {
            let gap = self.trim_last_part(stream, finish.sizes[stream])?;
            assert_eq!(gap, finish.gaps[stream], "both threads count the same gap");
            let stored = self.store().stored_size(run_id, stream)?;
            if stored + gap != finish.sizes[stream] {
                return Err(Problem::Altered);
            }
        }
        let has_gap = finish.gaps.iter().any(|gap| *gap > 0);
        let recording = if has_gap { Recording::Cut } else { Recording::Complete };
        self.store().finish_run(run_id, finish, recording)
    }

    /// Cuts the last part to its exact size. Returns the size of the gap before it.
    fn trim_last_part(&mut self, stream: usize, size: u64) -> Result<u64, Problem> {
        let progress = self.progress[stream];
        let Some(last_part) = progress.last_part else {
            assert!(size >= progress.first_end);
            return Ok(size - progress.first_end);
        };
        assert_eq!(last_part.end, size, "the last part has been saved completely");
        let start = self.head_size_bytes_max.max(size.saturating_sub(self.tail_size_bytes_max));
        assert!(start >= last_part.start);
        assert!(start - last_part.start < limits::SEGMENT_SIZE_BYTES_MAX);
        if start > last_part.start {
            let run_id = self.run_id();
            self.store().trim_row(run_id, stream, last_part.start, start)?;
        }
        Ok(start - progress.first_end)
    }

    /// Cleans up the store after the run. Only a failed sync matters to the record: the data may
    /// not have reached the disk. For everything else, the next run tries again.
    fn tidy(&mut self, store_size_bytes_max: Option<u64>) -> Result<(), Problem> {
        assert!(self.finish.is_some(), "the record comes first");
        let queue = self.queue;
        let result = self.store().tidy(store_size_bytes_max, &|| queue.is_stop_requested());
        match result {
            Err(Problem::Database(error)) if error.group() == ErrorGroup::Sync => {
                Err(Problem::Database(error))
            }
            _ => Ok(()),
        }
    }

    /// Stops recording, tells the main loop, and marks the record as incomplete as soon as the
    /// store allows it. Nobody waits for that.
    fn give_up(&mut self, problem: Problem) {
        self.check();
        self.monitor.set_single_try(true);
        self.queue.discard_output();
        let mut is_marked = self.mark_incomplete();
        if !self.queue.is_stop_requested() {
            self.queue.send(Notice::Failed(problem));
        }
        for attempt in 1..limits::MARK_ATTEMPTS_MAX {
            if is_marked {
                break;
            }
            std::thread::sleep(pause_before_attempt(attempt));
            is_marked = self.mark_incomplete();
        }
    }

    /// Returns whether nothing is left to do.
    fn mark_incomplete(&mut self) -> bool {
        let (Some(store), Some(run_id)) = (&mut self.store, self.run_id) else {
            // There is no record to mark.
            return true;
        };
        assert!(run_id > 0);
        let result =
            store.roll_back().and_then(|()| store.mark_incomplete(run_id, self.finish.as_ref()));
        // The main loop reports the original problem. This one only decides about another try.
        result.is_ok() || result == Err(Problem::Altered)
    }
}

/// How much longer a run has to last before merging a log of this size is worthwhile.
fn time_until_merging(log_size: u64, elapsed: Duration) -> Duration {
    assert!(log_size > 0);
    let mebibytes = log_size.div_ceil(limits::MEBIBYTE);
    let worthwhile_after = Duration::from_millis(mebibytes * limits::LOG_MERGE_MS_PER_MIB);
    assert!(!worthwhile_after.is_zero());
    worthwhile_after.saturating_sub(elapsed)
}

/// Pauses double each time, starting with one second.
fn pause_before_attempt(attempt: u32) -> Duration {
    assert!(attempt >= 1);
    assert!(attempt < limits::MARK_ATTEMPTS_MAX);
    Duration::from_millis(limits::MARK_PAUSE_MS_FIRST << (attempt - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: attempts to mark a record end after about nine minutes. Method: add up all pauses.
    #[test]
    fn ten_attempts_take_about_nine_minutes() {
        let pauses = (1..limits::MARK_ATTEMPTS_MAX).map(pause_before_attempt);
        assert_eq!(pauses.clone().count(), 9);
        assert_eq!(pauses.clone().next(), Some(Duration::from_secs(1)));
        assert_eq!(pauses.sum::<Duration>(), Duration::from_secs(511));
        assert!(std::panic::catch_unwind(|| pause_before_attempt(10)).is_err());
    }

    /// Goal: a run merges the log after 10 ms for each MiB of it. Method: ask just before and at
    /// that time, for a log of exactly 5 MiB and one that is a byte larger.
    #[test]
    fn merging_waits_10_ms_for_each_mib() {
        let size = 5 * limits::MEBIBYTE;
        let millisecond = Duration::from_millis(1);
        assert_eq!(time_until_merging(size, 49 * millisecond), millisecond);
        assert_eq!(time_until_merging(size, 50 * millisecond), Duration::ZERO);
        assert_eq!(time_until_merging(size + 1, 50 * millisecond), 10 * millisecond);
    }
}
