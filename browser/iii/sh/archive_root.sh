# Where the program $2 is in the unpacked folder $1: at its top, or in its only folder.
if [ -e "$1/$2" ]; then printf '%s\n' "$1"; exit 0; fi
top=$1
set -- "$top"/*/
if [ $# -eq 1 ] && [ -d "$1" ]; then printf '%s\n' "${1%/}"; else printf '%s\n' "$top"; fi
