# iii-directory in iii

The directory of `../`: skills, system prompts, agent profiles, downloads and the registry, with the same ids, fields, texts,
files and events. What each function does is in `../README.md`. `sh build.sh` puts the console page of `../ui` and the prompts
into the program.

## Not there yet

- **The skills of a kit for other coding agents.** A kit's `skills/claude-code/<name>/` is not copied to `~/.claude/skills` or
  `~/.agents/skills`; `claude_skills_folder` and `kit_agents_skills_folder` do nothing. Answers show both targets as off, the keys
  `claude-skills/<name>/` of `decisions` are refused, and what an older build recorded in `kits.lock` stays there untouched. So
  removing a kit leaves its files in those folders. The descriptions of the functions still speak of them, as in the original.
- **The cross-encoder** that orders the first results of a search again. `hybrid` keeps the order that words and meaning give.
- `provider::minilm::embed` belongs to a worker of its own. `function_search_model_path` and the download of the model do nothing
  here, and without that worker a search goes by words and by the judge.
- `--config` ends the worker with an error that says so. `--url` and `--manifest` are not there.

## What differs

- The files of a skill folder that are links leading out of it are left out or refused.
- A repository is cloned by the `shell` worker into `data/iii-directory/clones`, not into the temporary folder of the machine. So
  `shell` has to run on the same machine, with a jail that lets it write there, and its own limit of time counts too.
- Another folder in the settings counts after a restart. The other settings count with the next call, also when they came in the
  same change, which the original refuses as a whole.
- A relative folder is taken from where the worker runs, and not from `III_COMPOSE_DIR`. `kits.lock` is looked for in
  `III_COMPOSE_DIR`, and not beside the file that `III_COMPOSE_FILE` names.
- The registry is asked directly. A proxy of the environment (`HTTPS_PROXY`) is not used, and a redirect is not followed.
- The two questions of `directory::registry::workers::info` go out one after the other.
- `.iii-skill-complete` has the same fields, on one line.
- Functions that take nothing refuse fields that they do not know.
- Changes on the disk are looked for every three seconds, in place of a watcher. A file that changes twice in between counts once.
- The observer of `harness::hook::on-pre-generate` is always there. While `inject_hint` is off it lets each turn go on as it is.
- The edits of two sides are merged by `git merge-file`, which `shell` runs on files in `data/iii-directory/merges`. Where that
  fails, the plan asks for the kit's version or yours.
- A decision for a file of a kit that is no decision is refused with the choices that there are, and not as a wrong input.
- The words that tell why YAML, a version range or an answer can not be read are those of iii.

Checked and tested with `iiic` only. It has not run with an engine, Compose, the registry, `shell` or the console.
