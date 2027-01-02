#!/usr/bin/env bash
push=(iii call cockpit::widgets::push widget_id=w_… session_id=s_…)
measure() { ./bench --once; } # the work itself: one round, in ms

# What is so far. `say` keeps the last state alone, and whole. No `"` or `\` in `line`: it is put in as it is.
all=40 n=0 p95='' line='Starting'
dir=$(mktemp -d)
say() {
  printf '{"state":"%s","line":"%s","progress":{"done":%d,"all":%d},"data":{"p95":[%s]}}\n' \
    "$1" "$line" "$n" "$all" "$p95" >"$dir/next" && mv "$dir/next" "$dir/last"
}

# Beside the work: each state that is new, until the work is over or gone.
states() {
  local over='' last='' now
  until [[ $over ]]; do
    [[ ! -e $dir/over ]] && kill -0 $$ 2>/dev/null || over=1
    now=$(cat "$dir/last" 2>/dev/null) || return
    [[ $now == "$last" ]] || printf '%s\n' "$now" || return
    last=$now
    [[ $over ]] || sleep 0.5
  done
}
say running
# Half a minute for each call: it never hears of an engine that started again.
pause=1
until began=$SECONDS; states | "${push[@]}" --timeout-ms 30000; do # it ended before the work did: again
  ((SECONDS - began < 20)) || pause=1 # it ended soon: later each time
  sleep $pause
  kill -0 $$ 2>/dev/null || exit
  ((pause = pause < 15 ? 2 * pause : 30))
done >/dev/null 2>&1 &
teller=$!

finish() {
  (($? == 0)) || say failed
  touch "$dir/over"
  for _ in {1..50}; do kill -0 $teller 2>/dev/null && sleep 0.1 || break; done
  # Asleep, or held by an engine that went: a call of its own.
  kill $teller 2>/dev/null &&
    "${push[@]}" --no-follow --timeout-ms 3000 --json "$(cat "$dir/last")" >/dev/null 2>&1 || :
  rm -rf "$dir"
}
trap finish EXIT
trap 'exit 1' INT TERM HUP

while ((n < all)); do
  ms=$(measure) || exit 1
  n=$((n + 1)) p95+="${p95:+,}$ms" line="p95 $ms ms"
  say running
done
say done
