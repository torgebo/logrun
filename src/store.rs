//! The store: creating and checking it, writing records, and keeping it within its size limit.
//! `contracts/store.sql` is the layout, and `data-model.md` explains the rules.

use crate::environment::{Environment, TooLarge};
use crate::git::GitInformation;
use crate::limits::{self, signed};
use crate::outcome::Outcome;
use crate::platform::database::{Access, Database, DatabaseError, ErrorGroup, Monitor};
use crate::platform::database::{Statement, Value};
use crate::platform::files::Identity;
use crate::platform::locks::LockFile;
use crate::platform::{SystemError, files, system};
use crate::queue::Finish;
use crate::report::{Problem, Step, Text};
use std::ffi::{CStr, CString};
use std::time::{SystemTime, UNIX_EPOCH};

/// Layout of a new store, identical to `contracts/store.sql`.
pub const LAYOUT: &str = include_str!("store.sql");

const LAYOUT_COMMAND: &CStr =
    match CStr::from_bytes_with_nul(concat!(include_str!("store.sql"), "\0").as_bytes()) {
        Ok(layout) => layout,
        Err(_) => panic!("the layout contains no zero bytes"),
    };

/// The end of the layout, for stores of versions that recorded no Git information or environment.
/// It creates only what is missing. The layout version stays the same, because those versions can
/// go on using the store (004/R6, 006/R2).
const LATER_TABLES_COMMAND: &CStr = {
    let start = b"CREATE TABLE IF NOT EXISTS run_git ";
    let mut rest = LAYOUT_COMMAND.to_bytes_with_nul();
    while !begins_with(rest, start) {
        assert!(rest.len() > start.len(), "the layout contains the table");
        rest = rest.split_at(1).1;
    }
    match CStr::from_bytes_with_nul(rest) {
        Ok(tables) => tables,
        Err(_) => panic!("the layout contains no zero bytes"),
    }
};

/// Usable in constants, unlike the function of the standard library.
const fn begins_with(text: &[u8], start: &[u8]) -> bool {
    if text.len() < start.len() {
        return false;
    }
    let mut index = 0;
    while index < start.len() {
        if text[index] != start[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// "LOGR" in ASCII.
const APPLICATION_ID: u32 = u32::from_be_bytes(*b"LOGR");
const LAYOUT_VERSION: u32 = 1;

const FILE_HEADER_SIZE: usize = 100;
const FILE_MAGIC: &[u8] = b"SQLite format 3\0";

/// Every option that affects safety, durability or limits, whatever the library's defaults are.
/// Automatic checkpoints are off, because the connection's own commit callback replaces them.
const OPTIONS: &CStr = c"
    PRAGMA synchronous = NORMAL;
    PRAGMA journal_size_limit = 4194304;
    PRAGMA cache_size = -2048;
    PRAGMA mmap_size = 0;
    PRAGMA temp_store = MEMORY;
    PRAGMA foreign_keys = ON;
";
const _: () = assert!(limits::LOG_SIZE_BYTES_IDLE_MAX == 4_194_304, "journal_size_limit");
const _: () = assert!(limits::DATABASE_CACHE_KIB == 2_048, "cache_size");
const _: () = assert!(limits::DATABASE_PAGE_SIZE_BYTES == 16_384, "page_size in store.sql");

/// Size of the database file, including changes that are still in the log.
const PAGES: &CStr = c"PRAGMA page_count";
/// Pages of the file that new output can use.
const FREE_PAGES: &CStr = c"PRAGMA freelist_count";

/// Moves at most 64 pages, which is 1 MiB.
const SHRINK: &CStr = c"PRAGMA incremental_vacuum(64)";
const _: () = assert!(limits::SHRINK_STEP_BYTES == 64 * limits::DATABASE_PAGE_SIZE_BYTES);

/// Names of all files that belong to a store. Prepared during startup.
pub struct StoreFiles {
    path: CString,
    log: CString,
    shared_memory: CString,
    lock: CString,
    /// Where a new store is built before it gets its final name.
    temporary: CString,
    /// Directories above the store, starting at the top.
    directories: Vec<CString>,
}

impl StoreFiles {
    #[must_use]
    pub fn new(path: &CStr) -> Self {
        let bytes = path.to_bytes();
        assert!(bytes.starts_with(b"/"));
        assert!(!bytes.ends_with(b"/"));
        let with_ending = |ending: &str| {
            let name = CString::new([bytes, ending.as_bytes()].concat());
            assert!(name.is_ok(), "neither part contains a zero byte");
            name.unwrap_or_default()
        };
        let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        // The time tells runs apart that have the same process ID in different containers.
        let unique = format!(".new-{}-{}", std::process::id(), since_epoch.as_nanos());
        let slashes = bytes.iter().enumerate().filter(|(_, byte)| **byte == b'/');
        let ends = slashes.map(|(position, _)| position).filter(|position| *position > 0);
        let directories: Vec<_> = ends.filter_map(|end| CString::new(&bytes[..end]).ok()).collect();
        assert!(directories.iter().all(|directory| bytes.starts_with(directory.to_bytes())));
        Self {
            path: path.to_owned(),
            log: with_ending("-wal"),
            shared_memory: with_ending("-shm"),
            lock: with_ending("-lock"),
            temporary: with_ending(&unique),
            directories,
        }
    }

    /// The directory that holds the store.
    fn directory(&self) -> &CStr {
        assert!(!self.path.is_empty());
        assert!(self.path.to_bytes().starts_with(b"/"));
        self.directories.last().map_or(c"/", CString::as_c_str)
    }

    /// The database file that has the name of the store now.
    fn identity(&self) -> Result<Option<Identity>, Problem> {
        assert!(!self.path.is_empty());
        files::identity(&self.path).map_err(|error| Problem::System(Step::OpenStore, error))
    }

    /// Space that the store takes on disk.
    fn size_bytes(&self) -> Result<u64, SystemError> {
        let mut total = 0;
        for path in [&self.path, &self.log, &self.shared_memory, &self.lock] {
            total += files::size(path)?;
        }
        assert!(total <= i64::MAX as u64);
        Ok(total)
    }
}

/// What is known about a run when it starts.
pub struct RunStart {
    /// Name and arguments as given to the tool.
    pub command: &'static [&'static CStr],
    pub program_path: Option<Vec<u8>>,
    pub working_directory: Option<Vec<u8>>,
    pub started_at_us: i64,
    pub git: GitInformation,
    /// `None` if the user has not asked for it.
    pub environment: Option<Result<Environment, TooLarge>>,
}

/// One row of `run_output`.
pub struct Row<'a> {
    pub stream: usize,
    pub offset: u64,
    pub order: u64,
    pub arrived_us: u64,
    pub bytes: &'a [u8],
}

/// Final state of a record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recording {
    Complete,
    Cut,
}

/// The open store. Fields are dropped in this order: statements have to go before the connection,
/// and the lock of the run is given up last.
pub struct Store {
    read_version: Statement,
    save_row: Statement,
    save_sizes: Statement,
    delete_rows: Statement,
    database: Database,
    monitor: &'static Monitor,
    files: StoreFiles,
    /// The database file that is open.
    identity: Option<Identity>,
    locks: LockFile,
}

/// Checks what kind of database file this is.
fn check_layout(application_id: u32, version: u32) -> Result<(), Problem> {
    if application_id != APPLICATION_ID {
        return Err(Problem::NotAStore);
    }
    if version != LAYOUT_VERSION {
        return Err(Problem::UnknownVersion(version));
    }
    assert!(version > 0);
    assert!(application_id > 0);
    Ok(())
}

/// Checks a file without letting the database touch it, because opening a foreign file could
/// already change it (FR-023). Returns whether the file exists.
fn check_file(files: &StoreFiles) -> Result<bool, Problem> {
    let mut header = [0_u8; FILE_HEADER_SIZE];
    let length = files::read_beginning(&files.path, &mut header)
        .map_err(|error| Problem::System(Step::OpenStore, error))?;
    let Some(length) = length else {
        return Ok(false);
    };
    if length < limits::size(FILE_HEADER_SIZE) {
        return Err(Problem::NotAStore);
    }
    if !header.starts_with(FILE_MAGIC) {
        return Err(Problem::NotAStore);
    }
    let field = |start: usize| {
        u32::from_be_bytes([header[start], header[start + 1], header[start + 2], header[start + 3]])
    };
    assert_eq!(length, limits::size(FILE_HEADER_SIZE));
    const { assert!(FILE_MAGIC.len() < FILE_HEADER_SIZE) };
    check_layout(field(68), field(60))?;
    Ok(true)
}

/// Creates missing directories, each of which has to survive a power failure.
fn create_directories(files: &StoreFiles) -> Result<(), Problem> {
    let problem = |error| Problem::System(Step::CreateDirectory, error);
    let mut parent = c"/";
    for directory in &files.directories {
        assert!(directory.to_bytes().starts_with(b"/"));
        assert!(directory.to_bytes().len() >= parent.to_bytes().len());
        if files::create_directory(directory).map_err(problem)? {
            files::sync(parent).map_err(problem)?;
        }
        parent = directory;
    }
    Ok(())
}

/// Builds a new store under a temporary name, so that other runs never see an unfinished one (R8).
fn create(files: &StoreFiles, monitor: &'static Monitor) -> Result<(), Problem> {
    let problem = |error| Problem::System(Step::CreateStore, error);
    assert!(files.temporary != files.path);
    assert!(files.temporary.to_bytes().starts_with(files.path.to_bytes()), "links need one disk");
    create_directories(files)?;
    files::create_new(&files.temporary).map_err(problem)?;
    let result = build(files, monitor).and_then(|()| {
        // If the name is taken, another run was first, and its store is as good as this one.
        files::link(&files.temporary, &files.path).map_err(problem)
    });
    let removed = files::unlink(&files.temporary).map_err(problem);
    let is_new = result?;
    removed?;
    if is_new {
        files::sync(files.directory()).map_err(problem)?;
    }
    Ok(())
}

fn build(files: &StoreFiles, monitor: &'static Monitor) -> Result<(), Problem> {
    let database = Database::open(&files.temporary, Access::ReadAndWrite, monitor)?;
    // The file is saved to disk once, after it is complete, and before it gets its name.
    database.execute(c"PRAGMA synchronous = OFF")?;
    database.execute(LAYOUT_COMMAND)?;
    const { assert!(LAYOUT_COMMAND.count_bytes() == LAYOUT.len()) };
    assert!(!database.is_in_transaction());
    drop(database);
    files::sync(&files.temporary).map_err(|error| Problem::System(Step::CreateStore, error))
}

/// Adds the tables that a store of an earlier version lacks. If several runs do so at the same
/// time, the first one adds them and the others find them there. The time does not depend on the
/// number of runs in the store (004/FR-013, 006/FR-017).
fn add_later_tables(database: &Database, read_version: &mut Statement) -> Result<(), Problem> {
    assert!(!database.is_in_transaction());
    if has_later_tables(database)? {
        return Ok(());
    }
    database.begin()?;
    // Both may have changed while this run waited for its turn. After an error, the connection is
    // closed, which takes the transaction back.
    check_layout(APPLICATION_ID, unsigned(read_version)?)?;
    database.execute(LATER_TABLES_COMMAND)?;
    database.commit()?;
    assert!(!database.is_in_transaction());
    Ok(())
}

fn has_later_tables(database: &Database) -> Result<bool, Problem> {
    let count = c"SELECT count(*) FROM sqlite_schema
        WHERE type = 'table' AND name IN ('run_git', 'run_environment')";
    let count = unsigned(&mut database.prepare(count)?)?;
    assert!(count <= 2, "names of tables are unique");
    Ok(count == 2)
}

impl Store {
    /// Opens the store and creates it first if there is none.
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be used. A file of another program or a newer version is left
    /// untouched.
    pub fn open(files: StoreFiles, monitor: &'static Monitor) -> Result<Self, Problem> {
        if !check_file(&files)? {
            create(&files, monitor)?;
            // The name may have been taken by a file of another program meanwhile.
            if !check_file(&files)? {
                return Err(Problem::Altered);
            }
        }
        let database = Database::open(&files.path, Access::ReadAndWrite, monitor)?;
        let identity = files.identity()?;
        database.keep_log_on_close()?;
        database.execute(OPTIONS)?;
        // Changes that are still in the write-ahead log do not show in the file yet.
        let mut read_version = database.prepare(c"PRAGMA user_version")?;
        let mut read_application = database.prepare(c"PRAGMA application_id")?;
        check_layout(unsigned(&mut read_application)?, unsigned(&mut read_version)?)?;
        add_later_tables(&database, &mut read_version)?;
        let locks =
            LockFile::open(&files.lock).map_err(|error| Problem::System(Step::LockRun, error))?;
        let save_row = database.prepare(
            c"INSERT INTO run_output
                (run_id, stream, offset_bytes, arrival_order, arrived_us, bytes)
              VALUES (?, ?, ?, ?, ?, ?)
              ON CONFLICT (run_id, stream, offset_bytes) DO UPDATE SET bytes = excluded.bytes",
        )?;
        let save_sizes = database.prepare(
            c"UPDATE runs SET stdout_size_bytes = ?, stdout_gap_bytes = ?,
                              stderr_size_bytes = ?, stderr_gap_bytes = ?
              WHERE run_id = ? AND recording = 'unfinished'",
        )?;
        let delete_rows = database.prepare(
            c"DELETE FROM run_output
              WHERE run_id = ? AND stream = ? AND offset_bytes >= ? AND offset_bytes < ?",
        )?;
        assert!(!database.is_in_transaction());
        Ok(Self {
            database,
            monitor,
            files,
            identity,
            locks,
            read_version,
            save_row,
            save_sizes,
            delete_rows,
        })
    }

    /// Starts a transaction, unless a newer version of the tool has changed the layout meanwhile.
    ///
    /// # Errors
    ///
    /// Fails if the store is locked for too long or has another version.
    pub fn begin(&mut self) -> Result<(), Problem> {
        self.database.begin()?;
        check_layout(APPLICATION_ID, unsigned(&mut self.read_version)?)?;
        assert!(self.database.is_in_transaction());
        Ok(())
    }

    /// # Errors
    ///
    /// Fails if the changes could not be written.
    pub fn commit(&mut self) -> Result<(), Problem> {
        assert!(self.database.is_in_transaction());
        self.database.commit()?;
        assert!(!self.database.is_in_transaction());
        Ok(())
    }

    /// Creates the record of a run and marks the run as in progress. Both take effect together, so
    /// no other run can mistake it for the record of a tool that died (R10).
    ///
    /// # Errors
    ///
    /// Fails if the record cannot be written.
    pub fn create_run(&mut self, start: &RunStart) -> Result<u64, Problem> {
        assert!(!start.command.is_empty());
        let environment = match &start.environment {
            None => None,
            Some(Ok(environment)) => Some(environment),
            Some(Err(TooLarge)) => return Err(Problem::EnvironmentTooLarge),
        };
        self.begin()?;
        self.database
            .prepare(
                c"INSERT INTO runs
                    (command, program_path, working_directory, started_at_us, recording)
                  VALUES (?, ?, ?, ?, 'unfinished')",
            )?
            .run(&[
                Value::text_if_possible(start.command[0].to_bytes()),
                start.program_path.as_deref().map_or(Value::Null, Value::text_if_possible),
                start.working_directory.as_deref().map_or(Value::Null, Value::text_if_possible),
                Value::Integer(start.started_at_us),
            ])?;
        assert!(self.database.is_in_transaction());
        let run_id = self.database.last_row_id();
        let mut insert = self
            .database
            .prepare(c"INSERT INTO run_arguments (run_id, position, value) VALUES (?, ?, ?)")?;
        for (position, argument) in start.command.iter().enumerate().skip(1) {
            insert.run(&[
                Value::Integer(signed(run_id)),
                Value::Integer(signed(limits::size(position))),
                Value::text_if_possible(argument.to_bytes()),
            ])?;
        }
        self.save_git_information(run_id, &start.git)?;
        if let Some(environment) = environment {
            self.save_environment(run_id, environment)?;
        }
        self.locks.hold(run_id).map_err(|error| Problem::System(Step::LockRun, error))?;
        self.commit()?;
        Ok(run_id)
    }

    fn save_git_information(&mut self, run_id: u64, git: &GitInformation) -> Result<(), Problem> {
        git.check();
        assert!(run_id > 0);
        assert!(self.database.is_in_transaction());
        let known =
            |fact: Option<bool>| fact.map_or(Value::Null, |fact| Value::Integer(fact.into()));
        self.database
            .prepare(
                c"INSERT INTO run_git (run_id, lookup, problem, commit_id, modified, untracked)
                  VALUES (?, ?, ?, ?, ?, ?)",
            )?
            .run(&[
                Value::Integer(signed(run_id)),
                Value::Text(git.lookup.name()),
                git.problem.map_or(Value::Null, |problem| Value::Text(problem.text())),
                git.commit.as_ref().map_or(Value::Null, |commit| Value::Text(commit.as_str())),
                known(git.modified),
                known(git.untracked),
            ])?;
        self.expect_changed_rows(1)
    }

    fn save_environment(&mut self, run_id: u64, environment: &Environment) -> Result<(), Problem> {
        assert!(run_id > 0);
        assert!(self.database.is_in_transaction(), "it appears together with its run");
        let values = [Value::Integer(signed(run_id)), environment.value()];
        self.database
            .prepare(c"INSERT INTO run_environment (run_id, variables) VALUES (?, ?)")?
            .run_with_large_value(&values, environment.size_bytes())?;
        self.expect_changed_rows(1)
    }

    /// Adds a segment of output, or replaces its bytes if it has been saved before.
    ///
    /// # Errors
    ///
    /// Fails if the segment cannot be written.
    pub fn save_row(&mut self, run_id: u64, row: &Row<'_>) -> Result<(), Problem> {
        assert!(run_id > 0);
        assert!(self.database.is_in_transaction());
        assert!(!row.bytes.is_empty());
        assert!(limits::size(row.bytes.len()) <= limits::SEGMENT_SIZE_BYTES_MAX);
        self.save_row.run(&[
            Value::Integer(signed(run_id)),
            stream_number(row.stream),
            Value::Integer(signed(row.offset)),
            Value::Integer(signed(row.order)),
            Value::Integer(signed(row.arrived_us)),
            Value::Blob(row.bytes),
        ])?;
        self.expect_changed_rows(1)
    }

    /// Records the sizes of an unfinished run.
    ///
    /// # Errors
    ///
    /// Fails if the record cannot be written or is gone.
    pub fn save_sizes(
        &mut self,
        run_id: u64,
        sizes: [u64; limits::STREAMS],
        gaps: [u64; limits::STREAMS],
    ) -> Result<(), Problem> {
        assert!(run_id > 0);
        assert!(self.database.is_in_transaction());
        assert!(gaps[0] <= sizes[0]);
        assert!(gaps[1] <= sizes[1]);
        self.save_sizes.run(&[
            Value::Integer(signed(sizes[0])),
            Value::Integer(signed(gaps[0])),
            Value::Integer(signed(sizes[1])),
            Value::Integer(signed(gaps[1])),
            Value::Integer(signed(run_id)),
        ])?;
        self.expect_changed_rows(1)
    }

    /// Deletes the segments of a stream that start in the given range.
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be written.
    pub fn delete_rows(
        &mut self,
        run_id: u64,
        stream: usize,
        range: std::ops::Range<u64>,
    ) -> Result<(), Problem> {
        assert!(range.start <= range.end);
        assert!(self.database.is_in_transaction());
        self.delete_rows.run(&[
            Value::Integer(signed(run_id)),
            stream_number(stream),
            Value::Integer(signed(range.start)),
            Value::Integer(signed(range.end)),
        ])?;
        Ok(())
    }

    /// Cuts off the beginning of the segment at `offset`, so that it starts at `start`.
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be written or the segment is gone.
    pub fn trim_row(
        &mut self,
        run_id: u64,
        stream: usize,
        offset: u64,
        start: u64,
    ) -> Result<(), Problem> {
        assert!(run_id > 0);
        assert!(self.database.is_in_transaction());
        assert!(offset < start);
        assert!(start - offset < limits::SEGMENT_SIZE_BYTES_MAX);
        let removed = signed(start - offset);
        self.database
            .prepare(
                c"UPDATE run_output
                  SET offset_bytes = offset_bytes + ?1, arrival_order = arrival_order + ?1,
                      bytes = substr(bytes, ?1 + 1)
                  WHERE run_id = ?2 AND stream = ?3 AND offset_bytes = ?4",
            )?
            .run(&[
                Value::Integer(removed),
                Value::Integer(signed(run_id)),
                stream_number(stream),
                Value::Integer(signed(offset)),
            ])?;
        self.expect_changed_rows(1)
    }

    /// Bytes stored of one stream, read back from the store.
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be read.
    pub fn stored_size(&mut self, run_id: u64, stream: usize) -> Result<u64, Problem> {
        assert!(run_id > 0);
        let mut sum = self.database.prepare(
            c"SELECT coalesce(sum(length(bytes)), 0) FROM run_output
              WHERE run_id = ? AND stream = ?",
        )?;
        let size = sum.query_integer(&[Value::Integer(signed(run_id)), stream_number(stream)])?;
        assert!(size.is_some(), "a sum is always returned");
        let size = size.unwrap_or(0);
        assert!(size >= 0);
        Ok(size.unsigned_abs())
    }

    /// Completes the record.
    ///
    /// # Errors
    ///
    /// Fails if the record cannot be written or is gone.
    pub fn finish_run(
        &mut self,
        run_id: u64,
        finish: &Finish,
        recording: Recording,
    ) -> Result<(), Problem> {
        assert!(self.database.is_in_transaction());
        let has_gap = finish.gaps.iter().any(|gap| *gap > 0);
        assert_eq!(has_gap, recording == Recording::Cut);
        // A deleted file can still be written, but nobody would find the record.
        if self.files.identity()? != self.identity {
            return Err(Problem::Altered);
        }
        self.save_sizes(run_id, finish.sizes, finish.gaps)?;
        let recording = match recording {
            Recording::Complete => "complete",
            Recording::Cut => "cut",
        };
        if finish.duration_us.is_none() {
            assert_eq!(finish.sizes, [0, 0], "a command that did not start writes nothing");
        }
        self.save_outcome(run_id, recording, Some(finish))
    }

    /// Marks a record as incomplete. Keeps an outcome that is stored already.
    ///
    /// # Errors
    ///
    /// Fails if the record cannot be written or is gone.
    pub fn mark_incomplete(&mut self, run_id: u64, finish: Option<&Finish>) -> Result<(), Problem> {
        assert!(run_id > 0);
        assert!(!self.database.is_in_transaction());
        self.begin()?;
        self.save_outcome(run_id, "incomplete", finish)?;
        self.commit()
    }

    fn save_outcome(
        &mut self,
        run_id: u64,
        recording: &str,
        finish: Option<&Finish>,
    ) -> Result<(), Problem> {
        assert!(run_id > 0);
        assert!(["complete", "cut", "incomplete"].contains(&recording));
        assert!(self.database.is_in_transaction());
        let text;
        let [outcome, code, signal, name, error] = match finish.map(|finish| finish.outcome) {
            None => [Value::Null; 5],
            Some(Outcome::Exited(code)) => {
                let code = Value::Integer(i64::from(code));
                [Value::Text("exited"), code, Value::Null, Value::Null, Value::Null]
            }
            Some(Outcome::Killed(signal)) => {
                let name = Value::Text(system::signal_name(signal));
                let signal = Value::Integer(i64::from(signal));
                [Value::Text("killed"), Value::Null, signal, name, Value::Null]
            }
            Some(Outcome::NotStarted(error)) => {
                text = Text::<256>::of(format_args!("{error}"));
                let code = Value::Integer(i64::from(error.status()));
                let error = Value::Text(text.as_str());
                [Value::Text("not_started"), code, Value::Null, Value::Null, error]
            }
        };
        let duration = finish.and_then(|finish| finish.duration_us);
        let duration = duration.map_or(Value::Null, |duration| Value::Integer(signed(duration)));
        self.database
            .prepare(
                c"UPDATE runs SET recording = ?, outcome = coalesce(?, outcome),
                    exit_code = coalesce(?, exit_code), signal_number = coalesce(?, signal_number),
                    signal_name = coalesce(?, signal_name),
                    start_error = coalesce(?, start_error), duration_us = coalesce(?, duration_us)
                  WHERE run_id = ?",
            )?
            .run(&[
                Value::Text(recording),
                outcome,
                code,
                signal,
                name,
                error,
                duration,
                Value::Integer(signed(run_id)),
            ])?;
        self.expect_changed_rows(1)
    }

    /// Fails if the last statement did not find the row that belongs to this run.
    fn expect_changed_rows(&self, expected: u64) -> Result<(), Problem> {
        assert!(expected > 0);
        let changed = self.database.changed_rows();
        assert!(changed <= expected, "rows are addressed by their keys");
        if changed == expected { Ok(()) } else { Err(Problem::Altered) }
    }

    /// Takes back the open transaction, if there is one.
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be used any more.
    pub fn roll_back(&mut self) -> Result<(), Problem> {
        self.database.roll_back()?;
        assert!(!self.database.is_in_transaction());
        Ok(())
    }

    /// Size of the write-ahead log after the last commit of this run.
    #[must_use]
    pub fn log_size_bytes(&self) -> u64 {
        assert!(!self.database.is_in_transaction());
        self.monitor.log_size_bytes()
    }

    /// Copies the write-ahead log into the database file. If another program prevents that, the
    /// next run or the next pause takes care of it.
    ///
    /// # Errors
    ///
    /// Fails if the disk reports a problem.
    pub fn merge_log(&mut self) -> Result<(), Problem> {
        assert!(!self.database.is_in_transaction());
        ignore_busy(self.database.checkpoint(false))
    }

    /// Cuts the write-ahead log to size 0 after merging it, unless another program uses it.
    fn empty_log(&mut self) -> Result<(), Problem> {
        assert!(!self.database.is_in_transaction());
        self.merge_log()?;
        // Waiting would delay the end of the command only to save space.
        self.monitor.set_single_try(true);
        let result = ignore_busy(self.database.checkpoint(true));
        self.monitor.set_single_try(false);
        assert!(!self.database.is_in_transaction());
        result
    }

    /// Cleans up after a run (R11): merges the log if that is quick or urgent, and deletes the
    /// oldest runs until the store is within its limit, with some space to spare for the next run.
    ///
    /// # Errors
    ///
    /// Fails if the disk reports a problem or `is_stopped` ends the work.
    pub fn tidy(
        &mut self,
        size_bytes_max: Option<u64>,
        is_stopped: &dyn Fn() -> bool,
    ) -> Result<(), Problem> {
        assert!(!self.database.is_in_transaction());
        if is_merged_at_the_end(self.log_size_bytes()) {
            self.empty_log()?;
        }
        let Some(size_bytes_max) = size_bytes_max else {
            return Ok(());
        };
        assert!(size_bytes_max >= limits::STORE_SIZE_MIB_SPARE * limits::MEBIBYTE);
        let shared_memory = files::size(&self.files.shared_memory)
            .map_err(|error| Problem::System(Step::OpenStore, error))?;
        let share = size_bytes_max / limits::STORE_SIZE_SHARE_SPARE;
        let reserved = share.min(limits::LOG_SIZE_BYTES_BUSY_MAX) + shared_memory;
        let file_max = size_bytes_max.saturating_sub(reserved);
        let used_max = file_max.saturating_sub(share.min(limits::FREE_SIZE_BYTES_MAX));
        assert!(used_max <= file_max);
        self.delete_oldest_runs(used_max / limits::DATABASE_PAGE_SIZE_BYTES, is_stopped)?;
        self.shrink(file_max / limits::DATABASE_PAGE_SIZE_BYTES, is_stopped)?;
        if self.size_bytes()? > size_bytes_max {
            self.empty_log()?;
        }
        Ok(())
    }

    fn size_bytes(&self) -> Result<u64, Problem> {
        assert!(self.identity.is_some(), "the store was found when it was opened");
        self.files.size_bytes().map_err(|error| Problem::System(Step::OpenStore, error))
    }

    fn count(&self, pragma: &CStr) -> Result<u64, Problem> {
        assert!(pragma.to_bytes().starts_with(b"PRAGMA"));
        assert!(!pragma.to_bytes().contains(&b'='), "counting changes nothing");
        Ok(u64::from(unsigned(&mut self.database.prepare(pragma)?)?))
    }

    fn delete_oldest_runs(
        &mut self,
        pages_max: u64,
        is_stopped: &dyn Fn() -> bool,
    ) -> Result<(), Problem> {
        let mut find = self
            .database
            .prepare(c"SELECT run_id FROM runs WHERE run_id > ? ORDER BY run_id LIMIT 1")?;
        assert!(!self.database.is_in_transaction());
        let mut previous = 0;
        for _ in 0..limits::DELETED_RUNS_MAX {
            let free = self.count(FREE_PAGES)?;
            let used = self.count(PAGES)?.saturating_sub(free);
            if used <= pages_max {
                return Ok(());
            }
            if is_stopped() {
                return Ok(());
            }
            self.begin()?;
            let oldest = self.find_deletable_run(&mut find, previous)?;
            if let Some(run_id) = oldest {
                assert!(run_id > previous);
                self.delete_run(run_id)?;
                previous = run_id;
            }
            self.commit()?;
            if oldest.is_none() {
                return Ok(());
            }
            if self.log_size_bytes() > limits::LOG_SIZE_BYTES_BUSY_MAX {
                self.merge_log()?;
            }
        }
        Ok(())
    }

    /// The oldest run after `previous` that is not in progress. Runs whose tool died are included.
    fn find_deletable_run(
        &self,
        find: &mut Statement,
        previous: u64,
    ) -> Result<Option<u64>, Problem> {
        assert!(self.database.is_in_transaction(), "no run may start or end meanwhile");
        let mut previous = previous;
        for _ in 0..limits::SKIPPED_RUNS_MAX {
            let Some(run_id) = find.query_integer(&[Value::Integer(signed(previous))])? else {
                return Ok(None);
            };
            assert!(run_id > 0);
            let run_id = run_id.unsigned_abs();
            assert!(run_id > previous, "the search goes from old to new");
            let is_in_progress = self
                .locks
                .is_held(run_id)
                .map_err(|error| Problem::System(Step::LockRun, error))?;
            if !is_in_progress {
                return Ok(Some(run_id));
            }
            previous = run_id;
        }
        Ok(None)
    }

    fn delete_run(&mut self, run_id: u64) -> Result<(), Problem> {
        assert!(run_id > 0);
        assert!(self.database.is_in_transaction());
        for statement in [
            c"DELETE FROM run_output WHERE run_id = ?",
            c"DELETE FROM run_arguments WHERE run_id = ?",
            c"DELETE FROM runs WHERE run_id = ?",
        ] {
            self.database.prepare(statement)?.run(&[Value::Integer(signed(run_id))])?;
        }
        self.expect_changed_rows(1)
    }

    /// Gives free pages back to the file system until the file is small enough. Does so in small
    /// steps, so that other runs can write in between.
    fn shrink(&mut self, pages_max: u64, is_stopped: &dyn Fn() -> bool) -> Result<(), Problem> {
        assert!(!self.database.is_in_transaction());
        let excess = self.count(PAGES)?.saturating_sub(pages_max);
        let pages_per_step = limits::SHRINK_STEP_BYTES / limits::DATABASE_PAGE_SIZE_BYTES;
        let steps_max = excess.div_ceil(pages_per_step);
        assert!(steps_max <= u64::from(u32::MAX));
        for _ in 0..steps_max {
            if is_stopped() {
                break;
            }
            if self.count(FREE_PAGES)? == 0 {
                break;
            }
            self.database.prepare(SHRINK)?.run(&[])?;
            if self.log_size_bytes() > limits::LOG_SIZE_BYTES_EASY_MAX {
                self.merge_log()?;
            }
        }
        if steps_max > 0 {
            // The file itself becomes smaller only when the log is merged.
            self.empty_log()?;
        }
        assert!(!self.database.is_in_transaction());
        Ok(())
    }
}

/// Whether the end of a run has to wait until a log of this size is merged. Everything between the
/// two cases is left to a run that has a pause, because merging takes time.
fn is_merged_at_the_end(log_size: u64) -> bool {
    const { assert!(limits::LOG_SIZE_BYTES_IDLE_MAX < limits::LOG_SIZE_BYTES_EASY_MAX) };
    const { assert!(limits::LOG_SIZE_BYTES_EASY_MAX < limits::LOG_SIZE_BYTES_BUSY_MAX) };
    let is_worthwhile = log_size > limits::LOG_SIZE_BYTES_IDLE_MAX;
    let is_quick = log_size <= limits::LOG_SIZE_BYTES_EASY_MAX;
    let is_urgent = log_size > limits::LOG_SIZE_BYTES_BUSY_MAX;
    (is_worthwhile && is_quick) || is_urgent
}

fn unsigned(statement: &mut Statement) -> Result<u32, DatabaseError> {
    let value = statement.query_integer(&[])?;
    assert!(value.is_some(), "the statement returns one row");
    let value = u32::try_from(value.unwrap_or(0));
    assert!(value.is_ok(), "the file format has 32 bits for these values");
    Ok(value.unwrap_or(0))
}

/// The number of a stream in the store: 1 for stdout, 2 for stderr.
fn stream_number(stream: usize) -> Value<'static> {
    assert!(stream < limits::STREAMS);
    let number = signed(limits::size(stream)) + 1;
    assert!(matches!(number, 1 | 2));
    Value::Integer(number)
}

fn ignore_busy(result: Result<(), DatabaseError>) -> Result<(), Problem> {
    match result {
        Err(error) if error.group() == ErrorGroup::Busy => {
            assert!(error.code > 0);
            Ok(())
        }
        result => Ok(result?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: the end of a run waits only for a small log or a very large one. Method: ask about
    /// sizes at and just above each limit.
    #[test]
    fn logs_are_merged_at_the_end_if_small_or_very_large() {
        for (limit, at, above) in [
            (limits::LOG_SIZE_BYTES_IDLE_MAX, false, true),
            (limits::LOG_SIZE_BYTES_EASY_MAX, true, false),
            (limits::LOG_SIZE_BYTES_BUSY_MAX, false, true),
        ] {
            assert_eq!(is_merged_at_the_end(limit), at, "{limit}");
            assert_eq!(is_merged_at_the_end(limit + 1), above, "{limit} + 1");
        }
    }
}
