#!/bin/bash
set -euo pipefail
phase=60
trap 'rc=$?; if (( rc != 0 )); then exit "$phase"; fi' EXIT
umask 077
[[ $# == 4 ]]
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
# A live folder (the publisher's project) and exact files (execute.py's
# project in /dev/shm); the mixed lane has both.
case $scenario in
 live-folder|multi-folder) folder=1 exact=0;;
 mixed) folder=1 exact=1;;
 exact-files|exact-ro|exact-rw|many-files) folder=0 exact=1;;
 *) exit 1;;
esac
if (( folder )); then
 mount -t tmpfs -o "size=256m,nodev,nosuid,noexec,mode=0711,uid=$uid,gid=$gid" tmpfs /iii-note-project
 [[ -u /usr/bin/fusermount3 && -c /dev/fuse ]]
 # Keep setuid FUSE delegation available, not general-purpose setuid tools.
fi
if (( exact )); then
 mkdir -p /dev/shm
 mount -t tmpfs -o size=256m,nodev,nosuid,noexec,mode=1777 tmpfs /dev/shm
 # The jail launcher mounts the exact files itself (no setuid helper).
 [[ $(uname -m) == x86_64 || -c /dev/fuse ]]
fi
phase=63
cd /
# Only execute.py writes here: root-owned files of the controller on fds 3
# and 4, which the harness never inherits. Diagnostics only, never evidence.
for f in /infra/accept.detail /infra/accept.panic; do
  [[ -f $f && ! -L $f && ! -s $f ]]
done
exec 3>> /infra/accept.detail 4>> /infra/accept.panic
python=(/usr/bin/setpriv --reuid="$uid" --regid="$gid" --clear-groups --ambient-caps=-all --inh-caps=-all /usr/bin/env -i
        PATH=/usr/bin:/bin HOME=/run/r7 TMPDIR=/run/r7 XDG_RUNTIME_DIR=/run/r7 SEALED_TEST_ADAPTER=/infra/adapter SEALED_TEST_PEER=/infra/peer /usr/bin/python3 -I)
exec "${python[@]}" /infra/execute.py "$scenario" "$name"
