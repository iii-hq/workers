#!/bin/bash
set -euo pipefail
phase=60
trap 'rc=$?; if (( rc != 0 )); then exit "$phase"; fi' EXIT
umask 077
[[ $# == 4 || ( $# == 6 && $5 == reference && ( $6 == active || $6 == inactive ) ) ]]
scenario=$1; name=$2; uid=$3; gid=$4
[[ $(findmnt -no PROPAGATION /) == private ]]
phase=61
member=$(sed -n 's/^0:://p' /proc/self/cgroup)
[[ $member == /system.slice/r7-accept.service ]]
cg=/sys/fs/cgroup$member
[[ $(stat -f -c %T "$cg") == cgroup2fs ]]
mkdir "$cg/owner"; echo $$ > "$cg/owner/cgroup.procs"
echo '+cpu +pids +memory' > "$cg/cgroup.subtree_control"
chown "$uid:$gid" "$cg" "$cg/cgroup.procs" "$cg/owner/cgroup.procs"
phase=62
mount -t tmpfs -o "size=64m,nodev,nosuid,noexec,mode=0700,uid=$uid,gid=$gid" tmpfs /iii-note-state
mkdir -p /run/r7
mount -t tmpfs -o "size=1g,nodev,nosuid,mode=0700,uid=$uid,gid=$gid" tmpfs /run/r7
if [[ $scenario == live-folder ]]; then
 mount -t tmpfs -o "size=256m,nodev,nosuid,noexec,mode=0711,uid=$uid,gid=$gid" tmpfs /iii-note-project
 [[ -u /usr/bin/fusermount3 && -c /dev/fuse ]]
 mount --bind /infra/site /usr/local/lib/python3.12/dist-packages
 mount -o remount,bind,ro /usr/local/lib/python3.12/dist-packages
 # Keep setuid FUSE delegation available, not general-purpose setuid tools.
else
 mkdir -p /dev/shm
 mount -t tmpfs -o size=256m,nodev,nosuid,noexec,mode=1777 tmpfs /dev/shm
fi
phase=63
cd /
python=(/usr/bin/setpriv --reuid="$uid" --regid="$gid" --clear-groups --ambient-caps=-all --inh-caps=-all /usr/bin/env -i
        PATH=/usr/bin:/bin HOME=/run/r7 TMPDIR=/run/r7 XDG_RUNTIME_DIR=/run/r7 SEALED_TEST_ADAPTER=/infra/adapter SEALED_TEST_PEER=/infra/peer /usr/bin/python3 -I)
if [[ $# == 6 ]]; then
  exec "${python[@]}" -c 'import os,sys; os.execv("/infra/harness", ["/infra/harness", "harness", *sys.argv[1:]])' "$scenario" "$6"
fi
exec "${python[@]}" /infra/execute.py "$scenario" "$name"
