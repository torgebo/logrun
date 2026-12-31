//! Every limit of the tool, with its unit. `contracts/cli.md` documents the same values and what
//! happens when each one is reached.

pub const KIBIBYTE: u64 = 1024;
pub const MEBIBYTE: u64 = 1024 * KIBIBYTE;

/// Output streams of a command: stdout and stderr.
pub const STREAMS: usize = 2;

// Settings: default, smallest and largest value.

pub const STORE_SIZE_MIB_DEFAULT: u64 = 10_240;
/// Room that a store needs besides the output of the current run and of one older run.
pub const STORE_SIZE_MIB_SPARE: u64 = 64;
/// About 8 EiB, the largest file size that the system can express.
pub const STORE_SIZE_MIB_MAX: u64 = i64::MAX as u64 / MEBIBYTE;
pub const HEAD_SIZE_MIB_DEFAULT: u64 = 64;
pub const HEAD_SIZE_MIB_MAX: u64 = 1024;
pub const TAIL_SIZE_MIB_DEFAULT: u64 = 1;
pub const TAIL_SIZE_MIB_MAX: u64 = 16;
pub const STORAGE_WAIT_MS_DEFAULT: u64 = 5_000;
pub const STORAGE_WAIT_MS_MIN: u64 = 10;
pub const STORAGE_WAIT_MS_MAX: u64 = 60_000;
pub const OUTPUT_WAIT_MS_MAX: u64 = 24 * 60 * 60 * 1000;
pub const GIT_WAIT_MS_DEFAULT: u64 = 100;
pub const GIT_WAIT_MS_MAX: u64 = 10_000;

// Forwarding.

/// Largest piece of output that is read, forwarded and stored at once.
pub const SEGMENT_SIZE_BYTES_MAX: u64 = 64 * KIBIBYTE;
/// Output still accepted from background processes once the wait for them has ended.
pub const LEFTOVER_SIZE_BYTES_MAX: u64 = MEBIBYTE;
/// Largest write to a terminal that could block, because it could not be opened separately.
pub const TERMINAL_WRITE_SIZE_BYTES_MAX: u64 = 256;
/// Keystrokes passed to a full-screen program in one pass of the main loop.
pub const KEYS_SIZE_BYTES_MAX: u64 = 1024;
/// Pieces in which a directory in `/proc` is read, enough for more than 100,000 processes.
pub const DIRECTORY_READS_MAX: u32 = 1000;
/// How long the command may take a key from stdin before it is passed to one of its terminals.
pub const KEYS_DELAY_MS: u64 = 20;
pub const TERMINAL_CHECK_INTERVAL_MS: u64 = 50;
/// How long a SIGWINCH from another process counts as a repetition of the kernel's own (008/R8).
/// Each run around this one repeats the news once, after up to one interval of the checks.
pub const WINDOW_SIZE_NEWS_MS_MAX: u64 = 150;
/// How often one system call is repeated after an interruption before giving up on it.
pub const INTERRUPTIONS_MAX: u32 = 100;
/// Passes of the main loop that go on with flowing output before it looks for other events.
pub const PASSES_WITHOUT_WAIT_MAX: u32 = 8;
/// Signals handled in one pass of the main loop.
pub const SIGNALS_PER_PASS_MAX: u32 = 64;
/// Longest message on stderr. Longer ones are cut.
pub const MESSAGE_SIZE_BYTES_MAX: usize = 1024;
/// Longest list of called functions after a fault in the tool, only in builds with additional
/// checks (specs/007-github-ci-releases/research.md, R6).
pub const FAULT_TRACE_SIZE_BYTES_MAX: usize = 65_536;
/// How long a message may wait for a full stderr.
pub const MESSAGE_WAIT_MS_MAX: u64 = 1_000;

// Looking up Git information.

/// How long the tool waits for the end of a helper process that it has killed. The command starts
/// at most 10 ms after the time limit, so this leaves the other half for a busy processor.
pub const HELPER_END_WAIT_MS_MAX: u64 = 5;
/// How often it looks. Most helpers end within the first few times.
pub const HELPER_END_CHECKS_MAX: u32 = 200;
/// Longer than any conversation with a helper, which sends a few messages.
pub const HELPER_READS_MAX: u32 = 1_000;
/// Each read takes more than a microsecond, so the longest time limit ends before this.
pub const PROGRAM_READS_MAX: u32 = 10_000_000;
pub const PROGRAM_READ_SIZE_BYTES: u64 = 64 * KIBIBYTE;
/// Files that the helper closes one by one if the kernel cannot close all of them at once.
pub const DESCRIPTORS_CLOSED_MAX: u32 = 65_536;
/// Longest path that the system accepts, including the zero at its end.
pub const PATH_SIZE_BYTES_MAX: u64 = 4 * KIBIBYTE;
/// Folders that are searched for a repository. No path has more of them.
pub const PARENT_FOLDERS_MAX: u64 = PATH_SIZE_BYTES_MAX / 2;
/// Submodules, including those inside others, and the size of all of their paths.
pub const SUBMODULES_MAX: u64 = 1_000;
pub const SUBMODULE_PATHS_SIZE_BYTES_MAX: u64 = 256 * KIBIBYTE;
/// Changed files that are examined one by one, because a filter would have to look at them.
pub const DOUBTFUL_FILES_MAX: u64 = 100;
pub const FILTERS_MAX: u64 = 100;
/// Longest entry in an answer of Git: a few numbers and a path. A longer one is not understood.
pub const GIT_ENTRY_SIZE_BYTES_MAX: u64 = 16 * KIBIBYTE;
pub const GIT_MEMORY_BYTES_MAX: u64 = 1024 * MEBIBYTE;

// Queue between the main loop and the storage thread.

pub const QUEUE_SIZE_BYTES: u64 = 8 * MEBIBYTE;
pub const QUEUE_ENTRIES_MAX: u64 = 4_096;
/// Messages from the storage thread that the main loop has not read yet.
pub const NOTICES_MAX: usize = 8;

// Storing.

pub const SEGMENT_GROUPING_US_MAX: u64 = 10_000;
pub const SEGMENTS_TIMED_MAX: u32 = 8_192;
pub const COMMIT_SIZE_BYTES_MAX: u64 = MEBIBYTE;
pub const COMMIT_ENTRIES_MAX: u64 = QUEUE_ENTRIES_MAX / 2;
pub const COMMIT_INTERVAL_MS_MAX: u64 = 250;
pub const LAST_PART_INTERVAL_MS_MAX: u64 = 500;
pub const MARK_ATTEMPTS_MAX: u32 = 10;
pub const MARK_PAUSE_MS_FIRST: u64 = 1_000;
/// Longest pause of the storage thread before it looks for work again. All work wakes it, so this
/// is only a bound. While memory is used up, each needless wake-up would slow the system down.
pub const STORAGE_PAUSE_MS_MAX: u64 = 60_000;
/// Longest wait for a locked store while the command is not held up by it.
pub const LOCK_WAIT_MS_MAX: u64 = 60_000;

// Environment variables of a run. Linux accepts at most 6 MiB of them, so these limits are reached
// only with a kernel that accepts more.

/// Size of the stored value, and the memory that SQLite gets in addition while it stores the value.
pub const ENVIRONMENT_SIZE_BYTES_MAX: u64 = 8 * MEBIBYTE;
pub const ENVIRONMENT_ENTRIES_MAX: u64 = 1_000_000;

// Database.

pub const DATABASE_MEMORY_BYTES_MAX: u64 = 8 * MEBIBYTE;
pub const DATABASE_CACHE_KIB: u64 = 2 * KIBIBYTE;
pub const DATABASE_PAGE_SIZE_BYTES: u64 = 16 * KIBIBYTE;
/// Size of the write-ahead log from which on it is merged into the database file.
pub const LOG_SIZE_BYTES_IDLE_MAX: u64 = 4 * MEBIBYTE;
/// Largest log that is merged at the end of a run, which has to wait for the disk then.
pub const LOG_SIZE_BYTES_EASY_MAX: u64 = 8 * MEBIBYTE;
/// Log that is merged at the end of a run in any case.
pub const LOG_SIZE_BYTES_BUSY_MAX: u64 = 256 * MEBIBYTE;
/// How long a run must have lasted before it merges a log during a pause, for each MiB. Merging
/// takes about as long on a slow disk, so runs become at most twice as long by it.
pub const LOG_MERGE_MS_PER_MIB: u64 = 10;
/// Free space that is kept in the store once it has reached its size limit, so that most runs can
/// be stored without making the file larger and smaller again.
pub const FREE_SIZE_BYTES_MAX: u64 = 160 * MEBIBYTE;
/// Largest share of the size limit that is set aside for the log, and the same for free space.
pub const STORE_SIZE_SHARE_SPARE: u64 = 8;
pub const SHRINK_STEP_BYTES: u64 = MEBIBYTE;
/// Old runs that one run deletes at most. The next run continues.
pub const DELETED_RUNS_MAX: u32 = 10_000;
/// Runs in progress that are skipped at most in the search for an old one.
pub const SKIPPED_RUNS_MAX: u32 = 10_000;
/// Stack of the storage thread.
pub const STORAGE_STACK_BYTES: u64 = MEBIBYTE;

// Relations between the limits.

const _: () = assert!(SEGMENT_SIZE_BYTES_MAX <= 65_536, "store.sql allows no larger segment");
const _: () = assert!(QUEUE_SIZE_BYTES >= 2 * COMMIT_SIZE_BYTES_MAX);
const _: () = assert!(QUEUE_SIZE_BYTES.is_multiple_of(SEGMENT_SIZE_BYTES_MAX));
const _: () = assert!(QUEUE_ENTRIES_MAX >= 2 * COMMIT_ENTRIES_MAX);
const _: () = assert!(MEBIBYTE.is_multiple_of(SEGMENT_SIZE_BYTES_MAX), "blocks fit the parts");
const _: () = assert!(LAST_PART_INTERVAL_MS_MAX + COMMIT_INTERVAL_MS_MAX < 1_000, "FR-015");
const _: () = assert!(SHRINK_STEP_BYTES.is_multiple_of(DATABASE_PAGE_SIZE_BYTES));
const _: () = assert!(LOG_SIZE_BYTES_IDLE_MAX < LOG_SIZE_BYTES_EASY_MAX);
const _: () = assert!(LOG_SIZE_BYTES_EASY_MAX < LOG_SIZE_BYTES_BUSY_MAX);
const _: () = assert!(
    STREAMS as u64 * (HEAD_SIZE_MIB_DEFAULT + TAIL_SIZE_MIB_DEFAULT) * MEBIBYTE
        < FREE_SIZE_BYTES_MAX,
    "the free space is enough for any run with the default settings"
);
const _: () = assert!(DATABASE_CACHE_KIB * KIBIBYTE < DATABASE_MEMORY_BYTES_MAX);
const _: () = assert!(STORAGE_WAIT_MS_MAX <= LOCK_WAIT_MS_MAX);
const _: () = assert!(HEAD_SIZE_MIB_DEFAULT <= HEAD_SIZE_MIB_MAX);
const _: () = assert!(TAIL_SIZE_MIB_DEFAULT <= TAIL_SIZE_MIB_MAX);
const _: () = assert!(STORAGE_WAIT_MS_MIN <= STORAGE_WAIT_MS_DEFAULT);
const _: () = assert!(STORAGE_WAIT_MS_DEFAULT <= STORAGE_WAIT_MS_MAX);
const _: () = assert!(GIT_WAIT_MS_DEFAULT <= GIT_WAIT_MS_MAX);
const _: () = assert!(HELPER_END_WAIT_MS_MAX < 10, "004/SC-003 allows 10 ms in total");
const _: () = assert!(GIT_ENTRY_SIZE_BYTES_MAX > PATH_SIZE_BYTES_MAX, "an entry contains a path");
const _: () = assert!(
    STORE_SIZE_MIB_DEFAULT >= 2 * (HEAD_SIZE_MIB_MAX + TAIL_SIZE_MIB_MAX) + STORE_SIZE_MIB_SPARE,
    "changing only the size of the parts always leads to valid settings"
);
const _: () = assert!(STORE_SIZE_MIB_DEFAULT <= STORE_SIZE_MIB_MAX);
const _: () = assert!(COMMIT_SIZE_BYTES_MAX >= SEGMENT_SIZE_BYTES_MAX);
const _: () = assert!(SEGMENT_GROUPING_US_MAX < COMMIT_INTERVAL_MS_MAX * 1000);
const _: () = assert!(COMMIT_INTERVAL_MS_MAX < STORAGE_PAUSE_MS_MAX);
const _: () = assert!(KEYS_DELAY_MS < TERMINAL_CHECK_INTERVAL_MS);
const _: () = assert!(WINDOW_SIZE_NEWS_MS_MAX == 3 * TERMINAL_CHECK_INTERVAL_MS);
const _: () = assert!(LEFTOVER_SIZE_BYTES_MAX <= QUEUE_SIZE_BYTES);
const _: () = assert!(MESSAGE_SIZE_BYTES_MAX <= 4_096, "pipes keep such a message in one piece");
const _: () = assert!(NOTICES_MAX >= 5, "there are five kinds, and each is sent once at a time");
const _: () = assert!(DATABASE_PAGE_SIZE_BYTES.is_power_of_two());
const _: () = assert!(DATABASE_PAGE_SIZE_BYTES <= 65_536, "the file format allows no larger page");
const _: () = {
    let last_parts = STREAMS as u64 * (TAIL_SIZE_MIB_MAX * MEBIBYTE + SEGMENT_SIZE_BYTES_MAX);
    let total = last_parts + QUEUE_SIZE_BYTES + DATABASE_MEMORY_BYTES_MAX + STORAGE_STACK_BYTES;
    assert!(total < 64 * MEBIBYTE, "SC-005");
};
const _: () = {
    // The value exists only until the record has been created. No last part has been kept by then.
    let segments = STREAMS as u64 * SEGMENT_SIZE_BYTES_MAX;
    let database = DATABASE_MEMORY_BYTES_MAX + ENVIRONMENT_SIZE_BYTES_MAX;
    let received = 6 * MEBIBYTE;
    let environment = received + ENVIRONMENT_SIZE_BYTES_MAX;
    let total = environment + segments + QUEUE_SIZE_BYTES + database + STORAGE_STACK_BYTES;
    assert!(total < 64 * MEBIBYTE, "006/SC-005");
};
const _: () = assert!(
    STREAMS as u64 * (HEAD_SIZE_MIB_DEFAULT + TAIL_SIZE_MIB_DEFAULT) * MEBIBYTE
        + ENVIRONMENT_SIZE_BYTES_MAX
        < FREE_SIZE_BYTES_MAX,
    "the free space is enough for the environment as well"
);
const _: () = assert!(ENVIRONMENT_SIZE_BYTES_MAX < i32::MAX as u64, "SQLite allows larger values");

/// Converts a size or position for indexing and for library and system calls.
#[must_use]
pub const fn index(value: u64) -> usize {
    assert!(value <= usize::MAX as u64, "value exceeds the address space");
    let index = value as usize;
    assert!(index as u64 == value);
    index
}

/// Converts a length that a library or system call returned.
#[must_use]
pub const fn size(length: usize) -> u64 {
    let size = length as u64;
    assert!(size as usize == length);
    assert!(size <= i64::MAX as u64, "no object is larger than this");
    size
}

/// Converts a value to the signed integers of the database and of system calls.
#[must_use]
pub const fn signed(value: u64) -> i64 {
    assert!(value <= i64::MAX as u64, "value exceeds the range of the database");
    let signed = value as i64;
    assert!(signed >= 0);
    signed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: conversions keep values up to the limit and stop above it. Method: convert the
    /// largest allowed value and the one after it.
    #[test]
    fn conversions_stop_at_their_limit() {
        assert_eq!(signed(i64::MAX as u64), i64::MAX);
        assert!(std::panic::catch_unwind(|| signed(i64::MAX as u64 + 1)).is_err());
        assert_eq!(size(index(u64::from(u32::MAX))), u64::from(u32::MAX));
        assert_eq!(index(0), 0);
    }
}
