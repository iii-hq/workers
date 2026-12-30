#!/bin/bash
# Trusted base only, sourced by qualify.sh as root. The product root step is
# the only grant. Every check below fails the job at once; nothing is unloaded,
# removed or retried. GitHub deletes the VM after the job (last cleanup).
# Globals from qualify.sh: base, r, control_props, unit_gone, pt_kind. Set
# here: pt_launcher, pt_hashes (by pt_effects).
# shellcheck disable=SC2154

# The product's root step, per job (pt_kind, set by qualify.sh in both
# roles): `v1` runs `<adapter folder>/iii-jail install` (launcher copies);
# `door` runs `<adapter folder>/iii-door install --trust-key <the job's key>`
# (the signed door, design section 12).
#
# Reviewed constants: the profile names, files and texts that one root step
# may add. A v1 reference expects what the base product installs
# (pt_base_copies, set by qualify.sh from the base tree); a v1 candidate may
# install the jail and the VMM helper (same launcher bytes, two paths and
# profiles). A door installs one profile, iii-door.
pt_expected_names() {
  case ${pt_kind:?}:$1 in
    v1:reference) [[ -n ${pt_base_copies:-} ]] && echo "$pt_base_copies";;
    v1:candidate) echo iii-jail iii-sealed-vmm;;
    door:reference|door:candidate) echo iii-door;;
    *) return 1;;
  esac
}

# The copies the base product's root step installs: the `name:` of each
# entry of `COPIES` in its jail/install.rs, in order. Each name must have a
# reviewed text, appear once, and the count must match the array length. A
# `cfg` in the list stops the job: the set must be the same on every arch.
# usage: pt_product_names <install.rs>
pt_product_names() {
  local head='^pub const COPIES: \[InstalledCopy; ([1-9][0-9]*)\] = \[$'
  local entry='^ +name: "([a-z0-9-]+)",$'
  local line n='' closed=no name names=() seen=' '
  [[ $(realpath -e -- "$1") == "$1" && -f $1 ]] || return 1
  while IFS= read -r line; do
    if [[ -z $n ]]; then
      if [[ $line =~ $head ]]; then n=${BASH_REMATCH[1]}; fi
      continue
    fi
    if [[ $line == '];' ]]; then closed=yes; break; fi
    if [[ $line == *cfg* ]]; then return 1; fi
    if [[ $line =~ $entry ]]; then names+=("${BASH_REMATCH[1]}"); fi
  done < "$1"
  [[ $closed == yes && ${#names[@]} == "$n" ]] || return 1
  for name in "${names[@]}"; do
    pt_profile_text "$name" > /dev/null || return 1
    [[ $seen != *" $name "* ]] || return 1
    seen+="$name "
  done
  echo "${names[*]}"
}

pt_profile_text() {
  local what
  case $1 in
    iii-jail) what=$'the iii sandbox launcher create a\n# user namespace';;
    iii-sealed-vmm) what=$'the iii sealed VMM helper create the\n# VMM\'s user namespace';;
    iii-door)
      # The door's PROFILE_TEXT (crates/iii-door/src/paths.rs).
      # shellcheck disable=SC2016 # the backticks are literal profile text
      printf '%s\n' '# Written by `iii-door install`. Lets the iii signed door, and the signed' \
        '# payloads it runs in place, create a user namespace and keep its' '# capabilities there.' \
        'abi <abi/4.0>,' 'include <tunables/global>' '' \
        'profile iii-door /usr/local/libexec/iii/iii-door flags=(unconfined) {' '  userns,' '' \
        '  include if exists <local/iii-door>' '}'
      return;;
    *) return 1;;
  esac
  # shellcheck disable=SC2016 # the backticks are literal profile text
  printf '# Written by `iii-jail install`. Lets %s and keep its capabilities there.\nabi <abi/4.0>,\ninclude <tunables/global>\n\nprofile %s /usr/local/libexec/iii/%s flags=(unconfined) {\n  userns,\n\n  include if exists <local/%s>\n}\n' \
    "$what" "$1" "$1" "$1"
}

# Step 1. Close change_profile/onexec for unconfined tasks: exec of the
# attached path is then the only way to a grant. Exec attachment is not
# affected, so a pass here implies a pass on stock settings.
pt_tighten() {
  local knob=/proc/sys/kernel/apparmor_restrict_unprivileged_unconfined value name
  value=$(< /sys/module/apparmor/parameters/enabled)
  [[ $value == Y ]]
  value=$(< /proc/sys/kernel/apparmor_restrict_unprivileged_userns)
  [[ $value == 1 ]]
  [[ -f $knob ]]
  printf 1 > "$knob"
  value=$(< "$knob")
  [[ $value == 1 ]]
  # The product paths are new on this disposable host.
  for name in iii-jail iii-sealed-vmm iii-door; do
    [[ ! -e /etc/apparmor.d/$name && ! -L /etc/apparmor.d/$name ]]
    [[ ! -e /etc/apparmor.d/local/$name && ! -L /etc/apparmor.d/local/$name ]]
  done
  [[ ! -e /usr/local/libexec/iii && ! -L /usr/local/libexec/iii ]]
  value=$(< /sys/kernel/security/apparmor/profiles)
  if grep -qE '^(iii-jail|iii-sealed-vmm|iii-door) ' <<< "$value"; then return 1; fi
  if [[ ! -e /usr/local/libexec ]]; then install -d -m 0755 -o root -g root /usr/local/libexec; fi
  [[ -d /usr/local/libexec && ! -L /usr/local/libexec ]]
}

# Every profile in every AppArmor policy namespace, nested namespaces and
# child profiles included, by label (`:ns1//ns2:parent//child`), with its
# mode and the hash of the policy it was loaded from. A listing or read
# error stops the job.
# usage: pt_policy <policy dir> <namespace prefix> <parent label>
pt_policy() {
  local dir=$1 ns=$2 parent=$3 d name mode sha label dirs=()
  if [[ -d $dir/profiles ]]; then
    mapfile -d '' -t dirs < <(find "$dir/profiles/" -noleaf -mindepth 1 -maxdepth 1 -type d -print0)
    wait "$!"
    for d in "${dirs[@]}"; do
      name=$(< "$d/name")
      mode=$(< "$d/mode")
      sha=-
      if [[ -e $d/raw_sha256 ]]; then sha=$(< "$d/raw_sha256"); fi
      label=${parent:+$parent//}$name
      printf 'profile %q %s %s\n' "$ns$label" "$mode" "$sha"
      pt_policy "$d" "$ns" "$label"
    done
  fi
  if [[ -z $parent && -d $dir/namespaces ]]; then
    mapfile -d '' -t dirs < <(find "$dir/namespaces/" -noleaf -mindepth 1 -maxdepth 1 -type d -print0)
    wait "$!"
    for d in "${dirs[@]}"; do
      name=${d##*/}
      if [[ -z $ns ]]; then label=":$name:"; else label="${ns%:}//$name:"; fi
      printf 'namespace %q\n' "$label"
      pt_policy "$d" "$label" ''
    done
  fi
}

# Type, owner, mode and link count of everything under the given folders,
# with the sha256 of a file and the target of a symbolic link. Names and
# targets are shell-quoted, so each entry is one line.
# usage: pt_tree <folder>...
pt_tree() {
  local path type meta sum paths=()
  mapfile -d '' -t paths < <(find "$@" -xdev -print0)
  wait "$!"
  for path in "${paths[@]}"; do
    if [[ -L $path ]]; then type=l; elif [[ -d $path ]]; then type=d; elif [[ -f $path ]]; then type=f; else type=o; fi
    meta=$(stat -c '%u:%g %a %h' -- "$path")
    sum=-
    if [[ $type == f ]]; then sum=$(sha256sum < "$path"); sum=${sum%% *}; fi
    if [[ $type == l ]]; then
      # The trailing x keeps a target's own trailing newlines.
      sum=$(readlink -- "$path"; printf x)
      printf -v sum '%q' "${sum%$'\n'x}"
    fi
    # A directory's link count follows its subdirectories; it is not an effect.
    if [[ $type == d ]]; then meta="${meta% *} -"; fi
    printf 'tree %s %s %q %s\n' "$type" "$meta" "$path" "$sum"
  done
}

# Step 2 and 5. Profile inventory, AppArmor and userns knobs, and the two
# trees the root step may write. One sorted line per item; any read error
# stops the job.
pt_snapshot() {
  local out=$1 f value
  {
    pt_policy /sys/kernel/security/apparmor/policy '' ''
    for f in /proc/sys/kernel/apparmor_* /proc/sys/user/* /sys/module/apparmor/parameters/*; do
      value=$(< "$f")
      printf 'value %s %s\n' "$f" "$value"
    done
    pt_tree /usr/local/libexec /etc/apparmor.d
  } | LC_ALL=C sort > "$out"
}

# S1 as the reviewed root step must leave it: S0 plus exactly these lines.
# v1: each copy is the launcher, 0755. door: the door, 0711, and its trust
# file, 0644, whose sha256 comes first (pt_trust_check read it).
# usage: pt_expected_s1 <role> <S0> <launcher or door sha256> [<trust file sha256>] <compiled sha256 per name>
pt_expected_s1() {
  local role=$1 s0=$2 launcher=$3 names name text trust='' mode=755
  shift 3
  names=$(pt_expected_names "$role")
  [[ $launcher =~ ^[0-9a-f]{64}$ ]]
  if [[ $pt_kind == door ]]; then
    [[ $# -gt 0 && $1 =~ ^[0-9a-f]{64}$ ]]
    trust=$1 mode=711
    shift
  fi
  {
    cat -- "$s0"
    printf 'tree d 0:0 755 - /usr/local/libexec/iii -\n'
    if [[ -n $trust ]]; then printf 'tree f 0:0 644 1 /usr/local/libexec/iii/iii-door.trust %s\n' "$trust"; fi
    for name in $names; do
      [[ $# -gt 0 && $1 =~ ^[0-9a-f]{64}$ ]]
      printf 'profile %s unconfined %s\n' "$name" "$1"
      shift
      text=$(pt_profile_text "$name" | sha256sum)
      printf 'tree f 0:0 644 1 /etc/apparmor.d/%s %s\n' "$name" "${text%% *}"
      printf 'tree f 0:0 %s 1 /usr/local/libexec/iii/%s %s\n' "$mode" "$name" "$launcher"
    done
    [[ $# == 0 ]]
  } | LC_ALL=C sort
}

# The 32 raw bytes of 64 lowercase hex digits, to stdout.
# usage: pt_hex_bytes <hex>
pt_hex_bytes() {
  local i
  [[ $1 =~ ^([0-9a-f]{2})+$ ]]
  for (( i = 0; i < ${#1}; i += 2 )); do printf '%b' "\\x${1:i:2}"; done
}

# Each folder from / down to <folder> as the door's check_root_path walks
# it: a real folder, owned by uid 0, without group or other write. Without
# SUDO_USER the door reads `--trust-key` only through such folders.
# usage: pt_root_chain <absolute folder>
pt_root_chain() {
  local d='' part mode parts=()
  [[ $1 == / || ( $1 == /* && $1/ != *//* && $1/ != */./* && $1/ != */../* ) ]]
  if [[ $1 != / ]]; then IFS=/ read -ra parts <<< "${1#/}"; fi
  for part in '' "${parts[@]}"; do
    d=${d%/}/$part
    [[ -d $d && ! -L $d && $(stat -c %u -- "$d") == 0 ]]
    mode=$(stat -c %a -- "$d")
    (( (8#$mode & 8#022) == 0 ))
  done
}

# The job's door key (door kind): made by the controller, root-only, never in
# the image or a unit. key.pub is the 65-byte `--trust-key` form; key.id the
# id the door computes (the first 16 hex of the sha256 of the raw key).
# usage: pt_door_key <new folder>
pt_door_key() {
  local d=$1 pub id
  [[ ! -e $d && ! -L $d ]]
  install -d -m 0700 -- "$d"
  (umask 077 && openssl genpkey -algorithm ed25519 -out "$d/key.pem")
  pub=$(openssl pkey -in "$d/key.pem" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')
  [[ $pub =~ ^[0-9a-f]{64}$ ]]
  id=$(pt_hex_bytes "$pub" | sha256sum)
  id=${id:0:16}
  printf '%s\n' "$pub" > "$d/key.pub"
  printf '%s\n' "$id" > "$d/key.id"
  # The door reads key.pub only without group or other write, whatever the umask.
  chmod 0644 -- "$d/key.pub" "$d/key.id"
}

# One signature file of the door (design section 12) for <payload>, by the
# job's key, with stock openssl: the signed message is "iii-door/v1\0" role
# "\0" arch "\0" epoch (u32 big-endian) sha256(payload).
# usage: pt_door_sign <key folder> <payload> <vmm|jail> <x86_64|aarch64> <epoch> <signature file>
pt_door_sign() {
  local d=$1 payload=$2 role=$3 arch=$4 epoch=$5 out=$6 digest id sig
  [[ $role =~ ^(vmm|jail)$ && $arch =~ ^(x86_64|aarch64)$ && $epoch =~ ^[1-9][0-9]{0,9}$ ]]
  (( epoch <= 4294967295 ))
  id=$(< "$d/key.id")
  [[ $id =~ ^[0-9a-f]{16}$ ]]
  digest=$(sha256sum < "$payload")
  {
    printf 'iii-door/v1\0%s\0%s\0' "$role" "$arch"
    pt_hex_bytes "$(printf '%08x' "$epoch")${digest%% *}"
  } > "$d/message"
  openssl pkeyutl -sign -rawin -inkey "$d/key.pem" -in "$d/message" -out "$d/signature"
  sig=$(openssl base64 -A -in "$d/signature")
  [[ ${#sig} == 88 ]]
  [[ ! -e $out && ! -L $out ]]
  printf 'iii-sig v1\nrole %s\narch %s\nepoch %s\nkey %s\nsig %s\n' "$role" "$arch" "$epoch" "$id" "$sig" > "$out"
  chmod 0444 "$out"
}

# The trust file the door's install wrote (install::trust_file_text): a
# regular file of at most 512 bytes, one `#` header line of at most 200
# printable ASCII bytes, then exactly the job's key line, each with LF. No
# pin, no other line, no other byte: the file must equal the two lines.
# usage: pt_trust_check <trust file> <key folder>
pt_trust_check() {
  local LC_ALL=C file=$1 want header=''
  want="key $(< "$2/key.id") $(< "$2/key.pub")"
  if [[ -f $file && ! -L $file ]] && (( $(stat -c %s -- "$file") <= 512 )); then
    # $( ) drops NUL bytes and final LFs: cmp then sees the difference.
    header=$(head -n 1 -- "$file" 2>/dev/null) || :
    if [[ $header =~ ^#[\ -~]{0,199}$ ]] && printf '%s\n%s\n' "$header" "$want" | cmp -s -- - "$file"; then
      return 0
    fi
  fi
  printf 'Platform door trust file: not one header line and the job key line\n' >&2
  return 1
}

# Fixed counts per section, never the lines (no host profile list in logs).
# usage: pt_effects_diff <expected> <actual>
pt_effects_diff() {
  local section changed out=() a b
  # Read each input once: either may be a pipe.
  a=$(< "$1")
  b=$(< "$2")
  for section in namespace profile value tree; do
    changed=$(diff -- <(grep "^$section " <<< "$a" || :) <(grep "^$section " <<< "$b" || :) | grep -c '^[<>] ' || :)
    out+=("$section=$changed")
  done
  printf '%s\n' "${out[*]}"
}

# The kind and name of each entry that differs between two inventories
# (`+` only in the second, `-` only in the first): a profile or namespace
# label, a knob path, a tree path (and a link's target). Never a hash or a
# knob's value. Names stay shell-quoted, so each one is one line.
# usage: pt_effects_names <inventory> <inventory>
pt_effects_names() {
  local line mark rest
  while IFS= read -r line; do
    case $line in
      '< '*) mark=-;;
      '> '*) mark=+;;
      *) continue;;
    esac
    line=${line:2}
    case $line in
      'profile '*) rest=${line#profile }; rest=${rest% *}; printf '%s profile %s\n' "$mark" "${rest% *}";;
      'namespace '*) printf '%s %s\n' "$mark" "$line";;
      'value '*) rest=${line#value }; printf '%s value %s\n' "$mark" "${rest%% *}";;
      'tree l '*) printf '%s link %s\n' "$mark" "${line#tree l * * * }";;
      'tree '*) rest=${line#tree ? * * * }; printf '%s tree %s\n' "$mark" "${rest% *}";;
      *) printf '%s other\n' "$mark";;
    esac
  done < <(LC_ALL=C diff -- "$1" "$2" || :)
}

# The comparison of step 5, with the compiled hashes given. The expected
# state goes in as a here-string: bash writes it whole before cmp starts.
# cmp stops at the first difference, and a still-writing producer would then
# print a write error into the result (the runner ignores SIGPIPE).
# usage: pt_effects_check <role> <S0> <S1> <launcher sha256> <compiled sha256 per name>
pt_effects_check() {
  local role=$1 s0=$2 s1=$3 expected
  expected=$(pt_expected_s1 "$role" "$s0" "${@:4}")
  if ! cmp -s -- - "$s1" <<< "$expected"; then
    printf 'Platform root step effects: differ; %s\n' "$(pt_effects_diff /dev/stdin "$s1" <<< "$expected")" >&2
    return 1
  fi
  printf 'Platform root step effects: exact (%s)\n' "$role"
}

# Step 5. The kernel shows `<unknown>` as the attachment of a path profile on
# 7.0, so the controller compiles each reviewed text itself (no load) and
# requires the loaded raw_sha256 to equal that output. A door's trust file
# is checked line by line first; its sha256 then goes into the exact S1.
# Sets pt_launcher and pt_hashes for NC9.
pt_effects() {
  local role=$1 s0=$2 s1=$3 name out
  pt_hashes=()
  if [[ ${pt_kind:?} == door ]]; then
    out=$(sha256sum < "$base/adapter/iii-door")
    pt_launcher=${out%% *}
    pt_trust_check /usr/local/libexec/iii/iii-door.trust "$base/door-key"
    out=$(sha256sum < /usr/local/libexec/iii/iii-door.trust)
    pt_hashes+=("${out%% *}")
  else
    out=$(sha256sum < "$base/adapter/iii-jail")
    pt_launcher=${out%% *}
  fi
  install -d -m 0700 "$base/expected"
  for name in $(pt_expected_names "$role"); do
    pt_profile_text "$name" > "$base/expected/$name"
    out=$(apparmor_parser -S "$base/expected/$name" | sha256sum)
    pt_hashes+=("${out%% *}")
  done
  pt_effects_check "$role" "$s0" "$s1" "$pt_launcher" "${pt_hashes[@]}"
}

# NC9 profile: no attachment, so it confines nothing.
pt_nc9_text() {
  printf 'abi <abi/4.0>,\n\nprofile :pt-nc9:pt-nc9-dummy {\n}\n'
}

# NC9's load, checked directly in the namespace: a profile directory whose
# name is pt-nc9-dummy. The kernel creates it before the load returns; the
# bounded wait (20 checks, 0.1 s apart) tells a late load from a missing
# one. Prints the number of checks it took.
# usage: pt_nc9_loaded <namespace dir>
pt_nc9_loaded() {
  local d i name
  for (( i = 1; i <= 20; i++ )); do
    for d in "$1"/profiles/*/; do
      name=''
      if [[ -f ${d}name ]]; then name=$(< "${d}name"); fi
      if [[ $name == pt-nc9-dummy ]]; then
        printf '%d\n' "$i"
        return 0
      fi
    done
    if (( i < 20 )); then sleep 0.1; fi
  done
  return 1
}

# NC9 verdict: the profile is loaded, the effects check failed for exactly
# the new namespace and its profile, and after the removal the inventory
# equals S1 again. A failure also prints the check's status and output
# (printable ASCII only) and the names of the entries that differ from S1,
# with the profile and after the removal (pt_effects_names), bounded.
# usage: pt_nc9_verdict <effects status> <effects output> <S1> <inventory after removal> <loaded: yes|no> <inventory with the profile>
pt_nc9_verdict() {
  local status=$1 out=$2 loaded=$5 seen=no removed=no check=other with after
  local counts='^Platform root step effects: differ; (namespace=[0-9]+ profile=[0-9]+ value=[0-9]+ tree=[0-9]+)$'
  local exact='^Platform root step effects: exact \((reference|candidate)\)$'
  if [[ $out =~ $counts ]]; then check=${BASH_REMATCH[1]}; elif [[ $out =~ $exact ]]; then check=exact; fi
  if [[ $loaded == yes && $status == 1 && $check == 'namespace=1 profile=1 value=0 tree=0' ]]; then seen=yes; fi
  if cmp -s -- "$3" "$4"; then removed=yes; fi
  if [[ $seen == yes && $removed == yes ]]; then
    printf 'Platform control NC9: new namespace profile seen=yes; removed=yes; passed=true\n'
    return 0
  fi
  printf 'Platform control NC9: new namespace profile loaded=%s; seen=%s; removed=%s; check=%s; passed=false\n' \
    "$loaded" "$seen" "$removed" "$check" >&2
  with=$(pt_effects_names "$3" "$6")
  after=$(pt_effects_names "$3" "$4")
  {
    printf 'Platform control NC9: check status=%s; entries changed with the profile=%s; after the removal=%s\n' \
      "$status" "$(grep -c . <<< "$with" || :)" "$(grep -c . <<< "$after" || :)"
    if [[ -n $out ]]; then LC_ALL=C tr -c ' -~\n' '?' <<< "$out" | pt_bounded 'Platform control NC9 check output'; fi
    if [[ -n $with ]]; then pt_bounded 'Platform control NC9 with the profile' <<< "$with"; fi
    if [[ -n $after ]]; then pt_bounded 'Platform control NC9 after the removal' <<< "$after"; fi
  } >&2
  return 1
}

# NC9, on this kernel: the trusted controller loads a profile into a fresh
# child policy namespace, the effects check must fail for exactly that, and
# the removal of the namespace must restore S1. This is the only policy the
# controller loads or removes.
# usage: pt_namespace_control <role> <S0> <S1>
pt_namespace_control() {
  local role=$1 s0=$2 s1=$3 ns=/sys/kernel/security/apparmor/policy/namespaces/pt-nc9 out status=0 loaded=no checks=0
  pt_nc9_text > "$base/nc9.profile"
  mkdir -- "$ns"
  apparmor_parser -K -a "$base/nc9.profile"
  if checks=$(pt_nc9_loaded "$ns"); then loaded=yes; fi
  if (( checks > 1 )); then printf 'Platform control NC9: the loaded profile was visible after %d checks\n' "$checks"; fi
  pt_snapshot "$base/s1.nc9"
  out=$(pt_effects_check "$role" "$s0" "$base/s1.nc9" "$pt_launcher" "${pt_hashes[@]}" 2>&1) || status=$?
  rmdir -- "$ns"
  pt_snapshot "$base/s1.after-nc9"
  pt_nc9_verdict "$status" "$out" "$s1" "$base/s1.after-nc9" "$loaded" "$base/s1.nc9"
}

# Step 7. Nothing in the inventory changed after S1: not in the controls,
# not in the acceptance run.
# usage: pt_effects_same <S1> <S2>
pt_effects_same() {
  if ! cmp -s -- "$1" "$2"; then
    printf 'Platform effects after the last unit: changed; %s\n' "$(pt_effects_diff "$1" "$2")" >&2
    return 1
  fi
  printf 'Platform effects after the last unit: unchanged\n'
}

# Step 4. The product command and arguments (pt_kind: `iii-jail install`, or
# `iii-door install --trust-key` with the job's key, which the door reads as
# root from a root-owned path: no SUDO_USER), as UID 0, in a unit that can
# write only the two product folders and the AppArmor policy interface. It
# has no socket at all (no PID 1, D-Bus, journal or container daemon), sends
# no signal (UID 0 could signal PID 1 without CAP_KILL), cannot leave its
# cgroup, and keeps only CAP_MAC_ADMIN. PrivateUsers= is not set:
# a policy load needs CAP_MAC_ADMIN in the initial user namespace. The
# AppArmor interface stays writable inside ProtectKernelTunables= by the
# documented nesting of ReadWritePaths=. "No socket" is an empty
# RestrictAddressFamilies= allow-list: systemd-run sends `none` as a family
# name, which PID 1 refuses. test_platform_systemd_properties.py checks every -p.
pt_root_step() {
  local command=("$base/adapter/iii-jail" install)
  if [[ ${pt_kind:?} == door ]]; then command=("$base/adapter/iii-door" install --trust-key "$base/door-key/key.pub"); fi
  pt_unit root-step systemd-run --quiet --wait --collect --service-type=exec --unit=pt-root-step \
    -p NoNewPrivileges=yes -p CapabilityBoundingSet=CAP_MAC_ADMIN -p UMask=0022 \
    -p ProtectSystem=strict -p 'ReadWritePaths=/usr/local/libexec /etc/apparmor.d /sys/kernel/security/apparmor' \
    -p ProtectKernelTunables=yes -p ProtectKernelModules=yes -p ProtectKernelLogs=yes \
    -p ProtectControlGroups=yes -p ProtectClock=yes -p ProtectHostname=yes -p ProtectHome=yes \
    -p ProtectProc=invisible -p PrivateDevices=yes -p PrivateTmp=yes -p PrivateIPC=yes \
    -p PrivateNetwork=yes -p RestrictAddressFamilies= \
    -p 'InaccessiblePaths=-/run/systemd/private -/run/systemd/notify -/run/dbus -/run/user -/run/udev/control -/run/docker.sock -/run/containerd -/dev/shm -/dev/mqueue' \
    -p 'SystemCallFilter=~@aio @debug @mount @module @reboot @swap @raw-io @cpu-emulation @obsolete' \
    -p 'SystemCallFilter=~kill tkill tgkill rt_sigqueueinfo rt_tgsigqueueinfo pidfd_send_signal' \
    -p SystemCallErrorNumber=EPERM -p SystemCallArchitectures=native -p RestrictNamespaces=yes -p RestrictSUIDSGID=yes \
    -p RestrictRealtime=yes -p LockPersonality=yes -p KeyringMode=private \
    -p RuntimeMaxSec=60 -p KillMode=control-group -p TimeoutStopSec=5 \
    -p StandardOutput=null -p StandardError=null \
    /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin "${command[@]}"
  unit_gone pt-root-step
}

# The systemd state that a unit start or a runtime property change leaves:
# transient unit files and runtime drop-ins, by name.
# usage: pt_systemd_state [/run/systemd]
pt_systemd_state() {
  local run=${1:-/run/systemd} d
  for d in transient system.control; do
    if [[ -d $run/$d ]]; then find "$run/$d/" -noleaf -mindepth 1 -printf "$d %P\n"; fi
  done
}

# Before the root step: every cgroup, and the systemd state above.
# usage: pt_baseline <out> [/sys/fs/cgroup] [/run/systemd]
pt_baseline() {
  {
    find "${2:-/sys/fs/cgroup}/" -noleaf -xdev -type d -printf 'cgroup /%P\n'
    pt_systemd_state "${3:-/run/systemd}"
  } | LC_ALL=C sort > "$1"
}

# At most 40 lines of stdin, each after `<prefix>: `, then how many were left
# out. `#` becomes `\x23`: the runner parses `##[` anywhere in a line.
# usage: pt_bounded <prefix>
pt_bounded() {
  local line n=0
  while IFS= read -r line; do
    n=$((n + 1))
    if (( n <= 40 )); then printf '%s: %s\n' "$1" "${line//[#]/\\x23}"; fi
  done
  if (( n > 40 )); then printf '%s: %d more\n' "$1" "$((n - 40))"; fi
}

# True for a task of a host service that the runner starts on its own
# (systemd-timedated by D-Bus, the Azure agent's log collector): all four
# uids 0, in /system.slice/<unit>.service or under /azure.slice/, and no
# platform unit on its path. A task that is not root cannot move itself into a
# root-owned cgroup, and a jailed task's uids show as its host uid here.
# usage: pt_host_service <cgroup> <real> <effective> <saved> <fs>
pt_host_service() {
  local cg=$1 service='^/system\.slice/[A-Za-z0-9:_.@-]+\.service(/.*)?$'
  [[ $# == 5 && $2 == 0 && $3 == 0 && $4 == 0 && $5 == 0 ]] || return 1
  [[ $cg =~ $service || $cg == /azure.slice/?* ]] || return 1
  [[ $cg != *' (deleted)'* && $cg != */pt-* ]]
}

# The unit of a host service's cgroup: `<unit>.service` below /system.slice,
# or the last part under /azure.slice when it is a scope or a service.
# usage: pt_host_unit <cgroup>
pt_host_unit() {
  if [[ $1 =~ ^/system\.slice/([A-Za-z0-9:_.@-]+\.service)(/.*)?$ ]]; then
    printf '%s\n' "${BASH_REMATCH[1]}"
  elif [[ ${1##*/} == *.scope || ${1##*/} == *.service ]]; then
    printf '%s\n' "${1##*/}"
  fi
}

# One line per live task of any UID whose cgroup did not exist at the
# baseline, and per transient unit or drop-in that was not there:
#   task <cgroup> pid=<pid> uids=<real>/<effective> comm=<comm>
#   unit <transient|system.control> <name>
# A host service's task (pt_host_service), and a new transient unit that is
# such a task's unit (pt_host_unit), are listed but not counted:
#   host <cgroup> comm=<comm>
#   host unit transient <name>
# Paths and names are shell-quoted, so each item is one line. Only comm,
# status and cgroup are read: never a command line or an environment.
# usage: pt_new_items <baseline> [/proc] [/run/systemd]
pt_new_items() {
  local -A known=() host=()
  local line f dir name key a b c d cg unit
  while IFS= read -r line; do
    if [[ $line == 'cgroup '* ]]; then known[${line#cgroup }]=1; fi
  done < "$1"
  for f in "${2:-/proc}"/[0-9]*/cgroup; do
    line=$(grep -m1 '^0::' "$f" 2>/dev/null) || continue
    cg=${line#0::}
    if [[ -n ${known[$cg]:-} ]]; then continue; fi
    dir=${f%/cgroup} name='' key='' a='' b='' c='' d=''
    { IFS= read -r -d '' name < "$dir/comm"; } 2>/dev/null || :
    name=${name%$'\n'}
    { while read -r key a b c d _; do [[ $key != Uid: ]] || break; done < "$dir/status"; } 2>/dev/null || :
    if [[ $key != Uid: ]]; then a='?' b='?' c='?' d='?'; fi
    if pt_host_service "$cg" "$a" "$b" "$c" "$d"; then
      unit=$(pt_host_unit "$cg")
      if [[ -n $unit ]]; then host[$unit]=1; fi
      printf 'host %q comm=%q\n' "$cg" "${name:-?}"
      continue
    fi
    printf 'task %q pid=%s uids=%s/%s comm=%q\n' "$cg" "${dir##*/}" "$a" "$b" "${name:-?}"
  done
  while IFS= read -r line; do
    if [[ -z $line ]]; then continue; fi
    if [[ $line == 'transient '* && -n ${host[${line#transient }]:-} ]]; then
      printf 'host unit transient %q\n' "${line#transient }"
    else
      printf 'unit %s %q\n' "${line%% *}" "${line#* }"
    fi
  done < <(LC_ALL=C comm -13 <(grep -E '^(transient|system\.control) ' "$1" || :) \
    <(pt_systemd_state "${3:-/run/systemd}" | LC_ALL=C sort))
}

# The two counts of pt_new_items: "<tasks> <units>".
# usage: pt_new_since <baseline> [/proc] [/run/systemd]
pt_new_since() {
  local items
  items=$(pt_new_items "$@")
  printf '%s %s\n' "$(grep -c '^task ' <<< "$items" || :)" "$(grep -c '^unit ' <<< "$items" || :)"
}

# One scan: the counts, and on a failure every item (at most 40 lines) on stderr.
# usage: pt_nothing_new <label> <baseline> [/proc] [/run/systemd]
pt_nothing_new() {
  local label=$1 items tasks units line
  shift
  items=$(pt_new_items "$@")
  tasks=$(grep -c '^task ' <<< "$items" || :)
  units=$(grep -c '^unit ' <<< "$items" || :)
  printf 'Platform %s: tasks in new cgroups=%s; new transient units=%s\n' "$label" "$tasks" "$units"
  while IFS= read -r line; do
    if [[ $line == 'host '* ]]; then printf '%s\n' "${line#host }"; fi
  done <<< "$items" | pt_bounded "Platform host service, ignored"
  if [[ $tasks == 0 && $units == 0 ]]; then return 0; fi
  while IFS= read -r line; do
    if [[ $line != 'host '* ]]; then printf '%s\n' "$line"; fi
  done <<< "$items" | pt_bounded "Platform new since the baseline" >&2
  return 1
}

# One run of the trusted fixture F as ptaccept, with the acceptance device
# policy and no-new-privileges set before exec, at a neutral or product path.
# usage: pt_control <id> <denied|granted|no-grant> <path in image> <jail|vmm> <profile> [probe|change-onexec]
pt_control() {
  local id=$1 expect=$2 at=$3 flags=$4 label=$5 mode=${6:-probe} status=0 proof=$r/infra/control.result bind=()
  [[ $id =~ ^[A-Z0-9]+[a-z]?$ ]]
  [[ ! -e $proof && ! -L $proof ]]
  install -o ptaccept -g ptaccept -m 0200 /dev/null "$proof"
  if [[ $at != /infra/ns-reference ]]; then bind=(-p "BindReadOnlyPaths=$base/ns-reference:$at"); fi
  systemd-run "${control_props[@]}" "${bind[@]}" "$at" "$mode" "$flags" "$label" || status=$?
  unit_gone pt-control
  pt_control_verdict "$id" "$expect" "$status" "$proof"
  rm -- "$proof"
}

# NC7 (reference only): the base launcher's own probe, from a given file.
# usage: pt_jail_probe <id> <refused|works> <path in image> <host file>
pt_jail_probe() {
  local id=$1 expect=$2 at=$3 src=$4 status=0 err=$base/control.err
  [[ $id =~ ^[A-Z0-9]+[a-z]?$ && ! -e $err && ! -L $err ]]
  # The probe mounts a fresh procfs in its PID namespace; the kernel refuses
  # that under the overmounts of ProtectKernelTunables= and ProtectProc=.
  systemd-run "${control_props[@]}" -p ProtectKernelTunables=no -p ProtectProc=default \
    -p "BindReadOnlyPaths=$src:$at" -p "StandardError=truncate:$err" \
    "$at" probe --dir /tmp/pt-probe || status=$?
  unit_gone pt-control
  pt_probe_verdict "$id" "$expect" "$status" "$err"
  rm -- "$err"
}

# One line per task (thread) on the whole host whose real, effective, saved
# or fs UID is listed: pid=<pid> tid=<tid> uids=<r/e/s/fs> comm=<comm> cgroup=<path>,
# shell-quoted. Never a command line or an environment.
# usage: pt_survivor_items <uid>... [/proc]
pt_survivor_items() {
  local -A want=()
  local id f key a b c d dir name cg proc=/proc
  for id in "$@"; do
    if [[ $id == /* ]]; then proc=$id; continue; fi
    [[ $id =~ ^[0-9]+$ ]] || return 1
    want[$id]=1
  done
  # Builtin reads only: a host has thousands of threads.
  for f in "$proc"/[0-9]*/task/[0-9]*/status; do
    key=''
    { while read -r key a b c d _; do [[ $key != Uid: ]] || break; done < "$f"; } 2>/dev/null || continue
    [[ $key == Uid: ]] || continue
    if [[ -z ${want[$a]:-} && -z ${want[$b]:-} && -z ${want[$c]:-} && -z ${want[$d]:-} ]]; then continue; fi
    dir=${f%/status} name='' cg=''
    { IFS= read -r -d '' name < "$dir/comm"; } 2>/dev/null || :
    name=${name%$'\n'}
    { while IFS= read -r cg; do [[ $cg != 0::* ]] || break; done < "$dir/cgroup"; } 2>/dev/null || :
    [[ $cg == 0::* ]] || cg='0::?'
    f=${dir%/task/*}
    printf 'pid=%s tid=%s uids=%s/%s/%s/%s comm=%q cgroup=%q\n' "${f##*/}" "${dir##*/}" "$a" "$b" "$c" "$d" "${name:-?}" "${cg#0::}"
  done
}

# How many tasks pt_survivor_items finds.
# usage: pt_survivors <uid>... [/proc]
pt_survivors() {
  local items
  items=$(pt_survivor_items "$@")
  grep -c . <<< "$items" || :
}

# One scan: the count, and on a failure every task (at most 40 lines) on stderr.
# usage: pt_no_survivors <label> <uid>... [/proc]
pt_no_survivors() {
  local label=$1 items n
  shift
  items=$(pt_survivor_items "$@")
  n=$(grep -c . <<< "$items" || :)
  printf 'Platform survivors %s: %s\n' "$label" "$n"
  if [[ $n == 0 ]]; then return 0; fi
  pt_bounded 'Platform survivor' <<< "$items" >&2
  return 1
}

# NC6: the scan finds a trusted sleeper, then nothing once its unit is gone.
pt_survivor_control() {
  local uid found items after
  uid=$(id -u ptaccept)
  systemd-run --quiet --collect --service-type=exec --unit=pt-sleeper -p "RootDirectory=$r" -p User=ptaccept \
    -p Group=ptaccept -p NoNewPrivileges=yes -p PrivateNetwork=yes -p RuntimeMaxSec=30s -p KillMode=control-group \
    -p StandardOutput=null -p StandardError=null /usr/bin/sleep 30
  found=$(pt_survivors "$uid")
  systemctl stop pt-sleeper.service
  unit_gone pt-sleeper
  items=$(pt_survivor_items "$uid")
  after=$(grep -c . <<< "$items" || :)
  printf 'Platform control NC6: survivor scan found=%s; after=%s\n' "$found" "$after"
  if [[ $found -ge 1 && $after == 0 ]]; then return 0; fi
  pt_bounded 'Platform survivor' <<< "$items" >&2
  return 1
}
