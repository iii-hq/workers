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
  for f in qualify.sh build.sh accept.sh deps.sh transfer.py execute.py witness.py observations.py peer.c python-requirements.txt; do install -m 0555 "$src/$f" "$base/$f"; done
  exec /bin/bash "$base/qualify.sh" "$@"
fi
[[ $0 == "$base/qualify.sh" ]]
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
packages=ca-certificates,curl,git,jq,build-essential,pkg-config,libcap-ng-dev,libssl-dev,clang,cmake,python3,util-linux,iproute2,musl-tools,libnss-resolve
if [[ $2 == live-folder ]]; then packages+=,fuse3,libfuse3-dev,python3-dev,python3-venv,python3-setuptools,python3-wheel,cython3,python3-attr,python3-outcome,python3-sortedcontainers,python3-sniffio,python3-idna; fi
debootstrap --force-check-gpg --variant=minbase --components=main,universe --include="$packages" noble "$r" "$mirror"
if [[ $2 == live-folder ]]; then echo user_allow_other > "$r/etc/fuse.conf"; fi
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
install -d -m 0700 -o r7deps -g r7deps "$base/deps"
install -d -m 0700 -o r7build -g r7build "$base/work" "$base/out"
mkdir -p "$r"/{work,out,source,infra/site,deps,run/r7,run/systemd/resolve,iii-note-project,iii-note-state,usr/local/libexec/iii,usr/local/lib/python3.12/dist-packages}
for f in build.sh accept.sh deps.sh execute.py witness.py observations.py peer.c python-requirements.txt; do install -m 0555 "$base/$f" "$r/infra/$f"; done
find "$r" -xdev -type f -perm /6000 ! -path "$r/usr/bin/fusermount3" -exec chmod a-s {} +
# Only the host resolver's dedicated NSS socket, not a private-address HTTP
# exception, the system bus, or the runner's general /run.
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
build=( -p "BindReadOnlyPaths=$resolver:$resolver" -p 'IPAddressDeny=localhost link-local 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 fc00::/7' -p NoNewPrivileges=yes -p CapabilityBoundingSet= -p RestrictNamespaces=yes -p PrivateDevices=yes -p ProtectSystem=strict -p ProtectControlGroups=yes -p RestrictSUIDSGID=yes -p 'RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' )
prep=(-p RuntimeMaxSec=10min -p User=r7deps -p Group=r7deps -p "BindPaths=$base/deps:/deps" -p ReadWritePaths=/deps)
systemd-run "${common[@]}" "${build[@]}" "${prep[@]}" --unit=r7-peer -p PrivateNetwork=yes /usr/bin/env -i HOME=/deps PATH=/usr/bin:/bin /bin/bash /infra/deps.sh peer
unit_gone r7-peer
install -m 0555 "$base/deps/peer" "$r/infra/peer"
if [[ $2 == live-folder ]]; then
  systemd-run "${common[@]}" "${build[@]}" "${prep[@]}" --unit=r7-deps /usr/bin/env -i HOME=/deps PATH=/usr/bin:/bin /bin/bash /infra/deps.sh live-folder
  unit_gone r7-deps
fi
systemd-run "${common[@]}" "${build[@]}" --unit=r7-build -p RuntimeMaxSec=40min -p User=r7build -p Group=r7build -p "BindReadOnlyPaths=$3/.git:/source" -p "BindPaths=$base/work:/work $base/out:/out" -p 'ReadWritePaths=/work /out' /usr/bin/env -i HOME=/work PATH=/usr/bin:/bin /bin/bash /infra/build.sh "$1" "$4" "$testname"
unit_gone r7-build
/usr/bin/python3 -IS "$base/transfer.py"
devices=(/dev/net/tun)
[[ $1 != x86_64 ]] || devices+=(/dev/kvm)
if [[ $2 == live-folder ]]; then
  devices+=(/dev/fuse)
  common+=(-p "BindReadOnlyPaths=$base/deps/site:/infra/site")
fi
for dev in "${devices[@]}"; do
  [[ -c $dev ]]; setfacl -m u:r7accept:rw "$dev"; common+=(-p "BindPaths=$dev")
done
if [[ $(cat /sys/module/apparmor/parameters/enabled) == Y ]]; then
  for path in /usr/local/libexec/iii/iii-jail /infra/adapter; do
    printf 'abi <abi/4.0>,\ninclude <tunables/global>\nprofile r7-%s %s%s flags=(unconfined) {\n userns,\n}\n' "${path##*/}" "$r" "$path" > "$base/profile"; apparmor_parser -a "$base/profile"
  done
fi
systemd-run "${common[@]}" --unit=r7-accept -p PrivateNetwork=yes -p MemoryMax=6G -p 'Delegate=cpu memory pids' -p RuntimeMaxSec=180s /usr/bin/unshare --mount --propagation private /bin/bash /infra/accept.sh "$2" "$testname" "$(id -u r7accept)" "$(id -g r7accept)"
unit_gone r7-accept
umount "$r"
