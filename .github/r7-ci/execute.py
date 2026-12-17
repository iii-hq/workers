"""Non-root supervisor. A libtest success is necessary but never sufficient."""
import ctypes
import grp
import os
import re
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time

LOG_LIMIT = 32 * 1024  # Candidate test transcript only, not filesystem I/O.
# accept.sh (UID 0) opens these on root-owned 0600 files before it drops to
# the acceptance user. The harness never gets them (close_fds), and the
# process is not dumpable, so the same-UID candidate cannot open them through
# /proc/<pid>/fd.
DETAIL_FD = 3
PANIC_FD = 4
PANIC_LINES = 2
# libtest panic header; Rust >= 1.89 adds the thread ID: thread 'name' (123) panicked at
PANIC_HEADER = re.compile(rb"thread '[^']*'(?: \(\d+\))? panicked at ")
PANIC_BYTES = 300
# After a failure the harness may still be in its own cleanup; it prints its
# test result only when it ends. Bounded well inside RuntimeMaxSec=420s.
GRACE = 20
PR_GET_DUMPABLE = 3
PR_SET_DUMPABLE = 4
# Exception classes a failure summary may name. Never an exception's text.
NAMED = frozenset({
    'BrokenPipeError', 'ConnectionAbortedError', 'ConnectionRefusedError', 'ConnectionResetError',
    'FileExistsError', 'FileNotFoundError', 'JSONDecodeError', 'KeyError', 'OSError', 'PermissionError',
    'TimeoutError', 'TimeoutExpired', 'TypeError', 'UnicodeDecodeError', 'ValueError', 'error'})
RECORD = re.compile(r'phase=\d{2,3} check=[a-z0-9]+(-[a-z0-9]+)* step=[a-z0-9]+(-[a-z0-9]+)* '
                    r'harness=(none|running|exit:\d{1,3}|signal:\d{1,2}) '
                    r'transcript=(absent|ok|failed|other) bytes=\d{1,6}')
# The drain check's facts on a process it could not inspect (witness.unseen):
# printable ASCII tokens, no `#`.
NOTE = re.compile(r'drain( [a-z]+=[!"$-~]+){1,8}')
NOTE_BYTES = 768


class Facts:
    """What the summary may say about the harness: never its transcript."""
    def __init__(self):
        self.started = False
        self.step = None  # The verifier's fixed key for the check in progress.
        self.returncode = None
        self.reader = None
        self.output = []
        self.partial = bytearray()


def undumpable():
    """Make this process non-dumpable before any candidate code runs. The flag
    resets when the harness execs, so the harness itself is not affected."""
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) != 0 or libc.prctl(PR_GET_DUMPABLE, 0, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), 'PR_SET_DUMPABLE')


def settle(proc, observer):
    """End the evidence stream and give the failed harness a bounded time to
    print its own result. Only on a failure; it never changes the verdict."""
    try:
        observer.shutdown(socket.SHUT_RDWR)
    except OSError:
        pass
    try:
        proc.wait(timeout=GRACE)
    except subprocess.TimeoutExpired:
        pass


def transcript_ok(raw, case):
    if len(raw) > LOG_LIMIT:
        return False
    try:
        lines = raw.decode('utf-8', 'strict').splitlines()
    except UnicodeError:
        return False
    summaries = [s for s in lines if s.startswith('test result:')]
    return (lines.count('running 1 test') == 1 and
            lines.count('test ' + case + ' ... ok') == 1 and len(summaries) == 1 and
            re.fullmatch(r'test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; \d+ filtered out; finished in [0-9.]+s', summaries[0]) is not None)


def lane_groups(scenario, lane, name):
    """The supplementary groups accept.sh gives: the extra group on the groups
    lane, else none. None (never equal) when the group is missing."""
    if scenario != lane:
        return []
    try:
        return [grp.getgrnam(name).gr_gid]
    except KeyError:
        return None


def main(scenario, case, *, mark, facts=None):
    facts = Facts() if facts is None else facts
    # /infra contains only reviewed, base-owned verifier code. -I excludes cwd.
    sys.path.insert(0, '/infra')
    from witness import EXACT, EXTRA_GROUP, FOLDER_LANES, GROUPS_LANE, SCENARIOS, Trees, deadline, verify
    from observations import Check
    if os.getuid() == 0 or os.getgroups() != lane_groups(scenario, GROUPS_LANE, EXTRA_GROUP) or scenario not in SCENARIOS:
        raise Check('unexpected acceptance identity or scenario')
    env = {k: os.environ[k] for k in ('HOME', 'PATH', 'TMPDIR', 'XDG_RUNTIME_DIR',
                                        'SEALED_TEST_ADAPTER', 'SEALED_TEST_PEER')}
    fd = None
    placement = None
    trees = None
    if scenario in EXACT:
        label = tempfile.mkdtemp(prefix='r7-', dir='/dev/shm')
        fd = os.open(label, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
        m = os.fstat(fd)
        # Not on the filesystem of the manager's state (HOME, TMPDIR).
        if (m.st_uid != os.geteuid() or stat.S_IMODE(m.st_mode) != 0o700 or
                m.st_dev == os.stat(env['TMPDIR']).st_dev):
            raise Check('ineligible disposable exact project')
        env.update(R7_EXACT_PROJECT_FD=str(fd), R7_EXACT_PROJECT_ROOT=label)
        placement = (label, fd)
    try:
        if scenario in FOLDER_LANES:
            # The host folders exist before the harness starts: it needs
            # R7_TREE (R7_OUTSIDE, R7_BIG_FILE_SHA256) to start the run.
            trees = Trees(scenario, os.uname().machine)
            env.update(trees.env)
        until = time.monotonic() + deadline(scenario)
        run(scenario, case, env, fd, placement, trees, until, mark=mark, facts=facts, verify=verify)
    finally:
        if trees is not None:
            trees.close()
        if fd is not None:
            os.close(fd)


def run(scenario, case, env, fd, placement, trees, until, *, mark, facts, verify):
    observer, subject = socket.socketpair()
    with observer, subject:
        env['R7_EVIDENCE_FD'] = str(subject.fileno())
        fds = (subject.fileno(),) if fd is None else (subject.fileno(), fd)
        proc = subprocess.Popen(['/infra/harness', '--ignored', '--exact', case, '--test-threads', '1'],
                                env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, close_fds=True, pass_fds=fds)
        subject.close()
        facts.started = True
        output = facts.output
        partial = facts.partial
        def capture():
            # Same bytes as one read(LOG_LIMIT + 1); the prefix stays readable
            # if a descendant keeps the pipe open.
            with proc.stdout as pipe:
                while len(partial) <= LOG_LIMIT:
                    chunk = pipe.read1(LOG_LIMIT + 1 - len(partial))
                    if not chunk:
                        break
                    partial.extend(chunk)
                output.append(bytes(partial))
        reader = threading.Thread(target=capture, daemon=True)
        facts.reader = reader
        reader.start()
        try:
            # Collect independent data and kernel observations BEFORE checking the
            # transcript. There is no mode in which the transcript can replace them.
            def step(key):
                facts.step = key
            verify(scenario, observer, placement, trees, until, mark=mark, step=step)
            mark(77)  # Verdict also requires the exact libtest result.
            status = proc.wait(timeout=max(0, until - time.monotonic()))
            reader.join(max(0, until - time.monotonic()))
            if status or reader.is_alive() or len(output) != 1 or not transcript_ok(output[0], case):
                raise Check('missing exact successful test')
        except Exception:
            settle(proc, observer)
            raise
        finally:
            facts.returncode = proc.poll()  # Before any kill below.
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)


def slug(text):
    words = re.sub(r'[^a-z0-9]+', '-', text.lower()).strip('-')
    return words[:64].rstrip('-') or 'empty'


def check_key(error):
    """A base literal for a Check, else only the exception's class name."""
    observations = sys.modules.get('observations')
    if (observations is not None and type(error) is getattr(observations, 'Check', None)
            and len(error.args) == 1 and isinstance(error.args[0], str)):
        return slug(error.args[0])
    name = type(error).__name__
    return 'exception-' + (name.lower() if name in NAMED else 'other')


def transcript(facts):
    if facts.reader is not None:
        facts.reader.join(2)
    if len(facts.output) == 1 and isinstance(facts.output[0], bytes):
        return facts.output[0]
    return bytes(facts.partial)


def printable(line):
    """Bytes outside ' '..'~', and '#', as \\xNN: no ANSI, NUL or CR, and no
    `##[`, which the runner parses as a command anywhere in a line."""
    return ''.join(chr(b) if 32 <= b < 127 and b != 0x23 else f'\\x{b:02x}' for b in line)


def panic_lines(raw, case):
    """Candidate text, never parsed for a verdict: the first panic or `Error:`
    line of the failing test's captured output and the next line, at most
    PANIC_LINES lines and PANIC_BYTES bytes."""
    lines = raw.split(b'\n')
    header = f'---- {case} stdout ----'.encode()
    if header not in lines:
        return []
    picked = []
    for line in lines[lines.index(header) + 1:]:
        text = line.strip()
        if text == b'failures:' or len(picked) == PANIC_LINES:
            break
        if picked:
            if text and text != b'Caused by:':
                picked.append(text)
        elif PANIC_HEADER.match(text) or text.startswith(b'Error: '):
            picked.append(text)
    out, left = [], PANIC_BYTES
    for line in picked:
        text = printable(line)[:left]
        if text:
            out.append(text)
            left -= len(text)
    return out


def summary(phase, error, facts, case):
    """One line of allow-listed fields: never transcript, path or exception text."""
    if not facts.started:
        harness = 'none'
    elif facts.returncode is None:
        harness = 'running'
    elif facts.returncode < 0:
        harness = f'signal:{-facts.returncode}'
    else:
        harness = f'exit:{facts.returncode}'
    raw = transcript(facts)
    if not raw:
        shape = 'absent'
    elif transcript_ok(raw, case):
        shape = 'ok'
    elif raw.startswith(b'test result: FAILED') or b'\ntest result: FAILED' in raw:
        shape = 'failed'
    else:
        shape = 'other'
    record = (f'phase={phase} check={check_key(error)} step={facts.step or "none"} harness={harness} '
              f'transcript={shape} bytes={len(raw)}')
    return record if RECORD.fullmatch(record) else None


def note(error):
    """The second line of accept.detail: a base Check's note, if any."""
    observations = sys.modules.get('observations')
    text = getattr(error, 'note', None)
    if (observations is not None and type(error) is getattr(observations, 'Check', None)
            and isinstance(text, str) and len(text) <= NOTE_BYTES and NOTE.fullmatch(text)):
        return text
    return None


def write_summary(fd, record):
    """Best effort, and only onto the regular file of accept.sh."""
    try:
        if fd is not None and record is not None and stat.S_ISREG(os.fstat(fd).st_mode):
            os.write(fd, (record + '\n').encode('ascii'))
    except (OSError, UnicodeError):
        pass


def exit_status(*args, detail_fd=None, panic_fd=None, harden=None):
    phase = 70
    facts = Facts()

    def mark(code):
        nonlocal phase
        if type(code) is not int or not (71 <= code <= 81 or 90 <= code <= 113):
            raise ValueError('unknown verifier phase')
        phase = code
        facts.step = None  # A step belongs to one phase.

    try:
        if harden is not None:
            harden()
        main(*args, mark=mark, facts=facts)
    except Exception as error:
        # Only a fixed negative status and, on the verifier's own descriptors,
        # the allow-listed summary and the bounded panic lines cross the unit
        # boundary. The rest of the transcript, exception text and host paths
        # stay private.
        case = args[1] if len(args) > 1 else ''
        try:
            record = summary(phase, error, facts, case)
        except Exception:
            record = None
        write_summary(detail_fd, record)
        if record is not None:
            write_summary(detail_fd, note(error))
        try:
            panic = '\n'.join(panic_lines(transcript(facts), case)) or None
        except Exception:
            panic = None
        write_summary(panic_fd, panic)
        return phase
    return 0


if __name__ == '__main__':
    sys.exit(exit_status(*sys.argv[1:], detail_fd=DETAIL_FD, panic_fd=PANIC_FD, harden=undumpable))
