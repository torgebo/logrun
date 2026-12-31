"""C11 to C13: terminals, full-screen programs and shells, used like a person uses them."""

import re
import shlex

from runner import scenarios, terminal
from runner.machine import TOOL

# Typed while the program hides the input. It must appear nowhere.
SECRET = "k7-hidden-q2"


def _wait_stopped(context, word):
    """Until the whole job has stopped. Only then does the shell read the next line."""
    script = f"""
for i in $(seq 100); do
    states=$(for p in $(pgrep -f 'react.py {word}$'); do sed 's/.*) \\(.\\).*/\\1/' /proc/$p/stat
        done | sort -u)
    [ "$states" = T ] && exit 0
    sleep 0.1
done
echo "$states"; exit 1"""
    context.remote.check(script)


def _react(context, screen, word, *, tool):
    """Uses `guest/react.py` on a screen with a shell. Returns its lines and its status."""
    screen.resize(80, 24)
    words = [*([TOOL] if tool else []), context.python, context.helper("react.py"), word]
    screen.wait_for_prompt()
    screen.type(shlex.join(words) + "\n")
    screen.expect(f"{word}1 ready 80x24 True True True")
    screen.resize(100, 30)
    screen.expect(f"{word}2 size 100x30")
    screen.type("\x03")
    screen.expect(f"{word}3 interrupted")
    screen.type("\x1a")
    _wait_stopped(context, word)
    screen.wait_for_prompt()
    screen.type(f"echo {word}-shell-$((40 + 2))\n")
    screen.expect(f"{word}-shell-42")
    screen.wait_for_prompt()
    screen.type("fg\n")
    screen.expect(f"{word}4 continued")
    screen.type("hidden\n")
    screen.expect(f"{word}5 password")
    screen.type(f"{SECRET}\n")
    screen.expect(f"{word}6 got {len(SECRET)} characters")
    screen.type("end\n")
    screen.expect(f"{word}7 end")
    screen.wait_for_prompt()
    screen.type(f"echo {word}-status-$?-\n")
    text = screen.expect(rf"{word}-status-\d+-")
    lines = [line.strip() for line in re.findall(rf"{word}(\d [^\n]*)", text)]
    status = re.search(rf"{word}-status-(\d+)-", text).group(1)
    return sorted(set(lines)), status, text


def _use_screen(context, screen):
    direct, direct_status, _ = _react(context, screen, "direct", tool=False)
    context.evidence("terminal of the expected size", "1 ready 80x24 True True True" in direct,
                     direct)
    tool, status, text = _react(context, screen, "tool", tool=True)
    context.expect("001/FR-009", "reactions of the program", direct, tool)
    # The program numbers its lines, so a signal that arrives twice is not hidden.
    for requirement, reaction in (("008/FR-004", "interrupted"), ("008/FR-006", "continued")):
        lines_direct, lines_tool = [[line for line in lines if reaction in line]
                                    for lines in (direct, tool)]
        context.expect(requirement, f"how often the program was {reaction}", lines_direct,
                       lines_tool)
    context.expect("001/FR-006", "status after the end", direct_status, status)
    context.require("001/FR-009", "hidden input is not shown", SECRET not in text, "shown")
    run = context.records().runs[-1]
    context.expect("001/FR-009", "state of the record", ("complete", 5),
                   (run.recording, run.exit_code))
    context.require("001/FR-009", "hidden input is not in the record",
                    SECRET.encode() not in run.stdout + run.stderr, run.stdout)
    context.require("001/FR-009", "the output is in the record", b"7 end" in run.stdout, run.stdout)


def remote_login(context):
    """Goal: Ctrl-C, Ctrl-Z, `fg`, the size of the window and hidden input work as without the
    tool. Method: the same program both ways in a remote login."""
    screen = terminal.login(context.machine, "tester")
    try:
        _use_screen(context, screen)
    finally:
        screen.close()


def multiplexer(context):
    """Goal and method: the same in a terminal multiplexer."""
    screen = terminal.TmuxScreen(context.machine, "sh")
    try:
        _use_screen(context, screen)
    finally:
        screen.close()


def system_console(context):
    """Goal and method: the same on a console of the system, after a login with a password."""
    screen = terminal.ConsoleScreen(context.machine)
    screen.log_in("tester", context.machine.password("tester"))
    _use_screen(context, screen)


ROWS = "/tmp/rows"


def _row(number):
    return rf"(?m)^row {number} *$"


FULL_SCREEN = {  # Program: keys, and what has to be on the screen afterwards.
    "less": ((" ", _row(46)), ("G", _row(200)), ("g", _row(1))),
    # The last step shows that the last row is gone.
    "vi": ((":100\r", _row(100)), ("G", _row(200)), ("dd:50\r", _row(50)),
           ("G", _row(199) + r"(?!\nrow 200)")),
    "nano": (("\x17row 150\r", _row(150)), ("\x16", _row(172))),
}
SETTINGS = "echo settings=$(stty -g)="  # Of the terminal. They need more than one line.
QUIT = {"less": "q", "vi": ":q!\r", "nano": "\x18"}


def _use_program(context, program, *, tool):
    """Returns what the screen showed after each step, and the settings of the terminal."""
    word = "tool" if tool else "direct"
    screen = terminal.TmuxScreen(context.machine, "sh")
    try:
        # `vim` remembers the last position in a file.
        screen.wait_for_prompt()
        screen.type(f"rm -f ~/.viminfo; {SETTINGS}; echo ready-$((40 + 2))\n")
        before = screen.expect("ready-42")
        screen.wait_for_prompt()
        screen.type(f"clear; {TOOL if tool else ''} {program} {ROWS}\n")
        screen.expect(_row(1))
        # Some programs lose keys that come before they are ready.
        shown = [screen.still_text()]
        shown += [screen.step(keys, expected) for keys, expected in FULL_SCREEN[program]]
        screen.type(QUIT[program])
        screen.wait_for_prompt()
        screen.type(f"clear; echo {word}-status-$?-; {SETTINGS}; echo ready-$((40 + 3))\n")
        after = screen.expect("ready-43")
    finally:
        screen.close()
    settings = [re.search(r"settings=([0-9a-f:]{20,})=", re.sub(r"\n", "", text)).group(1)
                for text in (before, after)]
    return shown, settings, re.search(r"-status-(\d+)-", after).group(1)


def _full_screen(program):
    def run(context):
        """Goal: a program that uses the whole screen works as without the tool.
        Method: open, move and quit. Compare the screen after each step."""
        context.remote.check(f"for i in $(seq 200); do echo row $i; done >{ROWS}; chmod 644 {ROWS}")
        direct, settings, status = _use_program(context, program, tool=False)
        context.evidence("the program shows the text", bool(re.search(_row(1), direct[0])), "yes")
        tool, settings_of_tool, status_of_tool = _use_program(context, program, tool=True)
        for number, (expected, actual) in enumerate(zip(direct, tool)):
            context.expect("001/FR-009", f"screen after step {number}", expected, actual)
        context.expect("001/FR-009", "settings of the terminal afterwards", settings[0],
                       settings[1])
        context.expect("001/FR-009", "the same with the tool", settings, settings_of_tool)
        context.expect("001/FR-009", "status", status, status_of_tool)

    return run


SHELLS = ("sh", "bash", "dash", "ash", "zsh")


def _shells(context):
    """The shells that this system has, with the program that each one really is."""
    script = f"for s in {' '.join(SHELLS)}; do command -v $s >/dev/null && echo $s; done; true"
    return context.remote.check(script).split()


def exit_codes(context):
    """Goal: every shell sees the same status (001/FR-004, FR-005), and a pipeline that ends early
    ends the command (001/FR-007). Method: the same script both ways in each shell."""
    for shell in _shells(context):
        name = context.remote.check(f"{shell} -c 'readlink /proc/$$/exe'", "tester")
        context.evidence(f"`{shell}` is", bool(name), name)
        results = []
        for prefix in ("", TOOL):
            script = (f"for n in 0 1 126 127 255; do {prefix} sh -c \"exit $n\"; echo $n:$?; done\n"
                      f"{prefix} no-such-command 2>/dev/null; echo missing:$?\n"
                      f"{prefix} /etc/passwd 2>/dev/null; echo not-executable:$?\n"
                      f"{{ {prefix} yes; echo yes:$? >&2; }} | head -n 1\n"
                      f"{prefix} echo text | {prefix} cat; echo pipeline:$?\n")
            answer = context.remote.run(f"{shell} -c {shlex.quote(script)}", "tester")
            results.append((answer.status, answer.stdout, answer.stderr))
        context.expect("001/FR-004", f"results in `{shell}`", *results)
        context.require("001/FR-005", "the values are the expected ones",
                        b"missing:127" in results[0][1] and b"255:255" in results[0][1], results[0])


def _interrupted_loop(context, shell, prefix, word):
    """Presses Ctrl-C in the first of three rounds. Returns which rounds began, and the status."""
    screen = terminal.TmuxScreen(context.machine, shell)
    try:
        screen.wait_for_prompt()
        screen.type(f"for i in 1 2 3; do {prefix} sh -c 'echo {word}-in-'$i'-; sleep 30'; "
                    f"echo {word}-next-$i-; done\n")
        screen.expect(f"{word}-in-1-")
        screen.type("\x03")
        # A shell either goes on with the next round or waits for a command.
        text = screen.expect(rf"{word}-in-2-|{terminal.PROMPT}")
        if f"{word}-in-2-" in text:
            return sorted(re.findall(rf"{word}-(in-\d|next-\d)-", text)), "goes on"
        screen.type(f"echo {word}-status-$?-\n")
        text = screen.expect(rf"{word}-status-\d+-")
        return (sorted(re.findall(rf"{word}-(in-\d|next-\d)-", text)),
                re.search(rf"{word}-status-(\d+)-", text).group(1))
    finally:
        screen.close()


def loop_with_ctrl_c(context):
    """Goal: Ctrl-C ends a loop in the shell just as without the tool (001/FR-005).
    Method: press it in the first of three rounds, in each shell."""
    context.remote.check("touch /home/tester/.zshrc")  # Or `zsh` asks questions first.
    for shell in _shells(context):
        direct = _interrupted_loop(context, shell, "", "direct")
        context.evidence(f"rounds and status in `{shell}`", "in-1" in direct[0], direct)
        tool = _interrupted_loop(context, shell, TOOL, "tool")
        context.expect("001/FR-005", f"rounds and status in `{shell}`", direct, tool)


SCENARIOS = (
    scenarios.Scenario("C11", "terminals", (
            "001/FR-006", "001/FR-009", "008/FR-004", "008/FR-006"), (
        scenarios.Part("remote login", remote_login),
        scenarios.Part("terminal multiplexer", multiplexer),
        scenarios.Part("system console", system_console)), packages=("tmux",), duration_s=60),
    scenarios.Scenario(
        "C12", "pager and editors", ("001/FR-009",),
        tuple(scenarios.Part(program, _full_screen(program)) for program in FULL_SCREEN),
        packages=("nano", "tmux"), duration_s=60),
    scenarios.Scenario("C13", "shells", ("001/FR-002", "001/FR-004", "001/FR-005", "001/FR-007"), (
        scenarios.Part("exit codes and pipelines", exit_codes),
        scenarios.Part("loop with Ctrl-C", loop_with_ctrl_c)), packages=("tmux", "zsh"),
        duration_s=60),
)
