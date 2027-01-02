first() { kind=$1; shift; for p in "$@"; do if [ -f "$p" ] && [ -x "$p" ]; then printf '%s\n%s\n' "$kind" "$p"; exit 0; fi; done; }
set -f
while [ $# -gt 0 ]; do
  kind=$1; shift
  case $kind in
    file) first "$1" "$2"; shift 2;;
    newest)
      name=$1; dir=$2; layouts=$3; shift 3
      for folder in $(ls -1 "$dir" 2>/dev/null | grep -E '^(chromium-[0-9]+|[a-z0-9_]+-[0-9][0-9.]*)$' | sed 's/^\([^-]*\)-\(.*\)$/\2 \1-\2/' | sort -t. -k1,1nr -k2,2nr -k3,3nr -k4,4nr | sed 's/^[^ ]* //'); do
        old=$IFS; IFS='|'
        for l in $layouts; do IFS=$old; first "$name" "$dir/$folder/$l"; done
        IFS=$old
      done;;
  esac
done
exit 1
