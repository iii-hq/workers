#!/usr/bin/env bash
# Puts state-blood in the place of state in a project that `iii compose` starts, and goes back.
# The guide is SWAP.md. Linux only. Needs iii, jq, pgrep and flock.
set -uo pipefail

SWAP=$(cd "$(dirname "$0")" && pwd -P)
die() { echo "$*" >&2; exit 1; }

CONTAINER=state NS=default PROJECT='' ENGINE='' COMPOSE='' DATA=''
[ -r "$SWAP/settings" ] || die "$SWAP/settings is missing: see step 1 of SWAP.md"
. "$SWAP/settings"
[ -d "$PROJECT" ] || die "PROJECT is not a folder: $PROJECT"
COMPOSE=$(readlink -f -- "${COMPOSE:-$PROJECT/worker-compose.yaml}")
DATA=$(readlink -f -- "${DATA:-$PROJECT/data/state}")
[ -f "$COMPOSE" ] || die "COMPOSE is not a file: $COMPOSE"
BACKUPS=$PROJECT/.iii/backups/state-swap
NOW=$(date +%Y%m%dT%H%M%S)

call() { iii call --engine "$ENGINE" -n "$NS" "$@"; }

# The process of the worker itself, below sh and cargo.
worker_pid() {
  local pid child
  pid=$(call compose::status file="$COMPOSE" | jq -r --arg c "$CONTAINER" '.containers[] | select(.container==$c) | .pid // empty')
  [ -n "$pid" ] || return 1
  while child=$(pgrep -P "$pid" | head -1); [ -n "$child" ]; do pid=$child; done
  echo "$pid"
}

# Every process that Compose started for the container, also one that it no longer reports.
processes() {
  grep -lzxF "III_WORKER_NAME=$CONTAINER" /proc/[0-9]*/environ 2>/dev/null |
    xargs -r grep -lzxF "III_COMPOSE_FILE=$COMPOSE" 2>/dev/null | cut -d/ -f3 | xargs
}

scopes() { call state::list_groups | jq -r '.groups[]' | LC_ALL=C sort; }

# The scopes that have a file in a folder: an empty scope has none.
saved_scopes() {
  local f
  for f in "$1"/*.bin "$1"/.bin; do
    [ -e "$f" ] || continue
    f=${f##*/}; f=${f%.bin}; printf '%b\n' "${f//%/\\x}"
  done | LC_ALL=C sort
}

not_ready() {
  call compose::status file="$COMPOSE" | jq -r '.containers[] | select(.state != "ready") | .container' | LC_ALL=C sort
}

# Fails if a worker of the project is not ready.
status() {
  local pid waits
  pid=$(worker_pid) || die "$CONTAINER does not run"
  echo "runs: $(readlink "/proc/$pid/exe")"
  waits=$(not_ready)
  [ -z "$waits" ] || { sed 's/^/not ready: /' <<<"$waits"; return 1; }
}

need_program() { # state-rust | state-blood, and the data that it will read
  case $1 in state-rust | state-blood) ;; *) die "the program is state-rust or state-blood, not '$1'" ;; esac
  [ -x "$SWAP/$1" ] || die "$SWAP/$1 is missing"
  [ "$1" = state-blood ] || return 0
  ! grep -qE '^fx:' "$COMPOSE" || die "the project uses fx, and state-blood does not know it"
  [ -z "$(find "$2" -name '*.bin' -size +1000M)" ] || die "a file in $2 is too large for state-blood"
}

# Proves that the worker that runs saves in $DATA, and not in memory, in Redis or in another folder.
check_folder() { # what is true if the check fails
  local scope=swapcheck$$ found=
  call state::set scope="$scope" key=k value=1 >/dev/null || die "state::set does not answer. $1"
  for _ in $(seq 60); do
    [ -e "$DATA/$scope.bin" ] && { found=1; break; }
    sleep 0.25
  done
  call state::delete scope="$scope" key=k >/dev/null || echo "delete it yourself: scope $scope, key k"
  [ -n "$found" ] || die "the worker does not save in $DATA within 15 s: correct DATA in $SWAP/settings, or look at save_interval_ms. $1"
}

# Stops the worker, and the workers that start after it. Ends the script if a process stays.
stop() {
  local pid left
  if pid=$(worker_pid); then
    [[ " $(processes) " == *" $pid "* ]] || die "cannot find process $pid in /proc: nothing was changed"
  fi
  call compose::down file="$COMPOSE" container="$CONTAINER" || die "compose::down failed: nothing was copied or started"
  for _ in $(seq 20); do
    left=$(processes)
    [ -z "$left" ] && return
    sleep 0.25
  done
  die "still runs: process $left. Nothing was copied or started. Wait for its end, then run the command again"
}

start() { # state-rust | state-blood
  local pid
  ln -sfn "$1" "$SWAP/current" && [ "$(readlink "$SWAP/current")" = "$1" ] || die "the link did not move: nothing was started"
  call compose::up file="$COMPOSE" || die "compose::up failed: look at its answer and at the log"
  status
  pid=$(worker_pid) && [ "$(readlink "/proc/$pid/exe")" = "$SWAP/$1" ] || die "this is not $SWAP/$1"
  check_folder "$1 runs now. If DATA is wrong, its data has no backup"
}

# Runs last: a worker that does not start must not hide a missing scope.
same_ready() { # what was not ready before
  local new
  new=$(LC_ALL=C comm -13 <(echo "$1") <(not_ready))
  [ -z "$new" ] || die "not ready after this: $(xargs <<<"$new")"
}

switch() { # state-rust | state-blood
  local backup=$BACKUPS/$NOW-before-$1 had='' missing not_ready_before
  [ -d "$DATA" ] || die "DATA is not a folder: $DATA"
  need_program "$1" "$DATA"
  # Nothing is ready while the worker is down, so that is no measure.
  not_ready_before=$(worker_pid >/dev/null && not_ready)
  if worker_pid >/dev/null; then
    check_folder "Nothing was changed"
    had=$(scopes) || die "state::list_groups does not answer: nothing was changed"
  else
    echo "NOT CHECKED: $CONTAINER does not run, so nobody can say if $DATA is its folder, or if a scope is missing after this"
  fi
  mkdir -p "$backup" && chmod 700 "$BACKUPS" "$backup" || die "cannot make $backup: nothing was changed"
  stop
  # The name "data" is only for a complete copy.
  cp -a "$DATA" "$backup/part" && diff -r "$DATA" "$backup/part" && mv "$backup/part" "$backup/data" ||
    die "the backup is not complete: the link did not move, and nothing was started"
  echo "backup: $backup"
  start "$1"
  missing=$(LC_ALL=C comm -12 <(echo "$had") <(saved_scopes "$backup/data") | LC_ALL=C comm -23 - <(scopes) | sed 's/.*/"&"/')
  [ -z "$missing" ] || die "MISSING SCOPE: $missing"
  same_ready "$not_ready_before"
}

restore() { # folder of a backup, state-rust | state-blood
  local new=$DATA.$NOW replaced=$BACKUPS/$NOW-replaced not_ready_before
  [ -d "$1/data" ] || die "$1 has no folder data"
  need_program "$2" "$1/data"
  not_ready_before=$(worker_pid >/dev/null && not_ready)
  if worker_pid >/dev/null; then check_folder "Nothing was changed"; fi
  stop
  cp -a "$1/data" "$new" && diff -r "$1/data" "$new" || { rm -rf -- "$new"; die "cannot copy the backup: $DATA did not change, and nothing was started"; }
  mkdir -p "$replaced" && chmod 700 "$BACKUPS" "$replaced" || die "cannot make $replaced: $DATA did not change, and nothing was started"
  if [ -d "$DATA" ]; then mv "$DATA" "$replaced/data" || die "cannot move $DATA: nothing was started"; fi
  mv "$new" "$DATA" || die "cannot move $new to $DATA: nothing was started. The data from before is in $replaced"
  echo "the data from before: $replaced"
  start "$2"
  same_ready "$not_ready_before"
}

prepare() { # folder of state-blood
  local pid
  [[ $SWAP != *\'* ]] || die "the path of the project has a quotation mark: $SWAP"
  pid=$(worker_pid) || die "$CONTAINER does not run"
  case $(readlink "/proc/$pid/exe") in "$SWAP"/*) die "the project already runs a copy from $SWAP" ;; esac
  cp "/proc/$pid/exe" "$SWAP/state-rust" && cp "$1/dist/state-blood" "$SWAP/state-blood" &&
    chmod +x "$SWAP/state-rust" "$SWAP/state-blood" && ln -sfn state-rust "$SWAP/current" &&
    { [ -e "$SWAP/compose.before" ] || cp "$COMPOSE" "$SWAP/compose.before"; } || die "the copy failed"
  for pid in state-rust state-blood; do "$SWAP/$pid" --manifest | jq -c '{name, version}'; done
  printf "run: \"'%s'\"\n" "$SWAP/current"
}

update() { # state-rust | state-blood, and its new binary
  case $1 in state-rust | state-blood) ;; *) die "the program is state-rust or state-blood, not '$1'" ;; esac
  [ "$(readlink -f -- "$2")" != "$(readlink -f -- "$SWAP/current")" ] || die "$2 is the copy that runs now"
  cp "$2" "$SWAP/$1.new" && chmod +x "$SWAP/$1.new" && mv -f "$SWAP/$1.new" "$SWAP/$1" || die "the copy failed"
  "$SWAP/$1" --manifest | jq -c '{name, version}'
}

case ${1:-} in
  status | worker_pid) ;;
  prepare | switch) [ $# = 2 ] || die "usage: swap.sh $1 $([ "$1" = switch ] && echo 'state-blood|state-rust' || echo FOLDER)" ;;
  restore) [ $# = 3 ] || die "usage: swap.sh restore BACKUP state-blood|state-rust" ;;
  update) [ $# = 3 ] || die "usage: swap.sh update state-blood|state-rust BINARY" ;;
  call) [ $# -ge 2 ] || die "usage: swap.sh call FUNCTION [NAME=VALUE...]" ;;
  *) die "usage: swap.sh status | prepare | switch | restore | update | call: see SWAP.md" ;;
esac
case $1 in prepare | switch | restore | update) exec 9>"$SWAP/lock"; flock -n 9 || die "another swap.sh works now" ;; esac
"$@"
