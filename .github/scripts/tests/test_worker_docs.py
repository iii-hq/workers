import subprocess
from pathlib import Path

import _lib
import pytest
import validate_worker
import worker_docs
import yaml
from worker_docs import doc_warnings, readme_warnings, skill_doc_warnings

REPO_ROOT = Path(__file__).resolve().parents[3]


def _tracked_workers() -> list[str]:
    listed = subprocess.run(
        ["git", "ls-files", "--", "*/iii.worker.yaml"], cwd=REPO_ROOT, check=True, capture_output=True, text=True
    ).stdout.split()
    return sorted(path.split("/")[0] for path in listed if path.count("/") == 1)


@pytest.mark.parametrize("worker", _tracked_workers())
def test_every_worker_doc_is_checked_without_raising(worker: str) -> None:
    warnings = doc_warnings(worker, REPO_ROOT / worker)
    assert all(isinstance(warning, str) and warning.startswith(f"{worker}/") for warning in warnings)


SKILL = """---
name: demo
description: >-
  Greets people when an agent needs a greeting.
---

# demo

Greets people.

## When to Use

- A greeting is needed.

## Boundaries

- Does not say goodbye.

## Functions

- `demo::greet` — say hello.
"""

EVENTS = """
## Observing events

Observe `demo::on-greet`.

```typescript
iii.observe({ function_id: 'demo::on-greet' }, 'consumer::on-greet')
```
"""

README = """# demo

Greets people.

## Install

```bash
iii call compose::add worker=demo
```

## Quickstart

```bash
iii call demo::greet name=Ada
```

## Configuration

```yaml
greeting: Hello   # the word
```

Design notes are in [docs](docs/design.md) and [the spec](https://github.com/iii-hq/workers/blob/main/specs/x.md).
"""


def _skill(tmp_path: Path, text: str) -> list[str]:
    path = tmp_path / "SKILL.md"
    path.write_text(text)
    return skill_doc_warnings("demo", path)


def _readme(tmp_path: Path, text: str) -> list[str]:
    path = tmp_path / "README.md"
    path.write_text(text)
    return readme_warnings("demo", path)


def test_skill_following_the_guideline_passes(tmp_path: Path) -> None:
    assert _skill(tmp_path, SKILL) == []


def test_skill_with_observing_events_passes(tmp_path: Path) -> None:
    assert _skill(tmp_path, SKILL + EVENTS) == []


def test_skill_without_front_matter_is_reported(tmp_path: Path) -> None:
    text = SKILL.split("---\n", 2)[2]
    assert _skill(tmp_path, text) == [
        "demo/skills/SKILL.md must open with YAML front matter (---) declaring name and description"
    ]


def test_skill_name_other_than_the_worker_is_reported(tmp_path: Path) -> None:
    warnings = _skill(tmp_path, SKILL.replace("name: demo", "name: other"))
    assert warnings == ["demo/skills/SKILL.md front matter name='other' must match the worker name 'demo'"]


def test_skill_without_description_is_reported(tmp_path: Path) -> None:
    text = SKILL.replace("description: >-\n  Greets people when an agent needs a greeting.\n", "")
    assert _skill(tmp_path, text) == ["demo/skills/SKILL.md front matter must declare a non-empty description"]


def test_skill_with_another_title_is_reported(tmp_path: Path) -> None:
    warnings = _skill(tmp_path, SKILL.replace("# demo\n", "# Demo worker\n"))
    assert warnings == ["demo/skills/SKILL.md first heading must be '# demo', got '# Demo worker'"]


def test_skill_sections_out_of_order_are_reported(tmp_path: Path) -> None:
    text = SKILL.replace("## When to Use", "## Functions first").replace("## Boundaries", "## When to Use")
    [warning] = _skill(tmp_path, text)
    assert "sections are ['Functions first', 'When to Use', 'Functions']" in warning


def test_skill_extra_section_is_reported(tmp_path: Path) -> None:
    [warning] = _skill(tmp_path, SKILL + "\n## Inputs\n\nname: string\n")
    assert "'Inputs'" in warning


def test_skill_second_title_is_reported(tmp_path: Path) -> None:
    assert _skill(tmp_path, SKILL + "\n# Inputs\n\n- name: string\n") == [
        "demo/skills/SKILL.md has `#` headings besides the title: ['# Inputs']; the guideline leaves out "
        "# Inputs, # Outputs, # Worked example and # Related, and puts the rest under the ## sections"
    ]


def test_skill_second_title_names_the_heading_that_is_not_the_worker(tmp_path: Path) -> None:
    text = SKILL.replace("# demo\n", "# Greetings\n\n# demo\n")
    warnings = _skill(tmp_path, text)
    assert any("besides the title: ['# Greetings']" in warning for warning in warnings)


def test_skill_heading_inside_a_code_block_is_not_a_section(tmp_path: Path) -> None:
    assert _skill(tmp_path, SKILL + "\n````markdown\n## Not a section\n```\n````\n") == []


def test_skill_json_block_is_reported(tmp_path: Path) -> None:
    warnings = _skill(tmp_path, SKILL + '\n```json\n{"type": "object", "properties": {}}\n```\n')
    assert warnings == [
        "demo/skills/SKILL.md has a JSON block that is not an observe example; schemas and event payloads "
        "belong to `get function info`, not the skill doc"
    ]


def test_skill_json_observe_example_passes(tmp_path: Path) -> None:
    example = '\n```json\n{"function_id": "demo::on-greet", "filters": {"input.name": {"$eq": "Ada"}}}\n```\n'
    assert _skill(tmp_path, SKILL + EVENTS + example) == []


def test_skill_front_matter_that_is_not_yaml_is_reported(tmp_path: Path) -> None:
    [warning] = _skill(tmp_path, SKILL.replace("name: demo", "name: demo\ndescription: a: b: c"))
    assert warning.startswith("demo/skills/SKILL.md front matter is not valid YAML: ")


def test_skill_front_matter_that_yaml_cannot_load_is_reported(tmp_path: Path) -> None:
    # PyYAML raises ValueError, not YAMLError, for an impossible date.
    [warning] = _skill(tmp_path, SKILL.replace("name: demo", "name: demo\nupdated: 2026-02-30"))
    assert warning.startswith("demo/skills/SKILL.md front matter is not valid YAML: ")


def test_skill_front_matter_after_a_byte_order_mark_is_read(tmp_path: Path) -> None:
    assert _skill(tmp_path, "\ufeff" + SKILL) == []


def test_skill_without_a_name_is_reported(tmp_path: Path) -> None:
    assert _skill(tmp_path, SKILL.replace("name: demo\n", "")) == [
        "demo/skills/SKILL.md front matter must declare name: demo"
    ]


def test_skill_repeated_section_is_reported(tmp_path: Path) -> None:
    [warning] = _skill(tmp_path, SKILL + "\n## When to Use\n\n- Again.\n")
    assert "sections are ['When to Use', 'Boundaries', 'Functions', 'When to Use']" in warning


def test_skill_title_with_closing_hashes_passes(tmp_path: Path) -> None:
    assert _skill(tmp_path, SKILL.replace("# demo\n", "# demo #\n")) == []


def test_skill_of_120_lines_is_reported(tmp_path: Path) -> None:
    padding = 120 - len(SKILL.splitlines())
    text = SKILL + "".join(f"- `demo::greet` line {n}\n" for n in range(padding))
    assert _skill(tmp_path, text) == ["demo/skills/SKILL.md is 120 lines; the guideline aims for under 120"]


def test_skill_of_119_lines_passes(tmp_path: Path) -> None:
    padding = 119 - len(SKILL.splitlines())
    assert _skill(tmp_path, SKILL + "".join(f"- `demo::greet` line {n}\n" for n in range(padding))) == []


def test_skill_without_closing_front_matter_is_reported(tmp_path: Path) -> None:
    text = SKILL.replace("---\n\n# demo", "\n# demo")
    assert "demo/skills/SKILL.md front matter is not closed with ---" in _skill(tmp_path, text)


def test_skill_front_matter_that_is_not_a_mapping_is_reported(tmp_path: Path) -> None:
    text = "---\n- demo\n---\n" + SKILL.split("---\n", 2)[2]
    assert _skill(tmp_path, text) == [
        "demo/skills/SKILL.md front matter must be a mapping declaring name and description"
    ]


def test_skill_that_is_not_utf8_is_reported(tmp_path: Path) -> None:
    path = tmp_path / "SKILL.md"
    path.write_bytes(b"\xff\xfe---")
    [warning] = skill_doc_warnings("demo", path)
    assert warning.startswith("demo/skills/SKILL.md could not be read: ")


@pytest.mark.parametrize(
    "block",
    [
        "~~~markdown\n## Not a section\n~~~",
        "```markdown\n```bash\n## Not a section\n```",
        "````markdown\n```\n## Not a section\n````",
        "```markdown\n~~~\n## Not a section\n```",
    ],
)
def test_skill_heading_inside_any_fence_is_not_a_section(tmp_path: Path, block: str) -> None:
    assert _skill(tmp_path, SKILL + "\n" + block + "\n") == []


def test_skill_backticks_in_an_info_string_open_no_fence(tmp_path: Path) -> None:
    [warning] = _skill(tmp_path, SKILL + "\n```js `x`\n\n## Real\n")
    assert "'Functions', 'Real']" in warning


@pytest.mark.parametrize("language", ["json", "jsonc", "json5", "JSON"])
def test_skill_json_block_of_any_dialect_is_reported(tmp_path: Path, language: str) -> None:
    [warning] = _skill(tmp_path, SKILL + f'\n```{language}\n{{"type": "object"}}\n```\n')
    assert "has a JSON block" in warning


def test_skill_with_an_empty_description_is_reported(tmp_path: Path) -> None:
    text = SKILL.replace(">-\n  Greets people when an agent needs a greeting.", '"  "')
    assert _skill(tmp_path, text) == ["demo/skills/SKILL.md front matter must declare a non-empty description"]


def test_readme_following_the_guideline_passes(tmp_path: Path) -> None:
    assert _readme(tmp_path, README) == []


def test_readme_with_a_table_of_contents_and_a_specific_quickstart_passes(tmp_path: Path) -> None:
    text = README.replace("## Install", "## Table of contents\n\n- Install\n\n## Install").replace(
        "## Quickstart", "## Greet someone"
    )
    assert _readme(tmp_path, text) == []


def test_readme_with_another_title_is_reported(tmp_path: Path) -> None:
    warnings = _readme(tmp_path, README.replace("# demo\n", "# The demo worker\n"))
    assert warnings == ["demo/README.md first heading must be '# demo', got '# The demo worker'"]


def test_readme_title_in_an_html_banner_passes(tmp_path: Path) -> None:
    text = README.replace("# demo\n", '<div align="center">\n\n# demo\n\n</div>\n')
    assert _readme(tmp_path, text) == []


def test_readme_without_a_title_is_reported(tmp_path: Path) -> None:
    warnings = _readme(tmp_path, README.replace("# demo\n\nGreets people.\n\n", ""))
    assert warnings[0] == "demo/README.md first heading must be '# demo', got '## Install'"


def test_readme_sections_out_of_order_are_reported(tmp_path: Path) -> None:
    text = README.replace("## Quickstart", "## Configuration first").replace("## Configuration\n", "## Usage\n")
    [warning] = _readme(tmp_path, text)
    assert "sections are ['Install', 'Configuration first', 'Usage']" in warning


def test_readme_without_configuration_is_reported(tmp_path: Path) -> None:
    [warning] = _readme(tmp_path, README.replace("## Configuration\n", "Configured by defaults.\n"))
    assert "sections are ['Install', 'Quickstart']" in warning


def test_readme_install_without_compose_add_is_reported(tmp_path: Path) -> None:
    text = README.replace("iii call compose::add worker=demo", "iii worker add demo")
    assert _readme(tmp_path, text) == ["demo/README.md ## Install must show `iii call compose::add worker=demo`"]


def test_readme_install_for_another_worker_is_reported(tmp_path: Path) -> None:
    text = README.replace("worker=demo", "worker=demo-extra")
    assert _readme(tmp_path, text) == ["demo/README.md ## Install must show `iii call compose::add worker=demo`"]


def test_readme_install_over_several_lines_passes(tmp_path: Path) -> None:
    text = README.replace("iii call compose::add worker=demo", "iii call compose::add \\\n  worker=demo")
    assert _readme(tmp_path, text) == []


def test_readme_repeated_install_section_is_reported(tmp_path: Path) -> None:
    text = README.replace("## Quickstart", "## Install")
    [warning] = _readme(tmp_path, text)
    assert "sections are ['Install', 'Install', 'Configuration']" in warning


def test_readme_optional_section_before_configuration_passes(tmp_path: Path) -> None:
    text = README.replace("## Configuration", "## Event functions\n\nNone yet.\n\n## Configuration")
    assert _readme(tmp_path, text) == []


@pytest.mark.parametrize(
    "command",
    [
        "iii call --engine ws://127.0.0.1:49134 compose::add worker=demo",
        "iii call compose::add worker=demo@^0.2",
        "Run `iii call compose::add worker=demo`.",
        "On iii 0.26 or later: `iii call compose::add worker=demo`",
        "iii worker start && iii call compose::add worker=demo",
        "$ iii call compose::add worker=state worker=demo",
    ],
)
def test_readme_install_with_flags_pins_or_companions_passes(tmp_path: Path, command: str) -> None:
    assert _readme(tmp_path, README.replace("iii call compose::add worker=demo", command)) == []


@pytest.mark.parametrize(
    "command",
    ["iii trigger compose::add worker=demo", "iii call compose::remove worker=demo", "echo compose::add worker=demo"],
)
def test_readme_install_with_another_command_is_reported(tmp_path: Path, command: str) -> None:
    text = README.replace("iii call compose::add worker=demo", command)
    assert _readme(tmp_path, text) == ["demo/README.md ## Install must show `iii call compose::add worker=demo`"]


def test_readme_install_with_a_companion_passes(tmp_path: Path) -> None:
    assert _readme(tmp_path, README.replace("worker=demo", "worker=demo worker=state")) == []


@pytest.mark.parametrize(
    "link",
    [
        "[spec](../specs/x.md)",
        "[sibling](../state)",
        "![logo](../docs/logo.png)",
        "[root](/docs/README.md)",
        "[sneaky](docs/../../state)",
        '<img src="../docs/logo.png">',
        "[spec]\n\n[spec]: ../specs/x.md",
    ],
)
def test_readme_link_leaving_the_worker_folder_is_reported(tmp_path: Path, link: str) -> None:
    [warning] = _readme(tmp_path, README + f"\nSee {link}.\n")
    assert warning.startswith("demo/README.md links that leave the worker folder 404 on the registry page: ")


@pytest.mark.parametrize(
    "link",
    [
        "[local](docs/design.md)",
        "[anchor](#configuration)",
        "[web](https://iii.dev/docs)",
        "[mail](mailto:team@example.com)",
        "[cdn](//cdn.example.com/logo.png)",
        "[^1]\n\n[^1]: /usr/bin is outside the folder, but this is a footnote",
        "`[code](../not/a/link)`",
    ],
)
def test_readme_link_inside_the_folder_or_absolute_passes(tmp_path: Path, link: str) -> None:
    assert _readme(tmp_path, README + f"\nSee {link}.\n") == []


def test_readme_link_in_a_code_block_is_not_reported(tmp_path: Path) -> None:
    assert _readme(tmp_path, README + "\n```markdown\n[spec](../specs/x.md)\n```\n") == []


def test_readme_without_install_gets_one_warning(tmp_path: Path) -> None:
    [warning] = _readme(tmp_path, README.replace("## Install", "## Setup"))
    assert "sections are ['Setup', 'Quickstart', 'Configuration']" in warning


def test_readme_links_out_of_the_folder_are_one_warning(tmp_path: Path) -> None:
    text = README + "\nSee [a](../a), [b](../b/README.md) and [a again](../a).\n"
    assert _readme(tmp_path, text) == [
        "demo/README.md links that leave the worker folder 404 on the registry page: ../a, ../b/README.md; "
        "link to https://github.com/iii-hq/workers/... instead"
    ]


def test_readme_after_a_byte_order_mark_passes(tmp_path: Path) -> None:
    assert _readme(tmp_path, "\ufeff" + README) == []


def test_readme_install_command_outside_install_is_reported(tmp_path: Path) -> None:
    text = README.replace("iii call compose::add worker=demo", "see below").replace(
        "iii call demo::greet name=Ada", "iii call compose::add worker=demo"
    )
    assert _readme(tmp_path, text) == ["demo/README.md ## Install must show `iii call compose::add worker=demo`"]


def test_doc_warnings_skip_missing_files(tmp_path: Path) -> None:
    assert doc_warnings("demo", tmp_path) == []


def test_doc_warnings_cover_both_files(tmp_path: Path) -> None:
    (tmp_path / "README.md").write_text(README.replace("worker=demo", "worker=other"))
    (tmp_path / "skills").mkdir()
    (tmp_path / "skills" / "SKILL.md").write_text(SKILL.replace("name: demo", "name: other"))
    assert doc_warnings("demo", tmp_path) == [
        "demo/README.md ## Install must show `iii call compose::add worker=demo`",
        "demo/skills/SKILL.md front matter name='other' must match the worker name 'demo'",
    ]


def test_doc_warnings_skip_an_empty_readme(tmp_path: Path) -> None:
    (tmp_path / "README.md").write_text("")
    assert doc_warnings("demo", tmp_path) == []


def _catalog_worker(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> list[str]:
    """A bundle worker `demo` validate_worker.main accepts, and the arguments to validate it."""
    worker = tmp_path / "demo"
    (worker / "tests").mkdir(parents=True)
    (worker / "tests" / "test_demo.py").write_text("")
    (worker / "package.json").write_text('{"name": "demo", "version": "0.1.0"}')
    (worker / "README.md").write_text(README.replace("## Install", "## Setup"))
    (worker / "iii.worker.yaml").write_text(
        "iii: v1\nname: demo\nlanguage: node\ndeploy: bundle\nmanifest: package.json\n"
        "description: Greets people.\nlicense: Apache-2.0\ntags: [demo]\nscripts:\n  start: node index.js\n"
    )
    entry = {
        "source": {"path": "demo", "package_manifest": "package.json"},
        "artifact": {"kind": "javascript-bundle"},
        "publish": True,
    }
    (tmp_path / ".deploy").mkdir()
    catalog = tmp_path / ".deploy" / "workers.yaml"
    catalog.write_text(yaml.safe_dump({"workers": {"demo": entry}}))
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(_lib, "worker_catalog_path", lambda: catalog)
    return ["--worker", "demo", "--base-ref", "HEAD", "--source-changed", '["demo"]']


def test_main_prints_warnings_and_passes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys) -> None:
    args = _catalog_worker(tmp_path, monkeypatch)
    assert validate_worker.main(args) == 0
    out = capsys.readouterr().out
    assert "::warning::demo/README.md sections are ['Setup', 'Quickstart', 'Configuration']" in out
    assert "::error::" not in out


def test_main_passes_when_the_doc_check_raises(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys) -> None:
    args = _catalog_worker(tmp_path, monkeypatch)

    def broken(worker: str, worker_dir: Path) -> list[str]:
        raise RuntimeError("parser bug")

    monkeypatch.setattr(worker_docs, "doc_warnings", broken)
    assert validate_worker.main(args) == 0
    assert (
        "::warning::demo: could not check SKILL.md and README.md: RuntimeError('parser bug')" in capsys.readouterr().out
    )


def test_skill_indented_delimiter_in_description_is_content(tmp_path: Path) -> None:
    text = SKILL.replace("  Greets people when", "  A greeting.\n  ---\n  Greets people when")
    assert _skill(tmp_path, text) == []


def test_skill_indented_title_and_tab_separated_heading(tmp_path: Path) -> None:
    text = SKILL.replace("# demo", "   # demo ##") + "\n#\tInputs\n"
    [warning] = _skill(tmp_path, text)
    assert "besides the title: ['# Inputs']" in warning


def test_readme_separate_commands_do_not_make_an_install(tmp_path: Path) -> None:
    text = README.replace("worker=demo", "worker=other && iii call compose::remove worker=demo")
    assert _readme(tmp_path, text) == ["demo/README.md ## Install must show `iii call compose::add worker=demo`"]


def test_main_preserves_literal_link_in_one_annotation(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys) -> None:
    args = _catalog_worker(tmp_path, monkeypatch)
    (tmp_path / "demo/README.md").write_text(README + '\n<a href="../one%0A\ntwo">link</a>\n')
    assert validate_worker.main(args) == 0
    [line] = capsys.readouterr().out.splitlines()
    assert line.startswith("::warning::demo/README.md")
    assert "../one%250A%0Atwo" in line


def test_missing_readme_still_fails_for_source_changes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys) -> None:
    args = _catalog_worker(tmp_path, monkeypatch)
    (tmp_path / "demo/README.md").unlink()
    assert validate_worker.main(args) == 1
    assert "::error::demo/README.md is missing" in capsys.readouterr().out


def test_sandbox_alias_only_installs_the_default_adapter(tmp_path: Path) -> None:
    readme = tmp_path / "README.md"
    text = README.replace("worker=demo", "worker=iii-sandbox")
    readme.write_text(text.replace("# demo", "# sandbox-libkrun"))
    assert readme_warnings("sandbox-libkrun", readme) == []
    assert _readme(tmp_path, text) == ["demo/README.md ## Install must show `iii call compose::add worker=demo`"]
