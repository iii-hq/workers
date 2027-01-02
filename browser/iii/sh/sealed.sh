# `free`: says how many KiB of memory are free, and nothing where the system does not tell.
# `run <program> <args..>`: runs a browser in a folder of its own that goes with it, and ends it when it takes too much:
# 97 when it holds over 2 GiB, 98 when hardly any is left for the tabs.
free() {
  [ -r /proc/meminfo ] || return 0
  least=$(awk '/^MemAvailable:/ { print $2 }' /proc/meminfo)
  group=/sys/fs/cgroup
  if [ -r $group/memory.max ]; then max=$(cat $group/memory.max); used=$(cat $group/memory.current); names='active_file|inactive_file|slab_reclaimable'; stat=$group/memory.stat
  elif [ -r $group/memory/memory.limit_in_bytes ]; then max=$(cat $group/memory/memory.limit_in_bytes); used=$(cat $group/memory/memory.usage_in_bytes); names=total_inactive_file; stat=$group/memory/memory.stat
  else max=max; fi
  case "$max" in max|'') ;; *) least=$(awk -v least="$least" -v max="$max" -v used="$used" -v names="^($names)\$" '$1 ~ names { back += $2 } END { u = used - back; if (u < 0) u = 0; f = (max - u) / 1024; if (f < 0) f = 0; printf "%d", (f < least ? f : least) }' "$stat") ;; esac
  printf '%s\n' "$least"
}
if [ "$1" = free ]; then free; exit 0; fi
shift
umask 077
dir=$(mktemp -d "${TMPDIR:-/tmp}/browser-render-XXXXXXXXXXXX") || exit 96
if command -v setsid >/dev/null 2>&1; then setsid "$@" "--user-data-dir=$dir" about:blank & else set -m; "$@" "--user-data-dir=$dir" about:blank & fi
group=$!
finish() {
  kill -9 "-$group" 2>/dev/null
  n=0; while kill -0 "-$group" 2>/dev/null && [ $n -lt 40 ]; do sleep 0.05; n=$((n + 1)); done
  rm -rf "$dir"
  exit "$1"
}
trap 'finish 143' TERM INT HUP
sum() { cat $(printf "/proc/%s/$1 " $pids) 2>/dev/null | awk -v names="^($2):" '$0 ~ names { s += $2 } END { printf "%d", s }'; }
while kill -0 "$group" 2>/dev/null; do
  if [ -r /proc/meminfo ]; then
    left=$(free); [ "${left:-999999}" -lt 262144 ] && finish 98
    pids=$(awk -v g="$group" '{ name = FILENAME; sub(/^.*\) /, ""); if ($3 == g) { split(name, a, "/"); print a[3] } }' /proc/[0-9]*/stat 2>/dev/null)
    # The cheap sum counts what they share in each of them, so it is never less.
    if [ -n "$pids" ] && [ "$(sum status 'RssAnon|RssShmem')" -gt 2097152 ]; then
      part=$(sum smaps_rollup 'Pss_Anon|Pss_Shmem'); { [ "$part" -gt 2097152 ] || [ "$part" -eq 0 ]; } && finish 97
    fi
  fi
  sleep 0.2
done
wait "$group"; finish $?
