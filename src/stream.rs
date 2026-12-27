//! One output stream of the command: reading, forwarding, and choosing what to store.
//!
//! A stream is read again only when its previous chunk has been forwarded and queued. The chunk is
//! read straight into a ring that always holds the last part of the stream, so nothing is copied
//! only to keep it.

use crate::limits;
use crate::platform::SystemError;
use crate::platform::descriptors::{Descriptor, ReadOutcome, Sink, WriteOutcome, read};
use crate::platform::terminal::TerminalLink;
use crate::queue::{LastPart, Part, Piece, Queue};
use std::os::fd::RawFd;

const BLOCK: u64 = limits::SEGMENT_SIZE_BYTES_MAX;
/// Enough to forward a whole chunk in blocks of 4 KiB, the smallest that a ready pipe accepts.
const WRITES_PER_PASS_MAX: u32 = 16;

/// When the first byte of a block arrived.
#[derive(Clone, Copy, Default)]
struct Mark {
    order: u64,
    arrived_us: u64,
}

/// The last part while it is being queued. Its bytes must not be overwritten until then.
#[derive(Clone, Copy)]
struct Saving {
    next: u64,
    last_part: LastPart,
}

/// What reading a stream has brought.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Arrival {
    Nothing,
    Output,
    /// Nobody holds the other end open any more.
    End,
}

pub struct Stream {
    index: usize,
    source: Option<Descriptor>,
    sink: Sink,
    /// Whether anybody still receives the output.
    is_sink_open: bool,
    /// Why the output could not be forwarded, if it was not just the reader going away.
    sink_error: Option<SystemError>,
    /// Links the terminals if the command sees one here.
    pub link: Option<TerminalLink>,
    ring: Box<[u8]>,
    marks: Box<[Mark]>,
    head_size_bytes_max: u64,
    tail_size_bytes_max: u64,
    /// Bytes read so far.
    size: u64,
    /// Bytes forwarded so far.
    forwarded: u64,
    /// End of the first part that has been queued so far.
    first_queued: u64,
    chunk_start: u64,
    chunk_mark: Mark,
    saving: Option<Saving>,
    /// Size of the stream when its last part was queued most recently, and when that was.
    last_part_end: u64,
    last_part_at_us: u64,
}

impl Stream {
    /// Creates a stream. `source` is `None` if the command's stream was closed from the start.
    #[must_use]
    pub fn new(
        index: usize,
        source: Option<Descriptor>,
        link: Option<TerminalLink>,
        head_size_bytes_max: u64,
        tail_size_bytes_max: u64,
    ) -> Self {
        assert!(index < limits::STREAMS);
        assert!(tail_size_bytes_max.is_multiple_of(BLOCK));
        assert!(head_size_bytes_max.is_multiple_of(BLOCK));
        let capacity = tail_size_bytes_max + BLOCK;
        let marks = capacity / BLOCK + 1;
        if link.is_some() {
            assert!(source.is_some(), "a link needs a terminal to read from");
        }
        let stream = Self {
            index,
            source,
            sink: Sink::new(if index == 0 { 1 } else { 2 }),
            is_sink_open: true,
            sink_error: None,
            link,
            ring: vec![0; limits::index(capacity)].into_boxed_slice(),
            marks: vec![Mark::default(); limits::index(marks)].into_boxed_slice(),
            head_size_bytes_max,
            tail_size_bytes_max,
            size: 0,
            forwarded: 0,
            first_queued: 0,
            chunk_start: 0,
            chunk_mark: Mark::default(),
            saving: None,
            last_part_end: head_size_bytes_max,
            last_part_at_us: 0,
        };
        stream.check();
        stream
    }

    /// What is always true between two calls.
    fn check(&self) {
        assert!(self.chunk_start <= self.forwarded, "older chunks have been forwarded");
        assert!(self.forwarded <= self.size);
        assert!(self.size - self.chunk_start <= BLOCK);
        assert!(self.first_queued <= self.size);
        assert!(self.first_queued <= self.head_size_bytes_max);
        assert!(self.last_part_end >= self.head_size_bytes_max);
        if self.link.is_some() {
            assert!(self.source.is_some(), "a link needs a terminal to read from");
        }
        if !self.is_sink_open {
            assert!(self.source.is_none(), "nothing is read that nobody receives");
            assert_eq!(self.forwarded, self.size);
        }
        if let Some(saving) = &self.saving {
            assert!(self.tail_size_bytes_max > 0);
            assert!(saving.next >= saving.last_part.start);
            assert!(saving.next <= saving.last_part.end);
            assert!(saving.last_part.end <= self.size);
        }
    }

    fn capacity(&self) -> u64 {
        let capacity = limits::size(self.ring.len());
        assert_eq!(capacity, self.tail_size_bytes_max + BLOCK);
        capacity
    }

    #[must_use]
    pub fn size(&self) -> u64 {
        assert!(self.forwarded <= self.size);
        self.size
    }

    /// Bytes that belong neither to the first nor to the last part.
    #[must_use]
    pub fn gap(&self) -> u64 {
        let kept = self.head_size_bytes_max + self.tail_size_bytes_max;
        let gap = self.size.saturating_sub(kept);
        assert!(gap <= self.size);
        gap
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.source.is_some()
    }

    /// Whether nothing is left to read or to forward.
    #[must_use]
    pub fn is_over(&self) -> bool {
        assert!(self.forwarded <= self.size);
        self.source.is_none() && self.forwarded == self.size
    }

    #[must_use]
    pub fn has_output_to_forward(&self) -> bool {
        assert!(self.forwarded <= self.size);
        self.forwarded < self.size
    }

    #[must_use]
    pub fn sink_error(&self) -> Option<SystemError> {
        if self.sink_error.is_some() {
            assert!(!self.is_sink_open);
        }
        self.sink_error
    }

    /// The descriptor to wait for, if the stream can take more output. While the stream is being
    /// recorded, that needs its previous output to be queued.
    #[must_use]
    pub fn source_to_read(&self, is_recorded: bool) -> Option<RawFd> {
        let is_held_up = self.has_output_to_forward() || (is_recorded && self.waits_for_queue());
        self.source.as_ref().filter(|_| !is_held_up).map(Descriptor::number)
    }

    /// The descriptor to watch for a reader that goes away.
    #[must_use]
    pub fn sink_to_watch(&self) -> Option<RawFd> {
        if !self.is_sink_open {
            assert_eq!(self.forwarded, self.size);
        }
        let is_needed = self.is_sink_open && (self.is_open() || self.has_output_to_forward());
        is_needed.then(|| self.sink.number())
    }

    /// Whether output cannot be read because older output still has to be queued.
    #[must_use]
    pub fn waits_for_queue(&self) -> bool {
        let first_waits = self.first_queued < self.first_end();
        let last_waits = self.saving.is_some_and(|saving| {
            assert!(saving.next <= saving.last_part.end);
            // The next chunk would overwrite bytes that are still needed.
            self.size + self.chunk_size_max() > saving.next + self.capacity()
        });
        first_waits || last_waits
    }

    /// End of the first part as far as it has been read.
    fn first_end(&self) -> u64 {
        assert!(self.first_queued <= self.head_size_bytes_max);
        self.size.min(self.head_size_bytes_max)
    }

    /// Room for the next chunk, which must not wrap around the end of the ring.
    fn chunk_size_max(&self) -> u64 {
        let until_end = self.capacity() - self.size % self.capacity();
        assert!(until_end > 0);
        until_end.min(BLOCK)
    }

    /// Reads one chunk. After `Arrival::End`, the caller closes the source.
    ///
    /// # Errors
    ///
    /// Fails if the system reports an unexpected error.
    pub fn read(&mut self, now_us: u64, order: &mut u64) -> Result<Arrival, SystemError> {
        self.check();
        assert!(!self.has_output_to_forward());
        let Some(source) = &self.source else {
            return Ok(Arrival::Nothing);
        };
        let start = limits::index(self.size % self.capacity());
        let end = start + limits::index(self.chunk_size_max());
        assert!(end <= self.ring.len());
        match read(source.number(), &mut self.ring[start..end])? {
            ReadOutcome::Data(length) => {
                let arrived_us = now_us;
                self.accept_chunk(length, Mark { order: *order, arrived_us });
                *order += length;
                Ok(Arrival::Output)
            }
            ReadOutcome::WouldBlock => Ok(Arrival::Nothing),
            ReadOutcome::End => Ok(Arrival::End),
        }
    }

    fn accept_chunk(&mut self, length: u64, mark: Mark) {
        assert!(length > 0);
        assert!(length <= BLOCK);
        self.chunk_start = self.size;
        self.chunk_mark = mark;
        self.size += length;
        // A chunk contains the first byte of at most one block.
        let block = self.chunk_start.div_ceil(BLOCK);
        if block * BLOCK < self.size {
            let index = limits::index(block % limits::size(self.marks.len()));
            let order = mark.order + (block * BLOCK - self.chunk_start);
            self.marks[index] = Mark { order, arrived_us: mark.arrived_us };
        }
        assert!((block + 1) * BLOCK >= self.size);
        self.check();
    }

    /// Bytes of the ring. The range must be recent enough and must not wrap around.
    fn bytes(&self, start: u64, end: u64) -> &[u8] {
        assert!(start < end);
        assert!(end <= self.size);
        assert!(start + self.capacity() >= self.size, "the bytes have not been overwritten");
        let position = limits::index(start % self.capacity());
        assert!(position + limits::index(end - start) <= self.ring.len());
        &self.ring[position..position + limits::index(end - start)]
    }

    /// Forwards as much of the chunk as is possible without blocking. Returns whether there was
    /// any progress.
    pub fn forward(&mut self) -> bool {
        let before = self.forwarded;
        for _ in 0..WRITES_PER_PASS_MAX {
            if !self.has_output_to_forward() {
                break;
            }
            match self.sink.write(self.bytes(self.forwarded, self.size)) {
                Ok(WriteOutcome::Written(length)) => {
                    assert!(length <= self.size - self.forwarded);
                    self.forwarded += length;
                }
                Ok(WriteOutcome::WouldBlock) => break,
                Ok(WriteOutcome::ReaderGone) => self.close_sink(),
                Err(error) => {
                    self.close_sink();
                    self.sink_error = Some(error);
                }
            }
        }
        self.check();
        assert!(self.forwarded >= before);
        self.forwarded > before
    }

    /// Nobody receives the output any more. The command's next write fails, as it would without
    /// the tool (FR-007).
    pub fn close_sink(&mut self) {
        self.is_sink_open = false;
        self.forwarded = self.size;
        self.close_source();
        self.check();
        assert!(self.is_over());
    }

    /// Reacts to a reader that has gone away. If output is waiting, writing it shows that too.
    pub fn lose_reader(&mut self) {
        if !self.has_output_to_forward() {
            self.close_sink();
            assert!(!self.is_sink_open);
        }
    }

    pub fn close_source(&mut self) {
        self.source = None;
        self.link = None;
        assert!(!self.is_open());
        self.check();
    }

    /// Queues new output of the first part. Returns false if there is no room for it.
    pub fn queue_first_part(&mut self, queue: &Queue) -> bool {
        let end = self.first_end();
        if self.first_queued == end {
            return true;
        }
        // Everything before this chunk was queued before the chunk was read.
        assert_eq!(self.first_queued, self.chunk_start);
        let piece = Piece {
            stream: self.index,
            part: Part::First,
            offset: self.chunk_start,
            order: self.chunk_mark.order,
            arrived_us: self.chunk_mark.arrived_us,
            length: end - self.chunk_start,
        };
        assert_eq!(piece.end(), end);
        let is_queued = queue.push(piece, self.bytes(self.chunk_start, end));
        if is_queued {
            self.first_queued = end;
        }
        assert!(self.first_queued <= end);
        is_queued
    }

    /// When the last part has to be queued next, in microseconds since the start of the run.
    #[must_use]
    pub fn last_part_due_us(&self) -> Option<u64> {
        let is_kept = self.tail_size_bytes_max > 0;
        let is_changed = self.size > self.last_part_end;
        assert!(self.last_part_end >= self.head_size_bytes_max);
        let is_due = is_kept && is_changed && self.saving.is_none();
        is_due.then(|| self.last_part_at_us + limits::LAST_PART_INTERVAL_MS_MAX * 1000)
    }

    /// Queues the last part if its time has come, or if it is `final`. Returns false if there is
    /// no room for all of it.
    pub fn queue_last_part(&mut self, queue: &Queue, now_us: u64, is_final: bool) -> bool {
        let is_due = self.last_part_due_us().is_some_and(|due| is_final || now_us >= due);
        if is_due {
            // Starting at a full block keeps the rows of the last part at fixed positions.
            let start = self.size.saturating_sub(self.tail_size_bytes_max) / BLOCK * BLOCK;
            let start = start.max(self.head_size_bytes_max);
            let last_part = LastPart { stream: self.index, start, end: self.size };
            self.saving = Some(Saving { next: self.last_part_end.max(start), last_part });
            self.last_part_at_us = now_us;
        }
        let Some(mut saving) = self.saving else {
            return true;
        };
        self.check();
        for _ in 0..=self.marks.len() {
            if saving.next == saving.last_part.end {
                break;
            }
            let end = ((saving.next / BLOCK + 1) * BLOCK).min(saving.last_part.end);
            if !self.queue_block(queue, saving.next, end) {
                self.saving = Some(saving);
                return false;
            }
            saving.next = end;
        }
        assert_eq!(saving.next, saving.last_part.end);
        if !queue.push_last_part(saving.last_part) {
            self.saving = Some(saving);
            return false;
        }
        assert!(saving.last_part.end > self.last_part_end);
        self.last_part_end = saving.last_part.end;
        self.saving = None;
        true
    }

    /// Queues output of the last part that lies within one block.
    fn queue_block(&self, queue: &Queue, start: u64, end: u64) -> bool {
        assert!(start < end);
        assert_eq!(start / BLOCK, (end - 1) / BLOCK);
        let mark = self.marks[limits::index(start / BLOCK % limits::size(self.marks.len()))];
        let piece = Piece {
            stream: self.index,
            part: Part::Last,
            offset: start,
            order: mark.order + start % BLOCK,
            arrived_us: mark.arrived_us,
            length: end - start,
        };
        queue.push(piece, self.bytes(start, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::descriptors::{pipe, write};
    use crate::queue::Entry;

    /// Fits into every pipe. The system makes new pipes smaller once a user has very many.
    const CHUNK: u64 = 4096;

    /// A stream that reads from a pipe, and what a storage thread would have received from it.
    struct Fixture {
        stream: Stream,
        writer: Descriptor,
        queue: Queue,
        _alarm: Descriptor,
        order: u64,
    }

    impl Fixture {
        fn new(head_size: u64, tail_size: u64) -> Self {
            let (reader, writer) = pipe().unwrap();
            reader.set_nonblocking().unwrap();
            let (alarm, ring) = pipe().unwrap();
            let stream = Stream::new(0, Some(reader), None, head_size, tail_size);
            Self { stream, writer, queue: Queue::new(ring).unwrap(), _alarm: alarm, order: 0 }
        }

        /// Sends bytes through the stream without writing them to the output of the test.
        fn pass(&mut self, bytes: &[u8], now_us: u64) {
            for chunk in bytes.chunks(limits::index(CHUNK)) {
                write(self.writer.number(), chunk).unwrap();
                let mut left = limits::size(chunk.len());
                while left > 0 {
                    let before = self.stream.size();
                    assert_eq!(self.stream.read(now_us, &mut self.order), Ok(Arrival::Output));
                    left -= self.stream.size() - before;
                    self.stream.forwarded = self.stream.size;
                    assert!(self.stream.queue_first_part(&self.queue));
                    self.drain();
                }
            }
        }

        /// Takes everything from the queue and returns the output with its positions.
        fn drain(&self) -> Vec<(u64, Vec<u8>)> {
            let mut output = Vec::new();
            while let Some(entry) = self.queue.peek() {
                match entry {
                    Entry::Output(piece) => {
                        let mut bytes = vec![0; limits::index(piece.length)];
                        self.queue.take_bytes(&mut bytes);
                        output.push((piece.offset, bytes));
                    }
                    Entry::LastPart(_) => self.queue.take_mark(),
                }
            }
            output
        }
    }

    /// Goal: the last part is complete and correct at any size. Method: send streams of different
    /// lengths with a recognizable content, queue the last part and compare it.
    #[test]
    fn the_last_part_survives_in_the_ring() {
        let (head, tail) = (BLOCK, 2 * BLOCK);
        for size in [head + 1, head + tail, head + tail + 1, 5 * head + 77, 9 * head] {
            let bytes: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
            let mut fixture = Fixture::new(head, tail);
            fixture.pass(&bytes, 0);
            assert!(fixture.stream.queue_last_part(&fixture.queue, 0, true));
            let pieces = fixture.drain();
            let start = pieces[0].0;
            let output: Vec<u8> = pieces.into_iter().flat_map(|(_, bytes)| bytes).collect();
            assert!(start <= head.max(size - tail.min(size)));
            assert_eq!(output, bytes[limits::index(start)..], "size {size}");
            assert_eq!(fixture.stream.gap(), size.saturating_sub(head + tail));
            assert_eq!(fixture.stream.last_part_due_us(), None);
        }
    }

    /// Goal: output between two savings of the last part is queued once, and only when it is time.
    /// Method: send a little output before and after a saving.
    #[test]
    fn the_last_part_is_queued_in_steps() {
        let mut fixture = Fixture::new(0, BLOCK);
        fixture.pass(b"abc", 10);
        let interval_us = limits::LAST_PART_INTERVAL_MS_MAX * 1000;
        assert_eq!(fixture.stream.last_part_due_us(), Some(interval_us));
        assert!(fixture.stream.queue_last_part(&fixture.queue, interval_us - 1, false));
        assert_eq!(fixture.drain(), []);
        assert!(fixture.stream.queue_last_part(&fixture.queue, interval_us, false));
        assert_eq!(fixture.drain(), [(0, b"abc".to_vec())]);
        fixture.pass(b"de", interval_us + 5);
        assert_eq!(fixture.stream.last_part_due_us(), Some(2 * interval_us));
        assert!(fixture.stream.queue_last_part(&fixture.queue, 2 * interval_us, false));
        assert_eq!(fixture.drain(), [(3, b"de".to_vec())]);
    }

    /// Goal: a stream is not read while its last chunk waits for the queue. Method: fill the queue
    /// completely and read one more chunk.
    #[test]
    fn a_full_queue_holds_the_stream_up() {
        let mut fixture = Fixture::new(limits::QUEUE_SIZE_BYTES * 2, 0);
        let chunk = vec![1; limits::index(CHUNK)];
        for _ in 0..limits::QUEUE_SIZE_BYTES / CHUNK {
            write(fixture.writer.number(), &chunk).unwrap();
            assert_eq!(fixture.stream.read(0, &mut fixture.order), Ok(Arrival::Output));
            fixture.stream.forwarded = fixture.stream.size;
            assert!(fixture.stream.queue_first_part(&fixture.queue));
        }
        write(fixture.writer.number(), b"x").unwrap();
        assert_eq!(fixture.stream.read(0, &mut fixture.order), Ok(Arrival::Output));
        fixture.stream.forwarded = fixture.stream.size;
        assert!(!fixture.stream.queue_first_part(&fixture.queue));
        assert!(fixture.stream.waits_for_queue());
        assert_eq!(fixture.stream.source_to_read(true), None);
        assert!(fixture.stream.source_to_read(false).is_some());
        fixture.drain();
        assert!(fixture.stream.queue_first_part(&fixture.queue));
        assert!(fixture.stream.source_to_read(true).is_some());
    }
}
