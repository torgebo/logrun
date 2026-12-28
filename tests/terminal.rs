//! Story 1 at a terminal: commands see one, the record stays unaltered, and full-screen programs
//! can be used with the keyboard (R2).

mod common;

use common::{ALL_SHOWN, LOGRUN, Place, Shown, User, require, run, text};
use std::time::Duration;

/// Goal: acceptance scenario 6, and each stream on its own: the command sees a terminal exactly
/// where the tool has one. Method: ask the command, for every combination of streams.
#[test]
fn each_stream_is_a_terminal_only_if_the_tools_is() {
    let place = Place::new("each-stream");
    let answers = place.directory.join("answers");
    let script = format!(
        "for i in 0 1 2; do test -t $i && printf yes || printf no; printf ' '; done >{} 3>&1",
        answers.display()
    );
    // Asking about stdout itself needs a copy of it, because the answers go somewhere else.
    let script = script.replace("for i in 0 1 2", "exec 5>&1; for i in 0 5 2");
    for number in 0..8 {
        let (stdin, stdout, stderr) = (number & 1 != 0, number & 2 != 0, number & 4 != 0);
        let shown = Shown { stdin, stdout, stderr };
        let mut user = User::start(&place, &[LOGRUN, "sh", "-c", &script], shown);
        assert_eq!(user.end().code(), Some(0));
        let name = |is_terminal| if is_terminal { "yes" } else { "no" };
        let expected = format!("{} {} {} ", name(stdin), name(stdout), name(stderr));
        assert_eq!(std::fs::read_to_string(&answers).unwrap(), expected, "{shown:?}");
    }
}

/// Goal: acceptance scenario 7: the record holds what the command wrote, not what the terminal
/// made of it. Method: print lines at a terminal, and look at the screen and the record.
#[test]
fn records_hold_unaltered_output() {
    let place = Place::new("unaltered");
    let mut user = User::start(&place, &[LOGRUN, "printf", "a\\nb\\r\\n\\tc\\377"], ALL_SHOWN);
    assert_eq!(user.end().code(), Some(0));
    assert_eq!(user.screen, b"a\r\nb\r\r\n\tc\xff");
    assert_eq!(place.output(1, 1), b"a\nb\r\n\tc\xff");
    assert_eq!(place.record().sizes, [8, 0]);
}

/// Goal: the command always knows the size of the window. Method: ask for it at the start and after
/// a change, which the command must be told about by a signal.
#[test]
fn window_size_changes_reach_the_command() {
    let place = Place::new("window");
    let script = "trap 'stty size <&2; exit' WINCH; stty size <&1; while :; do sleep 0.01; done";
    require("bash");
    let mut user = User::start(&place, &[LOGRUN, "bash", "-c", script], ALL_SHOWN);
    user.wait_for("24 80");
    user.resize(50, 132);
    user.wait_for("50 132");
    assert_eq!(user.end().code(), Some(0));
}

/// Goal: a program that is still busy with the kernel's signal does not miss the new size. Method:
/// change the window several times while `less` shows a long file, and wait for a full page each time.
#[test]
fn less_redraws_after_a_size_change() {
    let place = Place::new("less-window");
    let file = place.directory.join("lines");
    std::fs::write(&file, "line\n".repeat(200)).unwrap();
    require("less");
    let mut user = User::start(&place, &[LOGRUN, "less", "lines"], ALL_SHOWN);
    user.wait_for("line");
    user.wait_for_calm();
    for rows in [40, 30, 50, 35, 45, 38] {
        user.screen.clear();
        user.resize(rows, 60);
        user.wait_for(&"line\r\n".repeat(usize::from(rows) - 5));
        user.wait_for_calm();
    }
    user.press(b"q");
    assert_eq!(user.end().code(), Some(0));
}

/// Goal: the terminal is left as it was. Method: let a command change the modes, once with and once
/// without restoring them, as in a direct run.
#[test]
fn terminal_modes_end_up_as_in_a_direct_run() {
    let place = Place::new("modes");
    for (script, is_changed) in [
        ("stty -echo -icanon <&1; sleep 0.2; stty echo icanon <&1", false),
        ("stty -echo -icanon <&1", true),
        ("stty -echo -icanon <&2; sleep 0.2; stty echo icanon <&2", false),
        ("stty -echo -icanon <&2; exit 1", true),
        ("stty -echo -icanon; sleep 0.2", true),
    ] {
        let mut user = User::start(&place, &[LOGRUN, "sh", "-c", script], ALL_SHOWN);
        let before = user.modes();
        user.end();
        let is_same = user.modes() == before;
        assert_eq!(is_same, !is_changed, "{script}");
        assert_eq!(user.modes().delivers_single_keys(), is_changed, "{script}");
        assert!(user.modes().processes_output(), "{script}");
    }
}

/// Goal: a password prompt hides what is typed. Method: use a command that turns off the echo of
/// its stderr terminal, as password prompts do, and look for the typed word on the screen.
#[test]
fn hidden_input_stays_hidden() {
    let place = Place::new("hidden");
    let script = "stty -echo <&2; printf 'Password: ' >&2; read word; stty echo <&2; echo; echo $word | wc -c";
    let mut user = User::start(&place, &[LOGRUN, "sh", "-c", script], ALL_SHOWN);
    user.wait_for("Password: ");
    // The tool copies modes before it shows output, so the echo is off by now.
    user.press(b"secret\n");
    user.wait_for("7");
    assert_eq!(user.end().code(), Some(0));
    assert!(!user.shows("secret"), "{}", user.screen_text());
}

/// Creates a repository with enough history for `git log` to need a pager.
fn create_history(place: &Place) {
    require("git");
    let script = "git init -q . && for i in $(seq 1 20); do
        git -c user.name=n -c user.email=e@example.org commit -q --allow-empty -m $i; done";
    let output = run(place.command("sh").args(["-c", script]));
    assert!(output.status.success(), "{}", text(&output.stderr));
}

/// Starts a full-screen program (R2), waits until it has drawn its screen, which shows `ready`, and
/// expects that the keys end it at once, without a line end, and leave the terminal in its first
/// state.
fn react_to_single_keys(place: &Place, arguments: &[&str], ready: &str, keys: &[u8]) {
    require(arguments[0]);
    let mut user = User::start(place, &[&[LOGRUN], arguments].concat(), ALL_SHOWN);
    let before = user.modes();
    user.wait_for(ready);
    user.wait_for_calm();
    user.press(keys);
    let status = user.ends_within(Duration::from_secs(5));
    let status = status.unwrap_or_else(|| panic!("it goes on:\n{}", user.screen_text()));
    assert_eq!(status.code(), Some(0), "{}", user.screen_text());
    assert!(user.modes() == before, "it left other modes");
}

/// Goal: `less` can be used. Method: see `react_to_single_keys`.
#[test]
fn less_reacts_to_single_keys() {
    let place = Place::new("less");
    react_to_single_keys(&place, &["less", "/etc/services"], "tcp", b"q");
}

/// Goal: `less` can be used if it reads its text from a pipeline. Method: see
/// `react_to_single_keys`.
#[test]
fn less_in_a_pipeline_reacts_to_single_keys() {
    let place = Place::new("pipeline");
    require("less");
    react_to_single_keys(&place, &["sh", "-c", "seq 1 1000 | less"], "23", b"q");
}

/// Goal: a pager can be used that reads its keys from the terminal behind stdout, as the one of
/// BusyBox does. Method: do the same in a script, because few systems have that pager installed.
#[test]
fn a_pager_that_reads_from_stdout_reacts_to_single_keys() {
    let place = Place::new("stdout-pager");
    let script = "
import os, termios
keys = os.open(os.ttyname(1), os.O_RDONLY | os.O_NONBLOCK)
os.dup2(os.open('/etc/services', os.O_RDONLY), 0)
before = termios.tcgetattr(keys)
single = termios.tcgetattr(keys)
single[3] &= ~(termios.ICANON | termios.ECHO)
termios.tcsetattr(keys, termios.TCSANOW, single)
print('ready', flush=True)
os.set_blocking(keys, True)
is_end = os.read(keys, 10) == b'q'
termios.tcsetattr(keys, termios.TCSANOW, before)
raise SystemExit(0 if is_end else 1)";
    react_to_single_keys(&place, &["python3", "-c", script], "ready", b"q");
}

/// Goal: a program that sets the modes of stdout but reads its keys from stdin, as editors do, gets
/// all of them, also if it is busy for longer than others may wait for a key. Method: press six
/// keys at once and take one of them every 0.2 seconds.
#[test]
fn a_busy_program_keeps_its_keys() {
    let place = Place::new("busy");
    let script = "stty raw -echo <&1; echo ready
        for i in 1 2 3 4 5 6; do sleep 0.2; head -c 1 >> keys; done; stty sane <&1";
    let mut user = User::start(&place, &[LOGRUN, "sh", "-c", script], ALL_SHOWN);
    user.wait_for("ready");
    user.press(b"abcdef");
    assert_eq!(user.end().code(), Some(0));
    assert_eq!(std::fs::read(place.directory.join("keys")).unwrap(), b"abcdef");
}

/// Goal: `more` can be used. Method: see `react_to_single_keys`.
#[test]
fn more_reacts_to_single_keys() {
    let place = Place::new("more");
    react_to_single_keys(&place, &["more", "/etc/services"], "More", b"q");
}

/// Goal: `man` can be used. Method: see `react_to_single_keys`.
#[test]
fn man_reacts_to_single_keys() {
    let place = Place::new("man");
    react_to_single_keys(&place, &["man", "ls"], "list directory", b"q");
}

/// Goal: `vi` can be used, whichever variant of it is installed. Method: see
/// `react_to_single_keys`.
#[test]
fn vi_reacts_to_single_keys() {
    let place = Place::new("vi");
    react_to_single_keys(&place, &["vi", "file"], "~", b":q\r");
}

/// Goal: `vim` can be used. Method: see `react_to_single_keys`.
#[test]
fn vim_reacts_to_single_keys() {
    let place = Place::new("vim");
    react_to_single_keys(&place, &["vim", "-u", "NONE", "file"], "~", b":q\r");
}

/// Goal: `nano` can be used. Method: see `react_to_single_keys`.
#[test]
fn nano_reacts_to_single_keys() {
    let place = Place::new("nano");
    react_to_single_keys(&place, &["nano", "file"], "Exit", b"\x18");
}

/// Goal: `htop` can be used. Method: see `react_to_single_keys`.
#[test]
fn htop_reacts_to_single_keys() {
    let place = Place::new("htop");
    react_to_single_keys(&place, &["htop"], "Quit", b"q");
}

/// Goal: `top` can be used. Method: see `react_to_single_keys`.
#[test]
fn top_reacts_to_single_keys() {
    let place = Place::new("top");
    react_to_single_keys(&place, &["top"], "Tasks", b"q");
}

/// Goal: `git log` can be used, which starts a pager itself. Method: see `react_to_single_keys`.
#[test]
fn git_log_reacts_to_single_keys() {
    let place = Place::new("git-log");
    require("less");
    create_history(&place);
    react_to_single_keys(&place, &["git", "log"], "commit", b"q");
}

/// Goal: keys typed before and after a full-screen program are not lost. Method: use `less` twice
/// within one command and read a line in between.
#[test]
fn typed_lines_reach_the_command() {
    let place = Place::new("typed");
    let script = "less /etc/services; read line; echo got $line; less /etc/services; echo end";
    let mut user = User::start(&place, &[LOGRUN, "sh", "-c", script], ALL_SHOWN);
    user.wait_for("tcp");
    user.wait_for_calm();
    user.press(b"q");
    user.wait_for_calm();
    user.press(b"words\n");
    user.wait_for("got words");
    user.wait_for_calm();
    user.press(b"q");
    assert_eq!(user.end().code(), Some(0));
    assert!(user.shows("end"));
}

/// Goal: a user whose terminal goes away does not leave the tool behind. Method: close the terminal
/// while a command runs, and wait until both have ended.
#[test]
fn a_closed_terminal_ends_the_run() {
    let place = Place::new("closed-terminal");
    let script = "echo $$; exec sleep 60";
    let mut user = User::start(&place, &[LOGRUN, "sh", "-c", script], ALL_SHOWN);
    user.wait_for("\n");
    let command: i32 = user.screen_text().trim().parse().unwrap();
    assert!(common::exists(command));
    user.close_terminal();
    common::wait_until("the end of the command", || !common::exists(command));
    let record = place.record();
    record.assert_killed(1, "SIGHUP");
}

/// Goal: a program that reads keys from its stderr terminal gets all of them, also if there are more
/// than fit in one pass. Method: press one byte less than 1 KiB, exactly that, one more, and 3,000
/// keys at once.
#[test]
fn many_keys_arrive_complete() {
    let place = Place::new("many-keys");
    for count in [1023, 1024, 1025, 3000] {
        let script = format!(
            "stty raw -echo <&2; echo ready; head -c {count} <&2 > keys; stty sane <&2; echo done"
        );
        let mut user = User::start(&place, &[LOGRUN, "sh", "-c", &script], ALL_SHOWN);
        user.wait_for("ready");
        user.wait_for_calm();
        let keys: Vec<u8> = (0..count).map(|index| b'a' + (index % 23) as u8).collect();
        user.press(&keys);
        assert_eq!(user.end().code(), Some(0));
        assert_eq!(std::fs::read(place.directory.join("keys")).unwrap(), keys);
    }
}
