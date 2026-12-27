#!/usr/bin/env bash
# Fail when the retired iii observer vocabulary ("arm a wake", "armed wake",
# "re-arm", "woken", `expects_wake`, ...) comes back. The words to use are
# observe / observer / observing / notify: see DOCUMENTATION_GUIDELINES.md.
#
# Usage:
#   scripts/check-terminology.sh [path ...]   scan the repo (or only these paths)
#   scripts/check-terminology.sh --self-test  prove the check catches a planted line
#
# A hit is allowed only by an entry in scripts/terminology-allowlist.txt
# (override with TERMINOLOGY_ALLOWLIST). Each entry is one line:
#
#   <path>:<regex>
#
# <path> is a file, or a directory ending in `/`, relative to the repo root;
# it matches every file it names or contains. <regex> (ripgrep syntax,
# case-insensitive, unanchored) must match the offending line's text; an
# empty <regex> allows every hit under <path>. Lines starting with `#` are
# comments: put the reason the old word has to stay above each entry.
#
# Needs bash and ripgrep (`rg`). Ignores what .gitignore ignores, plus
# node_modules, target and lockfiles.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
self="scripts/check-terminology.sh"

# One alternative per retired phrase. Case-insensitive.
patterns=(
  'arm(s|ed|ing)? (a |an |the |its |their |one |new )?wakes?'
  'armed[ _-]?wakes?'
  '\bre-?arm(s|ed|ing)? (a |an |the |its |that |this |your |one |each )?(wakes?|observers?|watch(es)?)\b'
  'expects_?wake|expectsWake'
  'armed_?wakes?|armedWakes?'
  'took_?wakes'
  'wake (expired unfired|removed)'
  '\bwakes? (the|its|this|that|a) session'
  'woken'
  # iii functions are functions, never tools ("the harness tool", "the `state::get` tool").
  '\b(iii|harness|engine) tools?\b'
  '`[a-z0-9_-]+::[a-z0-9_:.-]+` tools?\b'
)

# Prose agents and people read (agents, skills, prompts, READMEs, docs,
# architecture notes): there any "wake" needs an allowlist entry, because an
# observer notifies, it never wakes.
prose_pattern='\bwak(e|es|ing)\b|\bwoke\b|\bwoken\b'
prose_globs=('**/agents/**' '**/skills/**' '**/prompts/**' '**/README.md' 'README.md'
  '**/*.mdx' 'docs/**' '**/docs/**' '**/architecture/**' '!**/CHANGELOG.md')
prose_paths='^(\./)?([^:]*/)?((agents|skills|prompts|docs|architecture)/[^:]*|README\.md|[^:/]*\.mdx):'

scan() {
  # scan <allowlist> <path...>: print the hits the allowlist does not cover
  # as `path:line:text`; return 1 when there is any.
  local allowlist=$1
  shift
  local args=(--no-heading --line-number --with-filename --color never
    --ignore-case --hidden
    --glob '!.git/' --glob '!node_modules/' --glob '!target/'
    --glob '!*.lock' --glob '!pnpm-lock.yaml' --glob '!package-lock.json'
    --glob '!yarn.lock' --glob "!$self" --glob '!scripts/terminology-allowlist.txt')
  local p
  for p in "${patterns[@]}"; do args+=(-e "$p"); done

  local hits="$work/hits"
  # Always name a path: without one, rg reads stdin whenever it is not a
  # terminal (CI). rg exits 1 on no match; anything above that is an error.
  (($# > 0)) || set -- .
  local prose=(--no-heading --line-number --with-filename --color never
    --ignore-case --hidden --glob '!.git/' --glob '!node_modules/' --glob '!target/'
    --glob "!$self" -e "$prose_pattern")
  for p in "${prose_globs[@]}"; do prose+=(--glob "$p"); done
  {
    rg "${args[@]}" -- "$@" || [[ $? -le 1 ]]
    # rg ignores --glob for files named on the command line, so filter by path too.
    { rg "${prose[@]}" -- "$@" || [[ $? -le 1 ]]; } |
      { rg -e "$prose_paths" || [[ $? -le 1 ]]; } | { rg -v -e '(^|/)CHANGELOG\.md:' || [[ $? -le 1 ]]; }
  } | sed 's|^\./||' | LC_ALL=C sort -u >"$hits"
  [[ -s $hits ]] || return 0

  : >"$hits.allowed"
  if [[ -f $allowlist ]]; then
    local entry path re
    while IFS= read -r entry || [[ -n $entry ]]; do
      [[ -z ${entry//[[:space:]]/} || $entry == \#* ]] && continue
      path=${entry%%:*}
      re=${entry#*:}
      [[ $entry == *:* ]] || re=''
      # Hits under <path> whose text (after `path:line:`) matches <re>.
      awk -v p="$path" '
        { file = $0; sub(/:[0-9]+:.*/, "", file) }
        (substr(p, length(p)) == "/" ? index(file, p) == 1 : file == p) { print }
      ' "$hits" |
        if [[ -z $re ]]; then cat; else rg --ignore-case -e "^[^:]+:[0-9]+:.*(?:$re)" || true; fi \
          >>"$hits.allowed"
    done <"$allowlist"
  fi

  local left
  left=$(LC_ALL=C sort -u "$hits.allowed" | LC_ALL=C comm -23 "$hits" -)
  [[ -z $left ]] && return 0
  printf '%s\n' "$left"
  return 1
}

self_test() {
  local dir="$work/tree"
  mkdir -p "$dir/docs" "$dir/node_modules/pkg"
  printf 'The session observes `x::on-change`; the observer notifies it.\n' >"$dir/docs/clean.md"
  printf 'An agent can arm a wake on `x::on-change`.\n' >"$dir/docs/bad.md"
  printf 'Every write is woken here.\n' >"$dir/docs/legacy.md"
  printf 'arm a wake\n' >"$dir/node_modules/pkg/ignored.md"
  printf 'docs/legacy.md:is woken here\n' >"$dir/allow.txt"
  : >"$dir/empty.txt"
  cd "$dir"

  local fail=0 out
  if out=$(scan empty.txt docs/clean.md); then :; else
    echo "self-test: a clean file was flagged: $out" >&2
    fail=1
  fi
  if out=$(scan empty.txt docs); then
    echo "self-test: the planted 'arm a wake' line was not caught" >&2
    fail=1
  elif [[ $out != *'docs/bad.md:1:'* || $out != *'docs/legacy.md:1:'* ]]; then
    echo "self-test: expected both planted lines, got: $out" >&2
    fail=1
  fi
  if out=$(scan allow.txt docs); [[ $out == *legacy.md* || $out != *bad.md* ]]; then
    echo "self-test: the allowlist entry did not cover exactly its line: $out" >&2
    fail=1
  fi
  if ! out=$(scan empty.txt) && [[ $out == *node_modules* ]]; then
    echo "self-test: node_modules was scanned: $out" >&2
    fail=1
  fi
  local pattern_test
  for pattern_test in 'armed wakes' 'expects_wake' 'took_wakes' 're-arm the observer' 'wake expired unfired' \
    'it wakes the session' 'armedWakes' 'call the harness tool' 'the `state::get` tool'; do
    printf '%s\n' "$pattern_test" >docs/clean.md
    if scan empty.txt docs/clean.md >/dev/null; then
      echo "self-test: '$pattern_test' was not caught" >&2
      fail=1
    fi
  done
  # Outside prose (code, configs) only the retired phrases count.
  mkdir -p code
  for pattern_test in 'a firearm' 'the forearm' 'screen wake lock' 'the tab wakes on the next call' 'the timer re-arms' \
    'the ScheduleWakeup tool'; do
    printf '%s\n' "$pattern_test" >code/clean.txt
    if ! scan empty.txt code/clean.txt >/dev/null; then
      echo "self-test: '$pattern_test' was flagged" >&2
      fail=1
    fi
  done
  # Prose: a bare "wake" in a README or skill is caught; the same word in code is not.
  mkdir -p skills src
  printf 'On the wake, read the result.\n' >skills/bad.md
  printf 'let wake = Notify::new();\n' >src/ok.rs
  if out=$(scan empty.txt skills src); then
    echo "self-test: a bare wake in a skill was not caught" >&2
    fail=1
  elif [[ $out == *src/ok.rs* ]]; then
    echo "self-test: a wake in code was flagged by the prose check: $out" >&2
    fail=1
  fi
  ((fail == 0)) && echo "check-terminology self-test: ok"
  return "$fail"
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

command -v rg >/dev/null || {
  echo "check-terminology: ripgrep (rg) is required" >&2
  exit 2
}

if [[ ${1-} == --self-test ]]; then
  self_test
  exit
fi

cd "$root"
allowlist=${TERMINOLOGY_ALLOWLIST:-scripts/terminology-allowlist.txt}
if out=$(scan "$allowlist" "$@"); then
  echo "check-terminology: ok"
else
  printf '%s\n' "$out"
  cat >&2 <<'EOF'

check-terminology: retired iii observer wording above. Say observe / observer /
observing / notify instead ("observe X", "the session is observing", "the
observer fires", "notifies the session"). A line that must keep the old word
(a deprecated wire alias, a parser for old transcripts, a historical changelog
entry, a non-iii timer or tab) goes in scripts/terminology-allowlist.txt with
the reason above it.
EOF
  exit 1
fi
