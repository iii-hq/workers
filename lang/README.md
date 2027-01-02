# lang

The iii language as a worker: it checks, builds, tests and runs workers that are written in iii, for the ADE, for agents and for other workers. The compiler is the one in [`lang/` of the iii repository](https://github.com/iii-hq/iii), which has the guide to the language, its examples and its tests.

An agent writes a worker, `lang::check` gives its types, its problems with their fixes, and all that it can touch, `lang::test` runs its tests with the live mesh, and `lang::plan` gives what a person approves before it goes live. With `contained: true` the plan has the process of the worker held to what it says by the system it runs on. Without it the plan does as the mesh asks: an open mesh asks for nothing, and one with `policy: strict` refuses a worker that an agent adds without it.

## Install

`scripts/all.sh` makes one archive for each of Linux and macOS, on Intel and Arm, with `install.sh` beside them. An archive has one program with the compiler, LLVM and the linker in it, so a machine needs nothing else, no C compiler and no SDK. The release workflow of this repository does not build LLVM, so this worker is `publish: false` in the catalog. No archive for macOS has run on a Mac yet.

For a project, name the program in the compose file:

```yaml
containers:
  lang:
    worker: path://./lang
    scripts: { run: lang serve }
```

## Quickstart

```bash
iii call lang::new --json '{"folder":"hello"}'
iii call lang::check --json '{"folder":"hello"}'
iii call lang::test --json '{"folder":"hello"}'
```

| Functions | What they do |
| --- | --- |
| `lang::new`, `lang::learn` | a new worker, and how iii is written |
| `lang::check`, `lang::lint`, `lang::build`, `lang::test` | the worker in a folder, with files that are not saved yet |
| `lang::plan` | what a worker needs to go live, and the calls to `compose` that start it |
| `lang::hover`, `lang::complete`, `lang::definition`, `lang::references`, `lang::symbols`, `lang::rename`, `lang::format`, `lang::editor` | what an editor asks |

### On the command line

The same program, with arguments, is the command line: `lang new hello`, `lang test hello`. `install.sh` puts it on the path as `iiic`.

## Configuration

None. A folder is relative to the one that `lang` was started in, and has to lie in that project or in another working tree of its repository.

`tests/pilots.sh` runs every gate of the workers that are written in iii, on their release builds: the Rust worker's own tests, the tests in iii, the swap under load, and the attack scripts. Run it before the compiler changes here.
