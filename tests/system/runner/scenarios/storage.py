"""C01 to C07 and C28: trouble with the disk of the store, power failures, many runs at once."""

import re
import time

from runner import compare, places, records, scenarios
from runner.machine import STORE_FOLDER

FOLDER = f"{STORE_FOLDER}/s"
STORE = f"{FOLDER}/logrun.db"
ENV = {"LOGRUN_STORE_PATH": STORE}

# 5 MB, a long pause, and 5 MB again. The log of the database passes 4 MiB and is merged in a pause,
# which forces the kernel to wait for the disk. Without that, it would only fill its memory. The
# tool saves output after 0.25 seconds, so it can miss the short pauses, but not the long one.
DATA = "/tmp/data"
FIVE_MB = f"for i in 0 1 2 3 4; do cat {DATA}; sleep 0.3; done"
MUCH = ("sh", "-c", f"{FIVE_MB}; sleep 3; {FIVE_MB}; exit 3")
TROUBLE_AFTER_OUTPUT_S = 0.5  # By then the store is open, and its log is not yet merged.
LINES = ("sh", "-c", "i=0; while [ $i -lt 2000 ]; do echo line $i; sleep 0.01; i=$((i+1)); done")
SMALL = ("sh", "-c", "echo small; exit 4")

STORAGE_WAIT_S_MAX = 5  # 001/FR-022
TOO_SLOW = "storage held the command up for more than"
HELD_UP = f"is incomplete: {TOO_SLOW}"
TIMING_TOLERANCE_S = 1  # For the connection and a busy computer.
END_AFTER_DISK_S_MAX = 2  # The known limit on hanging disks, without the time for saving.


def _make_data(context):
    context.remote.check(f"head -c 1000000 /dev/urandom >{DATA} && chmod 644 {DATA}")


def _let_it_print(running, seconds=TROUBLE_AFTER_OUTPUT_S):
    """Waits until the command has been printing for a moment. Returns the seconds until then."""
    running.wait_for_output()
    time.sleep(seconds)
    return running.elapsed_s()


def _expect_usable(context, count):
    """The store still works: one more run is recorded, after `count` older ones."""
    context.forget_runs(count, STORE)
    context.compare(SMALL, store=STORE)


def _expect_not_complete(context, found, text):
    run = found.runs[-1] if found.runs else None
    context.require("001/FR-017", f"the record of the run {text} is not complete",
                    run is None or run.recording != "complete", run and run.recording)


# Writes a file until the system refuses it, and prints the name of the error. The programs of the
# systems word it differently.
_WRITE = """
import errno, os
file = os.open("probe", os.O_WRONLY | os.O_CREAT)
size = 0
try:
    while size < 32_000_000:
        size += os.write(file, bytes(1_000_000))
except OSError as error:
    print(errno.errorcode[error.errno])
os.unlink("probe")
"""


def _full(context, reason):
    """Prints 32 MiB into a store that has room for 8 MiB."""
    _make_data(context)
    words = ("sh", "-c", f"i=0; while [ $i -lt 34 ]; do cat {DATA}; i=$((i+1)); done; exit 3")
    line = f"cd {STORE_FOLDER} && {context.python} -"
    answer = context.remote.run(line, "tester", data=_WRITE.encode()).text.strip()
    context.evidence("the same amount of data does not fit", answer == reason, answer)
    direct = context.run(words, tool=False)
    tool = context.run(words, tool=True, env=ENV)
    context.expect_same(direct, tool)
    context.expect_warning(tool, "is incomplete: ")
    context.notes.append(tool.messages[0] if tool.messages else "no message")
    return context.records(STORE)


def full_disk(context):
    """Goal: a full disk costs the record and nothing else (001/FR-021).
    Method: leave 8 MiB, print 32 MiB, then make room again."""
    free = f"df -Pk {STORE_FOLDER} | awk 'NR == 2 {{ print $4 }}'"
    context.remote.check(f"fallocate -l $(( ($({free}) - 8192) * 1024 )) {STORE_FOLDER}/fill; sync")
    left_kib = int(context.remote.check(free))
    context.evidence("KiB left on the disk", 1_024 <= left_kib <= 9_216, left_kib)
    found = _full(context, "ENOSPC")
    _expect_not_complete(context, found, "on a full disk")
    context.remote.check(f"rm {STORE_FOLDER}/fill; sync")
    _expect_usable(context, len(found.runs))


def full_quota(context):
    """Goal: the same for a user who may not use more space, although the disk has room.
    Method: a quota of 8 MiB with the means of the file system."""
    guest, remote = context.machine, context.remote
    remote.check(f"umount {STORE_FOLDER}")
    if guest.system.file_system == "btrfs":
        # This file system limits folders and not users.
        guest.make_store_disk()
        remote.check(f"btrfs quota enable {STORE_FOLDER} && btrfs subvolume create {FOLDER} && "
                     f"btrfs qgroup limit 8M {FOLDER} && chown tester {FOLDER}")
        remote.check(f"mount --bind {FOLDER} {STORE_FOLDER}")
        remove = f"btrfs qgroup limit none {STORE_FOLDER}"
    else:
        # Without this feature, ext4 would need programs that only some systems have.
        features = "-O quota" if guest.system.file_system == "ext4" else ""
        guest.make_store_disk(features, "usrquota")
        script = (places.GUEST / "quota.py").read_bytes()
        words = f"{context.python} - {guest.store_device()} $(id -u tester)"
        remote.check(f"{words} 8192", data=script)
        remove = f"{words} 0"
    free_kib = int(remote.check(f"df -Pk {STORE_FOLDER} | awk 'NR == 2 {{ print $4 }}'"))
    context.evidence("KiB left for others", free_kib > 100_000, free_kib)
    found = _full(context, "EDQUOT")
    _expect_not_complete(context, found, "with a full quota")
    remote.check(remove, data=(places.GUEST / "quota.py").read_bytes())
    _expect_usable(context, len(found.runs))


def _not_writable(context, folder, reason):
    """Runs a command with a store that cannot be created in a folder."""
    probe = context.remote.run(f"su tester -c 'LC_ALL=C touch {folder}/probe'")
    context.evidence("`tester` cannot create a file", reason in probe.text, probe.text)
    store = f"{folder}/s/logrun.db"
    direct = context.run(SMALL, tool=False)
    tool = context.run(SMALL, tool=True, env={"LOGRUN_STORE_PATH": store})
    context.expect_same(direct, tool)
    context.expect_warning(tool, "run not recorded: ")
    context.require("003/FR-008", "the reason is in words",
                    any(reason in message for message in tool.messages), tool.messages)
    context.require("001/FR-021", "nothing was created", not context.records(store).exists, store)


def read_only_disk(context):
    """Goal: a store that cannot be created costs one warning. Method: a disk mounted read-only."""
    context.remote.check(f"mount -o remount,ro {STORE_FOLDER}")
    _not_writable(context, STORE_FOLDER, "Read-only file system")
    context.remote.check(f"mount -o remount,rw {STORE_FOLDER}")


def folder_of_administrator(context):
    """Goal: the same without the permission to write. Method: a folder that belongs to `root`."""
    context.remote.check(f"mkdir -m 755 {STORE_FOLDER}/admin")
    _not_writable(context, f"{STORE_FOLDER}/admin", "Permission denied")


def disk_errors(context):
    """Goal: a disk that fails during a run costs the record, and the store opens afterwards.
    Method: while it prints, every write to the disk begins to fail. Then mount it again. The output
    has a pause in which the tool waits for the disk. Without one, some systems do not tell the tool
    about the failure (known limit)."""
    guest, remote = context.machine, context.remote
    _make_data(context)
    context.compare(SMALL, store=STORE)
    remote.check("sync")
    direct = context.run(MUCH, tool=False)
    running = context.start(MUCH, tool=True, env=ENV)
    _let_it_print(running)
    guest.disk.set_errors(True)
    tool = compare.outcome(running.wait())
    messages = remote.run("dmesg | grep -iE 'I/O error|lost|abort|shut' | tail -n 5").text
    context.evidence("the kernel reports errors of the disk", "error" in messages.lower(), messages)
    context.expect_same(direct, tool)
    context.expect_warning(tool, "is incomplete: ")
    context.notes.append(tool.messages[0] if tool.messages else "no message")
    guest.disk.set_errors(False)
    remote.check(f"umount {STORE_FOLDER}")
    guest.mount_store_disk()
    found = context.records(STORE)
    context.require("001/FR-017", "the run before is still there", len(found.runs) >= 1, found.runs)
    if len(found.runs) > 1:
        _expect_not_complete(context, found, "with errors")
    _expect_usable(context, len(found.runs))


_THREADS = r"""
for p in /proc/[0-9]*; do
    [ "$(cat $p/comm 2>/dev/null)" = logrun ] || continue
    for t in $p/task/*; do sed 's/.*) \(.\).*/\1/' $t/stat; done
done 2>/dev/null | sort | uniq -c
"""


def _hanging_disk(context, hold_s):
    """Runs a command while the disk does not answer for a time. Returns both outcomes, when the
    disk was back, and how long this computer then needed for its data until the tool ended."""
    guest = context.machine
    _make_data(context)
    context.run(SMALL, tool=True, env=ENV)
    context.remote.check("sync")
    direct = context.run(MUCH, tool=False)
    running = context.start(MUCH, tool=True, env=ENV)
    paused_s = _let_it_print(running)
    guest.disk.pause()  # Both return only once they are confirmed.
    try:
        running.sleep_until(paused_s + min(hold_s - 0.4, STORAGE_WAIT_S_MAX + 4))
        states = context.remote.run(_THREADS).text.split()
        running.sleep_until(paused_s + hold_s)
    finally:
        guest.disk.resume()
    resumed_s, resumed_at_s = running.elapsed_s(), time.time()
    context.evidence("a thread of the tool waits for the disk (D)", "D" in states, states)
    held_s = resumed_s - paused_s
    context.evidence("seconds until the disk was back", held_s >= hold_s, f"{held_s:.1f}")
    tool = compare.outcome(running.wait())
    context.expect_same(direct, tool)
    ended_at_s = resumed_at_s + max(0, tool.times.end_s - resumed_s)
    return direct, tool, resumed_s, guest.disk.saving_s(resumed_at_s, ended_at_s)


def disk_hangs_for_2_s(context):
    """Goal: a disk that hangs for less than the allowed time costs nothing but time.
    Method: the disk stops for 2 seconds while the tool waits for it."""
    _, tool, _, _ = _hanging_disk(context, 2)
    if context.is_emulated and tool.messages:
        # There, even to look at the threads takes longer than the tool waits for the disk.
        context.expect_warning(tool, HELD_UP)
        _expect_not_complete(context, context.records(STORE), "on a hanging disk")
        context.notes.append("not judged in emulation: the disk hung for more than 2 seconds")
        return
    context.expect("001/FR-022", "messages of the tool", (), tool.messages)
    run = context.records(STORE).runs[-1]
    context.expect("001/FR-022", "state of the record", "complete", run.recording)
    context.expect("001/FR-022", "size of the recorded output", len(tool.stdout), len(run.stdout))


def disk_hangs_for_15_s(context):
    """Goal: after 5 seconds of waiting, the output goes on without a record.
    Method: the disk stops for 15 seconds. The end has to wait for the disk (known limit). What
    the disk of this computer needs to save the data does not count, because other test systems use
    it as well."""
    direct, tool, resumed_s, saving_s = _hanging_disk(context, 15)
    allowed_s = direct.times.end_s + STORAGE_WAIT_S_MAX + TIMING_TOLERANCE_S
    for name in ("stdout", "stderr"):
        arrivals = getattr(tool.times, f"{name}_arrivals")
        # The last line on stderr is `outcome`, which comes after the end of the tool.
        times = [time_s for time_s, _ in arrivals if time_s < resumed_s]
        context.require_time("001/FR-022", f"{name} arrives within {allowed_s:.1f} s",
                             times and times[-1] <= allowed_s, times[-1:])
    context.expect_warning(tool, HELD_UP)
    late_s = tool.times.end_s - resumed_s
    context.require_time("001/FR-022", f"end {END_AFTER_DISK_S_MAX} s after the disk is back, "
                         f"without {saving_s:.1f} s of saving",
                         late_s - saving_s <= END_AFTER_DISK_S_MAX, f"{late_s:.1f} s")
    context.notes.append(f"end {late_s:.2f} s after the disk was back, {saving_s:.2f} s of saving")
    _expect_not_complete(context, context.records(STORE), "on a hanging disk")


def power_failure(context):
    """Goal: finished runs survive a power failure, and the store can be used again.
    Method: three runs, `sync`, and a power failure during the fourth. The disk forgets what the
    system has not flushed, like a real one."""
    guest, remote = context.machine, context.remote
    boot = remote.check("cat /proc/sys/kernel/random/boot_id")
    for number in (1, 2, 3):
        context.compare(("sh", "-c", f"echo run {number}; exit {number}"), store=STORE)
    remote.check("sync")
    before = context.records(STORE).runs
    running = context.start(LINES, tool=True, env=ENV)
    _let_it_print(running, 2)
    context.require("001/FR-003", "the fourth run is in progress", running.is_running(), "ended")
    remote.check(f"echo lost >{STORE_FOLDER}/lost")
    guest.fail_power()
    running.kill()
    guest.start()
    guest.wait_ready()
    now = remote.check("cat /proc/sys/kernel/random/boot_id")
    context.evidence("the system was started again", now != boot, now)
    guest.mount_store_disk()
    lost = remote.run(f"cat {STORE_FOLDER}/lost 2>/dev/null").stdout
    context.evidence("a file written just before is lost", b"lost" not in lost, "yes")
    after = context.records(STORE)
    context.expect("001/FR-017", "finished records", before, after.runs[:3])
    if len(after.runs) > 3:
        _expect_not_complete(context, after, "during the power failure")
    context.require("001/FR-017", "at most four records", len(after.runs) <= 4, len(after.runs))
    _expect_usable(context, len(after.runs))


def at_once(count, store, flag=""):
    """A script that starts runs which wait for each other, so all of them exist together. Without
    a store, the tool chooses its default. Every second run, those with odd numbers, gets the
    flag."""
    setting = f"export LOGRUN_STORE_PATH={store}" if store else "unset LOGRUN_STORE_PATH"
    here = "/tmp/at-once"
    wait = f"while [ $(ls {here} | wc -l) -lt {count} ]; do sleep 0.5; done"
    return f"""rm -rf {here}; mkdir {here}
{setting}
i=0
while [ $i -lt {count} ]; do
    if [ $((i % 2)) = 1 ]; then flag={flag}; else flag=; fi
    /usr/local/bin/logrun $flag sh -c '>{here}/'$i'; {wait}; echo run '$i &
    i=$((i+1))
done
wait
ls {here} | wc -l >&2"""


def _many_runs(context, count, store):
    before = context.records(store)
    context.evidence("there is no store yet", not before.exists, "yes")
    answer = context.remote.run(at_once(count, store), "tester")
    *warnings, started = answer.stderr.splitlines() or [b""]
    context.evidence("runs at the same time", started == b"%d" % count, answer.stderr)
    expected = sorted(b"run %d" % number for number in range(count))
    context.expect("001/FR-003", "output of all runs", expected, sorted(answer.stdout.splitlines()))
    found = context.records(store).runs
    if context.is_emulated:
        expect_complete_or_reported(context, found, warnings, count)
        return
    context.expect("001/FR-021", "messages of the tool", [], warnings)
    states = [run.recording for run in found]
    context.expect("001/FR-020", "states of the records", ["complete"] * count, states)
    lines = sorted(run.stdout.strip() for run in found)
    context.expect("001/FR-020", "output in the records", expected, lines)


# The number of the record, if there is one, and one of the two time limits as the reason. The tool
# names no time if a single lock has lasted for 60 seconds.
_TIME_LIMIT = re.compile(
    rb"logrun: warning: (?:run not recorded|record (\d+) is incomplete): "
    rb"(?:another program locked the store|storage held the command up)(?: for more than \d+ ms)?")


def expect_complete_or_reported(context, found, warnings, count):
    """So many runs at once are too slow in emulation for the time limits of the tool, which are not
    judged there (FR-013). But no run may get lost without a warning, and no record may be wrong.
    A run has both if its last save succeeds just as the tool gives up."""
    reasons = [_TIME_LIMIT.fullmatch(line) for line in warnings]
    others = [line for line, reason in zip(warnings, reasons) if not reason]
    context.expect("001/FR-021", "messages other than on time limits", [], others)
    reported = {int(reason[1]) for reason in reasons if reason and reason[1]}
    complete = [run for run in found if run.recording == "complete"]
    unreported = [run for run in complete if run.run_id not in reported]
    # The last word of each command is its number.
    outputs = {run.arguments[-1].split()[-1]: run.stdout for run in complete}
    context.expect("001/FR-020", "complete records and warnings", count,
                   len(unreported) + len(warnings))
    context.require("001/FR-020", "some records are complete", complete, len(complete))
    context.expect("001/FR-017", "output in the complete records",
                   {number: b"run %s\n" % number.encode() for number in outputs}, outputs)
    context.notes.append(f"not judged in emulation: {len(warnings)} of {count} runs reached a time "
                         "limit of the tool")


def _kind(context, folder):
    return context.remote.check(f"df -T {folder} | awk 'END {{ print $(NF - 5) }}'")


def default_file_system(context):
    """Goal: the store works at its default place, on the file system that the system uses, and
    only its owner can read it. Method: 20 runs at once, then look at the permissions."""
    kind = context.machine.system.file_system
    context.evidence("file system", _kind(context, "/home/tester") == kind, kind)
    _many_runs(context, 20, None)
    folder = records.default_store().rpartition("/")[0]
    seen = context.remote.check(f"cd {folder} && stat -c '%a %U' . logrun.db").splitlines()
    context.expect("001/FR-018", "permissions and owner", ["700 tester", "600 tester"], seen)


def file_system_in_memory(context):
    """Goal: the store also works in memory. Method: 20 runs at once."""
    kind = _kind(context, "/dev/shm")
    context.evidence("file system", kind == "tmpfs", kind)
    _many_runs(context, 20, "/dev/shm/s/logrun.db")


def hundred_runs(context):
    """Goal: no run gets lost when many start at once and none finds a store (001/FR-020).
    Method: 100 commands that end only when all of them have started."""
    _many_runs(context, 100, STORE)


SLOW_BYTES_PER_S = 1_000_000
# Most runs end earlier, but the save in progress can be as large as the store.
SLOW_RUN_S_MAX = 30
END_AFTER_SLOW_DISK_S_MAX = 10  # For what is left of that save.
STORE_MIB_MAX = 84
SMALL_STORE = {**ENV, "LOGRUN_STORE_SIZE_MIB_MAX": STORE_MIB_MAX, "LOGRUN_HEAD_SIZE_MIB_MAX": 8,
               "LOGRUN_TAIL_SIZE_MIB_MAX": 1}
EIGHT_MB = ("sh", "-c", f"for i in 1 2 3 4 5 6 7 8; do cat {DATA}; done; exit 3")
WITH_PAUSE = ("sh", "-c", f"cat {DATA}; sleep 2; exit 3")


def _run_on_slow_disk(context, words):
    """The output is on time, and the tool ends at the latest when the disk has finished the save in
    progress (known limit). If that takes long, the disk gets fast again."""
    guest, direct = context.machine, context.run(words, tool=False)
    running = context.start(words, tool=True, env=SMALL_STORE)
    is_late = not running.has_ended_by(SLOW_RUN_S_MAX)
    freed_s = running.elapsed_s()
    if is_late:
        guest.limit_disk_speed(0)
    tool = compare.outcome(running.wait())
    guest.limit_disk_speed(SLOW_BYTES_PER_S)
    context.expect_same(direct, tool)
    if tool.messages:  # If even the store could not be opened in time, there is no record.
        context.expect_warning(tool, TOO_SLOW)
    last_s, end_s = tool.times.stdout_arrivals[-1][0], tool.times.end_s
    allowed_s = direct.times.end_s + STORAGE_WAIT_S_MAX + TIMING_TOLERANCE_S
    context.require_time("001/FR-022", f"output within {allowed_s:.1f} s", last_s <= allowed_s,
                         f"{last_s:.1f} s")
    if is_late:
        allowed_s = freed_s + END_AFTER_SLOW_DISK_S_MAX
        context.require_time("001/FR-022", f"end within {allowed_s:.1f} s", end_s <= allowed_s,
                             f"{end_s:.1f} s")
    context.notes.append(f"output {last_s:.1f} s, end {end_s:.1f} s"
                         + ", with a warning" * len(tool.messages)
                         + f", disk fast again after {freed_s:.1f} s" * is_late)


def slow_disk(context):
    """Goal: a very slow disk holds the output up for at most 5 seconds, although the tool has to
    delete old runs. Method: a store at its limit with a large log, and a disk that writes 1 MB in a
    second. During a pause in the output, the tool merges the log. Without one, it has no time."""
    guest, remote = context.machine, context.remote
    _make_data(context)
    for _ in range(9):
        context.run(EIGHT_MB, tool=True, env=SMALL_STORE)
    remote.check("sync")
    guest.limit_disk_speed(SLOW_BYTES_PER_S)
    start = time.monotonic()
    remote.check(f"dd if=/dev/zero of={STORE_FOLDER}/probe bs=1048576 count=4 conv=fsync")
    seconds = time.monotonic() - start
    context.evidence("seconds for 4 MiB", seconds > 3, f"{seconds:.1f}")
    for words in (WITH_PAUSE, EIGHT_MB, EIGHT_MB, EIGHT_MB):
        _run_on_slow_disk(context, words)
    guest.limit_disk_speed(0)
    for _ in range(2):
        context.run(EIGHT_MB, tool=True, env=SMALL_STORE)
    size = int(remote.check(f"cat {FOLDER}/logrun.db* | wc -c"))
    context.require("001/FR-026", f"at most {STORE_MIB_MAX} MiB", size <= STORE_MIB_MAX << 20, size)
    context.records(STORE)


def _scenario(identifier, name, checks, parts, **fields):
    named = tuple(scenarios.Part(text, function) for text, function in parts)
    return scenarios.Scenario(identifier, name, checks, named, store_disk=True, **fields)


SCENARIOS = (
    _scenario("C01", "full disk", ("001/FR-017", "001/FR-021"),
              (("full disk", full_disk), ("full quota", full_quota)), packages=("quota",),
              duration_s=45),
    _scenario("C02", "store cannot be written", ("001/FR-021", "003/FR-008"),
              (("read-only disk", read_only_disk),
               ("folder of the administrator", folder_of_administrator))),
    _scenario("C03", "disk errors", ("001/FR-017", "001/FR-021", "003/FR-008"),
              (("errors during a run", disk_errors),), depends_on_time=True, duration_s=40),
    _scenario("C04", "disk hangs", ("001/FR-017", "001/FR-022"),
              (("for 2 seconds", disk_hangs_for_2_s), ("for 15 seconds", disk_hangs_for_15_s)),
              depends_on_time=True, duration_s=60),
    _scenario("C05", "power failure", ("001/FR-017", "003/FR-003"),
              (("power failure during a run", power_failure),), duration_s=50),
    _scenario("C06", "file systems", ("001/FR-018", "001/FR-020"),
              (("default file system", default_file_system),
               ("in memory", file_system_in_memory))),
    _scenario("C07", "100 runs at once", ("001/FR-020",), (("100 runs", hundred_runs),)),
    _scenario("C28", "very slow disk", ("001/FR-022", "001/FR-026"),
              (("store at its limit", slow_disk),), depends_on_time=True, duration_s=100),
)
