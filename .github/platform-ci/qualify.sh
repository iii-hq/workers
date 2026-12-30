#!/bin/bash
# Trusted base only. Candidate code never runs under this identity.
# usage: qualify.sh reference|candidate <arch> <scenario> <workspace> <base sha> <head sha>
# One disposable VM per job. Exclusivity is per VM: every check stops the job
# at once, nothing is unloaded or retried, and GitHub deletes the VM last.
set -euo pipefail
shopt -s inherit_errexit
# The groups lane (aarch64 only): ptaccept keeps one extra group, ptextra,
# which the jail launcher must drop through the image's setuid newgidmap and
# ptaccept's /etc/subgid range. Every other lane runs with --clear-groups.
groups_lane=exact-ro
plan() {
  case "$1:$2" in
    x86_64:exact-files) echo worker_vm::sealed_start::platform_tests::selected_managed_exact_files;;
    # Exact files on the jail: A and B read-only, or A read-only and B read-write.
    aarch64:exact-ro) echo worker_vm::sealed_start::platform_tests::selected_managed_exact_ro;;
    aarch64:exact-rw) echo worker_vm::sealed_start::platform_tests::selected_managed_exact_rw;;
    # Host folders and exact files, on both boundaries (witness.py): a whole
    # RO tree, a whole RW tree with a host move-out, a big file, 5000 exact
    # files, 40 folders, and RO and RW folders with exact files in one run.
    x86_64:tree-ro|aarch64:tree-ro) echo worker_vm::sealed_start::platform_tests::selected_managed_tree_ro;;
    x86_64:tree-rw|aarch64:tree-rw) echo worker_vm::sealed_start::platform_tests::selected_managed_tree_rw;;
    x86_64:big-file|aarch64:big-file) echo worker_vm::sealed_start::platform_tests::selected_managed_big_file;;
    x86_64:many-files|aarch64:many-files) echo worker_vm::sealed_start::platform_tests::selected_managed_many_files;;
    x86_64:many-folders|aarch64:many-folders) echo worker_vm::sealed_start::platform_tests::selected_managed_many_folders;;
    x86_64:mixed|aarch64:mixed) echo worker_vm::sealed_start::platform_tests::selected_managed_mixed;;
    # The exact-ro run on an image that worker::build made in a jail (no
    # KVM), from the host's busybox-static as an offline base image.
    aarch64:jail-build) echo worker_vm::sealed_start::platform_tests::selected_managed_jail_build;;
    *) return 1;;
  esac
}
# One package set for every lane: the product serves FUSE itself (the jail
# opens /dev/fuse; the VM's views go through the guest kernel), so no fuse3.
# busybox-static is the jail-build lane's base image (no network there).
# The groups lane also gets uidmap, for its setuid newgidmap.
image_packages() {
  local packages=(ca-certificates curl git jq build-essential pkg-config libcap-ng-dev libssl-dev clang cmake python3 util-linux iproute2 musl-tools libnss-resolve busybox-static)
  case "$1" in
    exact-files|exact-ro|exact-rw|tree-ro|tree-rw|big-file|many-files|many-folders|mixed|jail-build) ;;
    *) return 1;;
  esac
  [[ $1 != "$groups_lane" ]] || packages+=(uidmap)
  printf '%s\n' "${packages[@]}"
}
if [[ ${1:-} == --package-plan ]]; then [[ $# == 2 ]]; image_packages "$2"; exit; fi
if [[ ${1:-} == --plan ]]; then [[ $# == 3 ]]; plan "$2" "$3"; exit; fi
[[ $# == 6 && $EUID == 0 && ${PT_DISPOSABLE_GITHUB_ACTIONS:-} == 1 && ( $1 == reference || $1 == candidate ) && $2 == "$(uname -m)" ]]
[[ $5 =~ ^[a-f0-9]{40}$ && $6 =~ ^[a-f0-9]{40}$ && $5 != "$6" ]]
role=$1 arch=$2 scenario=$3 workspace=$4 base_sha=$5 head_sha=$6
testname=$(plan "$arch" "$scenario")
[[ $workspace == /* && $(realpath -e -- "$workspace") == "$workspace" ]]
trusted=$workspace/trusted
# The reference job builds the base launcher from the trusted tree; only the
# candidate job reads the head, and only as build input.
source_tree=$trusted build_sha=$base_sha
if [[ $role == candidate ]]; then source_tree=$workspace/candidate build_sha=$head_sha; fi
for tree in "$trusted" "$source_tree"; do
  [[ $(realpath -e -- "$tree") == "$tree" && -d $tree/.git && ! -L $tree/.git ]]
done
src=$trusted/.github/platform-ci
[[ $(realpath -e -- "$src") == "$src" ]]
cd /
export PATH=/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive
base=/opt/pt-qualification
if [[ $0 == "$src/qualify.sh" ]]; then
  # GitHub's runner images make /opt 0777 (chmod -R 777 /opt). The door's
  # root step reads key.pub below $base only when root owns every folder
  # above it without group or other write (pt_root_chain).
  chmod go-w /opt
  mkdir -m 0755 "$base"
  for f in qualify.sh diagnostics.sh grant.sh build.sh accept.sh deps.sh transfer.py execute.py witness.py observations.py peer.c ns-reference.c; do install -m 0555 "$src/$f" "$base/$f"; done
  exec /bin/bash "$base/qualify.sh" "$@"
fi
[[ $0 == "$base/qualify.sh" ]]
# These copies belong to the trusted base, not to the candidate or any unit.
source "$base/diagnostics.sh"
source "$base/grant.sh"
stage=tighten
# A fixed label only: the stage that did not finish and its status.
# shellcheck disable=SC2154 # rc is set inside the trap
trap 'rc=$?; if (( rc != 0 )); then printf "Platform controller failed: phase=%s; status=%d\n" "$stage" "$rc" >&2; fi; exit "$rc"' EXIT
pt_tighten
# The reference expects what the base product's root step installs, read
# from the base tree like the scripts above: the signed door when the base
# has crates/iii-door/EPOCH, else the v1 launcher copies. Set in both roles,
# so no inherited value is ever used.
stage=base-copies
base_kind=v1 pt_base_copies='' pt_kind=''
if [[ -f $trusted/sandbox-libkrun/crates/iii-door/EPOCH && ! -L $trusted/sandbox-libkrun/crates/iii-door/EPOCH ]]; then base_kind=door; fi
if [[ $base_kind == v1 ]]; then pt_base_copies=$(pt_product_names "$trusted/sandbox-libkrun/crates/iii-init/src/jail/install.rs"); fi
stage=host-packages
apt-get update -qq
apt-get install -y --no-install-recommends debootstrap acl apparmor-utils e2fsprogs ubuntu-keyring
r=$base/root
# A plain chroot into a host subdirectory is not a mount root: the image is
# its own filesystem, which also holds the host folders (/srv) of a run.
stage=image-bootstrap
mkdir -m 0755 "$r"
truncate -s 6G "$base/root.ext4"
mkfs.ext4 -q -F -m 0 "$base/root.ext4"
mount -o loop "$base/root.ext4" "$r"
[[ $(findmnt -n -o FSROOT --mountpoint "$r") == / ]]
mirror=https://archive.ubuntu.com/ubuntu
[[ $arch != aarch64 ]] || mirror=https://ports.ubuntu.com/ubuntu-ports
# debootstrap is not a full dependency solver. Its bootstrap transaction
# installs only the minimal OS and CA roots. Let apt select a consistent
# installation order (and providers for alternatives) for optional packages.
# These diagnostics run before candidate checkout data enters the image.
printf 'Platform image stage: authenticated minbase (%s)\n' "$arch"
if ! debootstrap --force-check-gpg --variant=minbase --components=main --include=ca-certificates noble "$r" "$mirror"; then
  if [[ -f $r/debootstrap/debootstrap.log ]]; then
    grep -E '^(dpkg: (error|warning)|E: |Errors were encountered while processing:)' "$r/debootstrap/debootstrap.log" | tail -15 >&2 || :
  fi
  exit 1
fi
# All APT input below comes from trusted constants and the signed base. No
# daemons from package maintainer scripts should start on the disposable host.
printf '#!/bin/sh\nexit 101\n' > "$r/usr/sbin/policy-rc.d"
chmod 0755 "$r/usr/sbin/policy-rc.d"
printf 'deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] %s noble main universe\n' "$mirror" > "$r/etc/apt/sources.list"
package_plan=$(image_packages "$scenario")
mapfile -t packages <<< "$package_plan"
printf 'Platform image stage: resolve and configure %s packages (%s)\n' "${#packages[@]}" "$scenario"
chroot "$r" /usr/bin/apt-get -o APT::Update::Error-Mode=any update
chroot "$r" /usr/bin/apt-get install -y --no-install-recommends "${packages[@]}"
chroot "$r" /usr/bin/apt-get check
audit=$(chroot "$r" /usr/bin/dpkg --audit)
if [[ -n $audit ]]; then printf '%s\n' 'Platform image has unconfigured packages' >&2; exit 1; fi
# The .deb cache is not needed in the image: big-file adds 1.25 GiB to its 6G.
chroot "$r" /usr/bin/apt-get clean
printf 'Platform image stage: package database clean\n'
stage=identity-setup
n=27000
for u in ptdeps ptbuild ptaccept; do
  if id "$u" >/dev/null 2>&1; then exit 1; fi
  while getent passwd "$n" >/dev/null || getent group "$n" >/dev/null || chroot "$r" getent passwd "$n" >/dev/null || chroot "$r" getent group "$n" >/dev/null; do
    n=$((n + 1)); [[ $n -lt 28000 ]]
  done
  groupadd --gid "$n" "$u"
  useradd --no-create-home --uid "$n" --gid "$n" --shell /usr/sbin/nologin "$u"
  chroot "$r" /usr/sbin/groupadd --gid "$(id -g "$u")" "$u"
  chroot "$r" /usr/sbin/useradd --no-create-home --uid "$(id -u "$u")" --gid "$(id -g "$u")" --shell /usr/sbin/nologin "$u"
done
if [[ $scenario == "$groups_lane" ]]; then
  # No member: units with User=ptaccept (F's controls) keep only its own group.
  while getent group "$n" >/dev/null || chroot "$r" getent group "$n" >/dev/null; do
    n=$((n + 1)); [[ $n -lt 28000 ]]
  done
  if getent group ptextra >/dev/null; then exit 1; fi
  groupadd --gid "$n" ptextra
  chroot "$r" /usr/sbin/groupadd --gid "$n" ptextra
  # One subgid range for ptaccept, past every range useradd made.
  [[ -e $r/etc/subgid ]] || install -m 0644 /dev/null "$r/etc/subgid"
  sed -i '/^ptaccept:/d' "$r/etc/subgid"
  start=$(awk -F: '$2 ~ /^[0-9]+$/ && $3 ~ /^[0-9]+$/ && $2 + $3 > e { e = $2 + $3 } END { print (e > 100000 ? e : 100000) }' "$r/etc/subgid")
  printf 'ptaccept:%s:65536\n' "$start" >> "$r/etc/subgid"
fi
stage=prepare-paths
install -d -m 0700 -o ptdeps -g ptdeps "$base/deps"
install -d -m 0700 -o ptbuild -g ptbuild "$base/work" "$base/out"
# The host adapter folder: the product root step runs <adapter folder>/iii-jail.
install -d -m 0755 "$base/adapter"
mkdir -p "$r"/{work,out,source,infra,deps,run/pt,run/systemd/resolve,srv,usr/local/libexec/iii}
for f in build.sh accept.sh deps.sh execute.py witness.py observations.py peer.c ns-reference.c; do install -m 0555 "$base/$f" "$r/infra/$f"; done
# Empty mount points only. Units bind F, or the product-installed files at
# the same paths; the image itself never holds a launcher or a door. The
# paths of the other kind of root step go after the import (product-kind).
jail=/usr/local/libexec/iii/iii-jail vmm=/usr/local/libexec/iii/iii-sealed-vmm neutral=/infra/ns-reference
door=/usr/local/libexec/iii/iii-door trust=/usr/local/libexec/iii/iii-door.trust
mounts=("$r$jail" "$r$vmm" "$r$door" "$r$trust")
[[ $role == candidate ]] || mounts+=("$r/infra/adapter" "$r/infra/iii-jail")
for f in "${mounts[@]}"; do install -m 0444 /dev/null "$f"; done
if [[ $scenario == "$groups_lane" ]]; then
  # The one set-ID file the groups lane keeps, and only as setuid root.
  [[ $(stat -c '%U:%G %a %F' "$r/usr/bin/newgidmap") == 'root:root 4755 regular file' ]]
  find "$r" -xdev -type f -perm /6000 ! -path "$r/usr/bin/newgidmap" -exec chmod a-s {} +
  [[ $(find "$r" -xdev -type f -perm /6000) == "$r/usr/bin/newgidmap" ]]
  # Printed facts, not inference: the package, the range and the helper.
  # Each is read into a variable first, so a failed read stops the job.
  # shellcheck disable=SC2016 # a dpkg-query format, not a shell expansion
  uidmap_state=$(chroot "$r" /usr/bin/dpkg-query -W -f='${db:Status-Abbrev}' uidmap)
  [[ $uidmap_state == 'ii ' ]]
  uidmap_status=$(chroot "$r" /usr/bin/dpkg -s uidmap)
  subgid_line=$(grep '^ptaccept:' "$r/etc/subgid")
  [[ $subgid_line =~ ^ptaccept:[1-9][0-9]*:65536$ ]]
  extra_gid=$(chroot "$r" getent group ptextra | cut -d: -f3)
  [[ $extra_gid =~ ^[1-9][0-9]*$ ]]
  helper_mode=$(stat -c '%U:%G %a' "$r/usr/bin/newgidmap")
  [[ $helper_mode == 'root:root 4755' ]]
  printf '%s\n' "$uidmap_status" | sed 's/^/Platform groups lane: /'
  printf 'Platform groups lane: subgid %s\n' "$subgid_line"
  printf 'Platform groups lane: ptextra gid %s; /usr/bin/newgidmap %s\n' "$extra_gid" "$helper_mode"
else
  find "$r" -xdev -type f -perm /6000 -exec chmod a-s {} +
fi
# Only the host resolver's dedicated NSS socket, not a private-address HTTP
# exception, the system bus, or the runner's general /run.
stage='resolver-setup'
resolver=/run/systemd/resolve/io.systemd.Resolve
[[ -S $resolver ]]
sed -i 's/^hosts:.*/hosts: files resolve/' "$r/etc/nsswitch.conf"
grep -qx 'hosts: files resolve' "$r/etc/nsswitch.conf"
# Gone: no cgroup, and systemd has unloaded the transient unit.
unit_gone() {
  local until=$((SECONDS + 10))
  while [[ -e /sys/fs/cgroup/system.slice/$1.service || -e /run/systemd/transient/$1.service ]]; do
    if (( SECONDS >= until )); then return 1; fi
    sleep 0.05
  done
}
common=(--quiet --wait --collect --service-type=exec -p "RootDirectory=$r" -p MountAPIVFS=yes -p PrivateIPC=yes -p KeyringMode=private -p TasksMax=2048 -p LimitCORE=0 -p KillMode=control-group -p TimeoutStopSec=5 -p PrivateTmp=yes -p ProtectHome=yes -p ProtectProc=invisible -p ProtectKernelTunables=yes -p ProtectKernelModules=yes -p StandardOutput=null -p StandardError=null)
# systemd 255 expands localhost and link-local only as standalone values.
# spell out their IPv4/IPv6 expansions when mixing them with other CIDRs.
build=( -p "BindReadOnlyPaths=$resolver:$resolver" -p 'IPAddressDeny=127.0.0.0/8 ::1/128 169.254.0.0/16 fe80::/64 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 fc00::/7' -p NoNewPrivileges=yes -p CapabilityBoundingSet= -p RestrictNamespaces=yes -p PrivateDevices=yes -p ProtectSystem=strict -p ProtectControlGroups=yes -p RestrictSUIDSGID=yes -p 'RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' )
prep=(-p RuntimeMaxSec=10min -p User=ptdeps -p Group=ptdeps -p "BindPaths=$base/deps:/deps" -p ReadWritePaths=/deps)
stage=peer
pt_unit peer systemd-run "${common[@]}" "${build[@]}" "${prep[@]}" --unit=pt-peer -p PrivateNetwork=yes /usr/bin/env -i HOME=/deps PATH=/usr/bin:/bin /bin/bash /infra/deps.sh peer
stage=peer-retirement
unit_gone pt-peer
install -m 0555 "$base/deps/peer" "$r/infra/peer"
# Capture the trusted, statically built fixture F before any other producer runs.
install -m 0555 "$base/deps/ns-reference" "$base/ns-reference"
install -m 0555 "$base/deps/ns-reference" "$r$neutral"
stage=device-setup
# The verifier's deadline is 120 s, or 300 s for big-file, many-files and jail-build,
# after the host folders exist. The manager raises its own soft file limit
# for the exact files (two descriptors each).
accept_props=("${common[@]}" --unit=pt-accept -p PrivateNetwork=yes -p MemoryMax=6G -p 'Delegate=cpu memory pids' -p RuntimeMaxSec=420s -p LimitNOFILE=1024:524288)
# The signed door refuses a process under any seccomp filter (its first
# entry check, Seccomp: 0). Two common settings install one (systemd 255
# exec-invoke.c): ProtectKernelModules= (the module calls) and, on x86_64,
# ProtectKernelTunables= (one legacy call the kernel removed in 5.5). This unit
# turns both off and keeps the module part without a filter: no
# CAP_SYS_MODULE in the bounding set and no /usr/lib/modules. accept.sh checks
# Seccomp: 0 first.
accept_props+=(-p ProtectKernelModules=no -p ProtectKernelTunables=no -p 'CapabilityBoundingSet=~CAP_SYS_MODULE' -p 'InaccessiblePaths=-/usr/lib/modules')
# The jail (every arch but x86_64) mounts a fresh procfs in its PID namespace,
# as NC7c's probe does: the kernel refuses that under the overmounts of
# ProtectKernelTunables= (off above) and ProtectProc=. The VMM mounts no procfs.
[[ $arch == x86_64 ]] || accept_props+=(-p ProtectProc=default)
devices=(/dev/net/tun)
[[ $arch != x86_64 ]] || devices+=(/dev/kvm)
# The jail serves its folder and exact-file views on /dev/fuse. The VM's
# views go through the guest kernel instead.
[[ $arch == x86_64 ]] || devices+=(/dev/fuse)
device_props=()
for dev in "${devices[@]}"; do
  [[ -c $dev ]]; setfacl -m u:ptaccept:rw "$dev"; device_props+=(-p "BindPaths=$dev")
done
accept_props+=("${device_props[@]}")
# Controls: the same image root, devices and network as the acceptance unit,
# as ptaccept, with no-new-privileges set before the exec under test. F
# requires empty capability sets, as setpriv gives the acceptance run. systemd
# keeps CAP_SYS_ADMIN and CAP_SETPCAP inheritable in a User= unit with seccomp
# settings unless the bounding set lacks them, so the bounding set is empty.
control_props=("${common[@]}" --unit=pt-control -p PrivateNetwork=yes -p RuntimeMaxSec=30s -p User=ptaccept -p Group=ptaccept -p NoNewPrivileges=yes -p CapabilityBoundingSet= "${device_props[@]}")
stage=build
build_args=(launcher "$arch" "$build_sha")
[[ $role == reference ]] || build_args=(full "$arch" "$build_sha" "$testname")
pt_unit build systemd-run "${common[@]}" "${build[@]}" --unit=pt-build -p RuntimeMaxSec=40min -p User=ptbuild -p Group=ptbuild -p "BindReadOnlyPaths=$source_tree/.git:/source" -p "BindPaths=$base/work:/work $base/out:/out" -p 'ReadWritePaths=/work /out' /usr/bin/env -i HOME=/work PATH=/usr/bin:/bin /bin/bash /infra/build.sh "${build_args[@]}"
stage='build-retirement'
unit_gone pt-build
stage=artifact-import
/usr/bin/python3 -IS "$base/transfer.py" "$role"
chmod 0555 "$base/adapter"
# The root step of this job: the door when its build made one. The reference
# builds the base tree, so it must match base_kind; a door base takes only a
# door head (no way back to the v1 copies).
stage=product-kind
pt_kind=v1
if [[ -e $base/adapter/iii-door || -L $base/adapter/iii-door ]]; then pt_kind=door; fi
if [[ $role == reference ]]; then [[ $pt_kind == "$base_kind" ]]; fi
if [[ $base_kind == door ]]; then [[ $pt_kind == door ]]; fi
printf 'Platform root step: %s (%s)\n' "$pt_kind" "$role"
if [[ $pt_kind == door ]]; then
  # The adapter refuses a host with a v1 path: the image has none.
  rm -- "$r$jail" "$r$vmm"
  # The job's own key, which only this host's door trusts, and the candidate's
  # signatures beside its binaries in the image (the adapter and the harness
  # look in their own folder, /infra). A release adapter has no other way.
  stage='door-signatures'
  epoch=$(< "$base/EPOCH")
  [[ $epoch =~ ^[1-9][0-9]{0,9}$ ]]
  pt_door_key "$base/door-key"
  # The folders the door checks before it reads or writes: a bad one stops
  # here, at a named stage, not in the root-step unit (its stderr is null).
  pt_root_chain "$base/door-key"
  pt_root_chain /usr/local/libexec
  pt_root_chain /etc/apparmor.d
  if [[ $role == candidate ]]; then
    pt_door_sign "$base/door-key" "$base/adapter/iii-jail" jail "$arch" "$epoch" "$r/infra/iii-jail.iii-sig"
    if [[ $arch == x86_64 ]]; then
      pt_door_sign "$base/door-key" "$base/adapter/adapter" vmm "$arch" "$epoch" "$r/infra/sandbox-libkrun.iii-sig"
    fi
  fi
  # The root step (UID 0) gets only the public half.
  rm -- "$base/door-key/key.pem"
  rm -f -- "$base/door-key/message" "$base/door-key/signature"
  [[ ! -e $base/door-key/key.pem ]]
else
  rm -- "$r$door" "$r$trust"
fi
# Steps 2-7 of the grant (grant.sh). S0 is taken after every host package
# and before the first control, so the only change after it is the root step.
# S2 after the last unit must equal S1.
stage=snapshot-before
pt_snapshot "$base/s0"
stage=controls-before
pt_control NC1 denied "$neutral" jail unconfined
if [[ $pt_kind == door ]]; then
  pt_control NC2 denied "$door" jail unconfined
  pt_control NC2v denied "$door" vmm unconfined
else
  pt_control NC2 denied "$jail" jail unconfined
  pt_control NC2v denied "$vmm" vmm unconfined
  [[ $role == candidate ]] || pt_jail_probe NC7a refused /infra/iii-jail "$base/adapter/iii-jail"
fi
stage=baseline
# Timers start trusted host units on their own; stop them so that the scans
# against this baseline see only what the job starts.
systemctl stop '*.timer'
pt_baseline "$base/b0"
stage=root-step
pt_root_step
stage=root-step-survivors
pt_nothing_new 'after the root step' "$base/b0"
stage=effects
pt_snapshot "$base/s1"
pt_effects "$role" "$base/s0" "$base/s1"
stage=effects-control
pt_namespace_control "$role" "$base/s0" "$base/s1"
stage=controls-after
if [[ $pt_kind == door ]]; then
  # One profile at the door's path, for the payloads of both roles.
  pt_control PC3 granted "$door" jail iii-door
  pt_control NC4 denied "$neutral" jail unconfined
  pt_control NC5 no-grant "$neutral" jail iii-door change-onexec
  pt_control PC3v granted "$door" vmm iii-door
else
  pt_control PC3 granted "$jail" jail iii-jail
  pt_control NC4 denied "$neutral" jail unconfined
  pt_control NC5 no-grant "$neutral" jail iii-jail change-onexec
fi
# The VMM path has a grant only when the root step under test installs it.
installed=" $(pt_expected_names "$role") "
if [[ $installed == *' iii-sealed-vmm '* ]]; then
  pt_control PC3v granted "$vmm" vmm iii-sealed-vmm
elif [[ $pt_kind == v1 ]]; then
  pt_control NC2w denied "$vmm" vmm unconfined
fi
if [[ $role == reference ]]; then
  if [[ $pt_kind == v1 ]]; then
    pt_jail_probe NC7b refused /infra/iii-jail "$base/adapter/iii-jail"
    pt_jail_probe NC7c works "$jail" "$jail"
  fi
  # Trusted evidence that the adapter path itself has no grant (the KVM gap).
  [[ $arch != x86_64 ]] || pt_control NC8 denied /infra/adapter vmm unconfined
fi
pt_survivor_control
if [[ $role == candidate ]]; then
  # Exactly one acceptance run, with the product-installed files at their paths.
  stage=accept
  if [[ $pt_kind == door ]]; then
    accept_props+=(-p "BindReadOnlyPaths=$door $trust")
  else
    accept_props+=(-p "BindReadOnlyPaths=$jail $vmm")
  fi
  accept_command=("${accept_props[@]}" /usr/bin/unshare --mount --propagation private /bin/bash /infra/accept.sh "$scenario" "$testname" "$(id -u ptaccept)" "$(id -g ptaccept)")
  # The verifier's failure summary and panic lines (fds 3 and 4 of
  # execute.py only, see accept.sh). Printed only for a failed run.
  for f in "$r/infra/accept.detail" "$r/infra/accept.panic"; do
    [[ ! -e $f && ! -L $f ]]
    install -m 0600 -o root -g root /dev/null "$f"
  done
  accept_status=0
  pt_unit accept systemd-run "${accept_command[@]}" || accept_status=$?
  if (( accept_status != 0 )); then
    pt_accept_detail "$r/infra/accept.detail" "$accept_status" >&2
    pt_accept_panic "$r/infra/accept.panic" >&2
    exit "$accept_status"
  fi
  stage=accept-retirement
  unit_gone pt-accept
  rm -- "$r/infra/accept.detail" "$r/infra/accept.panic"
fi
stage=survivors
ids=()
for u in ptaccept ptbuild ptdeps; do ids+=("$(id -u "$u")"); done
pt_no_survivors 'after the last unit' "${ids[@]}"
pt_nothing_new 'after the last unit' "$base/b0"
stage=effects-after
pt_snapshot "$base/s2"
pt_effects_same "$base/s1" "$base/s2"
stage=end
printf 'Platform %s passed: %s on %s.\n' "$role" "$scenario" "$arch"
