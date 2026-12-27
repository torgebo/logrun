//! Entry point only. Rust's own start-up code is skipped, because it changes how the process
//! treats SIGPIPE, and the command would inherit that (R5).

#![no_main]
// The entry point is called by C code. Everything else that needs this is in `platform`.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_int};

/// Called by the system's start-up code.
///
/// # Safety
///
/// `values` must point to `count` strings that stay valid until the process ends.
// SAFETY: no other symbol of this name exists, because `no_main` removes Rust's own.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn main(count: c_int, values: *const *const c_char) -> c_int {
    assert!(count >= 0);
    assert!(!values.is_null());
    // SAFETY: the caller keeps the promise above.
    let arguments = unsafe { logrun::platform::arguments(count, values) };
    logrun::run::main(Box::leak(arguments.into_boxed_slice()))
}
