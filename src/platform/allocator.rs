//! Global allocator that stops the tool if project code allocates memory after startup.

use crate::report;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU8, Ordering};

/// Startup: allocating is normal.
const OPEN: u8 = 0;
/// The command has been started: allocating is a fault in the tool.
const LOCKED: u8 = 1;
/// The tool is already stopping because of a fault, and the diagnostic may need memory.
const STOPPING: u8 = 2;

pub struct Guard {
    state: AtomicU8,
}

#[global_allocator]
pub static GUARD: Guard = Guard { state: AtomicU8::new(OPEN) };

const _: () = assert!(OPEN < LOCKED, "permits() depends on this order");
const _: () = assert!(LOCKED < STOPPING, "permits() depends on this order");

impl Guard {
    /// Ends startup. From now on, any allocation stops the tool.
    pub fn lock(&self) {
        let previous =
            self.state.compare_exchange(OPEN, LOCKED, Ordering::SeqCst, Ordering::SeqCst);
        assert_eq!(previous, Ok(OPEN), "startup ends once");
        assert!(!self.permits());
    }

    /// Allows allocations again, because the tool is about to stop.
    pub fn allow_for_stopping(&self) {
        self.state.store(STOPPING, Ordering::SeqCst);
        assert!(self.permits());
    }

    #[must_use]
    pub fn permits(&self) -> bool {
        let state = self.state.load(Ordering::Relaxed);
        assert!(state <= STOPPING);
        state != LOCKED
    }

    fn check(&self) {
        assert!(GUARD.state.as_ptr() == self.state.as_ptr(), "there is one allocator");
        if !self.permits() {
            self.allow_for_stopping();
            // An assertion has failed on this thread, and its message is being put together, which
            // comes before the hook in `report`. Stopping here would hide the actual reason.
            if std::thread::panicking() {
                return;
            }
            // An allocator must not panic, so the diagnostic is written directly.
            report::stop(format_args!("memory was allocated after startup"));
        }
    }
}

// SAFETY: every call is passed on unchanged to the system allocator, which fulfils the contract.
unsafe impl GlobalAlloc for Guard {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.check();
        // SAFETY: the caller fulfils the requirements, which are the same.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.check();
        // SAFETY: the caller fulfils the requirements, which are the same.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        self.check();
        // SAFETY: the caller fulfils the requirements, which are the same.
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller fulfils the requirements, which are the same.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: allocating is allowed during startup and while stopping, but not in between. Method:
    /// take a separate guard through its states and ask it each time.
    #[test]
    fn allocation_is_permitted_only_before_the_lock_and_while_stopping() {
        let guard = Guard { state: AtomicU8::new(OPEN) };
        assert!(guard.permits());
        guard.lock();
        assert!(!guard.permits());
        guard.allow_for_stopping();
        assert!(guard.permits());
    }

    /// Goal: startup cannot end twice. Method: lock a separate guard a second time.
    #[test]
    fn locking_twice_is_a_fault() {
        let guard = Guard { state: AtomicU8::new(OPEN) };
        guard.lock();
        assert!(std::panic::catch_unwind(|| guard.lock()).is_err());
    }
}
