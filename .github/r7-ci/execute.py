"""Non-root supervisor. A libtest success is necessary but never sufficient."""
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
# accept.sh (UID 0) opens this descriptor on a root-owned 0600 file before it
# drops to the acceptance user. The harness never gets it (close_fds).
DETAIL_FD = 3
# Exception classes a failure summary may name. Never an exception's text.
NAMED = frozenset({
    'BrokenPipeError', 'ConnectionAbortedError', 'ConnectionRefusedError', 'ConnectionResetError',
    'FileExistsError', 'FileNotFoundError', 'JSONDecodeError', 'KeyError', 'OSError', 'PermissionError',
    'TimeoutError', 'TimeoutExpired', 'TypeError', 'UnicodeDecodeError', 'ValueError', 'error'})
RECORD = re.compile(r'phase=\d{2,3} check=[a-z0-9]+(-[a-z0-9]+)* harness=(none|running|exit:\d{1,3}|signal:\d{1,2}) '
                    r'transcript=(absent|ok|failed|other) bytes=\d{1,6}')


class Facts:
    """What the summary may say about the harness: never its transcript."""
    def __init__(self):
        self.started = False
        self.returncode = None
        self.reader = None
        self.output = []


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


def main(scenario, case, *, mark, facts=None):
    facts = Facts() if facts is None else facts
    # /infra contains only reviewed, base-owned verifier code. -I excludes cwd.
    sys.path.insert(0, '/infra')
    from witness import verify
    from observations import Check
    if os.getuid() == 0 or os.getgroups() or scenario not in ('live-folder', 'exact-files'):
        raise Check('unexpected acceptance identity or scenario')
    env = {k: os.environ[k] for k in ('HOME', 'PATH', 'TMPDIR', 'XDG_RUNTIME_DIR',
                                        'SEALED_TEST_ADAPTER', 'SEALED_TEST_PEER')}
    fd = None
    placement = None
    if scenario == 'exact-files':
        label = tempfile.mkdtemp(prefix='r7-', dir='/dev/shm')
        fd = os.open(label, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
        m = os.fstat(fd)
        if (m.st_uid != os.geteuid() or stat.S_IMODE(m.st_mode) != 0o700 or
                m.st_dev == os.stat('/iii-note-state').st_dev):
            raise Check('ineligible disposable exact project')
        env.update(R7_EXACT_PROJECT_FD=str(fd), R7_EXACT_PROJECT_ROOT=label)
        placement = (label, fd)
    else:
        import pyfuse3, trio  # noqa: F401 -- verify with the acceptance interpreter/uid
        from importlib.metadata import version
        if (version('pyfuse3'), version('trio')) != ('3.4.0', '0.27.0'):
            raise Check('unexpected publisher dependencies')
    until = time.monotonic() + 120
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
        def capture():
            with proc.stdout as pipe:
                output.append(pipe.read(LOG_LIMIT + 1))
        reader = threading.Thread(target=capture, daemon=True)
        facts.reader = reader
        reader.start()
        try:
            # Collect independent data and kernel observations BEFORE checking the
            # transcript. There is no mode in which the transcript can replace them.
            verify(scenario, observer, placement, until, mark=mark)
            mark(77)  # Verdict also requires the exact libtest result.
            status = proc.wait(timeout=max(0, until - time.monotonic()))
            reader.join(max(0, until - time.monotonic()))
            if status or reader.is_alive() or len(output) != 1 or not transcript_ok(output[0], case):
                raise Check('missing exact successful test')
        finally:
            facts.returncode = proc.poll()  # Before any kill below.
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
            if fd is not None:
                os.close(fd)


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
    if facts.reader is not None:
        facts.reader.join(2)  # The harness is reaped by now; its pipe is at EOF.
    raw = facts.output[0] if len(facts.output) == 1 and isinstance(facts.output[0], bytes) else b''
    if not raw:
        transcript = 'absent'
    elif transcript_ok(raw, case):
        transcript = 'ok'
    elif raw.startswith(b'test result: FAILED') or b'\ntest result: FAILED' in raw:
        transcript = 'failed'
    else:
        transcript = 'other'
    record = (f'phase={phase} check={check_key(error)} harness={harness} '
              f'transcript={transcript} bytes={len(raw)}')
    return record if RECORD.fullmatch(record) else None


def write_summary(fd, record):
    """Best effort, and only onto the regular file of accept.sh."""
    try:
        if fd is not None and record is not None and stat.S_ISREG(os.fstat(fd).st_mode):
            os.write(fd, (record + '\n').encode('ascii'))
    except (OSError, UnicodeError):
        pass


def exit_status(*args, detail_fd=None):
    phase = 70
    facts = Facts()

    def mark(code):
        nonlocal phase
        if type(code) is not int or not (71 <= code <= 81 or 90 <= code <= 113):
            raise ValueError('unknown verifier phase')
        phase = code

    try:
        main(*args, mark=mark, facts=facts)
    except Exception as error:
        # Only a fixed negative status, and the allow-listed summary on the
        # verifier's own descriptor, cross the unit boundary. The candidate,
        # transcript, exception text and host paths stay private.
        try:
            record = summary(phase, error, facts, args[1] if len(args) > 1 else '')
        except Exception:
            record = None
        write_summary(detail_fd, record)
        return phase
    return 0


if __name__ == '__main__':
    sys.exit(exit_status(*sys.argv[1:], detail_fd=DETAIL_FD))
