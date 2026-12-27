import json, os, re, shutil, signal, subprocess, tempfile, time, unittest
from contextlib import suppress
from pathlib import Path

KIT = Path(__file__).resolve().parents[1]
# A fake iii: the recipe runs it under env -i, so it logs to paths baked in at setup.
FAKE = """#!/bin/sh
if read -r line; then printf 'stdin %s\\n' "$line" >> LOG; fi
{ printf 'argv %s\\n' "$*"; printf 'home %s\\n' "$HOME"; printf 'url %s\\n' "${III_URL-unset}"; } >> LOG
case "$1" in
  kill) exit 1 ;;
  compose) trap 'exit 0' TERM; while :; do sleep 1; done ;;
  call) case "$*" in *compose::status*) cat STATUS ;; *engine::workers::list*) exit 1 ;; *) echo '{"ok":true}' ;; esac ;;
esac
"""


def recipe():
    block = (KIT / "agents/workflow-verifier-batch.md").read_text().split("## Stack recipe", 1)[1].split("```\n", 2)[1]
    return dict(re.findall(r"^(P|SWEEP|UP|WAIT|CALL): (.+)$", block, re.M))


class StackRecipeTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        (self.tmp / "bin").mkdir()
        self.log, self.status = self.tmp / "log", self.tmp / "status"
        iii = self.tmp / "bin/iii"
        iii.write_text(FAKE.replace("LOG", str(self.log)).replace("STATUS", str(self.status)))
        iii.chmod(0o755)
        self.lines = recipe()
        self.w = str(self.tmp / "worktree")
        self.env = {"PATH": f"{self.tmp}/bin:/usr/bin:/bin", "HOME": str(self.tmp / "realhome"),
                    "III_URL": "ws://127.0.0.1:49334", "WF_W": self.w}
        crc = subprocess.run(["sh", "-c", 'printf %s "$1" | cksum | cut -d" " -f1', "x", self.w],
                             capture_output=True, text=True).stdout.strip()
        self.p, self.port = f"/tmp/wf-stack-{os.getuid()}/{crc}", 47000 + int(crc) % 1000
        # The recipe never deletes; the test removes only the two folders it made, checked by shape first.
        self.assertRegex(self.p, r"^/tmp/wf-stack-\d+/\d+$")
        self.addCleanup(shutil.rmtree, self.p, True)
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def answer(self, containers, file=None):
        """A compose::status answer for these container entries, about this stack's file unless told."""
        return f'{{"containers":[{containers}],"file":"{file or self.p + "/worker-compose.yaml"}"}}'

    def run_step(self, step, stdin="", **values):
        return subprocess.run(["sh", "-c", f"{self.lines['P']} {self.lines[step]}"], input=stdin,
                              env={**self.env, **values}, capture_output=True, text=True, timeout=30)

    def start_up(self, yaml='  counter: {worker: "path:///w/counter"}'):
        up = subprocess.Popen(["sh", "-c", f"{self.lines['P']} {self.lines['UP']}"],
                              env={**self.env, "WF_YAML": yaml, "WF_TRY": "0"}, stdin=subprocess.DEVNULL,
                              start_new_session=True)
        def stop():
            with suppress(ProcessLookupError):
                os.killpg(up.pid, signal.SIGKILL)
            up.wait()
        self.addCleanup(stop)
        for _ in range(50):
            if self.log.exists() and "argv compose --up" in self.log.read_text():
                return up
            time.sleep(0.1)
        self.fail("UP never started compose")

    def test_every_line_needs_one_level_of_json_escaping(self):
        self.assertEqual(set(self.lines), {"P", "SWEEP", "UP", "WAIT", "CALL"})
        for name, line in self.lines.items():
            with self.subTest(line=name):
                self.assertNotIn('\\"', line)

    def test_p_refuses_a_missing_worktree(self):
        self.assertEqual(self.run_step("SWEEP", WF_W="").returncode, 6)
        self.assertFalse(self.log.exists())

    def test_sweep_names_only_this_worktrees_stack_file_and_never_fails(self):
        out = self.run_step("SWEEP")
        self.assertEqual(out.returncode, 0)
        self.assertIn(f"stack={self.p}", out.stdout)
        self.assertIn(f"argv kill --compose {self.p}/worker-compose.yaml", self.log.read_text())

    def test_up_writes_the_stack_file_and_starts_compose_on_the_worktrees_port(self):
        self.start_up()
        self.assertEqual((Path(self.p) / "worker-compose.yaml").read_text(),
                         'required_default: true\nstartup_timeout: 600s\nstop_timeout: 10s\nengine:\n'
                         f'  url: ws://127.0.0.1:{self.port}\ncontainers:\n'
                         '  counter: {worker: "path:///w/counter"}\n')
        self.assertIn(f"argv compose --up -f {self.p}/worker-compose.yaml", self.log.read_text())

    def test_iii_never_sees_the_callers_engine_or_home(self):
        self.run_step("SWEEP")
        self.start_up()
        log = self.log.read_text()
        self.assertNotIn("url ws://", log)
        self.assertEqual(set(re.findall(r"^home (.+)$", log, re.M)), {f"{self.p}/home"})

    def test_iii_reads_no_stdin(self):
        # `iii call` reads stdin: run from a script on stdin it eats the script, and an open pipe hangs it.
        self.run_step("SWEEP", stdin="the rest of a script\n")
        self.assertNotIn("stdin ", self.log.read_text())

    def test_call_names_the_stack_engine_before_the_function(self):
        self.start_up()
        out = self.run_step("CALL", WF_FN="greet::hello", WF_ARGS='{"name":"Ana"}', WF_MS="5000")
        self.assertIn(f'argv call --engine ws://127.0.0.1:{self.port} --timeout-ms 5000 greet::hello '
                      '--json {"name":"Ana"}', self.log.read_text())
        self.assertIn("exit=0", out.stdout)

    def test_wait_reads_each_state_and_a_dead_compose(self):
        up = self.start_up()
        # A package still downloading reads "owned":false,"state":"stopped": that is a wait, not a failure.
        for status, ms, code in (('{"state":"starting"}', "2000", 4), ('{"owned":false,"state":"stopped"}', "2000", 4),
                                 ('{"state": "ready"}', "5000", 0), ('{"state":"failed"}', "5000", 3),
                                 ('{"owned":true,"pid":7,"state":"stopped"}', "5000", 3)):
            with self.subTest(status=status):
                self.status.write_text(self.answer(status))
                self.assertEqual(self.run_step("WAIT", WF_MS=ms).returncode, code)
        self.assertIn(f"argv call --engine ws://127.0.0.1:{self.port} --timeout-ms 4000 compose::status "
                      f"file={self.p}/worker-compose.yaml", self.log.read_text())
        os.killpg(up.pid, signal.SIGKILL)
        up.wait()
        self.status.write_text(self.answer('{"state":"ready"}'))
        self.assertEqual(self.run_step("WAIT", WF_MS="5000").returncode, 3)

    def test_wait_needs_every_container_ready(self):
        self.start_up('  counter: {worker: "path:///w/counter"}\n'
                      '  greeter: {worker: "path:///w/greeter", start_after: [counter]}')
        self.status.write_text(self.answer('{"name":"counter","state":"ready"}'))
        self.assertEqual(self.run_step("WAIT", WF_MS="2000").returncode, 4)
        self.status.write_text(self.answer('{"name":"counter","state":"ready"},{"name":"greeter","state":"ready"}'))
        self.assertEqual(self.run_step("WAIT", WF_MS="5000").returncode, 0)

    def test_wait_counts_the_dependencies_compose_adds(self):
        # A package's own dependencies join the status: more ready entries than listed containers.
        self.start_up()
        self.status.write_text(self.answer('{"container":"state","state":"ready"},{"container":"counter","state":"ready"}'))
        self.assertEqual(self.run_step("WAIT", WF_MS="5000").returncode, 0)
        self.status.write_text(self.answer('{"container":"state","state":"starting"},{"container":"counter","state":"ready"}'))
        self.assertEqual(self.run_step("WAIT", WF_MS="2000").returncode, 4)

    def test_wait_ignores_another_stacks_answer(self):
        # A port another worktree's engine holds answers for its own file: never read as this stack.
        self.start_up()
        self.status.write_text(self.answer('{"state":"ready"}', "/private/tmp/wf-stack-0/1/worker-compose.yaml"))
        self.assertEqual(self.run_step("WAIT", WF_MS="2000").returncode, 4)
        self.status.write_text(self.answer('{"state":"ready"}', f"/private{self.p}/worker-compose.yaml"))
        self.assertEqual(self.run_step("WAIT", WF_MS="5000").returncode, 0)

    def test_every_iii_runs_isolated_and_names_its_engine(self):
        for name, line in self.lines.items():
            with self.subTest(line=name):
                self.assertEqual(re.findall(r"(?<!E )\biii\b", line), [])
                self.assertEqual(re.findall(r'\biii call(?! --engine "ws://127\.0\.0\.1:)', line), [])
        sweep = self.end_sweep()
        self.assertEqual(re.findall(r'(?<!PATH="\$PATH" )\biii\b', sweep), [])
        self.assertEqual(re.findall(r'\biii call(?! --engine "ws://127\.0\.0\.1:)', sweep), [])

    def test_two_worktrees_get_two_folders_and_two_ports(self):
        other = self.run_step("SWEEP", WF_W=self.w + "-2").stdout
        second = other.strip().removeprefix("stack=")
        self.assertRegex(second, r"^/tmp/wf-stack-\d+/\d+$")
        self.addCleanup(shutil.rmtree, second, True)
        self.assertTrue(other.startswith(f"stack=/tmp/wf-stack-{os.getuid()}/"))
        self.assertNotIn(f"stack={self.p}\n", other)
        self.start_up()
        self.assertEqual((Path(self.p) / "port").read_text().strip(), str(self.port))

    def end_sweep(self):
        text = (KIT / "agents/workflow-run.md").read_text()
        at = text.index("first the end sweep: `shell::exec ") + len("first the end sweep: `shell::exec ")
        return json.JSONDecoder().raw_decode(text[at:])[0]["args"][1]

    def run_end_sweep(self):
        return subprocess.run(["sh", "-c", self.end_sweep()], env=self.env, capture_output=True,
                              text=True, timeout=30).stdout.strip()

    def test_end_sweep_is_clean_when_nothing_was_left(self):
        self.run_step("SWEEP")
        (Path(self.p) / "worker-compose.yaml").write_text("containers:\n")
        self.assertEqual(self.run_end_sweep(), "clean")
        self.assertIn(f"argv kill --compose {self.p}/worker-compose.yaml", self.log.read_text())

    def test_end_sweep_names_a_process_left_in_the_stack_folder(self):
        self.run_step("SWEEP")
        (Path(self.p) / "worker-compose.yaml").write_text("containers:\n")
        left = subprocess.Popen(["sh", "-c", "sleep 30; true", f"{self.p}/left-behind"], start_new_session=True)
        self.addCleanup(lambda: (left.kill(), left.wait()))
        out = self.run_end_sweep()
        self.assertTrue(out.startswith(f"{self.p}: "), out)
        self.assertIn(str(left.pid), out)
    def foreign_base(self):
        """A fake `id` makes the recipe use a base folder of its own, here a symlink to a folder elsewhere."""
        uid = f"9{os.getpid()}{len(self.id())}"
        (self.tmp / "bin/id").write_text(f"#!/bin/sh\necho {uid}\n")
        (self.tmp / "bin/id").chmod(0o755)
        base, target = Path(f"/tmp/wf-stack-{uid}"), self.tmp / "elsewhere"
        target.mkdir()
        base.symlink_to(target)
        self.addCleanup(base.unlink)
        return target

    def test_p_refuses_a_base_folder_it_does_not_own(self):
        target = self.foreign_base()
        self.assertEqual(self.run_step("SWEEP").returncode, 7)
        self.assertEqual(list(target.iterdir()), [])
        self.assertFalse(self.log.exists())

    def test_end_sweep_reads_no_stack_under_a_base_folder_it_does_not_own(self):
        target = self.foreign_base()
        (target / Path(self.p).name).mkdir()
        (target / Path(self.p).name / "worker-compose.yaml").write_text("containers:\n")
        self.assertEqual(self.run_end_sweep(), "clean")
        self.assertFalse(self.log.exists())

    def test_p_keeps_the_base_folder_private(self):
        self.run_step("SWEEP")
        self.assertEqual(os.stat(Path(self.p).parent).st_mode & 0o777, 0o700)

if __name__ == "__main__":
    unittest.main()
