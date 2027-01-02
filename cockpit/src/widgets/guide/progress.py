#!/usr/bin/env python3
import contextlib, json, signal, subprocess, sys, threading, time

PUSH = ["iii", "call", "cockpit::widgets::push", "widget_id=w_…", "session_id=s_…"]
NONE = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}


class Widget:
    """Tells the widget, beside the work, which waits for nothing here."""

    def __enter__(self):
        self.last, self.over = "{}", threading.Event()
        self.teller = threading.Thread(target=self.tell, daemon=True)
        self.teller.start()
        return self

    def say(self, **state):  # the last one alone is kept, so each is whole
        self.last = json.dumps(state)

    def __exit__(self, error, *_):
        if error:
            last = json.loads(self.last)
            last.pop("within_s", None)
            self.say(**{**last, "state": "failed"})
        self.over.set()
        self.teller.join(5)
        if self.teller.is_alive():  # asleep, or held by an engine that went: a call of its own
            last = [*PUSH, "--no-follow", "--timeout-ms", "3000", "--json", self.last]
            with contextlib.suppress(OSError):
                subprocess.run(last, stdin=subprocess.DEVNULL, **NONE)

    def tell(self):
        pause, began = 1, time.monotonic()
        while not self.one_call():  # it ended before the work did: again
            if time.monotonic() - began > 20:
                pause = 1
            time.sleep(pause)  # it ended soon: later each time
            pause, began = min(2 * pause, 30), time.monotonic()

    def one_call(self):
        # Half a minute for each call: it never hears of an engine that started again.
        many = [*PUSH, "--timeout-ms", "30000"]
        try:
            with subprocess.Popen(many, stdin=subprocess.PIPE, text=True, **NONE) as call:
                told, over = "{}", False
                while not over:
                    over = self.over.wait(0.5)
                    now = self.last
                    if now != told:
                        call.stdin.write(now + "\n")
                        call.stdin.flush()
                        told = now
            return call.returncode == 0
        except OSError:
            return False


def measure():  # the work itself: one round, in ms
    return float(subprocess.check_output(["./bench", "--once"]))


signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))  # so that it says `failed`
with Widget() as widget:
    p95, every = [], 40
    for done in range(1, every + 1):
        p95.append(measure())
        widget.say(
            state="done" if done == every else "running",
            line=f"p95 {p95[-1]:.0f} ms",
            progress={"done": done, "all": every},
            data={"p95": p95},
        )
