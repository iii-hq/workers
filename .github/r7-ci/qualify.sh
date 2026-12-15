#!/bin/bash
# Trusted base only. Candidate code never runs under this identity.
set -euo pipefail
plan() {
  case "$1:$2" in
    x86_64:live-folder|aarch64:live-folder) echo worker_vm::sealed_start::platform_tests::selected_managed_live_folder;;
    x86_64:exact-files) echo worker_vm::sealed_start::platform_tests::selected_managed_exact_files;;
    *) return 1;;
  esac
}
image_packages() {
  local packages=(ca-certificates curl git jq build-essential pkg-config libcap-ng-dev libssl-dev clang cmake python3 util-linux iproute2 musl-tools libnss-resolve)
  case "$1" in
    live-folder) packages+=(fuse3 libfuse3-dev python3-dev python3-venv python3-setuptools python3-wheel cython3 python3-attr python3-outcome python3-sortedcontainers python3-sniffio python3-idna);;
    exact-files) ;;
    *) return 1;;
  esac
  printf '%s\n' "${packages[@]}"
}
if [[ ${1:-} == --package-plan ]]; then [[ $# == 2 ]]; image_packages "$2"; exit; fi
if [[ ${1:-} == --plan ]]; then [[ $# == 3 ]]; plan "$2" "$3"; exit; fi
[[ $# == 4 && $EUID == 0 && ${R7_DISPOSABLE_GITHUB_ACTIONS:-} == 1 && $1 == "$(uname -m)" && $4 =~ ^[a-f0-9]{40}$ ]]
testname=$(plan "$1" "$2")
[[ $3 == /*/candidate && $(realpath -e -- "$3") == "$3" && -d $3/.git && ! -L $3/.git ]]
workspace=${3%/candidate}
src=$workspace/trusted/.github/r7-ci
[[ $(realpath -e -- "$src") == "$src" ]]
cd /
export PATH=/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive
base=/opt/r7-qualification
if [[ $0 == "$src/qualify.sh" ]]; then
  mkdir -m 0755 "$base"
  for f in qualify.sh diagnostics.sh build.sh accept.sh deps.sh transfer.py execute.py witness.py observations.py peer.c ns-reference.c python-requirements.txt; do install -m 0555 "$src/$f" "$base/$f"; done
  exec /bin/bash "$base/qualify.sh" "$@"
fi
[[ $0 == "$base/qualify.sh" ]]
# This copy belongs to the trusted base, not to the candidate or any unit.
source "$base/diagnostics.sh"
apt-get update -qq
apt-get install -y --no-install-recommends debootstrap acl apparmor-utils e2fsprogs ubuntu-keyring
r=$base/root
# A plain chroot into a host subdirectory is not a mount root. The publisher
# checks that / is a filesystem root and its project is a separate direct child.
mkdir -m 0755 "$r"
truncate -s 6G "$base/root.ext4"
mkfs.ext4 -q -F -m 0 "$base/root.ext4"
mount -o loop "$base/root.ext4" "$r"
[[ $(findmnt -n -o FSROOT --mountpoint "$r") == / ]]
mirror=https://archive.ubuntu.com/ubuntu
[[ $1 != aarch64 ]] || mirror=https://ports.ubuntu.com/ubuntu-ports
# debootstrap is not a full dependency solver. Its bootstrap transaction
# installs only the minimal OS and CA roots. Let apt select a consistent
# installation order (and providers for alternatives) for optional packages.
# These diagnostics run before candidate checkout data enters the image.
printf 'R7 image stage: authenticated minbase (%s)\n' "$1"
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
package_plan=$(image_packages "$2")
mapfile -t packages <<< "$package_plan"
printf 'R7 image stage: resolve and configure %s packages (%s)\n' "${#packages[@]}" "$2"
chroot "$r" /usr/bin/apt-get -o APT::Update::Error-Mode=any update
chroot "$r" /usr/bin/apt-get install -y --no-install-recommends "${packages[@]}"
chroot "$r" /usr/bin/apt-get check
audit=$(chroot "$r" /usr/bin/dpkg --audit)
if [[ -n $audit ]]; then printf '%s\n' 'R7 image has unconfigured packages' >&2; exit 1; fi
printf 'R7 image stage: package database clean\n'
stage=publisher-config
trap 'rc=$?; if (( rc != 0 )); then printf "R7 controller failed: phase=%s; status=%d\n" "$stage" "$rc" >&2; fi; exit "$rc"' EXIT
if [[ $2 == live-folder ]]; then echo user_allow_other > "$r/etc/fuse.conf"; fi
stage=identity-setup
n=27000
for u in r7deps r7build r7accept; do
  if id "$u" >/dev/null 2>&1; then exit 1; fi
  while getent passwd "$n" >/dev/null || getent group "$n" >/dev/null || chroot "$r" getent passwd "$n" >/dev/null || chroot "$r" getent group "$n" >/dev/null; do
    n=$((n + 1)); [[ $n -lt 28000 ]]
  done
  groupadd --gid "$n" "$u"
  useradd --no-create-home --uid "$n" --gid "$n" --shell /usr/sbin/nologin "$u"
  chroot "$r" /usr/sbin/groupadd --gid "$(id -g "$u")" "$u"
  chroot "$r" /usr/sbin/useradd --no-create-home --uid "$(id -u "$u")" --gid "$(id -g "$u")" --shell /usr/sbin/nologin "$u"
done
stage=prepare-paths
install -d -m 0700 -o r7deps -g r7deps "$base/deps"
install -d -m 0700 -o r7build -g r7build "$base/work" "$base/out"
mkdir -p "$r"/{work,out,source,infra/site,deps,run/r7,run/systemd/resolve,iii-note-project,iii-note-state,usr/local/libexec/iii,usr/local/lib/python3.12/dist-packages}
for f in build.sh accept.sh deps.sh execute.py witness.py observations.py peer.c ns-reference.c python-requirements.txt; do install -m 0555 "$base/$f" "$r/infra/$f"; done
find "$r" -xdev -type f -perm /6000 ! -path "$r/usr/bin/fusermount3" -exec chmod a-s {} +
# Only the host resolver's dedicated NSS socket, not a private-address HTTP
# exception, the system bus, or the runner's general /run.
stage=resolver-setup
resolver=/run/systemd/resolve/io.systemd.Resolve
[[ -S $resolver ]]
sed -i 's/^hosts:.*/hosts: files resolve/' "$r/etc/nsswitch.conf"
grep -qx 'hosts: files resolve' "$r/etc/nsswitch.conf"
unit_gone() {
  local until=$((SECONDS + 10))
  while [[ -e /sys/fs/cgroup/system.slice/$1.service ]]; do
    if (( SECONDS >= until )); then return 1; fi
    sleep 0.05
  done
}
common=(--quiet --wait --collect --service-type=exec -p "RootDirectory=$r" -p MountAPIVFS=yes -p PrivateIPC=yes -p KeyringMode=private -p TasksMax=2048 -p LimitCORE=0 -p KillMode=control-group -p TimeoutStopSec=5 -p PrivateTmp=yes -p ProtectHome=yes -p ProtectProc=invisible -p ProtectKernelTunables=yes -p ProtectKernelModules=yes -p StandardOutput=null -p StandardError=null)
# systemd 255 expands localhost and link-local only as standalone values.
# spell out their IPv4/IPv6 expansions when mixing them with other CIDRs.
build=( -p "BindReadOnlyPaths=$resolver:$resolver" -p 'IPAddressDeny=127.0.0.0/8 ::1/128 169.254.0.0/16 fe80::/64 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 fc00::/7' -p NoNewPrivileges=yes -p CapabilityBoundingSet= -p RestrictNamespaces=yes -p PrivateDevices=yes -p ProtectSystem=strict -p ProtectControlGroups=yes -p RestrictSUIDSGID=yes -p 'RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' )
prep=(-p RuntimeMaxSec=10min -p User=r7deps -p Group=r7deps -p "BindPaths=$base/deps:/deps" -p ReadWritePaths=/deps)
stage=peer
r7_unit peer systemd-run "${common[@]}" "${build[@]}" "${prep[@]}" --unit=r7-peer -p PrivateNetwork=yes /usr/bin/env -i HOME=/deps PATH=/usr/bin:/bin /bin/bash /infra/deps.sh peer
stage=peer-retirement
unit_gone r7-peer
install -m 0555 "$base/deps/peer" "$r/infra/peer"
# Capture the trusted, statically built fixture before any other producer runs.
install -m 0555 "$base/deps/ns-reference" "$base/ns-reference"
if [[ $2 == live-folder ]]; then
  stage=deps
  r7_unit deps systemd-run "${common[@]}" "${build[@]}" "${prep[@]}" --unit=r7-deps /usr/bin/env -i HOME=/deps PATH=/usr/bin:/bin /bin/bash /infra/deps.sh live-folder
  stage=deps-retirement
  unit_gone r7-deps
fi
stage=device-setup
accept_props=("${common[@]}" --unit=r7-accept -p PrivateNetwork=yes -p MemoryMax=6G -p 'Delegate=cpu memory pids' -p RuntimeMaxSec=180s)
devices=(/dev/net/tun)
[[ $1 != x86_64 ]] || devices+=(/dev/kvm)
if [[ $2 == live-folder ]]; then
  devices+=(/dev/fuse)
  accept_props+=(-p "BindReadOnlyPaths=$base/deps/site:/infra/site")
fi
for dev in "${devices[@]}"; do
  [[ -c $dev ]]; setfacl -m u:r7accept:rw "$dev"; accept_props+=(-p "BindPaths=$dev")
done
stage=profile-setup
aa=inactive
if [[ -e /sys/module/apparmor/parameters/enabled ]]; then
  setting=$(cat /sys/module/apparmor/parameters/enabled)
  case $setting in Y) aa=active;; N) :;; *) exit 1;; esac
fi
if [[ $aa == active ]]; then
  for path in /usr/local/libexec/iii/iii-jail /infra/adapter; do
    printf 'abi <abi/4.0>,\ninclude <tunables/global>\nprofile r7-%s %s%s flags=(unconfined) {\n userns,\n}\n' "${path##*/}" "$r" "$path" > "$base/profile"; apparmor_parser -a "$base/profile"
  done
fi
r7_reference_inventory "$aa" /sys/kernel/security/apparmor/profiles
accept_command=("${accept_props[@]}" /usr/bin/unshare --mount --propagation private /bin/bash /infra/accept.sh "$2" "$testname" "$(id -u r7accept)" "$(id -g r7accept)")
# No candidate build or artifact exists yet. Use the ordinary immutable paths
# in this fresh image; no alternate attachment, permission or exec override.
stage=reference-install
ref_paths=("$r/infra/harness" "$r/infra/adapter")
[[ $1 != aarch64 ]] || ref_paths+=("$r/usr/local/libexec/iii/iii-jail")
for dest in "${ref_paths[@]}"; do
  [[ ! -e $dest && ! -L $dest ]]; install -m 0555 "$base/ns-reference" "$dest"
done
proof=$r/infra/ns-reference.result
records=("$proof" "$proof.entry" "$proof.boot")
for record in "${records[@]}"; do
  [[ ! -e $record && ! -L $record ]]; install -o r7accept -g r7accept -m 0200 /dev/null "$record"
done
stage=reference
reference_status=0
systemd-run "${accept_command[@]}" reference "$aa" || reference_status=$?
stage=reference-retirement
unit_gone r7-accept
printf 'R7 reference adapter execs: entry=%s; boot=%s\n' "$(r7_reference_exec_label "$proof.entry")" "$(r7_reference_exec_label "$proof.boot")"
reference_rc=0
r7_reference_result "$reference_status" "$aa" "$proof" || reference_rc=$?
rm -- "${records[@]}" "${ref_paths[@]}"
stage=build
r7_unit build systemd-run "${common[@]}" "${build[@]}" --unit=r7-build -p RuntimeMaxSec=40min -p User=r7build -p Group=r7build -p "BindReadOnlyPaths=$3/.git:/source" -p "BindPaths=$base/work:/work $base/out:/out" -p 'ReadWritePaths=/work /out' /usr/bin/env -i HOME=/work PATH=/usr/bin:/bin /bin/bash /infra/build.sh "$1" "$4" "$testname"
stage=build-retirement
unit_gone r7-build
stage=artifact-import
/usr/bin/python3 -IS "$base/transfer.py"
stage=accept
accept_rc=0
r7_unit accept systemd-run "${accept_command[@]}" || accept_rc=$?
stage=accept-retirement
unit_gone r7-accept
stage=image-unmount
umount "$r"
# The reference never substitutes for the real case; preserve failures from either.
if (( accept_rc != 0 )); then stage=accept; exit "$accept_rc"; fi
stage=reference-result
exit "$reference_rc"
