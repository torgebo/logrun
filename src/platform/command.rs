//! Finding and starting the command, and noticing how it ends (R5).

use super::fault::{self, Call};
use super::{SystemError, call, system};
use crate::limits;
use crate::outcome::StartError;
use std::ffi::{CStr, CString, c_char, c_int};
use std::os::fd::RawFd;

const SHELL: &CStr = c"/bin/sh";

unsafe extern "C" {
    static environ: *const *mut c_char;
}

/// The environment variables that the command receives, in their order. It is the list that is
/// passed on when the command starts. Unlike the standard library, this also returns entries
/// without an equals sign. If there are too many, it returns one more than the limit.
pub fn environment() -> impl Iterator<Item = &'static CStr> + Clone {
    // SAFETY: the C library has set the pointer before the program began.
    let entries = unsafe { environ };
    assert!(!entries.is_null());
    let positions = 0..=limits::index(limits::ENVIRONMENT_ENTRIES_MAX);
    let read = move |position| {
        // SAFETY: the list ends with a null pointer, and nothing is read after it.
        let entry = unsafe { *entries.add(position) };
        // SAFETY: each entry ends with a zero. The tool never changes its environment.
        (!entry.is_null()).then(|| unsafe { CStr::from_ptr(entry) })
    };
    positions.map_while(read).fuse()
}

/// A command that is ready to start. Prepared during startup, so that nothing has to be allocated
/// later.
pub struct Program {
    path: CString,
    /// Arguments of the command, ending with a null pointer.
    arguments: Vec<*const c_char>,
    /// The same for a file without a known format, which the shell runs.
    shell_arguments: Vec<*const c_char>,
}

impl Program {
    /// Looks up a command as a shell does. `directories` is the value of `PATH`.
    ///
    /// # Errors
    ///
    /// Fails if there is no such command, or if it is no program that the user may run.
    pub fn find(
        command: &'static [&'static CStr],
        directories: Option<&[u8]>,
    ) -> Result<Self, StartError> {
        assert!(!command.is_empty());
        let path = find_path(command[0].to_bytes(), directories)?;
        assert!(!path.is_empty());
        let mut arguments: Vec<_> = command.iter().map(|argument| argument.as_ptr()).collect();
        arguments.push(std::ptr::null());
        let mut shell_arguments = vec![SHELL.as_ptr(), path.as_ptr()];
        shell_arguments.extend_from_slice(&arguments[1..]);
        assert_eq!(shell_arguments.len(), arguments.len() + 1);
        Ok(Self { path, arguments, shell_arguments })
    }

    /// Full path of the program, for the record.
    #[must_use]
    pub fn full_path(&self, working_directory: Option<&[u8]>) -> Vec<u8> {
        let path = self.path.to_bytes();
        assert!(!path.is_empty());
        match working_directory {
            Some(directory) if !path.starts_with(b"/") => {
                assert!(directory.starts_with(b"/"));
                let path = path.strip_prefix(b"./").unwrap_or(path);
                [directory.strip_suffix(b"/").unwrap_or(directory), b"/", path].concat()
            }
            _ => path.to_vec(),
        }
    }

    /// Starts the command with its outputs connected to `outputs`. An output without a descriptor
    /// is inherited, or stays closed if it was closed.
    ///
    /// # Errors
    ///
    /// Fails if the system cannot run the file or has no room for another process.
    pub fn start(
        &self,
        outputs: [Option<RawFd>; limits::STREAMS],
        mask: &libc::sigset_t,
    ) -> Result<Child, SystemError> {
        assert!(!self.path.is_empty());
        assert_eq!(self.arguments.last(), Some(&std::ptr::null()));
        let result = spawn(&self.path, &self.arguments, outputs, mask);
        match result {
            Err(error) if error.code() == libc::ENOEXEC => {
                assert_eq!(self.shell_arguments.last(), Some(&std::ptr::null()));
                spawn(SHELL, &self.shell_arguments, outputs, mask)
            }
            result => result,
        }
    }

    /// Replaces the tool with the command. Returns only if that is not possible.
    #[must_use]
    pub fn replace_tool(&self) -> SystemError {
        assert_eq!(self.arguments.last(), Some(&std::ptr::null()));
        // SAFETY: the path ends with a zero, and both lists end with a null pointer.
        unsafe { libc::execve(self.path.as_ptr(), self.arguments.as_ptr(), environ.cast()) };
        let error = SystemError::last();
        if error.code() != libc::ENOEXEC {
            return error;
        }
        assert_eq!(self.shell_arguments.last(), Some(&std::ptr::null()));
        // SAFETY: as above.
        unsafe { libc::execve(SHELL.as_ptr(), self.shell_arguments.as_ptr(), environ.cast()) };
        SystemError::last()
    }
}

/// Whether a file can be run, and if not, why.
fn examine(path: &CStr) -> Result<(), SystemError> {
    assert!(path.to_bytes().contains(&b'/'), "PATH has been applied");
    assert!(!path.is_empty());
    // SAFETY: a structure of integers may be all zeros.
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the path ends with a zero, and the structure is writable.
    call(Call::Control, || unsafe { libc::stat(path.as_ptr(), &raw mut status) as isize })?;
    if status.st_mode & libc::S_IFMT == libc::S_IFDIR {
        return Err(SystemError::new(libc::EISDIR));
    }
    // SAFETY: the path ends with a zero.
    let result =
        call(Call::Control, || unsafe { libc::access(path.as_ptr(), libc::X_OK) as isize })?;
    assert_eq!(result, 0);
    Ok(())
}

fn find_path(name: &[u8], directories: Option<&[u8]>) -> Result<CString, StartError> {
    assert!(!name.contains(&0), "arguments end with their first zero");
    let is_missing =
        |error: SystemError| error.code() == libc::ENOENT || error.code() == libc::ENOTDIR;
    if name.is_empty() {
        return Err(StartError::NotFound);
    }
    if name.contains(&b'/') {
        let path = CString::new(name).map_err(|_| StartError::NotFound)?;
        return match examine(&path) {
            Ok(()) => Ok(path),
            Err(error) if is_missing(error) => Err(StartError::NotFound),
            Err(error) => Err(StartError::NotExecutable(error)),
        };
    }
    let directories = directories.unwrap_or(system::PROGRAM_DIRECTORIES_DEFAULT.as_bytes());
    let mut problem = StartError::NotFound;
    for directory in directories.split(|byte| *byte == b':') {
        // An empty entry stands for the working directory.
        let directory = if directory.is_empty() { b"." } else { directory };
        let path = [directory, b"/", name].concat();
        let path = CString::new(path).map_err(|_| StartError::NotFound)?;
        assert!(path.to_bytes().len() > name.len());
        match examine(&path) {
            Ok(()) => return Ok(path),
            // Shells skip directories, and remember files that lack the permission.
            Err(error) if error.code() == libc::EACCES => {
                problem = StartError::NotExecutable(error);
            }
            Err(_) => {}
        }
    }
    assert!(problem != StartError::NotExecutable(SystemError::new(libc::ENOENT)));
    Err(problem)
}

fn spawn(
    path: &CStr,
    arguments: &[*const c_char],
    outputs: [Option<RawFd>; limits::STREAMS],
    mask: &libc::sigset_t,
) -> Result<Child, SystemError> {
    assert!(arguments.len() >= 2, "a program gets at least its own name");
    assert_eq!(arguments.last(), Some(&std::ptr::null()));
    fault::check(Call::Spawn).map_err(SystemError::new)?;
    let mut process: libc::pid_t = 0;
    // SAFETY: both structures are initialized before use and destroyed afterwards. The path ends
    // with a zero, and both lists end with a null pointer. All functions of this family return
    // an error number instead of setting it.
    let code = unsafe {
        let mut actions: libc::posix_spawn_file_actions_t = std::mem::zeroed();
        let mut attributes: libc::posix_spawnattr_t = std::mem::zeroed();
        let mut code = libc::posix_spawn_file_actions_init(&raw mut actions);
        assert_eq!(code, 0, "this only fails without memory");
        code = libc::posix_spawnattr_init(&raw mut attributes);
        assert_eq!(code, 0, "this only fails without memory");
        for (output, target) in outputs.iter().zip([libc::STDOUT_FILENO, libc::STDERR_FILENO]) {
            if let (Some(output), 0) = (output, code) {
                assert!(*output > libc::STDERR_FILENO);
                code = libc::posix_spawn_file_actions_adddup2(&raw mut actions, *output, target);
            }
        }
        let flags = libc::POSIX_SPAWN_SETSIGMASK as libc::c_short;
        assert_eq!(libc::posix_spawnattr_setflags(&raw mut attributes, flags), 0);
        assert_eq!(libc::posix_spawnattr_setsigmask(&raw mut attributes, mask), 0);
        if code == 0 {
            code = libc::posix_spawn(
                &raw mut process,
                path.as_ptr(),
                &raw const actions,
                &raw const attributes,
                arguments.as_ptr().cast(),
                environ,
            );
        }
        libc::posix_spawn_file_actions_destroy(&raw mut actions);
        libc::posix_spawnattr_destroy(&raw mut attributes);
        code
    };
    assert!(code >= 0);
    if code == 0 { Ok(Child::new(process)) } else { Err(SystemError::new(code)) }
}

/// What happened to the command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Exited(u8),
    Killed(i32),
    Stopped(i32),
    Continued,
}

/// The running command. Must be given up once it has ended, because the system may then use its ID
/// for another process.
#[derive(Debug)]
pub struct Child {
    process: libc::pid_t,
}

impl Child {
    fn new(process: libc::pid_t) -> Self {
        assert!(process > 1, "the command is an ordinary process");
        Self { process }
    }

    #[must_use]
    pub fn id(&self) -> i32 {
        assert!(self.process > 1);
        self.process
    }

    /// The next change that has not been reported yet, if there is one.
    ///
    /// # Errors
    ///
    /// Fails if there is no such child, which is a fault of the tool.
    pub fn next_change(&self) -> Result<Option<Change>, SystemError> {
        assert!(self.process > 1);
        let mut status: c_int = 0;
        let options = libc::WNOHANG | libc::WUNTRACED | libc::WCONTINUED;
        // SAFETY: the status is written to a valid place.
        let process = call(Call::Control, || unsafe {
            libc::waitpid(self.process, &raw mut status, options) as isize
        })?;
        if process == 0 {
            return Ok(None);
        }
        assert_eq!(process, u64::from(self.process.unsigned_abs()));
        let change = if libc::WIFEXITED(status) {
            let code = u8::try_from(libc::WEXITSTATUS(status));
            assert!(code.is_ok(), "the system keeps 8 bits of an exit code");
            Change::Exited(code.unwrap_or(u8::MAX))
        } else if libc::WIFSIGNALED(status) {
            assert!(libc::WTERMSIG(status) > 0);
            Change::Killed(libc::WTERMSIG(status))
        } else if libc::WIFSTOPPED(status) {
            assert!(libc::WSTOPSIG(status) > 0);
            Change::Stopped(libc::WSTOPSIG(status))
        } else {
            assert!(libc::WIFCONTINUED(status), "there is no other kind of change");
            Change::Continued
        };
        Ok(Some(change))
    }

    /// Sends a signal to the command. It is no error if the command has just ended, because its ID
    /// stays reserved until `next_change` reports that.
    ///
    /// # Errors
    ///
    /// Fails if the command runs as a user that may not be signalled.
    pub fn send(&self, signal: i32) -> Result<(), SystemError> {
        assert!(self.process > 1);
        send_signal(self.process, signal)
    }
}

/// Sends a signal to a process.
///
/// # Errors
///
/// Fails if there is no such process or it may not be signalled.
pub fn send_signal(process: i32, signal: i32) -> Result<(), SystemError> {
    assert!(process > 1, "other values stand for groups of processes");
    assert!(signal > 0);
    assert!(process.unsigned_abs() != std::process::id(), "the tool does not signal itself");
    // SAFETY: the call takes only integers.
    let result = call(Call::Control, || unsafe { libc::kill(process, signal) as isize })?;
    assert_eq!(result, 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::signals::with_all_blocked;
    use std::time::Duration;

    fn command(words: &[&str]) -> &'static [&'static CStr] {
        let words = words.iter().map(|word| {
            let word: &'static CStr = Box::leak(CString::new(*word).unwrap().into_boxed_c_str());
            word
        });
        Box::leak(words.collect::<Vec<_>>().into_boxed_slice())
    }

    fn end_of(words: &[&str]) -> Change {
        let program = Program::find(command(words), Some(b"/bin:/usr/bin")).unwrap();
        // SAFETY: a set of zeros is an empty mask on this system.
        let mask = unsafe { std::mem::zeroed() };
        let child = with_all_blocked(|| program.start([None, None], &mask)).unwrap();
        for _ in 0..5000 {
            if let Some(change) = child.next_change().unwrap() {
                return change;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the command does not end");
    }

    /// Goal: exit codes and signals are told apart. Method: end small programs in both ways.
    #[test]
    fn the_end_of_a_command_is_reported() {
        assert_eq!(end_of(&["true"]), Change::Exited(0));
        assert_eq!(end_of(&["sh", "-c", "exit 255"]), Change::Exited(255));
        assert_eq!(end_of(&["sh", "-c", "kill -KILL $$"]), Change::Killed(libc::SIGKILL));
    }

    /// Goal: commands are found as in a shell. Method: look for a program, a missing one, a file
    /// without permission and a directory, with and without a path.
    #[test]
    fn commands_are_found_as_in_a_shell() {
        let find = |name, path: &[u8]| {
            let program = Program::find(command(&[name]), Some(path));
            program.map(|program| program.path.into_bytes())
        };
        let denied = StartError::NotExecutable(SystemError::new(libc::EACCES));
        let directory = StartError::NotExecutable(SystemError::new(libc::EISDIR));
        assert_eq!(find("sh", b"/nonexistent:/bin"), Ok(b"/bin/sh".to_vec()));
        assert_eq!(find("passwd", b"/etc"), Err(denied));
        assert_eq!(find("passwd", b"/etc:/usr/bin"), Ok(b"/usr/bin/passwd".to_vec()));
        assert_eq!(find("sh", b"/nonexistent"), Err(StartError::NotFound));
        assert_eq!(find("", b"/bin"), Err(StartError::NotFound));
        assert_eq!(find("bin", b"/usr"), Err(StartError::NotFound));
        assert_eq!(find("/etc/passwd", b""), Err(denied));
        assert_eq!(find("/usr/bin", b""), Err(directory));
        assert_eq!(find("/etc/passwd/x", b""), Err(StartError::NotFound));
    }

    /// Goal: 006/FR-001: the list is that of the process. Method: compare it with the one that the
    /// system shows.
    #[test]
    fn the_whole_environment_is_listed() {
        let shown = std::fs::read("/proc/self/environ").unwrap();
        let listed: Vec<u8> = environment().flat_map(CStr::to_bytes_with_nul).copied().collect();
        assert!(!listed.is_empty());
        // The message must not contain the environment of the developer.
        assert!(listed == shown, "{} and {} bytes", listed.len(), shown.len());
    }

    /// Goal: the record names the program by its full path. Method: complete relative paths.
    #[test]
    fn full_paths_are_absolute() {
        let program = |path: &str| Program {
            path: CString::new(path).unwrap(),
            arguments: Vec::new(),
            shell_arguments: Vec::new(),
        };
        assert_eq!(program("/bin/sh").full_path(Some(b"/tmp")), b"/bin/sh");
        assert_eq!(program("./a").full_path(Some(b"/tmp")), b"/tmp/a");
        assert_eq!(program("b/a").full_path(Some(b"/")), b"/b/a");
        assert_eq!(program("b/a").full_path(None), b"b/a");
    }
}
