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


def main(scenario, case, *, mark):
    # /infra contains only reviewed, base-owned verifier code. -I excludes cwd.
    sys.path.insert(0, '/infra')
    from witness import verify
    if os.getuid() == 0 or os.getgroups() or scenario not in ('live-folder', 'exact-files'):
        raise ValueError('unexpected acceptance identity or scenario')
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
            raise ValueError('ineligible disposable exact project')
        env.update(R7_EXACT_PROJECT_FD=str(fd), R7_EXACT_PROJECT_ROOT=label)
        placement = (label, fd)
    else:
        import pyfuse3, trio  # noqa: F401 -- verify with the acceptance interpreter/uid
        from importlib.metadata import version
        if (version('pyfuse3'), version('trio')) != ('3.4.0', '0.27.0'):
            raise ValueError('unexpected publisher dependencies')
    until = time.monotonic() + 120
    observer, subject = socket.socketpair()
    with observer, subject:
        env['R7_EVIDENCE_FD'] = str(subject.fileno())
        fds = (subject.fileno(),) if fd is None else (subject.fileno(), fd)
        proc = subprocess.Popen(['/infra/harness', '--ignored', '--exact', case, '--test-threads', '1'],
                                env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, close_fds=True, pass_fds=fds)
        subject.close()
        output = []
        def capture():
            with proc.stdout as pipe:
                output.append(pipe.read(LOG_LIMIT + 1))
        reader = threading.Thread(target=capture, daemon=True)
        reader.start()
        try:
            # Collect independent data and kernel observations BEFORE checking the
            # transcript. There is no mode in which the transcript can replace them.
            verify(scenario, observer, placement, until, mark=mark)
            mark(77)  # Verdict also requires the exact libtest result.
            status = proc.wait(timeout=max(0, until - time.monotonic()))
            reader.join(max(0, until - time.monotonic()))
            if status or reader.is_alive() or len(output) != 1 or not transcript_ok(output[0], case):
                raise ValueError('missing exact successful test')
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
            if fd is not None:
                os.close(fd)


def exit_status(*args):
    phase = 70

    def mark(code):
        nonlocal phase
        if type(code) is not int or not (71 <= code <= 81 or 90 <= code <= 113):
            raise ValueError('unknown verifier phase')
        phase = code

    try:
        main(*args, mark=mark)
    except Exception:
        # Only a fixed negative status may cross the unit boundary. The
        # candidate, transcript, Python exception and host paths stay private.
        return phase
    return 0


if __name__ == '__main__':
    sys.exit(exit_status(*sys.argv[1:]))
