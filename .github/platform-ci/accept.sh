#!/bin/bash
set -euo pipefail
phase=64
trap 'rc=$?; if (( rc != 0 )); then exit "$phase"; fi' EXIT
umask 077
# The signed door refuses a process under any seccomp filter: the unit gives none.
grep -qx $'Seccomp:\t0' /proc/self/status
phase=60
[[ $# == 4 ]]
scenario=$1; name=$2; uid=$3; gid=$4
[[ $(findmnt -no PROPAGATION /) == private ]]
phase=61
member=$(sed -n 's/^0:://p' /proc/self/cgroup)
[[ $member == /system.slice/pt-accept.service ]]
cg=/sys/fs/cgroup$member
[[ $(stat -f -c %T "$cg") == cgroup2fs ]]
# 0755 (umask 077 would give 0700): the unprivileged verifier lists the unit's
# tree for the drain check; root keeps the folder, so no child cgroup there.
mkdir -m 0755 "$cg/owner"; echo $$ > "$cg/owner/cgroup.procs"
echo '+cpu +pids +memory' > "$cg/cgroup.subtree_control"
chown "$uid:$gid" "$cg" "$cg/cgroup.procs" "$cg/owner/cgroup.procs"
phase=62
mkdir -p /run/pt
mount -t tmpfs -o "size=1g,nodev,nosuid,mode=0700,uid=$uid,gid=$gid" tmpfs /run/pt
# Host folders (witness.py builds them below /srv/pt-tree, on the image's own
# filesystem) and exact files (execute.py's project in /dev/shm); mixed has both.
case $scenario in
 tree-ro|tree-rw|big-file|many-folders) folder=1 exact=0;;
 mixed) folder=1 exact=1;;
 exact-files|exact-ro|exact-rw|many-files|jail-build) folder=0 exact=1;;
 *) exit 1;;
esac
if (( folder )); then
 # /srv/pt-outside is on the same filesystem and never granted.
 install -d -m 0700 -o "$uid" -g "$gid" /srv/pt-tree /srv/pt-outside
 if [[ $scenario == tree-ro ]]; then
  # An inner mount in the RO tree, which the view must hide.
  install -d -m 0755 -o "$uid" -g "$gid" /srv/pt-tree/ro /srv/pt-tree/ro/mnt
  mount -t tmpfs -o "size=1m,nodev,nosuid,noexec,mode=0755,uid=$uid,gid=$gid" tmpfs /srv/pt-tree/ro/mnt
 fi
fi
if (( exact )); then
 mkdir -p /dev/shm
 mount -t tmpfs -o size=256m,nodev,nosuid,noexec,mode=1777 tmpfs /dev/shm
fi
# The jail mounts its views itself on /dev/fuse (no setuid helper).
[[ $(uname -m) == x86_64 || -c /dev/fuse ]]
phase=63
cd /
# Only execute.py writes here: root-owned files of the controller on fds 3
# and 4, which the harness never inherits. Diagnostics only, never evidence.
for f in /infra/accept.detail /infra/accept.panic; do
  [[ -f $f && ! -L $f && ! -s $f ]]
done
exec 3>> /infra/accept.detail 4>> /infra/accept.panic
# The groups lane (qualify.sh): one extra group, which the jail launcher must
# drop. Every other lane has no supplementary group.
groups=--clear-groups
if [[ $scenario == exact-ro ]]; then
  extra=$(getent group ptextra | cut -d: -f3)
  [[ $extra =~ ^[1-9][0-9]*$ && $extra != "$gid" ]]
  groups=--groups=$extra
fi
python=(/usr/bin/setpriv --reuid="$uid" --regid="$gid" "$groups" --ambient-caps=-all --inh-caps=-all /usr/bin/env -i
        PATH=/usr/bin:/bin HOME=/run/pt TMPDIR=/run/pt XDG_RUNTIME_DIR=/run/pt SEALED_TEST_ADAPTER=/infra/adapter SEALED_TEST_PEER=/infra/peer /usr/bin/python3 -I)
exec "${python[@]}" /infra/execute.py "$scenario" "$name"
