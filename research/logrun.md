We want to log the run path, parameters, stderr and stdout and exit code from a command, while forwarding to stdout and stderr and returning the same code, transparently. The results should be stored in SQLite. We want a tool written in Rust supporting Linux and MacOs. Guide on apis to use and gotchas for process handling.

I'll build a working reference implementation, test it on Linux, and put the key APIs and gotchas in the reply.

I wrote a working version of the tool called logrun (main.rs and Cargo.toml) and tested it on Linux. Use it as logrun <cmd> [args…]. All settings come from environment variables, so every argument goes to the command. I couldn't compile it for macOS here because this workspace can't download the macOS build target. The only macOS-specific line reads the sender's pid in the signal handler, so build it on a Mac before relying on it.

APIs

std::process::Command: leave stdin inherited and set stdout and stderr to Stdio::piped(). Use .spawn(), not .output(), because .output() holds everything back until the command ends, so nothing is forwarded while it runs.
CommandExt::arg0: find the program on PATH yourself, run that exact path, and pass arg0 so the child still sees argv[0] as typed. That way the logged path is the one that actually ran.
ExitStatusExt::signal() / core_dumped(): code() is None when the child was killed by a signal.
libc: sigaction with SA_SIGINFO (handlers that forward signals), kill, raise, waitid(WNOWAIT) and setrlimit.
rusqlite with the bundled feature: this builds SQLite into the binary, so it doesn't depend on the system's SQLite.

Gotchas

Deadlock: if you read one pipe to the end before the other, the child can fill the unread pipe (64 KB) and block forever. Use one thread per pipe.
Forward first, log second: write each chunk straight to fd 1 or 2 without buffering, then send a copy to the logger. Never let a slow database delay the output.
Re-raise signals instead of exit(128+n): after logging, set the signal back to its default action, unblock it and raise() it, so the parent sees "killed by SIGINT". This matters because bash only stops a script loop on Ctrl-C if the child really died from SIGINT. Set the core-file limit to 0 first so the wrapper doesn't leave its own core dump.
Ctrl-C already reaches the child: the terminal sends it to the whole process group. Forward only signals that another process sent to the wrapper; those have a non-zero sender pid in siginfo. Forwarding everything delivers Ctrl-C twice. Also don't start a new process group or session, or terminal job control stops working.
Install handlers, never SIG_IGN: an ignored signal stays ignored in the child after exec, while a handler is reset to default.
SIGPIPE: Rust ignores SIGPIPE in your process but restores the default for the child. If writing to your stdout fails with broken pipe (logrun yes | head), close your end of the child's pipe. The child then dies from SIGPIPE exactly as it would without the wrapper, and you re-raise that.
Reused pids: wait for the child with waitid(…WNOWAIT) (it doesn't collect the exit status yet), clear the stored child pid, then call wait(). Otherwise a late signal could hit an unrelated process that got the same pid.
Background processes keep pipes open: sh -c 'daemon &' means end-of-output may never come. By default the tool waits for it, like a shell pipeline. LOGRUN_EOF_GRACE_MS stops waiting that long after the child exits.
Pipes aren't a terminal: the child sees a pipe instead of a terminal, so it may turn off colours and buffer its output in blocks. The only real fix is a pseudo-terminal, which merges stdout and stderr into one stream.
Stdout/stderr ordering is approximate: in my test, stderr was recorded before stdout that was written first. The run_chunks table keeps the order the chunks arrived and their timestamps, which is the best two pipes can give.
Store output as BLOB: output and arguments may not be valid UTF-8. Arguments go in their own table, one row per argument.
Logging must never change the result: if SQLite fails, print a warning and still exit with the child's code. Use 127 for "not found" and 126 for other spawn failures, as shells do.
Many runs at once: turn on WAL mode and set busy_timeout. The test ran 30 at once and recorded every run. Insert a running row as soon as the child starts so crashes still show up, and cap how much output is stored (LOGRUN_MAX_CAPTURE).
macOS: signal numbers differ from Linux (SIGUSR1 is 30, not 10), so the tool stores the signal name as well as the number. There's no /proc. On macOS the default database is in ~/Library/Application Support.

These all passed on Linux: exit codes, command not found (127), re-raised SIGTERM, SIGSEGV and SIGPIPE, a forwarded kill, binary output, and the grace timeout.

Main
Code
·RS
Cargo
Code
·TOML

Would it be better and more reliable to forward logs to syslog instead?

Not for the full capture. Syslog fits a short record of each run. It's a poor place to keep the output itself, and on several points it's less reliable than SQLite.

Where syslog is weaker

Size limits: messages get cut off or split. Older syslog formats cap a message at about 1 KB, and rsyslog defaults to around 8 KB. A command's output would be split over many lines that you'd have to put back together.
Text only: you can't store raw bytes, and invalid UTF-8 gets escaped or mangled. The printf '\xff\x00\xfe' test would not survive.
Rate limiting drops messages: journald and rsyslog throttle senders that write a lot. A chatty command could lose lines, often with only a "messages suppressed" note.
No structure: there's no run ID tying the lines together, no exit-code column, and you can't query "all runs of make that failed". You'd end up parsing text.
Retention isn't yours to control: logs get rotated or vacuumed by system policy. On macOS, syslog(3) goes into Apple's unified log, which has its own retention, may redact message content, and is searched with log show, not a syslog file.
Transport: remote syslog over UDP can silently lose messages. TCP or RELP fixes that but adds another service you depend on.

Where syslog is better

Central collection: logs already shipped off the machine end up in your aggregator for free.
No database work: no schema, locking or "database is locked" errors. Writing to the local socket is cheap.
Ownership: the logs belong to the system, not to one user's home directory, which helps when several users or services run the wrapper.

Recommendation

Keep SQLite as the record and add one structured summary line per run to the system log, for example logrun[run=42] exit=143 signal=SIGTERM dur_ms=812 exe=/usr/bin/sleep. That gives central visibility without trusting the system log with the output. Apply the same rule as for the database: if writing to the system log fails, the exit code doesn't change.

APIs if you add it

Linux: libc::openlog and syslog, or the syslog crate. If you're on systemd, use journald's native protocol through the systemd-journal-logger crate or sd_journal_send. It takes structured fields (RUN_ID=, EXIT_CODE=) and large or binary values, so you can query with journalctl RUN_ID=42. That makes journald a reasonable home for more than a summary, but it's Linux-only.
macOS: the oslog crate (os_log) is the native route. Plain syslog(3) still works and lands in the same unified log.
Don't log every chunk: sending one message per output chunk is where size limits and rate limiting will hurt.

I can add the summary line to logrun as an option, for example behind a LOGRUN_SYSLOG=1 setting.
