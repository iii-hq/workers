# Every suite of both repositories

    III=<clone of iii-hq/iii> bash lang/suites/all.sh        # as root, on Linux x64: from a bare machine to the results

It makes the machine ready, runs every suite on the original workers, and then every suite that can stand on the workers written in
iii. What failed runs once more, alone. The results are in `/work/results/original` and `/work/results/iii`: `RESULTS.md` to read,
`results.json` for programs, and the whole output of each suite beside them.

    python3 lang/suites/run.py --list                        # what there is
    python3 lang/suites/run.py -k 'workers/memory'           # some of it, by name
    python3 lang/suites/run.py --state iii --failed -j 1     # what does not pass yet, one at a time
    python3 lang/suites/run.py --new                         # goes on where a run was stopped

After a new commit: `setup.sh` again (or a part of it: `engine`, `workers`, `iiic`, `iii`), and then `run.py`.

| File | What it does |
|---|---|
| `suites.py` | the list: each suite with its command, as CI has it, and what it needs |
| `run.py` | runs them, each as a plain user with its own network, processes, home and `/tmp`, and counts |
| `setup.sh`, `iiic.sh`, `in-iii.sh`, `env.sh`, `programs.txt` | tools, both repositories at a commit, the engine, the compiler, and the workers of both kinds |

What is run on the workers in iii:

- their own tests (`iiic test`), and `tests/run.sh` where a worker has one
- the Rust suites of the original where `<worker>/iii/tests/rust` points them at the program in iii
- `tests/beside.py`: the same calls to both, and where the answers differ
- the originals' end-to-end scripts, which take any program, and the scenarios of the harness

What can't run on such a machine, and is listed as not run: suites that need KVM, macOS or Windows.
