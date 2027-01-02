# Says each link under the folder $1 that leads out of it, or nowhere.
root=$(cd "$1" && pwd -P) || exit 1
find "$root" -type l | while IFS= read -r link; do
  real=$(readlink -f "$link") || real=
  case "$real" in
    "$root"/*) [ -e "$real" ] || printf '%s\n' "$link" ;;
    *) printf '%s\n' "$link" ;;
  esac
done
