# $2 becomes $1. What was there goes aside first, and comes back when the new one can not take its place.
old="$1.old.$$"
if [ -e "$1" ]; then mv "$1" "$old" || exit 1; fi
if ! mv "$2" "$1"; then [ -e "$old" ] && mv "$old" "$1"; exit 1; fi
rm -rf "$old"
# With a third and a fourth one, the text $4 is written to $3 in one piece.
if [ -n "$3" ]; then printf '%s' "$4" > "$3.$$.tmp" && mv "$3.$$.tmp" "$3"; fi
