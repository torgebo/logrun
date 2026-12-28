//! Git information in records (spec 004). Each test creates repositories in certain states and
//! compares the record of a run with what plain Git says. The states have the numbers of the list
//! in `specs/004-git-commit-history/tasks.md`.

mod common;

use common::{GitRecord, LOGRUN, Place, Repository, fingerprint, processes_in, run, text, wait};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

const NEEDS_PROGRAM: &str = "an external program is needed";
const GIT_FAILED: &str = "git failed";
const NOT_RECOGNIZED: &str = "git does not recognize the repository";
const NO_WORKING_FILES: &str = "there are no working files here";
const TIME_LIMIT: &str = "the time limit was reached";

/// Where and with which variables the tool and Git are run.
struct Situation<'a> {
    repository: &'a Repository<'a>,
    directory: PathBuf,
    variables: Vec<(&'static str, String)>,
}

impl<'a> Situation<'a> {
    fn of(repository: &'a Repository<'a>) -> Self {
        Self { repository, directory: repository.directory.clone(), variables: Vec::new() }
    }

    fn within(mut self, folder: impl AsRef<Path>) -> Self {
        self.directory = self.directory.join(folder);
        self
    }

    fn with(mut self, name: &'static str, value: &Path) -> Self {
        self.variables.push((name, value.to_str().unwrap().to_owned()));
        self
    }

    fn command(&self, program: &str) -> Command {
        let mut command = self.repository.command(program);
        command.current_dir(&self.directory).envs(self.variables.clone());
        command
    }

    /// Runs a command through the tool, which must not say anything, and returns what the record
    /// says about Git. Other tests may keep the computer busy, so the time limit is long.
    fn record(&self, arguments: &[&str]) -> GitRecord {
        let mut command = self.command(LOGRUN);
        command.args(arguments).env("LOGRUN_GIT_WAIT_MS_MAX", "10000");
        let output = run(&mut command);
        assert_eq!(text(&output.stderr), "");
        assert_eq!(output.status.code(), Some(0));
        self.repository.place.last_git_record()
    }

    /// The identifier of the commit, `modified` and `untracked`, as plain Git reports them.
    fn plain(&self) -> (Option<String>, Option<bool>, Option<bool>) {
        let git = |arguments: &[&str]| {
            let mut command = self.command("git");
            command.args(arguments).env("GIT_OPTIONAL_LOCKS", "0");
            let output = run(&mut command);
            output.status.success().then(|| text(&output.stdout))
        };
        let commit = git(&["rev-parse", "--verify", "--quiet", "HEAD"]);
        let options = ["--porcelain", "--untracked-files=normal", "--ignore-submodules=none"];
        let state = git(&[&["status"], &options[..]].concat());
        let any = |is_new: bool| {
            let lines = state.as_ref()?.lines();
            Some(lines.into_iter().any(|line| line.starts_with("??") == is_new))
        };
        (commit.map(|commit| commit.trim().to_owned()), any(false), any(true))
    }

    /// Goal of most tests here: the record says the same as plain Git.
    fn agrees(&self, title: &str) -> GitRecord {
        let record = self.record(&["true"]);
        let (commit, modified, untracked) = self.plain();
        assert!(modified.is_some(), "{title}: Git itself fails");
        let (lookup, problem) = ("complete".to_owned(), None);
        let expected = GitRecord { lookup, problem, commit, modified, untracked };
        assert_eq!(record, expected, "{title}");
        record
    }

    /// The record says that something is unknown, and why. The commit is known if Git knows it.
    fn is_incomplete(&self, title: &str, problem: &str) {
        let record = self.record(&["true"]);
        let (commit, _, untracked) = self.plain();
        let untracked = if problem == NEEDS_PROGRAM { untracked } else { None };
        let expected = GitRecord {
            lookup: "incomplete".to_owned(),
            problem: Some(problem.to_owned()),
            commit,
            modified: None,
            untracked,
        };
        assert_eq!(record, expected, "{title}");
    }

    fn has_no_repository(&self, title: &str, problem: Option<&str>) {
        let expected = GitRecord {
            lookup: "no_repository".to_owned(),
            problem: problem.map(str::to_owned),
            commit: None,
            modified: None,
            untracked: None,
        };
        assert_eq!(self.record(&["true"]), expected, "{title}");
    }
}

/// Checks a state in which the record has to agree with Git, and what both say.
fn agree(repository: &Repository<'_>, title: &str, modified: bool, untracked: bool) {
    let record = Situation::of(repository).agrees(title);
    assert_eq!((record.modified, record.untracked), (Some(modified), Some(untracked)), "{title}");
}

/// Goal: 004/FR-002 and FR-003, states 1 to 6 and 12. Method: change files in the usual ways.
#[test]
fn changes_and_new_files_are_told_apart() {
    let place = Place::new("git-changes");
    let repository = Repository::new(&place, "a repository");
    agree(&repository, "1: clean", false, false);
    repository.write("a", "changed\n");
    agree(&repository, "2: file changed", true, false);
    repository.git(&["add", "."]);
    agree(&repository, "3: staged", true, false);
    repository.write("a", "one\n");
    agree(&repository, "4: staged and undone", true, false);
    let repository = Repository::new(&place, "new");
    repository.write("new", "x");
    agree(&repository, "5: new file", false, true);
    repository.git(&["add", "--intent-to-add", "new"]);
    agree(&repository, "6: new file, intended to be added", true, false);
    let repository = Repository::new(&place, "names");
    repository.write("new\n? line", "x");
    repository.write("a", "changed\n");
    agree(&repository, "12: line break in a name", true, true);
}

/// Goal: the same for changes of other kinds, states 7 to 11. Method: delete, rename and replace
/// files, and add some that Git ignores.
#[test]
fn unusual_changes_are_noticed() {
    let place = Place::new("git-unusual");
    let changed = |name: &str, change: &dyn Fn(&Repository<'_>), modified: bool| {
        let repository = Repository::new(&place, name);
        change(&repository);
        agree(&repository, name, modified, false);
    };
    let file = |repository: &Repository<'_>| repository.directory.join("a");
    changed("7-deleted", &|repository| std::fs::remove_file(file(repository)).unwrap(), true);
    changed("8-renamed", &|repository| drop(repository.git(&["mv", "a", "c"])), true);
    let executable = std::fs::Permissions::from_mode(0o755);
    let run_by_all = |repository: &Repository<'_>| {
        std::fs::set_permissions(file(repository), executable.clone()).unwrap();
    };
    changed("9-executable", &run_by_all, true);
    let ignored = |repository: &Repository<'_>| {
        repository.write("x.log", "x");
        std::fs::create_dir(repository.directory.join("empty")).unwrap();
    };
    changed("10-ignored", &ignored, false);
    let link = |repository: &Repository<'_>| {
        std::fs::remove_file(file(repository)).unwrap();
        std::os::unix::fs::symlink("folder/b", file(repository)).unwrap();
    };
    changed("11-link", &link, true);
}

/// Goal: repositories without a commit and in the middle of a merge, states 13 to 15. Method:
/// create both, and look at the commit too.
#[test]
fn unfinished_states_are_recorded() {
    let place = Place::new("git-unfinished");
    let repository = Repository::empty(&place, "empty");
    repository.write("a", "one\n");
    let record = Situation::of(&repository).agrees("13: no commit, new files");
    assert_eq!((record.commit, record.untracked), (None, Some(true)));
    repository.git(&["add", "."]);
    agree(&repository, "14: no commit, files added", true, false);
    let repository = Repository::new(&place, "conflict");
    repository.git(&["checkout", "--quiet", "-b", "other"]);
    repository.write("a", "2\n");
    repository.commit("two");
    repository.git(&["checkout", "--quiet", "main"]);
    repository.write("a", "3\n");
    repository.commit("three");
    assert!(!repository.try_git(&["merge", "other"]).status.success());
    agree(&repository, "15: merge conflict", true, false);
}

/// Goal: repositories inside of others, states 16 to 18. Method: put one there, add it without
/// making it a submodule, and change it.
#[test]
fn nested_repositories_are_part_of_the_state() {
    let place = Place::new("git-nested");
    let outer = Repository::new(&place, "outer");
    let inner = Repository::new(&place, "outer/inner");
    agree(&outer, "16: another repository inside", false, true);
    agree(&inner, "16: the inner one", false, false);
    outer.commit("inner");
    agree(&outer, "17: added without .gitmodules", false, false);
    inner.write("new", "x");
    agree(&outer, "18: new file in the inner one", true, false);
}

/// Goal: 004/FR-002 for submodules, states 19 to 22, 25 and 26. Method: change a submodule in all
/// ways that Git reports. Git would start itself for each of them, which it cannot do here.
#[test]
fn submodules_are_examined() {
    let place = Place::new("git-submodules");
    let source = Repository::new(&place, "source");
    let outer = Repository::new(&place, "outer");
    let module = outer.add_submodule(&source, "a module");
    agree(&outer, "19: submodule, clean", false, false);
    module.write("new", "x");
    agree(&outer, "20: new file in the submodule", true, false);
    Situation::of(&outer).within("folder").agrees("20: from a folder below the top");
    std::fs::remove_file(module.directory.join("new")).unwrap();
    module.write("a", "changed\n");
    agree(&outer, "21: file changed in the submodule", true, false);
    module.commit("changed");
    agree(&outer, "22: other commit in the submodule", true, false);
    outer.commit("other commit");
    agree(&outer, "19: the same, committed", false, false);
    let program = Trace::new(&place);
    module.git(&["config", "core.fsmonitor", &program.path()]);
    agree_without_trace(&outer, &program, "26: submodule that names a program", false);
    module.write("new", "x");
    agree_without_trace(&outer, &program, "26: the same with a new file", true);
    outer.git(&["submodule", "--quiet", "deinit", "--force", "a module"]);
    agree(&outer, "25: submodule without files", false, false);
}

/// Goal: submodules inside submodules, states 23 and 24. Method: nest three, change the innermost
/// one, and run the tool in the folders of all of them.
#[test]
fn submodules_inside_submodules_are_examined() {
    let place = Place::new("git-levels");
    let third = Repository::new(&place, "third");
    let second = Repository::new(&place, "second");
    second.add_submodule(&third, "module");
    let first = Repository::new(&place, "first");
    first.add_submodule(&second, "module");
    let outer = Repository::new(&place, "outer");
    outer.add_submodule(&first, "module");
    agree(&outer, "23: three levels, clean", false, false);
    let innermost = outer.directory.join("module/module/module");
    Repository::existing(&place, innermost.clone()).write("a", "changed\n");
    agree(&outer, "24: innermost file changed", true, false);
    let mut directory = innermost;
    while directory != outer.directory {
        agree(&Repository::existing(&place, directory.clone()), "24: inside", true, false);
        directory.pop();
    }
}

/// A program that leaves a trace when it is started. As a filter, which gets no arguments, it
/// replaces each letter, so that without it, every file with this filter seems to be changed. That is
/// also the case with Git LFS.
struct Trace {
    program: PathBuf,
    trace: PathBuf,
}

impl Trace {
    fn new(place: &Place) -> Self {
        let (program, trace) = (place.directory.join("program"), place.directory.join("trace"));
        std::fs::write(
            &program,
            format!("#!/bin/sh\necho x >> '{}'\n[ $# -gt 0 ] || tr a-y b-z\n", trace.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { program, trace }
    }

    fn path(&self) -> String {
        self.program.to_str().unwrap().to_owned()
    }

    /// Whether the program has been started since the last call.
    fn take(&self) -> bool {
        std::fs::remove_file(&self.trace).is_ok()
    }
}

/// As `agree`, and the tool has not started the program. Whether Git does so depends on the state.
fn agree_without_trace(repository: &Repository<'_>, program: &Trace, title: &str, modified: bool) {
    program.take();
    let situation = Situation::of(repository);
    situation.record(&["true"]);
    assert!(!program.take(), "{title}: the program has been started");
    let record = situation.agrees(title);
    assert_eq!(record.modified, Some(modified), "{title}");
}

fn set_time(repository: &Repository<'_>, name: &str, time: SystemTime) {
    let file = std::fs::File::options().append(true).open(repository.directory.join(name));
    file.unwrap().set_modified(time).unwrap();
}

/// Long ago, so that Git relies on the time of the file.
const SETTLED: SystemTime = SystemTime::UNIX_EPOCH;

fn soon() -> SystemTime {
    SystemTime::now() + Duration::from_secs(60)
}

/// A repository in which a filter treats the file `a`. Git compares files with a later time than
/// its index again, which `time` decides.
fn filtered<'a>(
    place: &'a Place,
    name: &str,
    program: &Trace,
    is_required: bool,
    time: SystemTime,
) -> Repository<'a> {
    let repository = Repository::empty(place, name);
    repository.git(&["config", "filter.x.clean", &program.path()]);
    repository.git(&["config", "filter.x.required", if is_required { "true" } else { "false" }]);
    repository.git(&["config", "filter.unused.process", &program.path()]);
    repository.write("a", "one\n");
    repository.write("b", "two\n");
    repository.write("folder/c", "three\n");
    repository.write(".gitattributes", "/a filter=x\n");
    set_time(&repository, "a", time);
    repository.commit("first");
    repository
}

/// Goal: 004/FR-010 and "unknown is never no", states 27 to 41 without 39 and 40. Method: let an
/// optional and a required filter leave a trace, and change this and other files. Where only the
/// filter could tell whether something has changed, `modified` is unknown.
#[test]
fn filters_are_never_started() {
    let place = Place::new("git-filters");
    let program = Trace::new(&place);
    for is_required in [false, true] {
        let new = |name: &str, time| {
            let name = format!("{name}-{is_required}");
            filtered(&place, &name, &program, is_required, time)
        };
        let unknown = |repository: &Repository<'_>, title: &str| {
            program.take();
            Situation::of(repository).record(&["true"]);
            assert!(!program.take(), "{title}: the filter has been started");
            Situation::of(repository).is_incomplete(title, NEEDS_PROGRAM);
            assert!(program.take(), "{title}: Git itself needs the filter");
        };
        let repository = new("written", soon());
        unknown(&repository, "27, 32: just written");
        let repository = new("settled", SETTLED);
        agree_without_trace(&repository, &program, "41: settled", false);
        set_time(&repository, "a", SETTLED + Duration::from_secs(1));
        unknown(&repository, "28, 33: only the time changed");
        let inside = Situation::of(&repository).within("folder");
        inside.is_incomplete("28, 33: from a folder below the top", NEEDS_PROGRAM);
        repository.write("a", "changed\n");
        agree_without_trace(&repository, &program, "29, 34: its file changed", true);
        repository.write("b", "changed\n");
        agree_without_trace(&repository, &program, "30, 35: another file changed", true);
        repository.write("new", "x");
        agree_without_trace(&repository, &program, "31, 36: and a new file", true);
        let repository = new("same-size", SETTLED);
        set_time(&repository, "a", SETTLED + Duration::from_secs(1));
        repository.write("b", "TWO\n");
        agree_without_trace(&repository, &program, "37, 38: change of the same size", true);
        Situation::of(&repository).within("folder").agrees("37, 38: from a folder below the top");
    }
}

/// Goal: the same inside a submodule, states 39 and 40. Method: change only the time of the file
/// with a filter, then add a new file.
#[test]
fn filters_of_submodules_are_never_started() {
    let place = Place::new("git-module-filter");
    let program = Trace::new(&place);
    let source = filtered(&place, "source", &program, false, SETTLED);
    let outer = Repository::new(&place, "outer");
    let module = outer.add_submodule(&source, "module");
    module.git(&["config", "filter.x.clean", &program.path()]);
    set_time(&module, "a", SETTLED);
    program.take();
    let situation = Situation::of(&outer);
    situation.record(&["true"]);
    assert!(!program.take());
    situation.is_incomplete("39: submodule with a filter, only the time changed", NEEDS_PROGRAM);
    module.write("new", "x");
    agree_without_trace(&outer, &program, "40: and a new file", true);
}

/// Goal: special states S1 and S2: without working files, only the commit is known. Method: run in
/// a bare repository, and in the folder `.git` of another one.
#[test]
fn folders_without_working_files_have_a_commit() {
    let place = Place::new("git-bare");
    let repository = Repository::new(&place, "repository");
    repository.git(&["clone", "--quiet", "--bare", ".", "../bare.git"]);
    let bare = Situation::of(&repository).within("../bare.git");
    bare.is_incomplete("S1: bare repository", NO_WORKING_FILES);
    let inside = Situation::of(&repository).within(".git");
    inside.is_incomplete("S2: folder inside .git", NO_WORKING_FILES);
    assert_eq!(bare.plain().0, Situation::of(&repository).plain().0);
}

/// Goal: S3 to S5: a damaged repository is no obstacle. Method: damage the parts of a repository
/// that Git needs. This is not done inside the repository of this project, because Git would then use
/// that one.
#[test]
fn damaged_repositories_are_recorded_as_such() {
    let place = Place::in_memory("git-damaged");
    let repository = Repository::new(&place, "head");
    std::fs::remove_file(repository.directory.join(".git/HEAD")).unwrap();
    Situation::of(&repository).has_no_repository("S3: HEAD is missing", Some(NOT_RECOGNIZED));
    let repository = Repository::new(&place, "index");
    repository.write(".git/index", "damaged");
    Situation::of(&repository).is_incomplete("S4: damaged index", GIT_FAILED);
    assert!(Situation::of(&repository).record(&["true"]).commit.is_some());
    let repository = Repository::new(&place, "config");
    repository.write(".git/config", "[damaged");
    Situation::of(&repository).is_incomplete("S5: damaged settings", GIT_FAILED);
}

/// Goal: S6, S7 and S10: Git decides which repository is used. Method: name another one with
/// variables, use a second working tree, and hide the repository.
#[test]
fn the_repository_is_the_one_that_git_uses() {
    let place = Place::in_memory("git-elsewhere");
    let repository = Repository::new(&place, "repository");
    repository.write("new", "x");
    let elsewhere = place.directory.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let situation = Situation::of(&repository)
        .within(&elsewhere)
        .with("GIT_DIR", &repository.directory.join(".git"))
        .with("GIT_WORK_TREE", &repository.directory);
    assert_eq!(situation.agrees("S6: named by variables").untracked, Some(true));
    // A name relative to the working directory.
    std::fs::remove_file(repository.directory.join("new")).unwrap();
    let relative =
        Situation::of(&repository).within("folder").with("GIT_DIR", Path::new("../.git"));
    relative.agrees("S6: named by a relative path");
    repository.git(&["worktree", "add", "--quiet", "../tree"]);
    let tree = Repository::existing(&place, place.directory.join("tree"));
    tree.write("a", "changed\n");
    agree(&tree, "S7: additional working tree", true, false);
    let hidden = Situation::of(&repository)
        .within("folder")
        .with("GIT_CEILING_DIRECTORIES", &repository.directory);
    hidden.has_no_repository("S10: hidden", Some(NOT_RECOGNIZED));
}

/// Goal: S8: longer identifiers are recorded whole. Method: create a repository with SHA-256.
#[test]
fn long_identifiers_are_recorded() {
    let place = Place::new("git-sha256");
    let repository = Repository::empty(&place, "repository");
    std::fs::remove_dir_all(repository.directory.join(".git")).unwrap();
    repository.git(&["init", "--quiet", "--object-format=sha256"]);
    repository.write("a", "one\n");
    repository.commit("first");
    let record = Situation::of(&repository).agrees("S8: SHA-256");
    assert_eq!(record.commit.unwrap().len(), 64);
}

/// Goal: S9: settings that hide something from the display do not change the meaning of a record.
/// Method: hide new files and submodules. The options of the comparison override that too.
#[test]
fn settings_for_the_display_do_not_matter() {
    let place = Place::new("git-display");
    let source = Repository::new(&place, "source");
    let repository = Repository::new(&place, "repository");
    let module = repository.add_submodule(&source, "module");
    repository.git(&["config", "status.showUntrackedFiles", "no"]);
    repository.git(&["config", "submodule.module.ignore", "all"]);
    repository.git(&["config", "diff.ignoreSubmodules", "all"]);
    repository.git(&["config", "status.renames", "copies"]);
    repository.git(&["config", "color.ui", "always"]);
    module.write("a", "changed\n");
    repository.write("new", "x");
    agree(&repository, "S9: everything hidden", true, true);
}

/// Goal: S11 and S12: a working directory that Git cannot examine, inside and outside of a
/// repository. Method: delete it, or close a folder above it, after a shell has changed to it.
#[test]
fn unusable_working_directories_are_recorded_as_such() {
    let place = Place::in_memory("git-unusable");
    let repository = Repository::new(&place, "repository");
    let id = text(&run(place.command("id").arg("-u")).stdout);
    assert_ne!(id.trim(), "0", "not run: the administrator may look into every folder");
    for top in [&repository.directory, &place.directory] {
        let situation = Situation::of(&repository).within(top);
        let failed = |title: &str, before: &str| {
            std::fs::create_dir_all(top.join("closed/inner")).unwrap();
            let script = format!("cd closed/inner && {before} && exec $0 true");
            let output = run(situation.command("sh").args(["-c", &script, LOGRUN]));
            let open = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(top.join("closed"), open).unwrap();
            assert_eq!(text(&output.stderr), "", "{title}");
            let record = place.last_git_record();
            assert_eq!(record.lookup, "incomplete", "{title}");
            assert_eq!(record.problem.as_deref(), Some(GIT_FAILED), "{title}");
            assert_eq!(record.commit, None, "{title}");
        };
        failed("S11: deleted", "rmdir ../inner");
        failed("S12: closed", "chmod 0 ../../closed");
    }
}

/// Goal: 004/FR-001 for folders outside of any repository. Method: use an empty folder, and one with
/// a file that happens to have the name `HEAD`.
#[test]
fn folders_outside_have_no_repository() {
    let place = Place::in_memory("git-outside");
    // Only for its settings. The tool is run above it.
    let repository = Repository::empty(&place, "repository");
    let outside = Situation::of(&repository).within("..");
    outside.has_no_repository("outside", None);
    std::fs::write(place.directory.join("HEAD"), "text").unwrap();
    outside.has_no_repository("a file named HEAD", None);
    assert_eq!(outside.record(&["true"]).problem, None);
}

/// Goal: a missing Git is no obstacle. Method: run with a `PATH` that has none.
#[test]
fn git_need_not_be_installed() {
    let place = Place::new("git-missing");
    let repository = Repository::new(&place, "repository");
    let programs = place.directory.join("programs");
    std::fs::create_dir(&programs).unwrap();
    std::os::unix::fs::symlink("/bin/true", programs.join("true")).unwrap();
    for path in [programs.display().to_string(), format!("{}::.", programs.display())] {
        let situation = Situation::of(&repository).with("PATH", Path::new(&path));
        let record = situation.record(&["true"]);
        assert_eq!(record.lookup, "incomplete");
        assert_eq!(record.problem.as_deref(), Some("git is not installed"));
        assert_eq!((record.commit, record.modified, record.untracked), (None, None, None));
    }
}

/// Goal: answers that the tool does not understand make the state unknown, and never "unchanged".
/// Method: use a shell script in place of Git, which answers as a future or an old version might, as
/// a broken one, or as one that is ended.
#[test]
fn strange_answers_count_as_unknown() {
    let place = Place::new("git-strange");
    let repository = Repository::new(&place, "repository");
    let (commit, _, _) = Situation::of(&repository).plain();
    let commit = commit.unwrap();
    let programs = place.directory.join("programs");
    std::fs::create_dir(&programs).unwrap();
    std::os::unix::fs::symlink("/bin/true", programs.join("true")).unwrap();
    let header = format!("# branch.oid {commit}\\0");
    for (answer, is_understood) in [
        (format!("printf '{header}'"), true),
        (format!("printf '{header}3 new kind\\0'"), false),
        (format!("printf '{header}? cut'"), false),
        (format!("printf '{header}'; exit 1"), false),
        (format!("printf '{header}'; kill -KILL $$"), false),
        ("printf '# branch.oid 123\\0'".to_owned(), false),
        ("echo \"error: unknown option 'no-ahead-behind'\" >&2; exit 129".to_owned(), false),
        ("exit 0".to_owned(), false),
    ] {
        let script = format!("case \"$*\" in *rev-parse*) echo {commit};; *) {answer};; esac\n");
        let git = programs.join("git");
        std::fs::write(&git, format!("#!/bin/sh\n{script}")).unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        let record = Situation::of(&repository).with("PATH", &programs).record(&["true"]);
        assert_eq!(record.commit.as_ref(), Some(&commit), "{answer}");
        let problem = (!is_understood).then_some(GIT_FAILED);
        assert_eq!(record.problem.as_deref(), problem, "{answer}");
        let known = is_understood.then_some(false);
        assert_eq!((record.modified, record.untracked), (known, known), "{answer}");
    }
}

/// Goal: 004/FR-004: the record shows the state before the command, whatever that does. Method: let
/// it create a commit and a new file, run in a folder below the top, and name a missing command.
#[test]
fn the_state_is_the_one_before_the_command() {
    let place = Place::new("git-before");
    let repository = Repository::new(&place, "repository");
    let situation = Situation::of(&repository).within("folder");
    let (before, _, _) = situation.plain();
    let script = "git commit --quiet --allow-empty --message second; echo x > new";
    let record = situation.record(&["sh", "-c", script]);
    assert_eq!(record.commit, before);
    assert_eq!((record.modified, record.untracked), (Some(false), Some(false)));
    let after = situation.agrees("after the command");
    assert_ne!(after.commit, before);
    assert_eq!(after.untracked, Some(true));
    let mut command = situation.command(LOGRUN);
    let output = run(command.arg("missing").env("LOGRUN_GIT_WAIT_MS_MAX", "10000"));
    assert_eq!(output.status.code(), Some(127));
    assert_eq!(place.last_git_record(), after);
}

/// Goal: 004/FR-006: the store learns nothing else about the repository. Method: use unmistakable
/// words for everything in it, in states with and without a problem, and search the store for them.
#[test]
fn nothing_else_is_recorded() {
    let place = Place::new("git-private");
    let repository = Repository::new(&place, "repository");
    repository.git(&["checkout", "--quiet", "-b", "unmistakable-branch"]);
    repository.git(&["remote", "add", "origin", "https://example.invalid/unmistakable"]);
    repository.write("unmistakable-file", "unmistakable content");
    repository.commit("unmistakable message");
    repository.write("unmistakable-file", "changed");
    repository.write("unmistakable-new", "x");
    let situation = Situation::of(&repository);
    situation.agrees("changed");
    repository.write(".git/index", "unmistakable");
    situation.is_incomplete("damaged index", GIT_FAILED);
    repository.write(".git/config", "[unmistakable");
    situation.is_incomplete("damaged settings", GIT_FAILED);
    assert_eq!(place.number("SELECT count(*) FROM run_git"), 3);
    for file in std::fs::read_dir(place.store_path().parent().unwrap()).unwrap() {
        let content = text(&std::fs::read(file.unwrap().path()).unwrap());
        for word in ["unmistakable", "Test Author", "example.invalid"] {
            assert!(!content.contains(word), "{word} is in the store");
        }
    }
}

/// Goal: 004/FR-009: the tool changes nothing in a repository, not even what Git itself refreshes.
/// Method: compare all files with their contents and times before and after 100 runs, in a clean
/// repository and in one whose index is out of date. Plain Git writes a new one there.
#[test]
fn nothing_in_the_repository_changes() {
    let place = Place::new("git-unchanged");
    let source = Repository::new(&place, "source");
    let repository = Repository::new(&place, "repository");
    let module = repository.add_submodule(&source, "module");
    let situation = Situation::of(&repository);
    for title in ["clean", "out of date"] {
        let before = fingerprint(&repository.directory);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..25 {
                        let output = run(&mut repository.logrun(&["true"]));
                        assert!(output.stderr.is_empty(), "{output:?}");
                    }
                });
            }
        });
        assert_eq!(situation.record(&["true"]).modified, Some(false), "{title}");
        assert_eq!(before, fingerprint(&repository.directory), "{title}");
        for file in [&repository, &module] {
            set_time(file, "a", SETTLED);
        }
    }
    assert_eq!(place.number("SELECT count(*) FROM runs"), 202);
    let before = fingerprint(&repository.directory);
    repository.git(&["status"]);
    assert_ne!(before, fingerprint(&repository.directory), "plain Git refreshes its index");
}

/// Goal: SC-004: Git commands at the same moment neither fail nor wait. Method: create 100 commits,
/// each while three runs look at the repository. Git fails at once if its index is locked.
#[test]
fn commits_at_the_same_moment_succeed() {
    let place = Place::new("git-commits");
    let repository = Repository::new(&place, "repository");
    for number in 0..100 {
        repository.write("a", &format!("{number}\n"));
        let start = |_| repository.logrun(&["true"]).spawn().unwrap();
        let tools: Vec<_> = (0..3).map(start).collect();
        repository.git(&["commit", "--quiet", "--all", "--message", "text"]);
        for mut tool in tools {
            assert!(wait(&mut tool).success());
        }
    }
    assert_eq!(repository.git(&["rev-list", "--count", "HEAD"]).trim(), "101");
    agree(&repository, "afterwards", false, false);
}

/// Settings and variables with which a repository or a user can name programs for Git.
const PROGRAM_SETTINGS: [&str; 19] = [
    "core.fsmonitor",
    "core.pager",
    "core.sshCommand",
    "core.gitProxy",
    "core.askPass",
    "core.editor",
    "credential.helper",
    "diff.external",
    "diff.x.command",
    "diff.x.textconv",
    "filter.x.clean",
    "filter.x.process",
    "filter.x.smudge",
    "gpg.program",
    "interactive.diffFilter",
    "merge.x.driver",
    "pager.status",
    "pager.rev-parse",
    "uploadpack.packObjectsHook",
];
const PROGRAM_VARIABLES: [&str; 10] = [
    "GIT_ASKPASS",
    "GIT_EDITOR",
    "GIT_EXTERNAL_DIFF",
    "GIT_PAGER",
    "GIT_PROXY_COMMAND",
    "GIT_SEQUENCE_EDITOR",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "PAGER",
    "SSH_ASKPASS",
];
const HOOKS: [&str; 10] = [
    "applypatch-msg",
    "fsmonitor-watchman",
    "post-checkout",
    "post-index-change",
    "pre-auto-gc",
    "pre-commit",
    "pre-push",
    "query-watchman",
    "reference-transaction",
    "update",
];

/// Names the program in every setting and as every hook of a repository.
fn name_everywhere(repository: &Repository<'_>, program: &Trace) {
    let hooks = repository.place.directory.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in HOOKS {
        let _ = std::fs::copy(&program.program, hooks.join(hook)).unwrap();
    }
    // Hooks and aliases come first: afterwards, every call of Git could start the program.
    repository.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
    repository.git(&["config", "alias.status", &format!("!{}", program.path())]);
    for setting in PROGRAM_SETTINGS {
        // This kind of filter begins a conversation, for which the program is not made. With an
        // argument, it ends at once.
        let argument = if setting.ends_with(".process") { " x" } else { "" };
        repository.git(&["config", setting, &format!("{}{argument}", program.path())]);
    }
}

/// Goal: 004/FR-010 and SC-005: no program is started that a repository or a variable names.
/// Method: name one that leaves a trace everywhere, in a repository and in its submodule, and look
/// at each state in which Git asks for one of them.
#[test]
fn no_named_program_is_started() {
    let place = Place::new("git-programs");
    let program = Trace::new(&place);
    let source = Repository::new(&place, "source");
    source.write(".gitattributes", "/a filter=x diff=x merge=x\n");
    source.commit("attributes");
    let outer = Repository::new(&place, "outer");
    outer.write(".gitattributes", "/a filter=x diff=x merge=x\n");
    let module = outer.add_submodule(&source, "module");
    for repository in [&outer, &module] {
        set_time(repository, "a", SETTLED);
        repository.git(&["status"]);
        name_everywhere(repository, &program);
    }
    let mut situation = Situation::of(&outer).with("GIT_CONFIG_COUNT", Path::new("1"));
    situation = situation.with("GIT_CONFIG_KEY_0", Path::new("core.fsmonitor"));
    situation = situation.with("GIT_CONFIG_VALUE_0", &program.program);
    for variable in PROGRAM_VARIABLES {
        situation = situation.with(variable, &program.program);
    }
    let check = |title: &str| {
        program.take();
        let record = situation.record(&["true"]);
        assert!(!program.take(), "{title}: the program has been started");
        run(situation.command("git").arg("status"));
        assert!(program.take(), "{title}: plain Git starts it");
        record
    };
    let record = check("clean");
    assert_eq!((record.modified, record.untracked), (Some(false), Some(false)));
    set_time(&outer, "a", SETTLED + Duration::from_secs(1));
    let record = check("only the time changed");
    assert_eq!((record.modified, record.problem.as_deref()), (None, Some(NEEDS_PROGRAM)));
    module.write("new", "x");
    let record = check("new file in the submodule");
    assert_eq!((record.modified, record.problem), (Some(true), None), "whatever is in doubt");
    outer.write("folder/b", "changed\n");
    assert_eq!(check("changed").modified, Some(true));
}

/// Goal: the tool does not use the network (FR-010). Method: a partial clone lacks what Git needs,
/// and the program that Git would start to fetch it leaves a trace.
#[test]
fn missing_objects_are_not_fetched() {
    let place = Place::new("git-partial");
    let program = Trace::new(&place);
    let source = Repository::new(&place, "source");
    source.git(&["config", "uploadpack.allowFilter", "true"]);
    let address = format!("file://{}", source.directory.display());
    let arguments =
        ["clone", "--quiet", "--no-checkout", "--filter=tree:0", &address, "../partial"];
    source.git(&arguments);
    let partial = Repository::existing(&place, place.directory.join("partial"));
    partial.git(&["config", "remote.origin.url", "ssh://example.invalid/repository"]);
    partial.git(&["config", "core.sshCommand", &program.path()]);
    let situation = Situation::of(&partial);
    let record = situation.record(&["true"]);
    assert!(!program.take(), "the tool wants to fetch something");
    assert_eq!(record.commit, situation.plain().0);
    assert!(record.commit.is_some());
    assert_eq!((record.modified, record.untracked), (None, None));
    assert_eq!(record.problem.as_deref(), Some(NEEDS_PROGRAM));
    run(partial.command("git").arg("status"));
    assert!(program.take(), "plain Git wants to fetch something");
}

/// Goal: a repository cannot bring its own `git` (FR-010). Method: name a folder in `PATH` relative
/// to the working directory, in which a program with this name leaves a trace.
#[test]
fn git_in_a_relative_folder_is_not_used() {
    let place = Place::new("git-relative");
    let program = Trace::new(&place);
    let repository = Repository::new(&place, "repository");
    std::fs::create_dir(repository.directory.join("programs")).unwrap();
    std::fs::copy(&program.program, repository.directory.join("programs/git")).unwrap();
    let folders = std::env::var("PATH").unwrap();
    for path in ["programs", "./programs", ""] {
        let within = if path.is_empty() { "programs" } else { "" };
        let path = format!("{path}:{folders}");
        let situation = Situation::of(&repository).within(within).with("PATH", Path::new(&path));
        let record = situation.record(&["true"]);
        assert!(!program.take(), "{path}: the program has been started");
        assert_eq!((record.lookup.as_str(), record.untracked), ("complete", Some(true)), "{path}");
        run(situation.command("sh").args(["-c", "git </dev/null"]));
        assert!(program.take(), "{path}: a shell would start it");
    }
}

/// Whether a process is waiting to read from a pipe. Opening it to write fails without a reader.
fn has_reader(pipe: &Path) -> bool {
    std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(pipe).is_ok()
}

/// Goal: 004/FR-008: the command starts when the time is up, and nothing is left of the lookup.
/// Method: let Git wait forever, for its settings or for its index, and measure whole runs with
/// different limits. `tests/performance.rs` measures more exactly.
#[test]
fn the_time_limit_holds() {
    let place = Place::in_memory("git-blocked");
    for (name, is_commit_known) in [(".git/config", false), (".git/index", true)] {
        let repository = Repository::new(&place, &name.replace('/', "-"));
        let commit = repository.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let pipe = repository.block(name);
        for limit_ms in [1, 100, 300] {
            let mut command = repository.logrun(&["echo", "started"]);
            command.env("LOGRUN_GIT_WAIT_MS_MAX", limit_ms.to_string());
            let start = Instant::now();
            let output = run(&mut command);
            let duration = start.elapsed();
            assert!(!has_reader(&pipe), "{name}: a process has the pipe open");
            assert_eq!(processes_in(&repository.directory), [0; 0], "{name}");
            assert_eq!(
                (text(&output.stdout), text(&output.stderr)),
                ("started\n".into(), "".into())
            );
            let limit = Duration::from_millis(limit_ms);
            assert!(duration >= limit, "{name}: {duration:?}");
            assert!(duration < limit + Duration::from_millis(500), "{name}: {duration:?}");
            let record = place.last_git_record();
            assert_eq!(record.lookup, "incomplete");
            assert_eq!(record.problem.as_deref(), Some(TIME_LIMIT));
            assert_eq!((record.modified, record.untracked), (None, None));
            if limit_ms > 1 {
                assert_eq!(record.commit, is_commit_known.then(|| commit.clone()), "{name}");
            }
        }
    }
    assert_eq!(place.number("SELECT count(*) FROM runs WHERE recording = 'complete'"), 6);
}

/// Goal: with the limit 0, nobody looks (FR-008). Method: let Git and its settings block, and use a
/// `git` that leaves a trace.
#[test]
fn the_lookup_can_be_turned_off() {
    let place = Place::new("git-off");
    let program = Trace::new(&place);
    let repository = Repository::new(&place, "repository");
    let pipe = repository.block(".git/config");
    let programs = place.directory.join("programs");
    std::fs::create_dir(&programs).unwrap();
    std::os::unix::fs::symlink(&program.program, programs.join("git")).unwrap();
    std::os::unix::fs::symlink("/bin/true", programs.join("true")).unwrap();
    let start = |limit_ms: &str| {
        let mut command = repository.logrun(&["true"]);
        let output = run(command.env("LOGRUN_GIT_WAIT_MS_MAX", limit_ms).env("PATH", &programs));
        assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
        place.last_git_record()
    };
    let record = start("0");
    assert_eq!((record.lookup.as_str(), record.problem), ("off", None));
    assert_eq!((record.commit, record.modified, record.untracked), (None, None, None));
    assert!(!program.take(), "Git has been started");
    assert!(!has_reader(&pipe));
    assert_eq!(start("10000").lookup, "incomplete");
    assert!(program.take(), "with a limit, it is started");
}

/// Goal: SC-009, FR-016 and FR-017: with the flag, Git is never started, whatever the state of the
/// repository, and the next run without the flag has Git information again. Method: five states, and
/// a `git` that leaves a trace and then starts the real one.
#[test]
fn the_flag_leaves_out_the_information() {
    let place = Place::new("git-flag");
    let trace = place.directory.join("trace");
    let programs = place.directory.join("programs");
    std::fs::create_dir(&programs).unwrap();
    let path = std::env::var("PATH").unwrap();
    let script =
        format!("#!/bin/sh\necho x >>'{}'\nPATH='{path}' exec git \"$@\"\n", trace.display());
    std::fs::write(programs.join("git"), script).unwrap();
    let executable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(programs.join("git"), executable).unwrap();
    let path = format!("{}:{path}", programs.display());
    type Change = fn(&Repository<'_>);
    // Other tests may keep the computer busy, so the limit is short only where it has to be reached.
    let states: [(&str, Change, &str, &str); 5] = [
        ("clean", |_| (), "10000", "complete"),
        ("modified", |repository| repository.write("a", "changed"), "10000", "complete"),
        ("untracked", |repository| repository.write("new", "new"), "10000", "complete"),
        ("damaged", |repository| repository.write(".git/index", "damaged"), "10000", "incomplete"),
        ("blocked", |repository| drop(repository.block(".git/config")), "300", "incomplete"),
    ];
    for (name, change, limit_ms, lookup) in states {
        let repository = Repository::new(&place, name);
        change(&repository);
        let start = |arguments: &[&str]| {
            let mut command = repository.logrun(arguments);
            command.env("LOGRUN_GIT_WAIT_MS_MAX", limit_ms);
            let output = run(command.env("PATH", &path));
            assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
            (output.stdout, place.records().pop().unwrap(), place.last_git_record())
        };
        for _ in 0..2 {
            let (_, record, git) = start(&["--no-git", "echo", "text"]);
            assert_eq!((record.recording.as_str(), record.command.text()), ("complete", "echo"));
            assert_eq!((git.lookup.as_str(), git.problem), ("off", None), "{name}");
            assert_eq!((git.commit, git.modified, git.untracked), (None, None, None), "{name}");
            assert!(!trace.exists(), "{name}: Git has been started");
        }
        assert_eq!(start(&["--no-git", "env"]).0, start(&["env"]).0, "{name}: the environment");
        assert_eq!(place.last_git_record().lookup, lookup, "{name}");
        std::fs::remove_file(&trace).expect("without the flag, Git is started");
    }
}

/// Goal: FR-017 and FR-018: the flag is for one run only, and not for the runs inside it, and it
/// does not hide mistakes in the settings. Method: nest the tool with the flag at different places,
/// and give it a wrong time limit.
#[test]
fn the_flag_is_for_one_run() {
    let place = Place::new("git-flag-nested");
    let repository = Repository::new(&place, "repository");
    let cases: [(&[&str], &str, &str); 3] = [
        (&["--no-git", LOGRUN, "true"], "off", "complete"),
        (&[LOGRUN, "--no-git", "true"], "complete", "off"),
        (&["--no-git", "--no-git", "--", LOGRUN, "--no-git", "--", "true"], "off", "off"),
    ];
    for (arguments, outer, inner) in cases {
        let output = run(repository.logrun(arguments).env("LOGRUN_GIT_WAIT_MS_MAX", "10000"));
        assert_eq!((output.status.code(), text(&output.stderr)), (Some(0), String::new()));
        // The command starts before the record is saved, so either of the two can come first.
        let query = "SELECT lookup FROM (SELECT * FROM runs ORDER BY run_id DESC LIMIT 2)
            JOIN run_git USING (run_id) ORDER BY command = 'true'";
        let lookups = place.query(query, &[]);
        assert_eq!((lookups[0][0].text(), lookups[1][0].text()), (outer, inner), "{arguments:?}");
    }
    let mut command = repository.logrun(&["--no-git", "true"]);
    let output = run(command.env("LOGRUN_GIT_WAIT_MS_MAX", "none"));
    assert_eq!(output.status.code(), Some(125));
    assert!(text(&output.stderr).starts_with("logrun: LOGRUN_GIT_WAIT_MS_MAX must be"));
    assert_eq!(place.records().len(), 6, "nothing is recorded");
}
