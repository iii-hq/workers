# Keeps the archive $3 as the build $2 of the folder $1, or only names it `current` when $3 is empty.
# $4: zip or tar.gz, $5: its SHA-256, $6: its program, $7: the record about it, $8: a name for files of its own, $9: says the links that lead out.
dir=$1; id=$2; archive=$3; program=$6; staging="$1/.staging-$8"; stale="$1/.stale-$8"
fail() { printf '%s\n' "$1" >&2; exit 1; }
runs() { ls -l /proc/[0-9]*/exe 2>/dev/null | grep -qF -- "-> $real/$1/"; }
named() { [ -f "$dir/$1" ] && cat "$dir/$1"; }
name_it() { printf '%s' "$2" > "$dir/.$1.new" && mv "$dir/.$1.new" "$dir/$1" || fail "cannot write $dir/$1"; }
make_current() {
  before=$(named current)
  [ "$before" = "$id" ] && return
  [ -n "$before" ] && name_it previous "$before"
  name_it current "$id"
}
real=$(cd "$dir" && pwd -P) || fail "cannot read $dir"
if [ -z "$archive" ]; then make_current; exit 0; fi
trap 'rm -rf "$archive" "$staging" "$stale"' EXIT

got=$( (sha256sum "$archive" 2>/dev/null || shasum -a 256 "$archive") | cut -c1-64)
[ "$got" = "$5" ] || fail "the build $id hashes to $got, not the $5 its provider named; nothing was kept"
mkdir "$staging" || fail "cannot create $staging"
most=8589934592
if [ "$4" = zip ]; then
  size=$(unzip -Zt "$archive" 2>/dev/null | awk '{ for (i = 1; i < NF; i++) if ($(i + 1) == "bytes" && $(i + 2) ~ /^uncompressed/) print $i }')
  [ -n "$size" ] || fail "the download is not a valid zip"
  [ "$size" -le $most ] || fail "the archive unpacks to more than 8 GiB"
  if [ "$(uname -s)" = Darwin ]; then /usr/bin/ditto -x -k "$archive" "$staging"; else unzip -q -o "$archive" -d "$staging" >/dev/null 2>&1; fi || fail "cannot unpack the build $id"
else
  # GNU writes `owner/group size`, others `links owner group size`.
  size=$(tar -tvzf "$archive" 2>/dev/null | awk '{ k = substr($0, 1, 1); if (k != "-" && k != "d" && k != "l") bad = 1; s += ($2 ~ /\//) ? $3 : $5 } END { if (bad) print "kind"; else printf "%.0f\n", s }')
  [ "$size" != kind ] || fail "refusing an archive entry that is not a file, folder or link"
  [ "$size" -le $most ] || fail "the archive unpacks to more than 8 GiB"
  tar -xzpf "$archive" --no-same-owner -C "$staging" >/dev/null 2>&1 || fail "the download is not a valid .tar.gz"
fi

# A single folder at the top is the root, but never the bundle of an app. Files that a Mac adds do not count.
root=$staging; count=0; only=
for f in "$staging"/* "$staging"/.[!.]* "$staging"/..?*; do
  [ -e "$f" ] || [ -L "$f" ] || continue
  case "${f##*/}" in ._*) continue ;; esac
  count=$((count + 1)); only=$f
done
if [ $count -eq 1 ] && [ -d "$only" ] && [ ! -L "$only" ]; then case "$only" in *.app) ;; *) root=$only ;; esac; fi
out=$(/bin/sh -c "$9" links "$root" | head -n 1)
[ -z "$out" ] || fail "refusing a link that leaves the build or leads nowhere: ${out#"$real/.staging-$8/"}"
[ -f "$root/$program" ] && [ -x "$root/$program" ] || fail "the build $id holds no executable file at $program"
# Never through anything that the archive put there.
[ ! -e "$root/.provided.json" ] && [ ! -L "$root/.provided.json" ] && printf '%s' "$7" > "$root/.provided.json" || fail "cannot record the build's check"

if [ -e "$dir/$id" ]; then
  runs "$id" && fail "$dir/$id does not hold the build $id as checked and is still running; nothing was replaced"
  mv "$dir/$id" "$stale" || fail "cannot replace $dir/$id"
fi
mv "$root" "$dir/$id" || fail "cannot move the build into $dir/$id"
make_current
# Only Linux says which builds are running.
[ -d /proc/self ] || exit 0
for d in "$dir"/*/; do
  name=${d%/}; name=${name##*/}
  [ "$name" = "$(named current)" ] || [ "$name" = "$(named previous)" ] || runs "$name" || rm -rf "${dir:?}/$name"
done
# What a worker left that was killed on its way.
find "$dir" -maxdepth 1 \( -name '.staging-*' -o -name '.stale-*' -o -name '.*.partial' \) -mmin +1440 -exec rm -rf {} + 2>/dev/null
exit 0
