set -f
t=$(printf '\t')
one() { [ -f "$2" ] && [ -x "$2" ] && printf '%s\t%s\n' "$1" "$2"; }
seek() {
  case $2 in
    "~/"*) one "$1" "$HOME/${2#??}" ;;
    */*) one "$1" "$2" ;;
    *) p="$PATH:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/home/linuxbrew/.linuxbrew/bin:/opt/local/bin"
       IFS=:; for d in $p; do [ -n "$d" ] && one "$1" "$d/$2"; done; unset IFS ;;
  esac
}
printf 'home\t%s\nhost\t%s\nuser\t%s\n' "$HOME" "$(uname -n)" "$(id -u)"
seek tmux "$1"
seek claude claude
exit 0
