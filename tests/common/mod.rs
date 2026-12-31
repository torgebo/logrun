//! What the integration tests share: a private store, runs with and without the tool, and a user
//! at a terminal. System calls go through the platform layer, so no test needs `unsafe`.

// Each test file is a program of its own and uses only a part of this one.
#![allow(dead_code)]

use logrun::platform::command::send_signal;
use logrun::platform::database::{Access, Database, Monitor, Patience, Row, Value};
use logrun::platform::descriptors::{ReadOutcome, read, write};
use logrun::platform::terminal::{Modes, PseudoTerminal, WindowSize};
use logrun::platform::wait::{Interest, readiness_within};
use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// The program under test. Usually Cargo has just built it, with the same features as the tests. If
/// `LOGRUN_TEST_PROGRAM` was set while the tests were built, it is that finished file instead. A
/// release is tested in this way with exactly the files that are published.
pub const LOGRUN: &str = match option_env!("LOGRUN_TEST_PROGRAM") {
    Some(program) => {
        // The tests start it from many different folders.
        assert!(
            matches!(program.as_bytes(), [b'/', ..]),
            "LOGRUN_TEST_PROGRAM must be an absolute path"
        );
        program
    }
    None => env!("CARGO_BIN_EXE_logrun"),
};

#[cfg(feature = "fault_injection")]
const _: () = assert!(
    option_env!("LOGRUN_TEST_PROGRAM").is_none(),
    "a finished file cannot simulate faults: use either LOGRUN_TEST_PROGRAM or fault_injection"
);

/// Whether the tested file was finished before, and not built for these tests.
pub const IS_FINISHED: bool = option_env!("LOGRUN_TEST_PROGRAM").is_some();

/// No test may take longer than this, whatever goes wrong.
pub const TIME_MAX: Duration = Duration::from_secs(12);

/// Distinguishes the folders of this process from those that failed tests have left behind. The ID
/// of the process is not enough: in a container, it is often the same as in an earlier one.
static PROCESS: LazyLock<String> = LazyLock::new(|| {
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap();
    format!("{}-{}", std::process::id(), started.as_millis())
});

/// Fails the test if a program that it needs is missing. A test that has checked nothing must not
/// pass, and the reason must be easy to see.
pub fn require(program: &str) {
    assert!(!program.contains('/'), "programs are looked up by name");
    let folders = std::env::var_os("PATH").unwrap();
    let is_installed = std::env::split_paths(&folders).any(|folder| folder.join(program).is_file());
    assert!(is_installed, "not run: the program '{program}' is not installed");
}

/// Versions whose stores this version has to prepare for itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Earlier {
    /// Commit `d1079e4`.
    WithoutGit,
    /// Commit `8a5d1da`. It records Git information, but no environment.
    WithGit,
}

impl Earlier {
    pub const ALL: [Self; 2] = [Self::WithoutGit, Self::WithGit];

    /// The part of the present layout that this version knew.
    fn layout(self) -> String {
        let end = match self {
            Self::WithoutGit => "-- The tables from here on",
            Self::WithGit => "-- Environment variables with which",
        };
        let layout = logrun::store::LAYOUT;
        let layout = layout[..layout.find(end).unwrap()].replace(" IF NOT EXISTS", "");
        assert_eq!(layout.contains("CREATE TABLE run_git ("), self == Self::WithGit);
        assert!(!layout.contains("run_environment"));
        layout
    }

    /// A statement that turns a store of this version into one of the present version.
    pub fn undo(self) -> &'static str {
        match self {
            Self::WithoutGit => {
                "DROP TABLE IF EXISTS run_git; DROP TABLE IF EXISTS run_environment"
            }
            Self::WithGit => "DROP TABLE IF EXISTS run_environment",
        }
    }
}

/// A folder of its own for each test, with a store in it.
pub struct Place {
    pub directory: PathBuf,
}

impl Place {
    pub fn new(name: &str) -> Self {
        Self::within(Path::new(env!("CARGO_TARGET_TMPDIR")), name)
    }

    /// A folder in memory, if the system has one. For tests with a fixed time in which something
    /// has to happen: a busy disk can hold up creating a store for more than a second.
    pub fn in_memory(name: &str) -> Self {
        let memory = Path::new("/dev/shm");
        if memory.is_dir() {
            Self::within(memory, &format!("logrun-{name}"))
        } else {
            Self::new(name)
        }
    }

    fn within(parent: &Path, name: &str) -> Self {
        let directory = parent.join(format!("{name}-{}", *PROCESS));
        std::fs::create_dir(&directory).unwrap();
        Self { directory }
    }

    pub fn store_path(&self) -> PathBuf {
        self.directory.join("store/logrun.db")
    }

    /// A command that cannot reach the user's own store, even if a test forgets a setting.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let program = program.as_ref();
        if !program.as_bytes().contains(&b'/') {
            require(program.to_str().unwrap());
        }
        let mut command = Command::new(program);
        for (name, _) in std::env::vars_os() {
            if name.as_bytes().starts_with(b"LOGRUN_") {
                command.env_remove(name);
            }
        }
        command
            .env("HOME", &self.directory)
            .env("XDG_DATA_HOME", self.directory.join("data"))
            .env("LOGRUN_STORE_PATH", self.store_path())
            .env("LC_ALL", "C.UTF-8")
            .env("TERM", "xterm")
            .current_dir(&self.directory)
            .stdin(Stdio::null());
        command
    }

    /// The tool with the given arguments.
    pub fn logrun<Argument: AsRef<OsStr>>(&self, arguments: &[Argument]) -> Command {
        let mut command = self.command(LOGRUN);
        command.args(arguments);
        command
    }

    pub fn database(&self, access: Access) -> Database {
        let path = CString::new(self.store_path().into_os_string().into_encoded_bytes()).unwrap();
        let monitor = Box::leak(Box::new(Monitor::new(&Patience)));
        Database::open(&path, access, monitor).unwrap()
    }

    /// Creates a store as an earlier version did, and fills it.
    pub fn create_earlier_store(&self, version: Earlier, statements: &str) {
        let layout = version.layout();
        let path = self.store_path();
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let script = self.directory.join("earlier.sql");
        // The program of Python brings its own SQLite, so nothing of the tool is involved.
        let text = format!("{layout}PRAGMA journal_mode = WAL; BEGIN; {statements}; COMMIT;");
        std::fs::write(&script, text).unwrap();
        let create = "import sqlite3, sys
database = sqlite3.connect(sys.argv[2], isolation_level=None)
database.executescript(open(sys.argv[1]).read())
database.close()";
        let output = run(self.command("python3").args(["-c", create]).args([script, path]));
        assert!(output.status.success(), "{output:?}");
    }

    /// Changes the store with a statement of the test.
    pub fn execute(&self, statement: &str) {
        let statement = CString::new(statement).unwrap();
        self.database(Access::ReadAndWrite).execute(&statement).unwrap();
    }

    /// Returns the rows of a query as text and numbers.
    pub fn query(&self, query: &str, values: &[Value<'_>]) -> Vec<Vec<Field>> {
        // The memory limit of the database applies to a whole process, here to all tests of a file.
        static READING: Mutex<()> = Mutex::new(());
        let _reading = READING.lock().unwrap_or_else(PoisonError::into_inner);
        let database = self.database(Access::Read);
        let query = CString::new(query).unwrap();
        let mut rows = Vec::new();
        let mut statement = database.prepare(&query).unwrap();
        let columns = statement.columns();
        let read_row = |row: &Row<'_>| {
            rows.push((0..columns).map(|column| Field::of(row, column)).collect());
        };
        statement.query(values, 1_000_000, read_row).unwrap();
        rows
    }

    /// Returns a single number.
    pub fn number(&self, query: &str) -> i64 {
        self.query(query, &[])[0][0].number()
    }

    /// All records, oldest first.
    pub fn records(&self) -> Vec<Record> {
        let fields = "run_id, command, program_path, working_directory, started_at_us,
            duration_us, recording, outcome, exit_code, signal_number, signal_name, start_error,
            stdout_size_bytes, stdout_gap_bytes, stderr_size_bytes, stderr_gap_bytes";
        let rows = self.query(&format!("SELECT {fields} FROM runs ORDER BY run_id"), &[]);
        rows.into_iter().map(|row| Record::new(self, &row)).collect()
    }

    /// The only record.
    pub fn record(&self) -> Record {
        let mut records = self.records();
        assert_eq!(records.len(), 1, "{records:?}");
        records.remove(0)
    }

    /// Stored output of a stream as rows of position and bytes.
    pub fn segments(&self, run_id: i64, stream: i64) -> Vec<Segment> {
        let query = "SELECT offset_bytes, arrival_order, arrived_us, bytes FROM run_output
            WHERE run_id = ? AND stream = ? ORDER BY offset_bytes";
        let rows = self.query(query, &[Value::Integer(run_id), Value::Integer(stream)]);
        rows.into_iter()
            .map(|row| Segment {
                offset: row[0].number(),
                order: row[1].number(),
                arrived_us: row[2].number(),
                bytes: row[3].bytes().to_vec(),
            })
            .collect()
    }

    pub fn output(&self, run_id: i64, stream: i64) -> Vec<u8> {
        let segments = self.segments(run_id, stream);
        segments.into_iter().flat_map(|segment| segment.bytes).collect()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        // After a failure, the store helps to find the reason.
        if !std::thread::panicking() {
            std::fs::remove_dir_all(&self.directory).unwrap();
        }
    }
}

/// A value from the store.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Field {
    Null,
    Number(i64),
    Text(String),
    Blob(Vec<u8>),
}

impl Field {
    fn of(row: &Row<'_>, column: u32) -> Self {
        if row.is_integer(column) {
            return Self::Number(row.integer(column).unwrap());
        }
        match row.bytes(column) {
            None => Self::Null,
            Some(bytes) if row.is_text(column) => {
                Self::Text(String::from_utf8(bytes.to_vec()).unwrap())
            }
            Some(bytes) => Self::Blob(bytes.to_vec()),
        }
    }

    pub fn number(&self) -> i64 {
        match self {
            Self::Number(number) => *number,
            other => panic!("{other:?} is no number"),
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            other => panic!("{other:?} is no text"),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Blob(bytes) => bytes,
            other => panic!("{other:?} is no BLOB"),
        }
    }

    pub fn is_null(&self) -> bool {
        *self == Self::Null
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Segment {
    pub offset: i64,
    pub order: i64,
    pub arrived_us: i64,
    pub bytes: Vec<u8>,
}

/// One row of `runs`, with the arguments. `sizes` and `gaps` belong to stdout and stderr.
#[derive(Clone, Debug)]
pub struct Record {
    pub run_id: i64,
    pub command: Field,
    pub arguments: Vec<Field>,
    pub program_path: Field,
    pub working_directory: Field,
    pub started_at_us: i64,
    pub duration_us: Field,
    pub recording: String,
    pub outcome: Field,
    pub exit_code: Field,
    pub signal_number: Field,
    pub signal_name: Field,
    pub start_error: Field,
    pub sizes: [i64; 2],
    pub gaps: [i64; 2],
}

impl Record {
    fn new(place: &Place, row: &[Field]) -> Self {
        let run_id = row[0].number();
        let query = "SELECT value FROM run_arguments WHERE run_id = ? ORDER BY position";
        let arguments = place.query(query, &[Value::Integer(run_id)]);
        Self {
            run_id,
            command: row[1].clone(),
            arguments: arguments.into_iter().map(|mut row| row.remove(0)).collect(),
            program_path: row[2].clone(),
            working_directory: row[3].clone(),
            started_at_us: row[4].number(),
            duration_us: row[5].clone(),
            recording: row[6].text().to_owned(),
            outcome: row[7].clone(),
            exit_code: row[8].clone(),
            signal_number: row[9].clone(),
            signal_name: row[10].clone(),
            start_error: row[11].clone(),
            sizes: [row[12].number(), row[14].number()],
            gaps: [row[13].number(), row[15].number()],
        }
    }

    pub fn assert_exited(&self, code: i64) {
        assert_eq!(self.recording, "complete", "{self:?}");
        assert_eq!(self.outcome, Field::Text("exited".to_owned()), "{self:?}");
        assert_eq!(self.exit_code, Field::Number(code), "{self:?}");
        assert!(self.signal_number.is_null(), "{self:?}");
    }

    pub fn assert_killed(&self, signal: i64, name: &str) {
        assert_eq!(self.recording, "complete", "{self:?}");
        assert_eq!(self.outcome, Field::Text("killed".to_owned()), "{self:?}");
        assert_eq!(self.signal_number, Field::Number(signal), "{self:?}");
        assert_eq!(self.signal_name, Field::Text(name.to_owned()), "{self:?}");
        assert!(self.exit_code.is_null(), "{self:?}");
    }
}

/// Runs a command to its end and collects its output. Fails if it takes too long.
pub fn run(command: &mut Command) -> Output {
    run_with_input(command, None)
}

pub fn run_with_input(command: &mut Command, input: Option<&[u8]>) -> Output {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().unwrap();
    let process = child.id().cast_signed();
    let stdin = child.stdin.take();
    let (sender, receiver) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                // A command need not read all of its input.
                let _ = std::io::Write::write_all(&mut stdin, input);
            }
        });
        let watcher = scope.spawn(move || {
            let is_late = receiver.recv_timeout(TIME_MAX).is_err();
            if is_late {
                // Its children could hold the output open, and then this would never end.
                for process in with_descendants(process) {
                    let _ = send_signal(process, libc::SIGKILL);
                }
            }
            is_late
        });
        let output = child.wait_with_output().unwrap();
        // Fails if the watcher has given up already.
        let _ = sender.send(());
        assert!(!watcher.join().unwrap(), "takes too long: {output:?}");
        output
    })
}

/// A process and all that it has started, directly or indirectly.
fn with_descendants(process: i32) -> Vec<i32> {
    let parent_of = |process: i32| -> Option<i32> {
        let facts = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
        facts.rsplit(") ").next()?.split(' ').nth(1)?.parse().ok()
    };
    let entries = std::fs::read_dir("/proc").unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let parents: Vec<(i32, i32)> = names
        .filter_map(|name| name.parse().ok())
        .filter_map(|process| Some((process, parent_of(process)?)))
        .collect();
    let mut found = vec![process];
    let mut position = 0;
    while position < found.len() {
        let children = parents.iter().filter(|(_, parent)| *parent == found[position]);
        let children: Vec<i32> = children.map(|(child, _)| *child).collect();
        found.extend(children);
        position += 1;
    }
    found
}

/// Waits for a process without reading its output.
pub fn wait(child: &mut Child) -> ExitStatus {
    let mut status = None;
    wait_until("the end of the process", || {
        status = child.try_wait().unwrap();
        status.is_some()
    });
    status.unwrap()
}

/// Waits until something happens elsewhere.
pub fn wait_until(what: &str, mut is_true: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_true() {
        assert!(start.elapsed() < TIME_MAX, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Everything that can change below a folder, except the times of the last access: for each file its
/// path, permissions, size, number, times and content.
pub fn fingerprint(folder: &Path) -> Vec<(PathBuf, [i64; 7], Vec<u8>)> {
    let mut waiting = vec![folder.to_owned()];
    let mut found = Vec::new();
    while let Some(path) = waiting.pop() {
        let facts = std::fs::symlink_metadata(&path).unwrap();
        let mut content = Vec::new();
        if facts.is_dir() {
            waiting.extend(std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
        } else if facts.is_file() {
            content = std::fs::read(&path).unwrap();
        }
        let numbers = [
            facts.mode().into(),
            facts.size().cast_signed(),
            facts.ino().cast_signed(),
            facts.mtime(),
            facts.mtime_nsec(),
            facts.ctime(),
            facts.ctime_nsec(),
        ];
        found.push((path, numbers, content));
    }
    found.sort_unstable();
    found
}

/// Processes whose working directory is a folder or lies below it.
pub fn processes_in(folder: &Path) -> Vec<i32> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap() {
        let Ok(process) = entry.unwrap().file_name().to_string_lossy().parse() else { continue };
        // Those of other users and those that end at this moment cannot be examined.
        let directory = std::fs::read_link(format!("/proc/{process}/cwd"));
        if directory.is_ok_and(|directory| directory.starts_with(folder)) {
            found.push(process);
        }
    }
    found
}

/// Whether a process exists.
pub fn exists(process: i32) -> bool {
    Path::new(&format!("/proc/{process}")).exists()
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Keeps the settings of the user out of the tests. The author is made up.
const GIT_SETTINGS: [(&str, &str); 7] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_AUTHOR_NAME", "Test Author"),
    ("GIT_AUTHOR_EMAIL", "author@example.invalid"),
    ("GIT_COMMITTER_NAME", "Test Author"),
    ("GIT_COMMITTER_EMAIL", "author@example.invalid"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

/// A Git repository for a test, below the folder of its place.
pub struct Repository<'a> {
    pub place: &'a Place,
    pub directory: PathBuf,
}

impl<'a> Repository<'a> {
    /// A new repository without a commit.
    pub fn empty(place: &'a Place, name: &str) -> Self {
        let directory = place.directory.join(name);
        std::fs::create_dir_all(&directory).unwrap();
        let repository = Self { place, directory };
        repository.git(&["init", "--quiet", "--initial-branch=main"]);
        repository
    }

    /// A repository with a commit of two files, `a` and `folder/b`. Files that end with `.log` are
    /// ignored.
    pub fn new(place: &'a Place, name: &str) -> Self {
        let repository = Self::empty(place, name);
        repository.write("a", "one\n");
        repository.write("folder/b", "two\n");
        repository.write(".gitignore", "*.log\n");
        repository.commit("first");
        repository
    }

    /// A folder that is a repository already, for example a submodule.
    pub fn existing(place: &'a Place, directory: PathBuf) -> Self {
        assert!(directory.join(".git").exists());
        Self { place, directory }
    }

    pub fn write(&self, name: &str, content: &str) {
        let path = self.directory.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// Replaces a file with a pipe. Whoever opens it to read waits forever.
    pub fn block(&self, name: &str) -> PathBuf {
        let path = self.directory.join(name);
        std::fs::remove_file(&path).unwrap();
        assert!(run(self.place.command("mkfifo").arg(&path)).status.success());
        path
    }

    /// Any program in the top folder of the repository, with the same settings as the tool.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = self.place.command(program);
        command.envs(GIT_SETTINGS).current_dir(&self.directory);
        command
    }

    pub fn logrun<Argument: AsRef<OsStr>>(&self, arguments: &[Argument]) -> Command {
        let mut command = self.command(LOGRUN);
        command.args(arguments);
        command
    }

    /// Runs Git and returns its output. Fails if Git fails.
    pub fn git<Argument: AsRef<OsStr>>(&self, arguments: &[Argument]) -> String {
        let output = self.try_git(arguments);
        assert!(output.status.success(), "{output:?}");
        text(&output.stdout)
    }

    pub fn try_git<Argument: AsRef<OsStr>>(&self, arguments: &[Argument]) -> Output {
        // Git refuses submodules from folders unless it is told that they are trusted.
        let mut command = self.command("git");
        run(command.args(["-c", "protocol.file.allow=always"]).args(arguments))
    }

    /// Commits everything in the folder.
    pub fn commit(&self, message: &str) {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", message]);
    }

    /// Adds another repository as a submodule and commits that.
    pub fn add_submodule(&self, source: &Self, name: &str) -> Self {
        let path = source.directory.to_str().unwrap();
        self.git(&["submodule", "--quiet", "add", path, name]);
        self.commit("submodule");
        self.git(&["submodule", "--quiet", "update", "--init", "--recursive"]);
        Self::existing(self.place, self.directory.join(name))
    }
}

/// One row of `run_git`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GitRecord {
    pub lookup: String,
    pub problem: Option<String>,
    pub commit: Option<String>,
    pub modified: Option<bool>,
    pub untracked: Option<bool>,
}

impl Place {
    /// What the record of a run says about Git, or `None` if it has no such row.
    pub fn git_record(&self, run_id: i64) -> Option<GitRecord> {
        let query = "SELECT lookup, problem, commit_id, modified, untracked FROM run_git
            WHERE run_id = ?";
        let rows = self.query(query, &[Value::Integer(run_id)]);
        assert!(rows.len() <= 1);
        let row = rows.first()?;
        let word = |field: &Field| (!field.is_null()).then(|| field.text().to_owned());
        let fact = |field: &Field| (!field.is_null()).then(|| field.number() == 1);
        Some(GitRecord {
            lookup: row[0].text().to_owned(),
            problem: word(&row[1]),
            commit: word(&row[2]),
            modified: fact(&row[3]),
            untracked: fact(&row[4]),
        })
    }

    /// The same for the latest run.
    pub fn last_git_record(&self) -> GitRecord {
        let run_id = self.number("SELECT max(run_id) FROM runs");
        self.git_record(run_id).expect("each run has a row")
    }
}

/// The environment in a record, as entries like `NAME=value`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedEnvironment {
    /// Whether it is stored as text, which is a JSON object.
    pub is_text: bool,
    pub entries: Vec<Vec<u8>>,
}

/// Restores the entries with the JSON reader and the SQLite of Python, so nothing of the tool is
/// involved. The first line of the answer is the kind of the value.
const READ_ENVIRONMENT: &str = r#"
import json, sqlite3, sys
database = sqlite3.connect(sys.argv[1])
query = "SELECT variables FROM run_environment WHERE run_id = ?"
row = database.execute(query, (int(sys.argv[2]),)).fetchone()
if row is None:
    kind, entries = b"none", b""
elif isinstance(row[0], bytes):
    kind, entries = b"blob", row[0]
else:
    pairs = json.loads(row[0], object_pairs_hook=list)
    assert not any("=" in name for name, _ in pairs)
    lines = [name if value is None else f"{name}={value}" for name, value in pairs]
    kind, entries = b"text", "".join(f"{line}\0" for line in lines).encode()
sys.stdout.buffer.write(kind + b"\n" + entries)
"#;

/// Splits entries that each end with a zero byte.
pub fn split_entries(bytes: &[u8]) -> Vec<Vec<u8>> {
    let Some(entries) = bytes.strip_suffix(b"\0") else {
        assert!(bytes.is_empty(), "the last entry does not end with a zero byte");
        return Vec::new();
    };
    entries.split(|byte| *byte == 0).map(<[u8]>::to_vec).collect()
}

impl Place {
    /// Entries for the tool, of which the first says where the store is.
    pub fn with_store(&self, entries: &[&[u8]]) -> Vec<Vec<u8>> {
        let path = self.store_path().into_os_string().into_encoded_bytes();
        let first = [b"LOGRUN_STORE_PATH=", &path[..]].concat();
        std::iter::once(first).chain(entries.iter().map(|entry| entry.to_vec())).collect()
    }

    /// Runs a program with exactly these entries and without a limit for the stack, which would
    /// also limit the size of the environment.
    pub fn run_with_entries(&self, entries: &[Vec<u8>], words: &[&str]) -> Output {
        const START: &str =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/system/guest/unusual_environment.py");
        assert!(words[0].starts_with('/'));
        let input: Vec<u8> =
            entries.iter().flat_map(|entry| entry.iter().chain(b"\0")).copied().collect();
        let mut command = self.command("python3");
        run_with_input(command.args(["-B", START, "unlimited"]).args(words), Some(&input))
    }

    /// The tool with a small, made-up environment. The one of the developer must not be recorded.
    pub fn logrun_in_small_environment(&self, arguments: &[&str]) -> Command {
        let mut command = self.logrun(arguments);
        command.env_clear().env("LOGRUN_STORE_PATH", self.store_path());
        command.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        command
    }

    /// The environment in the record of a run, if there is one.
    pub fn recorded_environment(&self, run_id: i64) -> Option<RecordedEnvironment> {
        let mut command = self.command("python3");
        let command = command.args(["-c", READ_ENVIRONMENT]).arg(self.store_path());
        let output = run(command.arg(run_id.to_string()));
        assert!(output.status.success(), "{}", text(&output.stderr));
        let line_feed = output.stdout.iter().position(|byte| *byte == b'\n').unwrap();
        let (kind, entries) = output.stdout.split_at(line_feed);
        let entries = split_entries(&entries[1..]);
        match kind {
            b"none" => None,
            kind => Some(RecordedEnvironment { is_text: kind == b"text", entries }),
        }
    }

    /// How often some bytes are in the files of the store.
    pub fn count_in_store(&self, wanted: &str) -> usize {
        let folder = self.store_path().parent().unwrap().to_owned();
        let files = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path());
        let contents: Vec<Vec<u8>> = files.map(|path| std::fs::read(path).unwrap()).collect();
        assert!(!contents.is_empty());
        let wanted = wanted.as_bytes();
        let count =
            |bytes: &[u8]| bytes.windows(wanted.len()).filter(|part| *part == wanted).count();
        contents.iter().map(|bytes| count(bytes)).sum()
    }
}

/// Everything one can see of a process that has ended.
#[derive(Debug, Eq, PartialEq)]
pub struct Ending {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl From<Output> for Ending {
    fn from(output: Output) -> Self {
        Self { status: output.status, stdout: output.stdout, stderr: output.stderr }
    }
}

/// A user at a terminal who has started one command.
pub struct User {
    /// `None` once the user has closed the window.
    terminal: Option<PseudoTerminal>,
    child: Child,
    /// Everything that has appeared on the screen.
    pub screen: Vec<u8>,
}

/// Streams of the command that go to the terminal. The others go nowhere.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shown {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
}

pub const ALL_SHOWN: Shown = Shown { stdin: true, stdout: true, stderr: true };

impl User {
    /// Starts a command in a new session whose controlling terminal is the user's.
    pub fn start(place: &Place, arguments: &[&str], shown: Shown) -> Self {
        let terminal = PseudoTerminal::create().unwrap();
        WindowSize::new(24, 80).apply(terminal.device.number()).unwrap();
        // The shell gives the program its streams after `setsid` has used stdin.
        let redirections = [
            if shown.stdin { "" } else { "</dev/null" },
            if shown.stdout { "" } else { ">/dev/null" },
            if shown.stderr { "" } else { "2>/dev/null" },
        ];
        let script = format!("exec \"$@\" {}", redirections.join(" "));
        let mut command = place.command("setsid");
        command.args(["-c", "sh", "-c", &script, "sh"]).args(arguments);
        let stream = || {
            let path = format!("/proc/self/fd/{}", terminal.device.number());
            let mut options = std::fs::OpenOptions::new();
            Stdio::from(options.read(true).write(true).open(path).unwrap())
        };
        let child = command.stdin(stream()).stdout(stream()).stderr(stream()).spawn().unwrap();
        Self { terminal: Some(terminal), child, screen: Vec::new() }
    }

    fn terminal(&self) -> &PseudoTerminal {
        self.terminal.as_ref().unwrap()
    }

    /// Closes the window, and waits for the end of the process that was started in it.
    pub fn close_terminal(&mut self) -> ExitStatus {
        self.terminal = None;
        wait(&mut self.child)
    }

    /// Starts the tool in a shell with job control. The prompt shows the last status, as in `<0>`.
    pub fn start_in_shell(place: &Place, command: &str) -> Self {
        require("bash");
        let arguments = ["bash", "--norc", "--noprofile", "-i"];
        let mut user = Self::start(place, &arguments, ALL_SHOWN);
        user.press(b"PS1='<$?>'\n");
        user.wait_for("<0>");
        user.press(format!("{LOGRUN} {command}\n").as_bytes());
        user
    }

    pub fn process(&self) -> i32 {
        self.child.id().cast_signed()
    }

    pub fn press(&self, keys: &[u8]) {
        let written = write(self.terminal().controller.number(), keys).unwrap();
        assert_eq!(written, keys.len() as u64);
    }

    pub fn resize(&self, rows: u16, columns: u16) {
        WindowSize::new(rows, columns).apply(self.terminal().controller.number()).unwrap();
    }

    pub fn modes(&self) -> Modes {
        Modes::of(self.terminal().device.number()).unwrap()
    }

    pub fn set_modes(&self, modes: Modes) {
        modes.apply(self.terminal().device.number()).unwrap();
    }

    /// Reads the screen for a while. Returns whether something new has appeared.
    pub fn look(&mut self, duration: Duration) -> bool {
        let controller = self.terminal().controller.number();
        let mut buffer = [0; 65536];
        if !readiness_within(controller, Interest::Read, duration).unwrap().readable {
            return false;
        }
        match read(controller, &mut buffer).unwrap() {
            ReadOutcome::Data(length) => {
                self.screen.extend_from_slice(&buffer[..usize::try_from(length).unwrap()]);
                true
            }
            ReadOutcome::End | ReadOutcome::WouldBlock => false,
        }
    }

    pub fn shows(&self, text: &str) -> bool {
        self.screen.windows(text.len()).any(|window| window == text.as_bytes())
    }

    /// Reads the screen until it shows a text.
    pub fn wait_for(&mut self, text: &str) {
        let start = Instant::now();
        while !self.shows(text) {
            assert!(start.elapsed() < TIME_MAX, "no {text:?} in {:?}", self.screen_text());
            self.look(Duration::from_millis(20));
        }
    }

    /// Reads the screen until nothing new has appeared for a moment.
    pub fn wait_for_calm(&mut self) {
        let start = Instant::now();
        while self.look(Duration::from_millis(150)) {
            assert!(start.elapsed() < TIME_MAX, "no end in {:?}", self.screen_text());
        }
    }

    pub fn screen_text(&self) -> String {
        text(&self.screen)
    }

    /// Whether the command ends within the given time.
    pub fn ends_within(&mut self, duration: Duration) -> Option<ExitStatus> {
        let start = Instant::now();
        while start.elapsed() < duration {
            self.look(Duration::from_millis(5));
            if let Some(status) = self.child.try_wait().unwrap() {
                while self.look(Duration::ZERO) {}
                return Some(status);
            }
        }
        None
    }

    pub fn end(&mut self) -> ExitStatus {
        let status = self.ends_within(TIME_MAX);
        assert!(status.is_some(), "no end: {:?}", self.screen_text());
        status.unwrap()
    }
}

impl Drop for User {
    fn drop(&mut self) {
        // Only processes of this test are in the session, and most have ended already.
        if self.child.try_wait().unwrap().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Asks the kernel directly for signals. The first lines of the script say what it can do.
pub const SIGNALS_SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/common/signals.pl");

/// What a listener has been told about one signal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Heard {
    pub number: i32,
    pub reason: i32,
    pub sender: i32,
}

impl Heard {
    /// Reads a line such as `signal 15 0 4711`.
    pub fn parse(line: &str) -> Self {
        let numbers: Vec<i32> = line.split(' ').skip(1).map(|word| word.parse().unwrap()).collect();
        assert_eq!(numbers.len(), 3, "{line}");
        Self { number: numbers[0], reason: numbers[1], sender: numbers[2] }
    }
}

/// The words that start a command which reports each signal, until a certain one arrives.
pub fn hearing_until(marker: i32) -> Vec<String> {
    require("perl");
    ["perl", SIGNALS_SCRIPT, "hear", &marker.to_string()].map(str::to_owned).to_vec()
}

/// A command that reports each signal, started directly or through the tool.
pub struct Listener {
    /// What was started, which is the tool or the command itself.
    pub child: Child,
    /// The command itself.
    pub process: i32,
    lines: std::io::Lines<std::io::BufReader<Box<dyn std::io::Read>>>,
}

impl Listener {
    /// Starts a command that ends with the words from `hearing_until`, and waits until it is ready.
    pub fn start(command: &mut Command) -> Self {
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let stdout = Box::new(child.stdout.take().unwrap());
        Self::reading(child, stdout)
    }

    /// Reads what a command reports elsewhere, once it is ready.
    pub fn reading(child: Child, reports: Box<dyn std::io::Read>) -> Self {
        let mut lines = std::io::BufRead::lines(std::io::BufReader::new(reports));
        let line = lines.next().expect("the command says that it is ready").unwrap();
        let process = line.strip_prefix("ready ").unwrap().parse().unwrap();
        Self { child, process, lines }
    }

    /// What was started, to which signals are sent.
    pub fn target(&self) -> i32 {
        self.child.id().cast_signed()
    }

    /// The next signal, or `None` after the last one. The command itself gives up after some time.
    pub fn next(&mut self) -> Option<Heard> {
        self.lines.next().map(|line| Heard::parse(&line.unwrap()))
    }

    /// Sends signals to what was started, each after the one before has arrived, then the marker.
    /// Fails if the command does not receive exactly these.
    pub fn assert_hears(&mut self, signals: &[i32], marker: i32, mut send: impl FnMut(i32, i32)) {
        assert!(!signals.contains(&marker));
        for signal in signals.iter().chain([&marker]) {
            send(self.target(), *signal);
            let heard = self.next().map(|heard| heard.number);
            assert_eq!(heard, Some(*signal), "what arrived after signal {signal} was sent");
        }
        assert_eq!(self.next(), None);
        assert_eq!(wait(&mut self.child).code(), Some(0));
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Only after a failure is there anything left to end.
        if self.child.try_wait().unwrap().is_none() {
            let _ = send_signal(self.process, libc::SIGKILL);
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Sends signals that look as if their sender were outside the container.
pub struct UnseenSender {
    child: Child,
    answers: std::io::Lines<std::io::BufReader<std::process::ChildStdout>>,
}

impl UnseenSender {
    pub fn start(place: &Place) -> Self {
        let mut command = place.command("perl");
        command.args([SIGNALS_SCRIPT, "send"]).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        Self { child, answers: std::io::BufRead::lines(stdout) }
    }

    /// Returns once the kernel has accepted the signal.
    pub fn send(&mut self, process: i32, signal: i32) {
        let line = format!("{process} {signal}\n");
        let stdin = self.child.stdin.as_mut().unwrap();
        std::io::Write::write_all(stdin, line.as_bytes()).unwrap();
        assert_eq!(self.answers.next().unwrap().unwrap(), "sent", "signal {signal}");
    }
}

impl Drop for UnseenSender {
    fn drop(&mut self) {
        // The end of its input ends it.
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

/// Does something for each value, for as many at the same time as there are processors.
pub fn for_each_at_once<Value: Sync>(values: &[Value], action: impl Fn(&Value) + Sync) {
    let position = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(value) =
                    values.get(position.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    action(value);
                }
            });
        }
    });
}
