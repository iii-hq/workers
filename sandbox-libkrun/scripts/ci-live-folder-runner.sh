#!/usr/bin/env bash
# Test infrastructure, not an installer. The workflow calls this on a fresh GitHub-hosted VM.
# Never run a worker, PR-built executable or Python dependency as root.
set -euo pipefail
umask 022
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
base=/opt/iii-r7-ci
user=iii-r7-accept
unit=iii-r7-accept.service
case_name=worker_vm::sealed_start::platform_tests::selected_managed_live_folder
die() { echo "::error::R7 live-folder: $*" >&2; exit 1; }
[[ $EUID == 0 && ${R7_DISPOSABLE_GITHUB_ACTIONS:-} == 1 ]] || die 'disposable CI provisioning only'

if [[ ${1:-} == --unit ]]; then
  # systemd owns this subtree. Do not touch the global hierarchy or any sibling unit.
  member=$(sed -n 's/^0:://p' /proc/self/cgroup)
  [[ $member == "/system.slice/$unit" ]] || die 'not in the dedicated systemd unit'
  cg=/sys/fs/cgroup$member
  [[ $(stat -f -c %T "$cg") == cgroup2fs ]] || die 'cgroup v2 unavailable'
  uid=$(id -u "$user"); gid=$(id -g "$user")
  mkdir "$cg/owner"; echo "$$" > "$cg/owner/cgroup.procs"
  for c in cpu memory pids; do grep -qw "$c" "$cg/cgroup.controllers" || die "missing delegated controller: $c"; done
  echo '+cpu +memory +pids' > "$cg/cgroup.subtree_control"
  chown "$uid:$gid" "$cg" "$cg/cgroup.procs" "$cg/owner/cgroup.procs"

  # unshare --propagation private has already created our own mount namespace.
  [[ $(findmnt -no PROPAGATION /) == private ]] || die 'expected private root propagation'
  for p in /iii-note-project /iii-note-state; do [[ ! -e $p && ! -L $p ]] || die "refusing to cover $p"; mkdir -m 700 "$p"; done
  mount -t tmpfs -o "size=256m,nodev,nosuid,noexec,mode=0711,uid=$uid,gid=$gid" tmpfs /iii-note-project
  mount -t tmpfs -o "size=64m,nodev,nosuid,noexec,mode=0700,uid=$uid,gid=$gid" tmpfs /iii-note-state
  # Keep Python modules and the FUSE delegation root-controlled and visible
  # only inside this session. No permanent edit to /etc/fuse.conf is needed.
  mount --bind "$base/fuse.conf" /etc/fuse.conf
  mount -o remount,bind,ro /etc/fuse.conf
  mount --bind "$base/python" /usr/local/lib/python3.12/dist-packages
  mount -o remount,bind,ro /usr/local/lib/python3.12/dist-packages
  mount -t tmpfs -o "size=1g,nodev,nosuid,mode=0700,uid=$uid,gid=$gid" tmpfs "$base/runtime"
  cd /
  # A full environment reset also prevents leaking runner, GitHub, or repository tokens.
  run=(setpriv --reuid="$uid" --regid="$gid" --clear-groups --inh-caps=-all --ambient-caps=-all env -i
       PATH=/usr/bin:/bin HOME="$base/runtime" TMPDIR="$base/runtime" XDG_RUNTIME_DIR="$base/runtime"
       SEALED_TEST_ADAPTER="$base/adapter" SEALED_TEST_PEER="$base/peer")
  "${run[@]}" /usr/bin/python3 -I -c 'import pyfuse3,trio; from importlib.metadata import version; assert version("pyfuse3")=="3.4.0" and version("trio")=="0.27.0"'
  "${run[@]}" "$base/harness" --list --ignored --exact "$case_name" | grep -Fx "$case_name: test"
  "${run[@]}" timeout -k 5s 120s "$base/harness" --ignored --exact "$case_name" --test-threads 1 --nocapture | tee "$base/result.log"
  grep -q '^test result: ok\. 1 passed; 0 failed;' "$base/result.log" || die 'no affirmative exact-instance result'
  exit 0
fi

[[ $# == 3 && $1 == "$(uname -m)" && ( $1 == x86_64 || $1 == aarch64 ) ]] || die 'architecture must match the dedicated native runner'
arch=$1; bundle=$2; modules=$3
[[ $bundle == /* && $modules == /* && -d $modules && ! -L $modules && -z $(find "$modules" ! -type d ! -type f -print -quit) ]] || die 'invalid Python bundle'
[[ ! -e $base && ! -L $base ]] || die "refusing to reuse $base"
for f in adapter harness peer iii-jail; do [[ -f $bundle/$f && ! -L $bundle/$f ]] || die "missing $f"; done
! id "$user" >/dev/null 2>&1 || die 'service account already exists'
useradd --system --user-group --no-create-home --shell /usr/sbin/nologin "$user"
mkdir -m 0755 "$base" "$base/runtime" "$base/python"
install -m 0755 "$bundle/adapter" "$bundle/peer" "$bundle/harness" "$base/"
install -m 0700 -- "$0" "$base/setup"
cp -R --no-preserve=ownership -- "$modules/." "$base/python/"
chmod -R a+rX,go-w "$base/python"
printf '%s\n' user_allow_other > "$base/fuse.conf"
mkdir -p /usr/local/lib/python3.12/dist-packages
[[ -f /etc/fuse.conf && -u /usr/bin/fusermount3 ]] || die 'authorized fusermount3 helper unavailable'
for dev in /dev/fuse /dev/net/tun; do [[ -c $dev ]] || die "device missing: $dev"; setfacl -m "u:$user:rw" "$dev"; done
if [[ $arch == x86_64 ]]; then
  [[ -c /dev/kvm ]] || die 'KVM unavailable'; setfacl -m "u:$user:rw" /dev/kvm
fi
# On Ubuntu grant userns only to the immutable executables for this job. Do
# not switch off AppArmor/userns restrictions globally; never run PR code as root.
launcher=/usr/local/libexec/iii/iii-jail
[[ ! -e $launcher && ! -L $launcher ]] || die 'unexpected preinstalled launcher'
install -D -m 0755 "$bundle/iii-jail" "$launcher"
if [[ -r /sys/module/apparmor/parameters/enabled && $(cat /sys/module/apparmor/parameters/enabled) == Y ]]; then
  for exe in "$launcher" "$base/adapter"; do
    profile="iii-r7-ci-${exe##*/}"
    printf 'abi <abi/4.0>,\ninclude <tunables/global>\nprofile %s %s flags=(unconfined) {\n  userns,\n}\n' "$profile" "$exe" > "$base/$profile"
    apparmor_parser -a "$base/$profile"
  done
fi
systemd-run --quiet --wait --collect --pipe --service-type=exec --unit="$unit" \
  -p 'Delegate=cpu memory pids' -p 'KillMode=control-group' -p 'RuntimeMaxSec=180s' \
  --setenv=R7_DISPOSABLE_GITHUB_ACTIONS=1 /usr/bin/unshare --mount --propagation private /bin/bash "$base/setup" --unit
