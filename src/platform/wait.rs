//! Waiting for events on a fixed number of descriptors.

use super::fault::Call;
use super::{SystemError, fault};
use crate::limits;
use std::os::fd::RawFd;
use std::time::{Duration, Instant};

/// Two for signals, storage, two sources, two sinks, and the keyboard with its destination.
const DESCRIPTORS_MAX: usize = 9;

const EMPTY: libc::pollfd = libc::pollfd { fd: -1, events: 0, revents: 0 };

/// What to wait for. A closed other side is always reported.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interest {
    Read,
    Write,
    Closing,
}

/// Position of a descriptor in the set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Slot(usize);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Readiness {
    /// Reading will not block. It may report the end or an error.
    pub readable: bool,
    /// Writing a small amount will not block.
    pub writable: bool,
    /// The other side is gone.
    pub closed: bool,
}

pub struct WaitSet {
    entries: [libc::pollfd; DESCRIPTORS_MAX],
    count: usize,
}

impl WaitSet {
    #[must_use]
    pub const fn empty() -> Self {
        Self { entries: [EMPTY; DESCRIPTORS_MAX], count: 0 }
    }

    pub fn clear(&mut self) {
        assert!(self.count <= DESCRIPTORS_MAX);
        self.count = 0;
    }

    pub fn add(&mut self, descriptor: RawFd, interest: Interest) -> Slot {
        assert!(descriptor >= 0);
        assert!(self.count < DESCRIPTORS_MAX, "the set has a place for every descriptor");
        let events = match interest {
            Interest::Read => libc::POLLIN,
            Interest::Write => libc::POLLOUT,
            Interest::Closing => 0,
        };
        assert!(self.entries[..self.count].iter().all(|entry| entry.fd >= 0));
        self.entries[self.count] = libc::pollfd { fd: descriptor, events, revents: 0 };
        self.count += 1;
        Slot(self.count - 1)
    }

    /// Waits until a descriptor is ready, a signal arrives or the time is up.
    ///
    /// # Errors
    ///
    /// Fails if the system cannot wait at all. An interruption counts as "nothing is ready".
    pub fn wait(&mut self, timeout: Option<Duration>) -> Result<(), SystemError> {
        assert!(self.count > 0, "there is always something to wait for");
        assert!(self.count <= DESCRIPTORS_MAX);
        let entries = &mut self.entries[..self.count];
        for entry in entries.iter_mut() {
            entry.revents = 0;
        }
        if let Err(code) = fault::check(Call::Poll) {
            let error = SystemError::new(code);
            return if code == libc::EINTR { Ok(()) } else { Err(error) };
        }
        let count = limits::size(entries.len()) as libc::nfds_t;
        // SAFETY: the pointer and count describe the entries of this set.
        let result = unsafe { libc::poll(entries.as_mut_ptr(), count, milliseconds(timeout)) };
        if result >= 0 {
            assert!(u64::from(result.unsigned_abs()) <= count, "only these can be ready");
            return Ok(());
        }
        assert_eq!(result, -1);
        let error = SystemError::last();
        for entry in entries.iter_mut() {
            entry.revents = 0;
        }
        if error.code() == libc::EINTR { Ok(()) } else { Err(error) }
    }

    #[must_use]
    pub fn readiness(&self, slot: Slot) -> Readiness {
        assert!(slot.0 < self.count, "the slot belongs to this pass");
        let events = self.entries[slot.0].revents;
        assert!(self.entries[slot.0].fd >= 0);
        assert_eq!(events & libc::POLLNVAL, 0, "all descriptors are open");
        let closed = events & (libc::POLLERR | libc::POLLHUP) != 0;
        Readiness {
            readable: closed || events & libc::POLLIN != 0,
            writable: events & libc::POLLOUT != 0,
            closed,
        }
    }
}

/// Rounds up, so that a wait never ends just before its time and then has to be repeated.
fn milliseconds(timeout: Option<Duration>) -> i32 {
    let Some(timeout) = timeout else { return -1 };
    let milliseconds = timeout.as_nanos().div_ceil(1_000_000);
    let milliseconds = i32::try_from(milliseconds).unwrap_or(i32::MAX);
    assert!(milliseconds >= 0);
    assert_eq!(timeout.is_zero(), milliseconds == 0);
    milliseconds
}

/// Waits for one descriptor, or only asks about it if the time is 0.
///
/// # Errors
///
/// Fails if the system cannot wait.
pub fn readiness_within(
    descriptor: RawFd,
    interest: Interest,
    timeout: Duration,
) -> Result<Readiness, SystemError> {
    assert!(descriptor >= 0);
    let mut set = WaitSet::empty();
    let slot = set.add(descriptor, interest);
    set.wait(Some(timeout))?;
    assert_eq!(set.count, 1);
    Ok(set.readiness(slot))
}

/// Waits until a descriptor takes data, but not longer than until a certain time. The answer is
/// "no" for one that is not open.
#[must_use]
pub fn is_writable_until(descriptor: RawFd, end: Instant) -> bool {
    assert!(descriptor >= 0);
    // Signals interrupt the wait, and then nothing is ready.
    for _ in 0..limits::INTERRUPTIONS_MAX {
        let rest = end.saturating_duration_since(Instant::now());
        let mut set = WaitSet::empty();
        let slot = set.add(descriptor, Interest::Write);
        if set.wait(Some(rest)).is_err() {
            continue;
        }
        let events = set.entries[slot.0].revents;
        assert_eq!(set.count, 1);
        if events != 0 {
            return events & libc::POLLOUT != 0;
        }
        if rest.is_zero() {
            break;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::descriptors::{pipe, read, write};

    /// Goal: the set tells readable, writable and closed apart. Method: take a pipe through these
    /// states and ask about both ends.
    #[test]
    fn readiness_follows_the_state_of_a_pipe() {
        let (reader, writer) = pipe().unwrap();
        assert!(
            !readiness_within(reader.number(), Interest::Read, Duration::ZERO).unwrap().readable
        );
        assert!(
            readiness_within(writer.number(), Interest::Write, Duration::ZERO).unwrap().writable
        );
        write(writer.number(), b"x").unwrap();
        assert!(
            readiness_within(reader.number(), Interest::Read, Duration::ZERO).unwrap().readable
        );
        drop(reader);
        assert!(
            readiness_within(writer.number(), Interest::Closing, Duration::ZERO).unwrap().closed
        );
    }

    /// Goal: a wait for room ends when there is some, at the latest after its time, and at once if
    /// there never will be any. Method: a full pipe, the same with a reader that starts later, one
    /// whose reader is gone, and a number that belongs to no open file.
    #[test]
    fn a_wait_for_room_has_an_end() {
        let soon = || Instant::now() + Duration::from_millis(50);
        let late = || Instant::now() + Duration::from_secs(20);
        let started = Instant::now();
        let (reader, writer) = pipe().unwrap();
        assert!(is_writable_until(writer.number(), started), "no time is needed");
        assert_eq!(write(writer.number(), &[0; 64 << 10]), Ok(64 << 10));
        assert!(!is_writable_until(writer.number(), soon()));
        assert!(started.elapsed() >= Duration::from_millis(50));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                read(reader.number(), &mut [0; 8 << 10]).unwrap()
            });
            assert!(is_writable_until(writer.number(), late()));
        });
        assert_eq!(write(writer.number(), &[0; 8 << 10]), Ok(8 << 10));
        drop(reader);
        assert!(!is_writable_until(writer.number(), late()));
        assert!(!is_writable_until(i32::MAX, late()));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// Goal: waits are never shorter than asked for, and a short one never turns into none. Method:
    /// convert times around whole milliseconds, and the shortest and longest ones.
    #[test]
    fn times_are_rounded_up() {
        for (nanoseconds, expected) in
            [(0, 0), (1, 1), (999, 1), (1_000_000, 1), (1_000_001, 2), (u64::MAX, i32::MAX)]
        {
            assert_eq!(milliseconds(Some(Duration::from_nanos(nanoseconds))), expected);
        }
        assert_eq!(milliseconds(None), -1);
    }

    /// Goal: a set holds as many descriptors as planned and not one more. Method: fill it.
    #[test]
    fn a_set_has_nine_places() {
        let mut set = WaitSet::empty();
        for _ in 0..DESCRIPTORS_MAX {
            set.add(0, Interest::Closing);
        }
        let result = std::panic::catch_unwind(move || set.add(0, Interest::Closing));
        assert!(result.is_err());
    }

    /// Goal: a wait is never shorter than asked for. Method: convert values around a millisecond.
    #[test]
    fn timeouts_are_rounded_up() {
        assert_eq!(milliseconds(None), -1);
        assert_eq!(milliseconds(Some(Duration::ZERO)), 0);
        assert_eq!(milliseconds(Some(Duration::from_micros(1))), 1);
        assert_eq!(milliseconds(Some(Duration::from_micros(1000))), 1);
        assert_eq!(milliseconds(Some(Duration::from_micros(1001))), 2);
        assert_eq!(milliseconds(Some(Duration::MAX)), i32::MAX);
    }
}
