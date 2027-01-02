# What the links under /proc say: the folder each process is in, and the sockets that it holds. Only those of this user can be read.
find /proc/[0-9]*/fd /proc/[0-9]*/cwd -maxdepth 1 \( -name cwd -o -lname 'socket:*' \) -printf '%p\t%l\n' 2>/dev/null
# The two variables that tie a process to iii, of each that owns a socket or belongs to a compose stack.
for p in "$@"; do
  [ -r "/proc/$p/environ" ] && tr '\0' '\n' < "/proc/$p/environ" 2>/dev/null | sed -n "s|^III_WORKER_NAME=|$p	name	|p; s|^III_URL=|$p	url	|p"
done
exit 0
