//! Thin binding to SQLite (R1, R7). SQLite allocates its own memory, outside Rust's allocator and
//! below a hard limit.

use super::fault::{self, Call};
use crate::limits;
use libsqlite3_sys as sqlite;
use std::ffi::{CStr, c_int, c_void};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How often a running statement asks whether it should stop, in steps of SQLite's machine.
const STEPS_BETWEEN_CHECKS: c_int = 1_000;
const LOCK_PAUSE_US_MIN: u64 = 500;
const LOCK_PAUSE_US_MAX: u64 = 4_000;

/// Groups of results that lead to different messages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorGroup {
    /// Another program holds a lock.
    Busy,
    /// The disk or the user's quota is full.
    Full,
    /// The file is not what the database wrote.
    Damaged,
    /// The file cannot be opened, read or written.
    Unreadable,
    /// Data may not have reached the disk.
    Sync,
    /// The memory limit was reached.
    Memory,
    /// The tool asked for the call to end.
    Interrupted,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DatabaseError {
    /// Extended result code of SQLite.
    pub code: i32,
}

impl DatabaseError {
    #[must_use]
    pub const fn new(code: i32) -> Self {
        assert!(code != sqlite::SQLITE_OK);
        assert!(code != sqlite::SQLITE_ROW, "this is no error");
        assert!(code != sqlite::SQLITE_DONE, "this is no error");
        Self { code }
    }

    #[must_use]
    pub const fn group(self) -> ErrorGroup {
        assert!(self.code & 0xff != sqlite::SQLITE_OK);
        assert!(self.code > 0);
        match self.code {
            sqlite::SQLITE_IOERR_FSYNC | sqlite::SQLITE_IOERR_DIR_FSYNC => ErrorGroup::Sync,
            sqlite::SQLITE_IOERR_NOMEM => ErrorGroup::Memory,
            _ => match self.code & 0xff {
                sqlite::SQLITE_BUSY | sqlite::SQLITE_LOCKED => ErrorGroup::Busy,
                sqlite::SQLITE_FULL => ErrorGroup::Full,
                sqlite::SQLITE_CORRUPT | sqlite::SQLITE_NOTADB => ErrorGroup::Damaged,
                sqlite::SQLITE_CANTOPEN
                | sqlite::SQLITE_READONLY
                | sqlite::SQLITE_PERM
                | sqlite::SQLITE_AUTH => ErrorGroup::Unreadable,
                sqlite::SQLITE_NOMEM => ErrorGroup::Memory,
                sqlite::SQLITE_INTERRUPT => ErrorGroup::Interrupted,
                _ => ErrorGroup::Other,
            },
        }
    }
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert!(self.code > 0);
        // SAFETY: the function returns a constant text for every code.
        let text = unsafe { CStr::from_ptr(sqlite::sqlite3_errstr(self.code)) };
        assert!(!text.is_empty());
        write!(formatter, "{} (SQLite code {})", text.to_str().unwrap_or("unknown"), self.code)
    }
}

/// Decides how long the database may take. The queue to the storage thread implements it.
pub trait Supervisor: Sync {
    /// Whether the call that is running should end.
    fn is_stop_requested(&self) -> bool;
    /// Called when the database starts or ends waiting for a lock.
    fn set_lock_awaited(&self, awaited: bool);
}

/// State for the callbacks of a connection. Created during startup and never freed.
pub struct Monitor {
    supervisor: &'static dyn Supervisor,
    created: Instant,
    waiting_since_us: AtomicU64,
    log_pages: AtomicU64,
    /// Try once instead of waiting for locks, and ignore requests to stop.
    single_try: AtomicBool,
}

impl Monitor {
    #[must_use]
    pub fn new(supervisor: &'static dyn Supervisor) -> Self {
        assert!(!supervisor.is_stop_requested());
        const { assert!(LOCK_PAUSE_US_MIN < LOCK_PAUSE_US_MAX) };
        Self {
            supervisor,
            created: Instant::now(),
            waiting_since_us: AtomicU64::new(0),
            log_pages: AtomicU64::new(0),
            single_try: AtomicBool::new(false),
        }
    }

    pub fn set_single_try(&self, enabled: bool) {
        self.single_try.store(enabled, Ordering::Relaxed);
        assert_eq!(self.single_try.load(Ordering::Relaxed), enabled);
    }

    /// Size of the write-ahead log after the last commit of this connection.
    #[must_use]
    pub fn log_size_bytes(&self) -> u64 {
        let pages = self.log_pages.load(Ordering::Relaxed);
        assert!(pages <= u64::from(u32::MAX), "SQLite counts pages in 32 bits");
        pages * limits::DATABASE_PAGE_SIZE_BYTES
    }

    fn now_us(&self) -> u64 {
        let now = u64::try_from(self.created.elapsed().as_micros());
        assert!(now.is_ok(), "a run takes less than 500,000 years");
        now.unwrap_or(u64::MAX)
    }

    /// Waits a moment for a lock. Returns whether the database should try again.
    fn wait_for_lock(&self, tries: u32) -> bool {
        assert!(tries < c_int::MAX.unsigned_abs());
        if self.single_try.load(Ordering::Relaxed) {
            return false;
        }
        let now = self.now_us();
        if tries == 0 {
            self.waiting_since_us.store(now, Ordering::Relaxed);
            self.supervisor.set_lock_awaited(true);
        }
        let waited = now.saturating_sub(self.waiting_since_us.load(Ordering::Relaxed));
        if waited >= limits::LOCK_WAIT_MS_MAX * 1000 {
            return false;
        }
        if self.supervisor.is_stop_requested() {
            return false;
        }
        assert!(waited < limits::LOCK_WAIT_MS_MAX * 1000);
        // Different pauses keep many runs from trying at the same moments.
        let spread = LOCK_PAUSE_US_MAX - LOCK_PAUSE_US_MIN;
        let mixed = (now ^ u64::from(std::process::id())).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let pause = LOCK_PAUSE_US_MIN + (mixed >> 32) % spread;
        assert!(pause >= LOCK_PAUSE_US_MIN);
        assert!(pause < LOCK_PAUSE_US_MAX);
        std::thread::sleep(Duration::from_micros(pause));
        true
    }
}

extern "C" fn on_busy(monitor: *mut c_void, tries: c_int) -> c_int {
    assert!(!monitor.is_null());
    assert!(tries >= 0);
    // SAFETY: the pointer was made from a `&'static Monitor` in `Database::open`.
    let monitor = unsafe { &*monitor.cast::<Monitor>() };
    c_int::from(monitor.wait_for_lock(tries.unsigned_abs()))
}

extern "C" fn on_progress(monitor: *mut c_void) -> c_int {
    assert!(!monitor.is_null());
    // SAFETY: the pointer was made from a `&'static Monitor` in `Database::open`.
    let monitor = unsafe { &*monitor.cast::<Monitor>() };
    let is_single_try = monitor.single_try.load(Ordering::Relaxed);
    c_int::from(!is_single_try && monitor.supervisor.is_stop_requested())
}

extern "C" fn on_commit(
    monitor: *mut c_void,
    database: *mut sqlite::sqlite3,
    _name: *const std::ffi::c_char,
    pages: c_int,
) -> c_int {
    assert!(!monitor.is_null());
    assert!(!database.is_null());
    assert!(pages >= 0);
    // SAFETY: the pointer was made from a `&'static Monitor` in `Database::open`.
    let monitor = unsafe { &*monitor.cast::<Monitor>() };
    monitor.log_pages.store(u64::from(pages.unsigned_abs()), Ordering::Relaxed);
    sqlite::SQLITE_OK
}

/// A value for a statement. The bytes are only borrowed while the statement runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Value<'a> {
    Null,
    Integer(i64),
    Text(&'a str),
    Blob(&'a [u8]),
}

impl<'a> Value<'a> {
    /// Text if the bytes are valid UTF-8 without zero bytes, and a BLOB otherwise.
    #[must_use]
    pub fn text_if_possible(bytes: &'a [u8]) -> Self {
        assert!(limits::size(bytes.len()) <= i32::MAX as u64);
        match std::str::from_utf8(bytes) {
            Ok(text) if !bytes.contains(&0) => {
                assert_eq!(text.as_bytes(), bytes);
                Value::Text(text)
            }
            _ => Value::Blob(bytes),
        }
    }
}

/// One connection to a database.
pub struct Database {
    handle: *mut sqlite::sqlite3,
    monitor: &'static Monitor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    Read,
    ReadAndWrite,
}

impl Database {
    /// Opens a file that exists already.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be opened.
    pub fn open(
        path: &CStr,
        access: Access,
        monitor: &'static Monitor,
    ) -> Result<Self, DatabaseError> {
        assert!(path.to_bytes().starts_with(b"/"), "a relative path could be taken for a URI");
        check(Call::Open)?;
        let access = match access {
            Access::Read => sqlite::SQLITE_OPEN_READONLY,
            Access::ReadAndWrite => sqlite::SQLITE_OPEN_READWRITE,
        };
        let flags = access | sqlite::SQLITE_OPEN_NOMUTEX | sqlite::SQLITE_OPEN_EXRESCODE;
        let mut handle = std::ptr::null_mut();
        limit_memory(limits::DATABASE_MEMORY_BYTES_MAX);
        // SAFETY: the path ends with a zero, and the handle is written to a valid place.
        let code = unsafe {
            sqlite::sqlite3_open_v2(path.as_ptr(), &raw mut handle, flags, std::ptr::null())
        };
        if handle.is_null() {
            return Err(DatabaseError::new(sqlite::SQLITE_NOMEM));
        }
        // From here on, dropping the value closes the connection, also after an error.
        let database = Self { handle, monitor };
        convert(code)?;
        assert!(!database.is_in_transaction());
        database.set_callbacks()?;
        assert!(!database.handle.is_null());
        Ok(database)
    }

    fn set_callbacks(&self) -> Result<(), DatabaseError> {
        assert!(!self.handle.is_null());
        let monitor = std::ptr::from_ref(self.monitor).cast_mut().cast::<c_void>();
        // SAFETY: the monitor lives as long as the process, and the callbacks only read it
        // through shared references.
        let code = unsafe {
            sqlite::sqlite3_progress_handler(
                self.handle,
                STEPS_BETWEEN_CHECKS,
                Some(on_progress),
                monitor,
            );
            sqlite::sqlite3_wal_hook(self.handle, Some(on_commit), monitor);
            sqlite::sqlite3_busy_handler(self.handle, Some(on_busy), monitor)
        };
        convert(code)
    }

    /// Leaves the write-ahead log alone when the last connection closes. Otherwise every single
    /// run would have to wait for the disk.
    ///
    /// # Errors
    ///
    /// Fails if SQLite does not know the option.
    pub fn keep_log_on_close(&self) -> Result<(), DatabaseError> {
        assert!(!self.handle.is_null());
        let mut enabled: c_int = 0;
        // SAFETY: this option takes an integer and a place for its new value.
        let code = unsafe {
            sqlite::sqlite3_db_config(
                self.handle,
                sqlite::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
                1 as c_int,
                &raw mut enabled,
            )
        };
        convert(code)?;
        assert_eq!(enabled, 1);
        Ok(())
    }

    /// Runs one or more statements without values and ignores their rows.
    ///
    /// # Errors
    ///
    /// Fails with the error of the first statement that fails.
    pub fn execute(&self, statements: &CStr) -> Result<(), DatabaseError> {
        assert!(!self.handle.is_null());
        assert!(!statements.is_empty());
        // SAFETY: the text ends with a zero, and no callback is given.
        let code = unsafe {
            sqlite::sqlite3_exec(
                self.handle,
                statements.as_ptr(),
                None,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        convert(code)
    }

    /// # Errors
    ///
    /// Fails if the statement does not fit the database.
    pub fn prepare(&self, text: &CStr) -> Result<Statement, DatabaseError> {
        assert!(!self.handle.is_null());
        assert!(!text.is_empty());
        let mut handle = std::ptr::null_mut();
        // SAFETY: the text ends with a zero, and the handle is written to a valid place.
        let code = unsafe {
            sqlite::sqlite3_prepare_v3(
                self.handle,
                text.as_ptr(),
                -1,
                sqlite::SQLITE_PREPARE_PERSISTENT as std::ffi::c_uint,
                &raw mut handle,
                std::ptr::null_mut(),
            )
        };
        convert(code)?;
        assert!(!handle.is_null(), "the text contains a statement");
        Ok(Statement { handle })
    }

    /// Starts a transaction that may write, and waits for other writers.
    ///
    /// # Errors
    ///
    /// Fails if another program keeps the lock for too long.
    pub fn begin(&self) -> Result<(), DatabaseError> {
        assert!(!self.is_in_transaction());
        check(Call::Begin)?;
        self.execute(c"BEGIN IMMEDIATE")?;
        self.monitor.supervisor.set_lock_awaited(false);
        assert!(self.is_in_transaction());
        Ok(())
    }

    /// # Errors
    ///
    /// Fails if the changes could not be written. The transaction may still be open then.
    pub fn commit(&self) -> Result<(), DatabaseError> {
        assert!(self.is_in_transaction());
        check(Call::Commit)?;
        self.execute(c"COMMIT")?;
        assert!(!self.is_in_transaction());
        Ok(())
    }

    /// Takes back the open transaction, if there is one. SQLite ends some of them by itself.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be used any more.
    pub fn roll_back(&self) -> Result<(), DatabaseError> {
        if !self.is_in_transaction() {
            return Ok(());
        }
        self.execute(c"ROLLBACK")?;
        assert!(!self.is_in_transaction());
        Ok(())
    }

    #[must_use]
    pub fn is_in_transaction(&self) -> bool {
        assert!(!self.handle.is_null());
        // SAFETY: the connection is open.
        unsafe { sqlite::sqlite3_get_autocommit(self.handle) == 0 }
    }

    /// Copies the write-ahead log into the database file. With `empty_log`, it also waits for
    /// other programs and cuts the log to size 0.
    ///
    /// # Errors
    ///
    /// Fails if a lock is held for too long or the disk reports an error.
    pub fn checkpoint(&self, empty_log: bool) -> Result<(), DatabaseError> {
        assert!(!self.is_in_transaction());
        check(Call::Checkpoint)?;
        let mode = match empty_log {
            true => sqlite::SQLITE_CHECKPOINT_TRUNCATE,
            false => sqlite::SQLITE_CHECKPOINT_PASSIVE,
        };
        let (mut log, mut copied): (c_int, c_int) = (0, 0);
        // SAFETY: a null name stands for all databases, and both numbers have a valid place.
        let code = unsafe {
            sqlite::sqlite3_wal_checkpoint_v2(
                self.handle,
                std::ptr::null(),
                mode,
                &raw mut log,
                &raw mut copied,
            )
        };
        convert(code)?;
        assert!(log >= -1, "-1 stands for a database without a log");
        assert!(copied <= log);
        if copied == log {
            // The next writer starts the log from the beginning.
            self.monitor.log_pages.store(0, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Rows changed by the last statement.
    #[must_use]
    pub fn changed_rows(&self) -> u64 {
        assert!(!self.handle.is_null());
        // SAFETY: the connection is open.
        let changed = unsafe { sqlite::sqlite3_changes64(self.handle) };
        assert!(changed >= 0);
        changed.unsigned_abs()
    }

    #[must_use]
    pub fn last_row_id(&self) -> u64 {
        assert!(!self.handle.is_null());
        // SAFETY: the connection is open.
        let row_id = unsafe { sqlite::sqlite3_last_insert_rowid(self.handle) };
        assert!(row_id > 0, "a row was inserted before");
        row_id.unsigned_abs()
    }

    /// Largest amount of memory that SQLite has used so far in this process.
    #[must_use]
    pub fn memory_peak_bytes() -> u64 {
        // SAFETY: the function only reads a counter.
        let peak = unsafe { sqlite::sqlite3_memory_highwater(0) };
        assert!(peak >= 0);
        let largest = limits::DATABASE_MEMORY_BYTES_MAX + limits::ENVIRONMENT_SIZE_BYTES_MAX;
        assert!(peak.unsigned_abs() <= largest);
        peak.unsigned_abs()
    }
}

/// Sets how much memory SQLite may use in this process, for all connections together.
fn limit_memory(size_bytes_max: u64) {
    assert!(size_bytes_max >= limits::DATABASE_MEMORY_BYTES_MAX);
    // SAFETY: the limit may be set at any time.
    let before = unsafe { sqlite::sqlite3_hard_heap_limit64(limits::signed(size_bytes_max)) };
    assert!(before >= 0);
}

impl Drop for Database {
    fn drop(&mut self) {
        assert!(!self.handle.is_null());
        // SAFETY: the connection is open and not used afterwards. If statements still exist, the
        // call fails and changes nothing.
        let code = unsafe { sqlite::sqlite3_close(self.handle) };
        assert_eq!(code, sqlite::SQLITE_OK, "statements are dropped before their connection");
    }
}

/// A prepared statement.
pub struct Statement {
    handle: *mut sqlite::sqlite3_stmt,
}

impl Statement {
    /// Runs the statement to its end and ignores its rows.
    ///
    /// # Errors
    ///
    /// Fails with the error of the database.
    pub fn run(&mut self, values: &[Value<'_>]) -> Result<(), DatabaseError> {
        assert!(!self.handle.is_null());
        self.query(values, u32::MAX, |_| ())
    }

    /// The same with a large value, of which SQLite needs a copy. It may use as much memory in
    /// addition until the statement has ended (006/R4).
    ///
    /// # Errors
    ///
    /// Fails with the error of the database.
    pub fn run_with_large_value(
        &mut self,
        values: &[Value<'_>],
        size_bytes: u64,
    ) -> Result<(), DatabaseError> {
        assert!(size_bytes > 0);
        assert!(size_bytes <= limits::ENVIRONMENT_SIZE_BYTES_MAX);
        limit_memory(limits::DATABASE_MEMORY_BYTES_MAX + size_bytes);
        let result = self.run(values);
        limit_memory(limits::DATABASE_MEMORY_BYTES_MAX);
        result
    }

    /// Runs the statement and returns the first column of its first row, if there is one.
    ///
    /// # Errors
    ///
    /// Fails with the error of the database.
    pub fn query_integer(&mut self, values: &[Value<'_>]) -> Result<Option<i64>, DatabaseError> {
        assert!(self.columns() >= 1, "the statement returns something");
        let mut result = None;
        self.query(values, 1, |row| result = row.integer(0))?;
        Ok(result)
    }

    /// Runs the statement and passes at most `rows_max` rows to `receive`.
    ///
    /// # Errors
    ///
    /// Fails with the error of the database.
    pub fn query(
        &mut self,
        values: &[Value<'_>],
        rows_max: u32,
        mut receive: impl FnMut(&Row<'_>),
    ) -> Result<(), DatabaseError> {
        assert!(!self.handle.is_null());
        assert!(rows_max > 0);
        let mut result = self.bind(values);
        for _ in 0..rows_max {
            if result.is_err() {
                break;
            }
            match self.step() {
                Ok(true) => receive(&Row { statement: self }),
                Ok(false) => break,
                Err(error) => result = Err(error),
            }
        }
        // SAFETY: the statement exists. Resetting repeats the error of the last step, which is
        // known already. Clearing ends the use of the borrowed values.
        unsafe {
            sqlite::sqlite3_reset(self.handle);
            sqlite::sqlite3_clear_bindings(self.handle);
        }
        result
    }

    /// Number of columns in each row.
    #[must_use]
    pub fn columns(&self) -> u32 {
        assert!(!self.handle.is_null());
        // SAFETY: the statement exists.
        let count = unsafe { sqlite::sqlite3_column_count(self.handle) };
        assert!(count >= 0);
        count.unsigned_abs()
    }

    fn step(&mut self) -> Result<bool, DatabaseError> {
        assert!(!self.handle.is_null());
        check(Call::Step)?;
        // SAFETY: the statement exists, and its values are still borrowed by the caller.
        match unsafe { sqlite::sqlite3_step(self.handle) } {
            sqlite::SQLITE_ROW => Ok(true),
            sqlite::SQLITE_DONE => Ok(false),
            code => Err(DatabaseError::new(code)),
        }
    }

    fn bind(&mut self, values: &[Value<'_>]) -> Result<(), DatabaseError> {
        assert!(!self.handle.is_null());
        // SAFETY: the statement exists.
        let expected = unsafe { sqlite::sqlite3_bind_parameter_count(self.handle) };
        assert_eq!(limits::size(values.len()), u64::from(expected.unsigned_abs()));
        for (index, value) in values.iter().enumerate() {
            let position = c_int::try_from(index + 1).unwrap_or(c_int::MAX);
            assert!(position <= expected);
            // SAFETY: the statement exists and the position is valid. The bytes stay borrowed
            // until `query` clears them, so SQLite need not copy them.
            let code = unsafe {
                match value {
                    Value::Null => sqlite::sqlite3_bind_null(self.handle, position),
                    Value::Integer(value) => {
                        sqlite::sqlite3_bind_int64(self.handle, position, *value)
                    }
                    Value::Text(text) => sqlite::sqlite3_bind_text64(
                        self.handle,
                        position,
                        text.as_ptr().cast(),
                        limits::size(text.len()),
                        sqlite::SQLITE_STATIC(),
                        sqlite::SQLITE_UTF8 as std::ffi::c_uchar,
                    ),
                    Value::Blob(bytes) => sqlite::sqlite3_bind_blob64(
                        self.handle,
                        position,
                        bytes.as_ptr().cast(),
                        limits::size(bytes.len()),
                        sqlite::SQLITE_STATIC(),
                    ),
                }
            };
            convert(code)?;
        }
        Ok(())
    }
}

impl Drop for Statement {
    fn drop(&mut self) {
        assert!(!self.handle.is_null());
        // SAFETY: the statement exists and is not used afterwards. The result repeats the error
        // of the last step, which is known already.
        unsafe { sqlite::sqlite3_finalize(self.handle) };
    }
}

/// The current row of a statement.
pub struct Row<'a> {
    statement: &'a Statement,
}

impl Row<'_> {
    fn kind(&self, column: u32) -> c_int {
        assert!(column < self.statement.columns());
        let column = column.cast_signed();
        assert!(column >= 0);
        // SAFETY: the statement has a current row, and the column exists.
        let kind = unsafe { sqlite::sqlite3_column_type(self.statement.handle, column) };
        assert!(kind >= sqlite::SQLITE_INTEGER, "the smallest number of a type");
        assert!(kind <= sqlite::SQLITE_NULL, "the largest number of a type");
        kind
    }

    /// An integer, or `None` for NULL.
    #[must_use]
    pub fn integer(&self, column: u32) -> Option<i64> {
        let kind = self.kind(column);
        if kind == sqlite::SQLITE_NULL {
            return None;
        }
        assert_eq!(kind, sqlite::SQLITE_INTEGER);
        assert!(!self.statement.handle.is_null());
        // SAFETY: the statement has a current row, and the column exists.
        let value =
            unsafe { sqlite::sqlite3_column_int64(self.statement.handle, column.cast_signed()) };
        Some(value)
    }

    /// Whether a value is stored as an integer.
    #[must_use]
    pub fn is_integer(&self, column: u32) -> bool {
        self.kind(column) == sqlite::SQLITE_INTEGER
    }

    /// Whether a value is stored as text.
    #[must_use]
    pub fn is_text(&self, column: u32) -> bool {
        self.kind(column) == sqlite::SQLITE_TEXT
    }

    /// The bytes of a text or BLOB, or `None` for NULL.
    #[must_use]
    pub fn bytes(&self, column: u32) -> Option<&[u8]> {
        let kind = self.kind(column);
        if kind == sqlite::SQLITE_NULL {
            return None;
        }
        assert!(matches!(kind, sqlite::SQLITE_TEXT | sqlite::SQLITE_BLOB));
        let column = column.cast_signed();
        // SAFETY: the statement has a current row, and the column exists. The bytes stay valid
        // until the next step, which needs exclusive access to the statement.
        unsafe {
            let bytes = sqlite::sqlite3_column_blob(self.statement.handle, column);
            let length = sqlite::sqlite3_column_bytes(self.statement.handle, column);
            assert!(length >= 0);
            if length == 0 {
                return Some(&[]);
            }
            if bytes.is_null() {
                return Some(&[]);
            }
            let length = limits::index(u64::from(length.unsigned_abs()));
            Some(std::slice::from_raw_parts(bytes.cast::<u8>(), length))
        }
    }
}

fn convert(code: c_int) -> Result<(), DatabaseError> {
    assert!(code >= 0);
    assert!(code != sqlite::SQLITE_ROW);
    if code == sqlite::SQLITE_OK { Ok(()) } else { Err(DatabaseError::new(code)) }
}

fn check(call: Call) -> Result<(), DatabaseError> {
    fault::check(call).map_err(DatabaseError::new)
}

/// Lets every call take as long as it needs. For reading a store in tests.
pub struct Patience;

impl Supervisor for Patience {
    fn is_stop_requested(&self) -> bool {
        false
    }

    fn set_lock_awaited(&self, _awaited: bool) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::files;
    use std::ffi::CString;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// The memory limit applies to all tests of this file together.
    static MEMORY: Mutex<()> = Mutex::new(());

    fn alone() -> MutexGuard<'static, ()> {
        MEMORY.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn database(name: &str) -> (CString, Database) {
        let name = format!("logrun-database-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let path = CString::new(path.into_os_string().into_encoded_bytes()).unwrap();
        files::unlink(&path).unwrap();
        files::create_new(&path).unwrap();
        let monitor = Box::leak(Box::new(Monitor::new(&Patience)));
        let database = Database::open(&path, Access::ReadAndWrite, monitor).unwrap();
        (path, database)
    }

    /// Goal: every kind of value comes back unchanged. Method: store and read one of each,
    /// including empty text and text that is no valid UTF-8.
    #[test]
    fn values_are_stored_exactly() {
        let _alone = alone();
        let (path, database) = database("values");
        database.execute(c"CREATE TABLE t (a ANY, b ANY, c ANY, d ANY) STRICT").unwrap();
        let mut insert = database.prepare(c"INSERT INTO t VALUES (?, ?, ?, ?)").unwrap();
        let values = [
            Value::Integer(i64::MIN),
            Value::text_if_possible(b""),
            Value::text_if_possible(b"a\0b"),
            Value::text_if_possible(b"\xff"),
        ];
        insert.run(&values).unwrap();
        assert_eq!(database.changed_rows(), 1);
        assert_eq!(database.last_row_id(), 1);
        let mut rows = 0;
        let mut select = database.prepare(c"SELECT a, b, c, d, NULL FROM t").unwrap();
        select
            .query(&[], 10, |row| {
                rows += 1;
                assert_eq!(row.integer(0), Some(i64::MIN));
                assert!(row.is_text(1));
                assert_eq!(row.bytes(1), Some(&b""[..]));
                assert!(!row.is_text(2));
                assert_eq!(row.bytes(2), Some(&b"a\0b"[..]));
                assert_eq!(row.bytes(3), Some(&b"\xff"[..]));
                assert_eq!(row.integer(4), None);
            })
            .unwrap();
        assert_eq!(rows, 1);
        files::unlink(&path).unwrap();
    }

    /// Goal: a transaction that is taken back leaves nothing behind. Method: insert and roll back.
    #[test]
    fn transactions_can_be_taken_back() {
        let _alone = alone();
        let (path, database) = database("transactions");
        database.execute(c"CREATE TABLE t (a INTEGER) STRICT").unwrap();
        database.begin().unwrap();
        database.execute(c"INSERT INTO t VALUES (1)").unwrap();
        database.roll_back().unwrap();
        database.roll_back().unwrap();
        let mut count = database.prepare(c"SELECT count(*) FROM t").unwrap();
        assert_eq!(count.query_integer(&[]), Ok(Some(0)));
        files::unlink(&path).unwrap();
    }

    /// Goal: SQLite stays below its memory limit and reports when it would exceed it. Method: ask
    /// for a value just below and just above the limit.
    #[test]
    fn the_memory_limit_is_enforced() {
        let _alone = alone();
        let (path, database) = database("memory");
        let mut length = database.prepare(c"SELECT length(zeroblob(?) || '')").unwrap();
        let below = Value::Integer(limits::signed(limits::DATABASE_MEMORY_BYTES_MAX / 4));
        assert!(length.query_integer(&[below]).is_ok());
        let above = Value::Integer(limits::signed(limits::DATABASE_MEMORY_BYTES_MAX + 1));
        let error = length.query_integer(&[above]).unwrap_err();
        assert_eq!(error.group(), ErrorGroup::Memory);
        assert!(memory_used_bytes() <= limits::DATABASE_MEMORY_BYTES_MAX);
        files::unlink(&path).unwrap();
    }

    fn memory_used_bytes() -> u64 {
        // SAFETY: the function only reads a counter.
        unsafe { sqlite::sqlite3_memory_used() }.unsigned_abs()
    }

    /// Goal: 006/FR-004, FR-020: the largest environment can be stored, and the usual limit applies
    /// again afterwards. Method: store a value of 8 MiB with and without the additional memory,
    /// also as a statement that fails. After each, ask for more than the usual limit.
    #[test]
    fn large_values_get_additional_memory() {
        let _alone = alone();
        let (path, database) = database("large");
        database.execute(c"PRAGMA journal_mode = WAL; PRAGMA cache_size = -2048").unwrap();
        database.execute(c"CREATE TABLE t (a INTEGER PRIMARY KEY, b ANY) STRICT").unwrap();
        let size = limits::ENVIRONMENT_SIZE_BYTES_MAX;
        let text = "x".repeat(limits::index(size));
        let mut insert = database.prepare(c"INSERT INTO t VALUES (?, ?)").unwrap();
        let mut length = database.prepare(c"SELECT length(zeroblob(?) || '')").unwrap();
        let above = [Value::Integer(limits::signed(limits::DATABASE_MEMORY_BYTES_MAX + 1))];
        let error = insert.run(&[Value::Integer(1), Value::Text(&text)]).unwrap_err();
        assert_eq!(error.group(), ErrorGroup::Memory);
        for (value, is_new) in [(Value::Text(&text), true), (Value::Blob(text.as_bytes()), false)] {
            let result = insert.run_with_large_value(&[Value::Integer(1), value], size);
            assert_eq!(result.is_ok(), is_new, "{result:?}");
            assert!(memory_used_bytes() < limits::DATABASE_MEMORY_BYTES_MAX);
            let error = length.query_integer(&above).unwrap_err();
            assert_eq!(error.group(), ErrorGroup::Memory);
        }
        // Unlike `length`, this does not have to load the text.
        let mut stored = database.prepare(c"SELECT sum(octet_length(b)) FROM t").unwrap();
        assert_eq!(stored.query_integer(&[]), Ok(Some(limits::signed(size))));
        files::unlink(&path).unwrap();
    }

    /// Goal: waiting for a lock ends after 60 seconds. Method: pretend to have waited for a little
    /// less and for exactly that time.
    #[test]
    fn waiting_for_a_lock_ends_after_a_minute() {
        let limit = Duration::from_millis(limits::LOCK_WAIT_MS_MAX);
        for (waited, expected) in [(limit - Duration::from_secs(1), true), (limit, false)] {
            let mut monitor = Monitor::new(&Patience);
            assert!(monitor.wait_for_lock(0), "a new wait begins");
            monitor.waiting_since_us = AtomicU64::new(0);
            monitor.created = Instant::now().checked_sub(waited).unwrap();
            assert_eq!(monitor.wait_for_lock(1), expected, "{waited:?}");
        }
    }

    /// Goal: every result code leads to the right message. Method: check one code of each group.
    #[test]
    fn result_codes_are_grouped() {
        let cases = [
            (sqlite::SQLITE_BUSY_SNAPSHOT, ErrorGroup::Busy),
            (sqlite::SQLITE_FULL, ErrorGroup::Full),
            (sqlite::SQLITE_CORRUPT, ErrorGroup::Damaged),
            (sqlite::SQLITE_NOTADB, ErrorGroup::Damaged),
            (sqlite::SQLITE_CANTOPEN, ErrorGroup::Unreadable),
            (sqlite::SQLITE_READONLY, ErrorGroup::Unreadable),
            (sqlite::SQLITE_IOERR_FSYNC, ErrorGroup::Sync),
            (sqlite::SQLITE_IOERR_NOMEM, ErrorGroup::Memory),
            (sqlite::SQLITE_INTERRUPT, ErrorGroup::Interrupted),
            (sqlite::SQLITE_IOERR_WRITE, ErrorGroup::Other),
        ];
        for (code, group) in cases {
            assert_eq!(DatabaseError::new(code).group(), group, "code {code}");
        }
        assert!(DatabaseError::new(sqlite::SQLITE_FULL).to_string().contains("full"));
    }
}
