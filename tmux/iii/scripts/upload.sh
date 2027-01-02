# Keeps a file for the person who pastes it: $1 save or sweep, $2 the new folder's name, $3 the file's name. The file comes as
# base64 on the input. Only this user can read what is kept, and nothing is followed through a link. Errors are one word.
umask 077
say() { printf 'error\t%s\n' "$1"; exit 0; }
c=
case $XDG_CACHE_HOME in /*) c=$XDG_CACHE_HOME ;; *) case $HOME in /*) c=$HOME/.cache ;; *) say home ;; esac ;; esac
if [ ! -e "$c" ]; then [ "$1" = save ] || exit 0; mkdir "$c" 2>/dev/null || [ -d "$c" ] || say write; fi
[ -d "$c" ] || say folder
[ -z "$(find "$c/." -maxdepth 0 -perm -0002 ! -perm -1000)" ] || say open
d=$c
for l in iii tmux uploads; do
  d=$d/$l
  [ -L "$d" ] && say link
  if [ ! -e "$d" ]; then [ "$1" = save ] || exit 0; mkdir "$d" 2>/dev/null || [ -d "$d" ] || say write; fi
  [ -L "$d" ] && say link
  [ -d "$d" ] || say folder
  [ -O "$d" ] || say owner
  chmod go-w "$d" || say write
done
chmod 700 "$d" || say write
# Ours are folders of this user with the name that this worker gives. Nothing else here is ever touched.
ours='[0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]-[0-9][0-9][0-9][0-9][0-9][0-9]-[0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f]'
me=$(id -u)
find "$d" -mindepth 1 -maxdepth 1 -type d -user "$me" -name "$ours" -mmin +10080 -exec rm -rf -- {} +
# What a write that was cut short left behind.
find "$d" -mindepth 1 -maxdepth 1 -type d -user "$me" -name "$ours" -mmin +60 | while IFS= read -r f; do
  [ -n "$(find "$f" -mindepth 1 -maxdepth 1 -type f ! -name '.upload-*')" ] || rm -rf -- "$f"
done
if [ "$1" = save ]; then
  mkdir "$d/$2" 2>/dev/null || say write
  t=$d/$2/.upload-$2
  if base64 -d > "$t" 2>/dev/null && chmod 600 "$t" && mv -n "$t" "$d/$2/$3" && [ -f "$d/$2/$3" ] && [ ! -e "$t" ]; then
    printf 'path\t%s\n' "$d/$2/$3"
  else
    rm -rf -- "$d/$2"; say write
  fi
fi
# The names begin with the time, so the oldest come first. They go while all of them are more than $4 bytes.
sum=0
for f in $(find "$d" -mindepth 1 -maxdepth 1 -type d -user "$me" -name "$ours" -exec basename {} \; | sort -r); do
  n=$(find "$d/$f" -type f -exec wc -c {} \; | awk '{ s += $1 } END { print s + 0 }')
  sum=$((sum + n))
  [ "$sum" -gt "$4" ] && [ "$f" != "$2" ] && { rm -rf -- "$d/$f"; sum=$((sum - n)); }
done
exit 0
