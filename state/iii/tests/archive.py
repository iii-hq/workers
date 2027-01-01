"""The files of a scope, byte for byte as the Rust worker wrote them: its own examples, read and written by the worker in iii. `IIIC` is the compiler."""
import os, shutil, subprocess, sys, tempfile
top = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); cases = top + "/../src/testdata/legacy_archive"; iiic = os.environ.get("IIIC", "iiic")
with tempfile.TemporaryDirectory() as t:
    shutil.copytree(top, t + "/state", ignore=shutil.ignore_patterns("tests", "build")); n = len([f for f in os.listdir(cases) if f.endswith(".bin")])
    with open(t + "/state/src/disk.iii", "a") as f:
        f.write('\nconst EMPTY = ""\n')
        for i in range(n):
            text, file = (open(f"{cases}/case-{i}.{e}", "rb").read() for e in ("json", "bin"))
            f.write(f'test "archive {i}" {{\n  const text = "{text.hex()}".from_hex().or(EMPTY.bytes())\n  const file = "{file.hex()}".from_hex().or(EMPTY.bytes())\n  expect archived(text, 4) == file\n  expect unarchived(file, 4) == Some(text)\n}}\n')
    r = subprocess.run([iiic, "test", t + "/state", "archive"], capture_output=True, text=True); print(r.stdout[-3000:] + r.stderr[-3000:]); sys.exit(r.returncode or f"{n} of {n}" not in r.stdout)
