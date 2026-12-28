//! Finds out in which state the Git repository of the working directory is. The texts and rules are
//! in `specs/004-git-commit-history/contracts/git-information.md`.
//!
//! Only Git itself knows all of its rules, so the tool asks it, in a helper process with a time
//! limit. Git cannot start other programs there. What it would have needed them for is found out
//! with further questions, or stays unknown. "Unknown" never becomes "no" on the way.

use crate::limits;
use crate::platform::SystemError;
use crate::platform::command::Program;
use crate::platform::helper::{
    self, Answer, MESSAGE_SIZE_BYTES, Message, Messenger, Output, ProgramEnd, ProgramProblem,
};
use std::ffi::{CStr, CString, OsString};
use std::io::ErrorKind;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::time::Duration;

/// Digits of the longest identifier, which SHA-256 makes. SHA-1 makes 40.
const COMMIT_DIGITS_MAX: usize = 64;
const COMMIT_DIGITS_SHA1: usize = 40;

/// The full identifier of a commit in hexadecimal digits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommitId {
    digits: [u8; COMMIT_DIGITS_MAX],
    count: u8,
}

impl CommitId {
    /// Returns `None` if the text is no full identifier.
    #[must_use]
    pub fn parse(text: &[u8]) -> Option<Self> {
        const { assert!(COMMIT_DIGITS_SHA1 < COMMIT_DIGITS_MAX) };
        const { assert!(COMMIT_DIGITS_MAX <= u8::MAX as usize) };
        if !matches!(text.len(), COMMIT_DIGITS_SHA1 | COMMIT_DIGITS_MAX) {
            return None;
        }
        if !text.iter().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let mut digits = [0; COMMIT_DIGITS_MAX];
        digits[..text.len()].copy_from_slice(text);
        Some(Self { digits, count: text.len() as u8 })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        let digits = &self.digits[..usize::from(self.count)];
        assert!(matches!(digits.len(), COMMIT_DIGITS_SHA1 | COMMIT_DIGITS_MAX));
        let text = std::str::from_utf8(digits);
        assert!(text.is_ok(), "digits are text");
        text.unwrap_or_default()
    }
}

/// How the lookup went.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lookup {
    Complete,
    Incomplete,
    NoRepository,
    Off,
}

impl Lookup {
    const ALL: [Self; 4] = [Self::Complete, Self::Incomplete, Self::NoRepository, Self::Off];

    /// The word in the store.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Incomplete => "incomplete",
            Self::NoRepository => "no_repository",
            Self::Off => "off",
        }
    }
}

/// Why something about the repository is unknown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    NotInstalled,
    TimeLimit,
    OtherOwner,
    NoWorkingFiles,
    ProgramNeeded,
    TooManySubmodules,
    NotRecognized,
    GitFailed,
    NotAllowed,
    Unexpected,
}

impl Reason {
    const ALL: [Self; 10] = [
        Self::NotInstalled,
        Self::TimeLimit,
        Self::OtherOwner,
        Self::NoWorkingFiles,
        Self::ProgramNeeded,
        Self::TooManySubmodules,
        Self::NotRecognized,
        Self::GitFailed,
        Self::NotAllowed,
        Self::Unexpected,
    ];

    /// The text in the store. None of them contains anything from the repository (004/FR-006).
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::NotInstalled => "git is not installed",
            Self::TimeLimit => "the time limit was reached",
            Self::OtherOwner => "the repository belongs to another user",
            Self::NoWorkingFiles => "there are no working files here",
            Self::ProgramNeeded => "an external program is needed",
            Self::TooManySubmodules => "there are too many submodules",
            Self::NotRecognized => "git does not recognize the repository",
            Self::GitFailed => "git failed",
            Self::NotAllowed => "the system does not allow it",
            Self::Unexpected => "the lookup ended unexpectedly",
        }
    }
}

/// One row of `run_git`. `None` stands for "unknown", and never for "no".
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GitInformation {
    pub lookup: Lookup,
    pub problem: Option<Reason>,
    /// Also `None` if there is no commit yet.
    pub commit: Option<CommitId>,
    pub modified: Option<bool>,
    pub untracked: Option<bool>,
}

impl GitInformation {
    /// Nobody has looked.
    pub const OFF: Self =
        Self { lookup: Lookup::Off, problem: None, commit: None, modified: None, untracked: None };

    /// Only the commit may be known.
    const fn incomplete(reason: Reason, commit: Option<CommitId>) -> Self {
        assert!(!matches!(reason, Reason::NotRecognized), "there is no repository then");
        Self {
            lookup: Lookup::Incomplete,
            problem: Some(reason),
            commit,
            modified: None,
            untracked: None,
        }
    }

    const fn no_repository(problem: Option<Reason>) -> Self {
        assert!(matches!(problem, None | Some(Reason::NotRecognized)));
        Self { lookup: Lookup::NoRepository, problem, ..Self::OFF }
    }

    /// What is always true for a row, see `data-model.md`, "States".
    pub fn check(&self) {
        let is_empty = self.commit.is_none() && self.modified.is_none() && self.untracked.is_none();
        let is_full = self.modified.is_some() && self.untracked.is_some();
        match self.lookup {
            Lookup::Complete => {
                assert!(is_full, "nothing is unknown");
                assert_eq!(self.problem, None);
            }
            Lookup::Incomplete => {
                assert!(!is_full, "something is unknown");
                assert!(self.problem.is_some(), "the reason is known");
            }
            Lookup::NoRepository => {
                assert!(is_empty);
                assert!(matches!(self.problem, None | Some(Reason::NotRecognized)));
            }
            Lookup::Off => {
                assert!(is_empty);
                assert_eq!(self.problem, None);
            }
        }
    }
}

// The conversation between the helper and the tool.

/// Places in a message: whether the lookup is finished, the fields, and the digits of the commit.
const FINISHED: usize = 0;
const LOOKUP: usize = 1;
const PROBLEM: usize = 2;
const MODIFIED: usize = 3;
const UNTRACKED: usize = 4;
const DIGITS_COUNT: usize = 5;
const DIGITS: usize = 8;
const _: () = assert!(DIGITS + COMMIT_DIGITS_MAX == MESSAGE_SIZE_BYTES);

fn encode(information: &GitInformation, is_finished: bool) -> Message {
    information.check();
    let place = |position: Option<usize>| position.map_or(0, |position| position as u8 + 1);
    let mut message = [0; MESSAGE_SIZE_BYTES];
    message[FINISHED] = is_finished.into();
    message[LOOKUP] = place(Lookup::ALL.iter().position(|word| *word == information.lookup));
    message[PROBLEM] = place(
        information
            .problem
            .and_then(|problem| Reason::ALL.iter().position(|reason| *reason == problem)),
    );
    message[MODIFIED] = place(information.modified.map(usize::from));
    message[UNTRACKED] = place(information.untracked.map(usize::from));
    if let Some(commit) = information.commit {
        message[DIGITS_COUNT] = commit.count;
        message[DIGITS..].copy_from_slice(&commit.digits);
    }
    assert_ne!(message[LOOKUP], 0, "each word has a place");
    assert_eq!(message[PROBLEM] == 0, information.problem.is_none());
    message
}

/// Returns what is known and whether the lookup is finished.
fn decode(message: &Message) -> (GitInformation, bool) {
    assert!(message[FINISHED] <= 1);
    assert!(message[LOOKUP] > 0, "the helper has written this message");
    let place = |byte: usize| usize::from(message[byte]).checked_sub(1);
    let count = usize::from(message[DIGITS_COUNT]);
    let information = GitInformation {
        lookup: place(LOOKUP).map_or(Lookup::Incomplete, |place| Lookup::ALL[place]),
        problem: place(PROBLEM).map(|place| Reason::ALL[place]),
        commit: CommitId::parse(&message[DIGITS..DIGITS + count]),
        modified: place(MODIFIED).map(|place| place == 1),
        untracked: place(UNTRACKED).map(|place| place == 1),
    };
    information.check();
    (information, message[FINISHED] == 1)
}

/// Finds out in which state the repository of the working directory is. Takes at most the given
/// time and a few milliseconds more. 0 turns it off.
///
/// The tool must still have a single thread, see `helper::ask`.
#[must_use]
pub fn look_up(limit_ms: u64) -> GitInformation {
    assert!(limit_ms <= limits::GIT_WAIT_MS_MAX);
    if limit_ms == 0 {
        return GitInformation::OFF;
    }
    let answer = helper::ask(Duration::from_millis(limit_ms), |messenger, prepared| {
        let information = match prepared {
            Ok(()) => examine_working_directory(messenger),
            Err(_) => GitInformation::incomplete(Reason::NotAllowed, None),
        };
        messenger.send(&encode(&information, true));
    });
    let information = conclude(answer);
    information.check();
    information
}

/// What the tool makes of the messages.
fn conclude(answer: Result<Answer, SystemError>) -> GitInformation {
    let Ok(Answer { last, is_late }) = answer else {
        return GitInformation::incomplete(Reason::NotAllowed, None);
    };
    let reason = if is_late { Reason::TimeLimit } else { Reason::Unexpected };
    let Some(message) = last else {
        return GitInformation::incomplete(reason, None);
    };
    let (information, is_finished) = decode(&message);
    if is_finished {
        return information;
    }
    assert_eq!(information.lookup, Lookup::Incomplete, "only the end is complete");
    assert_ne!(information.problem, Some(Reason::TimeLimit), "the helper has no clock");
    GitInformation { problem: Some(reason), ..information }
}

// Everything below runs in the helper process. It may allocate memory and wait.

/// What the folders say about a repository, before Git is asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Trail {
    /// There is none.
    Nothing,
    /// Only a file or folder with the name `HEAD`, as in a bare repository, or a folder that cannot
    /// be examined. Git has to decide.
    Doubtful,
    /// There is a `.git`, or a variable names the repository.
    Clear { has_submodules: bool },
}

/// Looks for a repository as Git does, but without its other rules. This takes less than a tenth of
/// the time that Git needs, and most folders are in no repository.
fn find_trail() -> Trail {
    if std::env::var_os("GIT_DIR").is_some() {
        return Trail::Clear { has_submodules: false };
    }
    let Ok(directory) = std::env::current_dir() else {
        return Trail::Doubtful;
    };
    assert!(directory.is_absolute());
    let mut trail = Trail::Nothing;
    for (count, folder) in directory.ancestors().enumerate() {
        assert!(limits::size(count) < limits::PARENT_FOLDERS_MAX, "no path has more folders");
        let exists = |name: &str| match folder.join(name).symlink_metadata() {
            Ok(_) => Some(true),
            Err(error) if error.kind() == ErrorKind::NotFound => Some(false),
            Err(_) => None,
        };
        let found = [exists(".git"), exists("HEAD")];
        if found[0] == Some(true) {
            return Trail::Clear { has_submodules: exists(".gitmodules") == Some(true) };
        }
        if found != [Some(false); 2] {
            trail = Trail::Doubtful;
        }
    }
    trail
}

/// Git's words for what can be wrong. They stay the same, because it is told to use no other
/// language.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Complaint {
    CannotStartProgram,
    NoRepository,
    NoWorkTree,
    OtherOwner,
}

const COMPLAINTS: [(&[u8], Complaint); 5] = [
    (b"cannot fork", Complaint::CannotStartProgram),
    (b"not a git repository", Complaint::NoRepository),
    (b"must be run in a work tree", Complaint::NoWorkTree),
    (b"dubious ownership", Complaint::OtherOwner),
    (b"unsafe repository", Complaint::OtherOwner),
];

/// Longer than any of these texts.
const COMPLAINT_SIZE_BYTES_MAX: usize = 32;

/// Looks for these texts in messages of any length, which arrive in pieces.
#[derive(Default)]
struct Complaints {
    found: Vec<Complaint>,
    /// End of the last piece, in which a text may have started.
    rest: Vec<u8>,
}

impl Complaints {
    fn read(&mut self, piece: &[u8]) {
        self.rest.extend_from_slice(piece);
        for (text, complaint) in COMPLAINTS {
            assert!(text.len() <= COMPLAINT_SIZE_BYTES_MAX);
            let is_known = self.found.contains(&complaint);
            if !is_known {
                let is_found = self.rest.windows(text.len()).any(|window| window == text);
                self.found.extend(is_found.then_some(complaint));
            }
        }
        let start = self.rest.len().saturating_sub(COMPLAINT_SIZE_BYTES_MAX - 1);
        self.rest.drain(..start);
        assert!(self.rest.len() < COMPLAINT_SIZE_BYTES_MAX);
        assert!(self.found.len() < COMPLAINTS.len(), "each kind is noted once");
    }

    fn contain(&self, complaint: Complaint) -> bool {
        assert!(self.rest.len() < COMPLAINT_SIZE_BYTES_MAX);
        self.found.contains(&complaint)
    }
}

/// Cuts an answer into its entries, which end with a zero, however it is divided into pieces.
#[derive(Default)]
struct Entries {
    /// Beginning of an entry whose end has not arrived.
    started: Vec<u8>,
    has_too_long: bool,
}

impl Entries {
    fn read(&mut self, piece: &[u8], take: &mut dyn FnMut(&[u8])) {
        for part in piece.split_inclusive(|byte| *byte == 0) {
            assert!(!part.is_empty());
            let size = limits::size(self.started.len() + part.len());
            if size > limits::GIT_ENTRY_SIZE_BYTES_MAX {
                self.has_too_long = true;
                self.started.clear();
                continue;
            }
            self.started.extend_from_slice(part);
            if self.started.ends_with(&[0]) {
                take(&self.started[..self.started.len() - 1]);
                self.started.clear();
            }
        }
        assert!(limits::size(self.started.len()) <= limits::GIT_ENTRY_SIZE_BYTES_MAX);
    }

    /// Whether everything has been taken.
    fn is_whole(&self) -> bool {
        assert!(!self.started.ends_with(&[0]), "whole entries have been taken");
        self.started.is_empty() && !self.has_too_long
    }
}

/// The answer of `git status --porcelain=v2 -z --branch`, see "Porcelain Format Version 2" in its
/// manual.
#[derive(Default)]
struct Status {
    /// `Some(None)` if there is no commit yet.
    commit: Option<Option<CommitId>>,
    is_untracked: bool,
    /// Something differs for sure.
    is_modified: bool,
    /// Files of which only the content seems to differ, while type and permissions are the same.
    /// If Git could not start a filter, this may be wrong.
    changed_files: Vec<Vec<u8>>,
    changed_files_total: u64,
    /// Something in the answer has an unknown form.
    is_unclear: bool,
    /// The next entry is not a record, but the former name of a renamed file.
    is_name_next: bool,
}

impl Status {
    fn take(&mut self, entry: &[u8]) {
        if self.is_name_next {
            self.is_name_next = false;
            return;
        }
        let (kind, rest) = entry.split_at(entry.len().min(2));
        match kind {
            b"# " => self.take_header(rest),
            b"1 " => self.take_change(rest),
            b"2 " => {
                self.is_modified = true;
                self.is_name_next = true;
            }
            b"u " => self.is_modified = true,
            b"? " => self.is_untracked = true,
            _ => self.is_unclear = true,
        }
        assert!(limits::size(self.changed_files.len()) <= limits::DOUBTFUL_FILES_MAX);
        assert!(limits::size(self.changed_files.len()) <= self.changed_files_total);
    }

    /// Headers with other names are no reason for doubt. New versions of Git may add some.
    fn take_header(&mut self, header: &[u8]) {
        let Some(commit) = header.strip_prefix(b"branch.oid ") else { return };
        let parsed = CommitId::parse(commit);
        let is_initial = commit == b"(initial)";
        let is_understood = parsed.is_some() != is_initial;
        if !is_understood {
            self.is_unclear = true;
            return;
        }
        self.commit = Some(parsed);
        assert_eq!(parsed.is_none(), is_initial);
    }

    /// Fields: state, submodule, permissions in the commit, index and folder, two identifiers, and
    /// the name, which can contain spaces.
    fn take_change(&mut self, record: &[u8]) {
        let fields: Vec<&[u8]> = record.splitn(8, |byte| *byte == b' ').collect();
        let [state, submodule, _, mode_in_index, mode_in_folder, _, _, name] = fields[..] else {
            self.is_unclear = true;
            return;
        };
        assert!(!fields.is_empty());
        let is_only_content =
            state == b".M" && submodule == b"N..." && mode_in_index == mode_in_folder;
        if !is_only_content {
            self.is_modified = true;
            return;
        }
        self.changed_files_total += 1;
        if self.changed_files_total <= limits::DOUBTFUL_FILES_MAX {
            self.changed_files.push(name.to_vec());
        }
        assert!(self.changed_files_total > 0);
    }
}

/// A repository in which Git is asked.
#[derive(Clone, Copy)]
enum Place<'a> {
    /// The one of the working directory. Git finds it as it does for the user.
    Main,
    /// The folder of a submodule.
    Submodule(&'a [u8]),
}

/// What is needed to run Git.
struct Git {
    path: CString,
    environment: Vec<CString>,
    /// Without variables that name another repository.
    submodule_environment: Vec<CString>,
}

/// How a run of Git ended.
struct Reply {
    is_success: bool,
    complaints: Complaints,
}

/// These make Git write a log, or read names in another way.
const UNWANTED_VARIABLES: [&[u8]; 8] = [
    b"GIT_TRACE",
    b"GIT_OPTIONAL_LOCKS",
    b"GIT_LITERAL_PATHSPECS",
    b"GIT_GLOB_PATHSPECS",
    b"GIT_NOGLOB_PATHSPECS",
    b"GIT_ICASE_PATHSPECS",
    b"LC_ALL",
    b"LANGUAGE",
];

const ADDED_VARIABLES: [&CStr; 5] = [
    // Git would otherwise write what it has found out into the index of the repository.
    c"GIT_OPTIONAL_LOCKS=0",
    // These have settings of their own, which a variable overrides.
    c"GIT_TRACE2=0",
    c"GIT_TRACE2_EVENT=0",
    c"GIT_TRACE2_PERF=0",
    c"LC_ALL=C",
];

/// Variables that describe one repository, as listed by `git rev-parse --local-env-vars`. Git
/// removes them too before it looks into a submodule. It keeps the settings among them.
const REPOSITORY_VARIABLES: [&[u8]; 13] = [
    b"GIT_ALTERNATE_OBJECT_DIRECTORIES",
    b"GIT_CONFIG",
    b"GIT_OBJECT_DIRECTORY",
    b"GIT_DIR",
    b"GIT_WORK_TREE",
    b"GIT_IMPLICIT_WORK_TREE",
    b"GIT_GRAFT_FILE",
    b"GIT_INDEX_FILE",
    b"GIT_NO_REPLACE_OBJECTS",
    b"GIT_REPLACE_REF_BASE",
    b"GIT_PREFIX",
    b"GIT_SHALLOW_FILE",
    b"GIT_COMMON_DIR",
];

/// The repository in a submodule is there or nowhere.
const SUBMODULE_VARIABLE: &CStr = c"GIT_DIR=.git";

/// Options for each run. The setting would start a program, which the system refuses. Without it,
/// Git does not even try.
const FIXED_ARGUMENTS: [&CStr; 4] = [c"git", c"--no-pager", c"-c", c"core.fsmonitor="];

/// Builds the environments for Git from the variables of the tool.
fn environments(variables: Vec<(OsString, OsString)>) -> (Vec<CString>, Vec<CString>) {
    let mut whole = Vec::with_capacity(variables.len() + ADDED_VARIABLES.len());
    let mut submodule = Vec::with_capacity(whole.capacity() + 1);
    for (name, value) in variables {
        let name = name.into_vec();
        let is_unwanted = UNWANTED_VARIABLES.contains(&&name[..]) || name.starts_with(b"GIT_TRACE");
        if is_unwanted {
            continue;
        }
        let is_local = REPOSITORY_VARIABLES.contains(&&name[..]);
        let entry = [&name[..], b"=", value.as_bytes()].concat();
        // The system ends each variable with its first zero, so there is none in it.
        let Ok(entry) = CString::new(entry) else { continue };
        if !is_local {
            submodule.push(entry.clone());
        }
        whole.push(entry);
    }
    whole.extend(ADDED_VARIABLES.map(CStr::to_owned));
    submodule.extend(ADDED_VARIABLES.map(CStr::to_owned));
    submodule.push(SUBMODULE_VARIABLE.to_owned());
    assert!(whole.len() >= ADDED_VARIABLES.len());
    assert!(submodule.len() <= whole.len() + 1);
    (whole, submodule)
}

/// Folders of `PATH` in which Git may be. With an entry such as `.`, a repository could bring a
/// program of its own.
fn absolute_folders(folders: &[u8]) -> Vec<u8> {
    let folders = folders.split(|byte| *byte == b':').filter(|folder| folder.starts_with(b"/"));
    let folders = folders.collect::<Vec<_>>().join(&b':');
    assert!(!folders.starts_with(b":"));
    assert!(!folders.ends_with(b":"));
    folders
}

impl Git {
    /// Finds Git as a shell does. Returns `None` if it is not installed.
    fn find() -> Option<Self> {
        const NAME: &[&CStr] = &[c"git"];
        let folders = std::env::var_os("PATH").map(|folders| absolute_folders(folders.as_bytes()));
        if folders.as_ref().is_some_and(Vec::is_empty) {
            return None;
        }
        let program = Program::find(NAME, folders.as_deref()).ok()?;
        let path = program.full_path(None);
        assert!(path.starts_with(b"/"));
        assert!(path.ends_with(b"/git"));
        let (environment, submodule_environment) = environments(std::env::vars_os().collect());
        assert!(submodule_environment.contains(&SUBMODULE_VARIABLE.to_owned()));
        Some(Self { path: CString::new(path).ok()?, environment, submodule_environment })
    }

    /// Asks Git something, and hands over each piece of its answer.
    fn ask(
        &self,
        place: Place<'_>,
        arguments: &[&CStr],
        receive: &mut dyn FnMut(&[u8]),
    ) -> Result<Reply, Reason> {
        assert!(!arguments.is_empty());
        assert!(arguments.iter().all(|argument| !argument.is_empty()));
        let mut words = FIXED_ARGUMENTS.to_vec();
        let folder;
        let environment = match place {
            Place::Main => &self.environment,
            Place::Submodule(path) => {
                folder = CString::new(path).map_err(|_| Reason::GitFailed)?;
                words.extend([c"-C", &folder]);
                &self.submodule_environment
            }
        };
        words.extend_from_slice(arguments);
        let mut complaints = Complaints::default();
        let end =
            helper::run_program(
                &self.path,
                &words,
                environment,
                &mut |output, piece| match output {
                    Output::Text => receive(piece),
                    Output::Errors => complaints.read(piece),
                },
            );
        match end {
            Ok(end) => Ok(Reply { is_success: end == ProgramEnd::Exited(0), complaints }),
            Err(ProgramProblem::System(_)) => Err(Reason::NotAllowed),
            Err(ProgramProblem::NotExecutable(_)) => Err(Reason::GitFailed),
        }
    }

    /// Asks something with a short answer of one line.
    fn ask_line(
        &self,
        place: Place<'_>,
        arguments: &[&CStr],
    ) -> Result<(Option<Vec<u8>>, Complaints), Reason> {
        let mut line = Vec::new();
        let reply = self.ask(place, arguments, &mut |piece| {
            let room = limits::index(limits::GIT_ENTRY_SIZE_BYTES_MAX) - line.len();
            line.extend_from_slice(&piece[..piece.len().min(room)]);
        })?;
        assert!(limits::size(line.len()) <= limits::GIT_ENTRY_SIZE_BYTES_MAX);
        let is_line = line.pop() == Some(b'\n');
        assert!(limits::size(line.len()) < limits::GIT_ENTRY_SIZE_BYTES_MAX);
        Ok(((reply.is_success && is_line).then_some(line), reply.complaints))
    }

    /// Asks something with an answer of many entries. Fails if there is anything but the answer.
    fn ask_entries(
        &self,
        place: Place<'_>,
        arguments: &[&CStr],
        take: &mut dyn FnMut(&[u8]),
    ) -> Result<(), Reason> {
        assert!(!arguments.is_empty());
        let mut entries = Entries::default();
        let reply = self.ask(place, arguments, &mut |piece| entries.read(piece, take))?;
        assert!(limits::size(entries.started.len()) <= limits::GIT_ENTRY_SIZE_BYTES_MAX);
        let is_complete = reply.is_success && entries.is_whole();
        if is_complete { Ok(()) } else { Err(Reason::GitFailed) }
    }

    fn status(
        &self,
        place: Place<'_>,
        ignore_submodules: &CStr,
        filters: &[CString],
    ) -> Result<(Status, Reply), Reason> {
        assert!(ignore_submodules.to_bytes().starts_with(b"--ignore-submodules="));
        assert!(limits::size(filters.len()) <= limits::FILTERS_MAX);
        let mut arguments = Vec::new();
        for filter in filters {
            arguments.extend([c"-c", filter]);
        }
        arguments.extend([
            c"status",
            c"--porcelain=v2",
            c"-z",
            c"--branch",
            c"--no-ahead-behind",
            c"--no-renames",
            c"--untracked-files=normal",
            ignore_submodules,
        ]);
        let (mut status, mut entries) = (Status::default(), Entries::default());
        let reply = self.ask(place, &arguments, &mut |piece| {
            entries.read(piece, &mut |entry| status.take(entry));
        })?;
        status.is_unclear |= !entries.is_whole() || status.commit.is_none();
        if status.changed_files.is_empty() {
            assert_eq!(status.changed_files_total, 0);
        }
        Ok((status, reply))
    }
}

/// What is known about one repository, without its submodules.
struct Finding {
    commit: Option<CommitId>,
    /// `None` if only a program could tell.
    modified: Option<bool>,
    untracked: bool,
    /// Submodules that still have to be examined.
    submodules: Vec<Vec<u8>>,
}

/// Counts the submodules of all repositories that belong to a lookup.
#[derive(Default)]
struct Tally {
    count: u64,
    paths_size_bytes: u64,
}

impl Tally {
    fn add(&mut self, path: &[u8]) -> Result<(), Reason> {
        assert!(self.count <= limits::SUBMODULES_MAX);
        assert!(self.paths_size_bytes <= limits::SUBMODULE_PATHS_SIZE_BYTES_MAX);
        let size = self.paths_size_bytes + limits::size(path.len());
        let is_too_much =
            self.count == limits::SUBMODULES_MAX || size > limits::SUBMODULE_PATHS_SIZE_BYTES_MAX;
        if is_too_much {
            return Err(Reason::TooManySubmodules);
        }
        self.count += 1;
        self.paths_size_bytes = size;
        assert!(self.paths_size_bytes >= self.count, "no path is empty");
        Ok(())
    }
}

/// The reason why Git has failed, as far as it can be told from its messages.
fn reason_of(complaints: &Complaints) -> Reason {
    let reasons = [
        (Complaint::NoRepository, Reason::NotRecognized),
        (Complaint::OtherOwner, Reason::OtherOwner),
        (Complaint::NoWorkTree, Reason::NoWorkingFiles),
        (Complaint::CannotStartProgram, Reason::ProgramNeeded),
    ];
    assert!(complaints.found.len() <= reasons.len());
    let reason = reasons.into_iter().find(|(complaint, _)| complaints.contain(*complaint));
    assert!(reason.is_some() != complaints.found.is_empty(), "each kind has a reason");
    reason.map_or(Reason::GitFailed, |(_, reason)| reason)
}

/// Name of the filter to which a setting belongs, such as `lfs` in `filter.lfs.clean`. Returns
/// `None` if it cannot be given to Git as an argument, where the first `=` ends a name.
fn filter_of(setting: &[u8]) -> Option<&[u8]> {
    assert!(!setting.contains(&0));
    let end = setting.iter().rposition(|byte| *byte == b'.')?;
    let name = setting[..end].strip_prefix(b"filter.")?;
    assert!(name.len() < setting.len());
    (!name.contains(&b'=')).then_some(name)
}

/// The path in an entry of `git ls-files --stage` if it is a submodule.
fn submodule_of(entry: &[u8]) -> Option<&[u8]> {
    const MODE: &[u8] = b"160000 ";
    const { assert!(MODE.len() == 7, "six digits and a space") };
    let rest = entry.strip_prefix(MODE)?;
    let tab = rest.iter().position(|byte| *byte == b'\t')?;
    assert!(tab < rest.len());
    Some(&rest[tab + 1..]).filter(|path| !path.is_empty())
}

fn join(folder: &[u8], name: &[u8]) -> Vec<u8> {
    assert!(folder.starts_with(b"/"));
    assert!(!name.is_empty());
    [folder.strip_suffix(b"/").unwrap_or(folder), b"/", name].concat()
}

/// Examines repositories, one after the other.
struct Examination {
    git: Git,
    tally: Tally,
}

impl Examination {
    /// Examines a repository, but only lists its submodules.
    fn examine(&mut self, place: Place<'_>, has_submodules: bool) -> Result<Finding, Reason> {
        const EXCEPT_SUBMODULES: &CStr = c"--ignore-submodules=dirty";
        let mut has_submodules = has_submodules;
        let ignore = if has_submodules { EXCEPT_SUBMODULES } else { c"--ignore-submodules=none" };
        let (mut status, mut reply) = self.git.status(place, ignore, &[])?;
        let mut filters = Vec::new();
        let mut is_program_needed = reply.complaints.contain(Complaint::CannotStartProgram);
        if is_program_needed {
            // For a submodule that nobody has announced, or for a filter.
            filters = self.filters(place)?;
            has_submodules = true;
            (status, reply) = self.git.status(place, EXCEPT_SUBMODULES, &as_arguments(&filters))?;
            is_program_needed = reply.complaints.contain(Complaint::CannotStartProgram);
        }
        if !reply.is_success {
            return Err(reason_of(&reply.complaints));
        }
        if status.is_unclear {
            return Err(Reason::GitFailed);
        }
        let mut finding = Finding {
            commit: status.commit.flatten(),
            modified: (!is_program_needed).then_some(false),
            untracked: status.is_untracked,
            submodules: Vec::new(),
        };
        let has_changed_files = status.changed_files_total > 0;
        let is_doubtful = is_program_needed && has_changed_files && !status.is_modified;
        let is_modified = if is_doubtful {
            self.is_any_unfiltered(place, &status, &filters)?
        } else {
            status.is_modified || has_changed_files
        };
        if is_modified {
            assert!(
                status.is_modified as u64 + status.changed_files_total > 0,
                "there is a reason"
            );
            finding.modified = Some(true);
        } else if has_submodules {
            finding.submodules = self.submodules(place)?;
        }
        Ok(finding)
    }

    /// Names of all filters. For each one, Git might want to start a program.
    fn filters(&self, place: Place<'_>) -> Result<Vec<Vec<u8>>, Reason> {
        const PATTERN: &CStr = c"^filter\\..*\\.(clean|process|required)$";
        let mut names: Vec<Vec<u8>> = Vec::new();
        let mut entries = Entries::default();
        let mut is_usable = true;
        let arguments = [c"config", c"-z", c"--name-only", c"--get-regexp", PATTERN];
        // Git reports an error if there are none.
        self.git.ask(place, &arguments, &mut |piece| {
            entries.read(piece, &mut |setting| match filter_of(setting) {
                Some(name) if names.iter().any(|known| known == name) => {}
                Some(name) if limits::size(names.len()) < limits::FILTERS_MAX => {
                    names.push(name.to_vec());
                }
                _ => is_usable = false,
            });
        })?;
        assert!(limits::size(names.len()) <= limits::FILTERS_MAX);
        assert!(names.iter().all(|name| !name.contains(&b'=')));
        is_usable &= entries.is_whole();
        if is_usable { Ok(names) } else { Err(Reason::ProgramNeeded) }
    }

    /// Whether one of the changed files has no filter, so that Git's answer is right for it. Fails
    /// if there are too many to find out.
    fn is_any_unfiltered(
        &self,
        place: Place<'_>,
        status: &Status,
        filters: &[Vec<u8>],
    ) -> Result<bool, Reason> {
        assert!(!status.changed_files.is_empty());
        assert!(!status.is_modified, "the answer would be known");
        if status.changed_files_total > limits::DOUBTFUL_FILES_MAX {
            return Ok(false);
        }
        let folder = self.top_folder(place)?;
        let files: Result<Vec<CString>, _> =
            status.changed_files.iter().map(|name| CString::new(join(&folder, name))).collect();
        let files = files.map_err(|_| Reason::GitFailed)?;
        let mut arguments = vec![c"check-attr", c"-z", c"filter", c"--"];
        arguments.extend(files.iter().map(|file| file.as_c_str()));
        let (mut position, mut is_any) = (0_u64, false);
        self.git.ask_entries(place, &arguments, &mut |entry| {
            // Each file has three entries: its name, the word `filter`, and the name of the filter.
            let is_value = position % 3 == 2;
            is_any |= is_value && !filters.iter().any(|filter| filter == entry);
            position += 1;
        })?;
        let is_expected = position == status.changed_files_total * 3;
        if is_expected { Ok(is_any) } else { Err(Reason::GitFailed) }
    }

    /// Lists the submodules of a repository that have been downloaded.
    fn submodules(&mut self, place: Place<'_>) -> Result<Vec<Vec<u8>>, Reason> {
        let folder = self.top_folder(place)?;
        let arguments = [c"ls-files", c"--stage", c"-z", c"--full-name", c"--", c":/"];
        let mut found = Vec::new();
        let mut result = Ok(());
        let tally = &mut self.tally;
        self.git.ask_entries(place, &arguments, &mut |entry| {
            let Some(path) = submodule_of(entry) else { return };
            if result.is_ok() {
                result = tally.add(path);
                found.push(join(&folder, path));
            }
        })?;
        result?;
        assert!(limits::size(found.len()) <= limits::SUBMODULES_MAX);
        found.retain(|folder| {
            let git = join(folder, b".git");
            Path::new(std::ffi::OsStr::from_bytes(&git)).symlink_metadata().is_ok()
        });
        Ok(found)
    }

    /// Full path of the top folder of a repository.
    fn top_folder(&self, place: Place<'_>) -> Result<Vec<u8>, Reason> {
        if let Place::Submodule(folder) = place {
            assert!(folder.starts_with(b"/"));
            assert!(!folder.ends_with(b"/"));
            return Ok(folder.to_vec());
        }
        let (folder, complaints) = self.git.ask_line(place, &[c"rev-parse", c"--show-toplevel"])?;
        let folder = folder.filter(|folder| folder.starts_with(b"/"));
        folder.ok_or_else(|| reason_of(&complaints))
    }

    /// Examines the submodules, and those inside of them. Returns whether any of them differs.
    /// Fails if that is unknown.
    fn examine_submodules(&mut self, submodules: Vec<Vec<u8>>) -> Result<bool, Reason> {
        assert!(!submodules.is_empty());
        assert!(limits::size(submodules.len()) <= self.tally.count);
        let mut waiting = submodules;
        let mut result = Ok(false);
        for _ in 0..=limits::SUBMODULES_MAX {
            let Some(folder) = waiting.pop() else {
                return result;
            };
            let has_submodules = Path::new(std::ffi::OsStr::from_bytes(&folder))
                .join(".gitmodules")
                .symlink_metadata()
                .is_ok();
            match self.examine(Place::Submodule(&folder), has_submodules) {
                Ok(finding) => {
                    if finding.untracked {
                        return Ok(true);
                    }
                    match finding.modified {
                        Some(true) => return Ok(true),
                        Some(false) => {}
                        None => result = result.and(Err(Reason::ProgramNeeded)),
                    }
                    waiting.extend(finding.submodules);
                }
                // Another one may still have a change.
                Err(reason) => result = result.and(Err(reason)),
            }
        }
        assert!(waiting.is_empty(), "all submodules have been counted");
        result
    }
}

fn as_arguments(filters: &[Vec<u8>]) -> Vec<CString> {
    let arguments = filters.iter().map(|name| [b"filter.", &name[..], b".required=false"].concat());
    let arguments: Vec<_> = arguments.filter_map(|text| CString::new(text).ok()).collect();
    assert_eq!(arguments.len(), filters.len(), "names from Git contain no zero");
    assert!(limits::size(arguments.len()) <= limits::FILTERS_MAX);
    arguments
}

/// The whole lookup. Sends what is known on the way, in case the time is up before the end.
fn examine_working_directory(messenger: &Messenger) -> GitInformation {
    let trail = find_trail();
    let has_submodules = match trail {
        Trail::Nothing => return GitInformation::no_repository(None),
        Trail::Doubtful => false,
        Trail::Clear { has_submodules } => has_submodules,
    };
    let Some(git) = Git::find() else {
        return GitInformation::incomplete(Reason::NotInstalled, None);
    };
    let failure = |reason: Reason, commit: Option<CommitId>| match reason {
        Reason::NotRecognized => {
            let is_clear = trail != Trail::Doubtful;
            GitInformation::no_repository(is_clear.then_some(Reason::NotRecognized))
        }
        reason => GitInformation::incomplete(reason, commit),
    };
    let mut commit = None;
    let question = [c"rev-parse", c"--verify", c"--quiet", c"HEAD"];
    match git.ask_line(Place::Main, &question) {
        Err(reason) => return failure(reason, None),
        Ok((Some(line), _)) => {
            commit = CommitId::parse(&line);
            let known = GitInformation::incomplete(Reason::Unexpected, commit);
            messenger.send(&encode(&known, false));
        }
        // There is no commit yet, or no repository.
        Ok((None, complaints)) => match reason_of(&complaints) {
            Reason::GitFailed => {}
            reason => return failure(reason, None),
        },
    }
    assert!(git.path.to_bytes().starts_with(b"/"));
    let mut examination = Examination { git, tally: Tally::default() };
    let finding = match examination.examine(Place::Main, has_submodules) {
        Ok(finding) => finding,
        Err(reason) => return failure(reason, commit),
    };
    complete(&mut examination, finding, messenger)
}

/// Examines the submodules if they matter, and puts everything together.
fn complete(
    examination: &mut Examination,
    finding: Finding,
    messenger: &Messenger,
) -> GitInformation {
    let known = GitInformation {
        untracked: Some(finding.untracked),
        ..GitInformation::incomplete(Reason::ProgramNeeded, finding.commit)
    };
    assert_eq!(known.lookup, Lookup::Incomplete);
    let mut modified = finding.modified.ok_or(Reason::ProgramNeeded);
    if !finding.submodules.is_empty() {
        assert_ne!(modified, Ok(true), "they are not listed then");
        messenger.send(&encode(&known, false));
        match examination.examine_submodules(finding.submodules) {
            Ok(false) => {}
            result => modified = result,
        }
    }
    let information = match modified {
        Ok(modified) => GitInformation {
            lookup: Lookup::Complete,
            problem: None,
            modified: Some(modified),
            ..known
        },
        Err(reason) => GitInformation { problem: Some(reason), ..known },
    };
    information.check();
    information
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: only full identifiers count as commits. Method: parse texts with the right number of
    /// digits, one less and one more, and with other characters.
    #[test]
    fn commits_have_40_or_64_digits() {
        for (count, is_valid) in
            [(0, false), (39, false), (40, true), (41, false), (63, false), (64, true), (65, false)]
        {
            let text = "0a".repeat(33)[..count].to_owned();
            let commit = CommitId::parse(text.as_bytes());
            assert_eq!(commit.map(|commit| commit.as_str().to_owned()), is_valid.then_some(text));
        }
        for other in ["g", "A", " ", "\n", "é"] {
            let text = format!("{}{other}", "0".repeat(40 - other.len()));
            assert_eq!(CommitId::parse(text.as_bytes()), None, "{other:?}");
        }
    }

    const COMMIT: &str = "4a4afad0123456789012345678901234567890ab";

    /// Reads an answer in pieces of the given size.
    fn read_status(answer: &[u8], piece_size: usize) -> Status {
        let (mut status, mut entries) = (Status::default(), Entries::default());
        for piece in answer.chunks(piece_size) {
            entries.read(piece, &mut |entry| status.take(entry));
        }
        status.is_unclear |= !entries.is_whole() || status.commit.is_none();
        status
    }

    /// What an answer means: modified, untracked, changed files, and whether it is unclear.
    fn meaning(answer: &str) -> (bool, bool, Vec<String>, bool) {
        let answer = format!("# branch.oid {COMMIT}\0# branch.head main\0{answer}");
        let mut meanings = [1, 7, 1000].map(|piece_size| {
            let status = read_status(answer.as_bytes(), piece_size);
            assert_eq!(status.commit, Some(CommitId::parse(COMMIT.as_bytes())));
            let files = status.changed_files.iter();
            let files = files.map(|name| String::from_utf8(name.clone()).unwrap()).collect();
            (status.is_modified, status.is_untracked, files, status.is_unclear)
        });
        assert_eq!(meanings[0], meanings[1], "pieces of 7 bytes");
        assert_eq!(meanings[0], meanings[2], "in one piece");
        std::mem::take(&mut meanings[0])
    }

    const HASHES: &str = "5626abf0f72e58d7a153368ba57db4c673c0e171 \
        5626abf0f72e58d7a153368ba57db4c673c0e171";

    /// Goal: 004/FR-002: each kind of record has its meaning, and nothing unknown counts as "no".
    /// Method: evaluate records as Git 2.43 writes them, and some that do not exist.
    #[test]
    fn records_of_git_are_understood() {
        let nothing = Vec::<String>::new;
        assert_eq!(meaning(""), (false, false, nothing(), false));
        assert_eq!(meaning("? new file\0"), (false, true, nothing(), false));
        let changed = |record: &str| meaning(&format!("{record} {HASHES} a b\0"));
        let content = changed("1 .M N... 100644 100644 100644");
        assert_eq!(content, (false, false, vec!["a b".to_owned()], false));
        for record in [
            "1 M. N... 100644 100644 100644", // Staged.
            "1 MM N... 100644 100644 100644", // Staged, and changed again.
            "1 .M N... 100644 100644 100755", // Made executable.
            "1 .T N... 100644 100644 120000", // Replaced by a link.
            "1 .D N... 100644 100644 000000", // Deleted.
            "1 .A N... 000000 000000 100644", // Will be added.
            "1 .M S.M. 160000 160000 160000", // Changed in the submodule.
            "1 .M SC.. 160000 160000 160000", // Other commit in the submodule.
        ] {
            assert_eq!(changed(record), (true, false, nothing(), false), "{record}");
        }
        let conflict = format!("u UU N... 100644 100644 100644 100644 {HASHES} {COMMIT} a\0");
        assert_eq!(meaning(&conflict), (true, false, nothing(), false));
        // The former name follows as an entry of its own, and could look like a record.
        let renamed = format!("2 R. N... 100644 100644 100644 {HASHES} R100 c\0? a\0");
        assert_eq!(meaning(&renamed), (true, false, nothing(), false));
        let line_break = format!("1 .M N... 100644 100644 100644 {HASHES} a\n? b\0? new\n? line\0");
        assert_eq!(meaning(&line_break), (false, true, vec!["a\n? b".to_owned()], false));
        for unknown in ["3 x\0", "x\0", "\0", "1 .M N... 100644\0", "? new"] {
            assert!(meaning(unknown).3, "{unknown:?}");
        }
    }

    /// Goal: the commit is read from the answer in all its forms. Method: use 40 and 64 digits, a
    /// repository without a commit, and headers that are wrong or missing.
    #[test]
    fn the_commit_is_read_from_the_answer() {
        let commit = |answer: &str| {
            let status = read_status(answer.as_bytes(), 1000);
            assert_ne!(status.commit.is_some(), status.is_unclear, "{answer:?}");
            status.commit
        };
        let long = "ab".repeat(32);
        assert_eq!(commit(&format!("# branch.oid {long}\0")).unwrap().unwrap().as_str(), long);
        assert_eq!(commit("# branch.oid (initial)\0# branch.head main\0"), Some(None));
        for other in ["", "# branch.oid 12345\0", "# branch.oid \0", "# branch.head main\0"] {
            assert_eq!(commit(other), None, "{other:?}");
        }
    }

    /// Goal: an answer that is cut off is never taken for a whole one. Method: cut one after each
    /// byte. Only between two entries, the cut cannot be seen in the answer. There, the exit status
    /// of Git tells it.
    #[test]
    fn cut_answers_are_noticed() {
        let change = format!("1 .M N... 100644 100644 100644 {HASHES} a\0");
        let answer = format!("# branch.oid {COMMIT}\0# branch.head main\0{change}? new\0");
        let mut whole = 0;
        for length in 0..=answer.len() {
            let status = read_status(&answer.as_bytes()[..length], 5);
            let is_between = answer[..length].ends_with('\0');
            assert_eq!(status.is_unclear, !is_between, "{length} bytes");
            whole += u32::from(is_between);
        }
        assert_eq!(whole, 4);
    }

    /// Goal: entries of up to 16 KiB are read, and longer ones are noticed, without affecting the
    /// next one. Method: read entries of a size around the limit, in pieces of different sizes.
    #[test]
    fn long_entries_are_noticed() {
        let limit = limits::index(limits::GIT_ENTRY_SIZE_BYTES_MAX);
        for (size, is_read) in [(limit - 1, true), (limit, true), (limit + 1, false)] {
            let answer = [vec![b'x'; size - 1], b"\0next\0".to_vec()].concat();
            for piece_size in [1000, limit, answer.len()] {
                let (mut sizes, mut entries) = (Vec::new(), Entries::default());
                for piece in answer.chunks(piece_size) {
                    entries.read(piece, &mut |entry| sizes.push(entry.len()));
                }
                assert_eq!(entries.is_whole(), is_read, "{size} in pieces of {piece_size}");
                assert_eq!(sizes.contains(&(size - 1)), is_read);
                assert_eq!(sizes.last(), Some(&4));
            }
        }
    }

    /// Goal: the messages of Git lead to the reasons of the contract. Method: read real messages of
    /// different versions, in pieces of each size.
    #[test]
    fn messages_of_git_are_understood() {
        for (message, expected) in [
            (
                "fatal: not a git repository (or any of the parent directories): .git\n",
                Reason::NotRecognized,
            ),
            (
                "fatal: not a git repository (or any parent up to mount point /)\nStopping at \
                 filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).\n",
                Reason::NotRecognized,
            ),
            ("fatal: this operation must be run in a work tree\n", Reason::NoWorkingFiles),
            ("fatal: detected dubious ownership in repository at '/x'\n", Reason::OtherOwner),
            ("fatal: unsafe repository ('/x' is owned by someone else)\n", Reason::OtherOwner),
            (
                "error: cannot fork to run external filter 'x'\n\
                 error: external filter 'x' failed\n",
                Reason::ProgramNeeded,
            ),
            ("fatal: cannot fork() for git: Operation not permitted\n", Reason::ProgramNeeded),
            ("fatal: index file corrupt\n", Reason::GitFailed),
            ("", Reason::GitFailed),
        ] {
            let message = format!("{}{message}", "warning: something else\n".repeat(20));
            for piece_size in [1, 13, 4096] {
                let mut complaints = Complaints::default();
                message.as_bytes().chunks(piece_size).for_each(|piece| complaints.read(piece));
                assert_eq!(reason_of(&complaints), expected, "{message}");
            }
        }
    }

    /// Goal: the second procedure reads settings and lists correctly. Method: give it names with
    /// special characters, and entries that are no submodules.
    #[test]
    fn names_of_filters_and_submodules_are_read() {
        let filter = |setting: &'static str| filter_of(setting.as_bytes());
        assert_eq!(filter("filter.lfs.clean"), Some(&b"lfs"[..]));
        assert_eq!(filter("filter.a.b c.required"), Some(&b"a.b c"[..]));
        for unusable in ["filter.a=b.clean", "filter", "", "other.lfs.clean"] {
            assert_eq!(filter(unusable), None, "{unusable}");
        }
        let submodule = |line: &str| {
            submodule_of(line.as_bytes()).map(|path| String::from_utf8(path.to_vec()).unwrap())
        };
        assert_eq!(submodule(&format!("160000 {COMMIT} 0\ta b\tc")), Some("a b\tc".to_owned()));
        for other in [format!("100644 {COMMIT} 0\ta"), format!("160000 {COMMIT} 0"), String::new()]
        {
            assert_eq!(submodule(&other), None, "{other}");
        }
    }

    /// Goal: Git gets the variables of the user, except those that would make it write something or
    /// look elsewhere. Method: build both environments from some of each kind.
    #[test]
    fn git_gets_a_suitable_environment() {
        let variables = [
            ("HOME", "/home/x"),
            ("GIT_TRACE", "/tmp/log"),
            ("GIT_TRACE2_EVENT", "/tmp/log"),
            ("GIT_TRACE_SETUP", "1"),
            ("GIT_OPTIONAL_LOCKS", "1"),
            ("LC_ALL", "de_DE.UTF-8"),
            ("GIT_DIR", "x"),
            ("GIT_CONFIG_COUNT", "0"),
        ];
        let variables = variables.map(|(name, value)| (name.into(), value.into())).to_vec();
        let (whole, submodule) = environments(variables);
        let added = ADDED_VARIABLES.map(|variable| variable.to_str().unwrap());
        let list = |environment: &[CString]| -> Vec<String> {
            environment.iter().map(|entry| entry.to_str().unwrap().to_owned()).collect()
        };
        let expected = [&["HOME=/home/x", "GIT_DIR=x", "GIT_CONFIG_COUNT=0"], &added[..]].concat();
        assert_eq!(list(&whole), expected);
        let expected = [&["HOME=/home/x", "GIT_CONFIG_COUNT=0"], &added[..], &["GIT_DIR=.git"]];
        assert_eq!(list(&submodule), expected.concat());
    }

    /// Goal: a repository cannot bring its own Git. Method: leave relative folders out of `PATH`.
    #[test]
    fn only_absolute_folders_count() {
        for (folders, expected) in [
            ("/usr/bin:/bin", "/usr/bin:/bin"),
            (".:/usr/bin::bin:/bin:", "/usr/bin:/bin"),
            (".", ""),
            ("", ""),
        ] {
            assert_eq!(absolute_folders(folders.as_bytes()), expected.as_bytes(), "{folders}");
        }
    }

    /// Goal: at most 1,000 submodules with 256 KiB of paths are examined. Method: count up to each
    /// limit and one more.
    #[test]
    fn submodules_are_counted() {
        let mut tally = Tally::default();
        for _ in 0..limits::SUBMODULES_MAX {
            assert_eq!(tally.add(b"x"), Ok(()));
        }
        assert_eq!(tally.add(b"x"), Err(Reason::TooManySubmodules));
        let half = vec![b'x'; limits::index(limits::SUBMODULE_PATHS_SIZE_BYTES_MAX / 2)];
        let mut tally = Tally::default();
        assert_eq!(tally.add(&half), Ok(()));
        assert_eq!(tally.add(&half), Ok(()));
        assert_eq!(tally.add(b"x"), Err(Reason::TooManySubmodules));
    }

    /// Goal: the tool understands every message of the helper, and never takes a lookup that has
    /// not ended for a complete one. Method: pass on all combinations of what can be known.
    #[test]
    fn messages_keep_their_meaning() {
        let commit = CommitId::parse(COMMIT.as_bytes());
        let mut messages = 0;
        let mut pass_on = |lookup, problem, modified, untracked| {
            let known = GitInformation { lookup, problem, commit, modified, untracked };
            assert_eq!(decode(&encode(&known, true)), (known, true));
            messages += 1;
        };
        for reason in Reason::ALL {
            for untracked in [None, Some(false), Some(true)] {
                pass_on(Lookup::Incomplete, Some(reason), None, untracked);
            }
        }
        for (modified, untracked) in [(false, false), (false, true), (true, false), (true, true)] {
            pass_on(Lookup::Complete, None, Some(modified), Some(untracked));
        }
        for none in [None, Some(Reason::NotRecognized)].map(GitInformation::no_repository) {
            assert_eq!(decode(&encode(&none, true)), (none, true));
        }
        assert_eq!(messages, 34);
    }

    /// Goal: the reason tells what happened to the helper. Method: conclude from a message in the
    /// middle, at the end and none, in time and too late, and from a failed start.
    #[test]
    fn missing_answers_have_a_reason() {
        let commit = CommitId::parse(COMMIT.as_bytes());
        let partly = GitInformation::incomplete(Reason::Unexpected, commit);
        let finished = GitInformation::incomplete(Reason::GitFailed, commit);
        for (is_late, reason) in [(true, Reason::TimeLimit), (false, Reason::Unexpected)] {
            let conclude = |last: Option<Message>| conclude(Ok(Answer { last, is_late }));
            assert_eq!(conclude(None), GitInformation::incomplete(reason, None));
            let expected = GitInformation::incomplete(reason, commit);
            assert_eq!(conclude(Some(encode(&partly, false))), expected);
            assert_eq!(conclude(Some(encode(&finished, true))), finished);
        }
        let refused = conclude(Err(SystemError::new(1)));
        assert_eq!(refused, GitInformation::incomplete(Reason::NotAllowed, None));
    }
}
