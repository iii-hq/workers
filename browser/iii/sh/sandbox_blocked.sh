r() { cat "$1" 2>/dev/null; }
[ "$(uname -s)" = Linux ] || exit 1
[ "$(r /proc/sys/kernel/apparmor_restrict_unprivileged_userns)" = 1 ] && exit 0
[ "$(r /proc/sys/kernel/unprivileged_userns_clone)" = 0 ] && exit 0
[ "$(r /proc/sys/user/max_user_namespaces)" = 0 ] && exit 0
command -v unshare >/dev/null 2>&1 || exit 1
unshare -U true 2>/dev/null && exit 1
exit 0
