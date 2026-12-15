#!/bin/bash
# Trusted base only, sourced by qualify.sh as root. The product root step is
# the only grant. Every check below fails the job at once; nothing is unloaded,
# removed or retried. GitHub deletes the VM after the job (last cleanup).
# Globals from qualify.sh: base, r, control_props, unit_gone.
# shellcheck disable=SC2154

# Reviewed constants: the profile names, files and texts that one root step
# may add. The base (reference) installs the jail only; the candidate also
# installs the VMM helper (same launcher bytes, second path and profile).
r7_expected_names() {
  case $1 in
    reference) echo iii-jail;;
    candidate) echo iii-jail iii-sealed-vmm;;
    *) return 1;;
  esac
}

r7_profile_text() {
  local what
  case $1 in
    iii-jail) what=$'the iii sandbox launcher create a\n# user namespace';;
    iii-sealed-vmm) what=$'the iii sealed VMM helper create the\n# VMM\'s user namespace';;
    *) return 1;;
  esac
  # shellcheck disable=SC2016 # the backticks are literal profile text
  printf '# Written by `iii-jail install`. Lets %s and keep its capabilities there.\nabi <abi/4.0>,\ninclude <tunables/global>\n\nprofile %s /usr/local/libexec/iii/%s flags=(unconfined) {\n  userns,\n\n  include if exists <local/%s>\n}\n' \
    "$what" "$1" "$1" "$1"
}

# Step 1. Close change_profile/onexec for unconfined tasks: exec of the
# attached path is then the only way to a grant. Exec attachment is not
# affected, so a pass here implies a pass on stock settings.
r7_tighten() {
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
  for name in iii-jail iii-sealed-vmm; do
    [[ ! -e /etc/apparmor.d/$name && ! -L /etc/apparmor.d/$name ]]
    [[ ! -e /etc/apparmor.d/local/$name && ! -L /etc/apparmor.d/local/$name ]]
  done
  [[ ! -e /usr/local/libexec/iii && ! -L /usr/local/libexec/iii ]]
  value=$(< /sys/kernel/security/apparmor/profiles)
  if grep -qE '^(iii-jail|iii-sealed-vmm) ' <<< "$value"; then return 1; fi
  if [[ ! -e /usr/local/libexec ]]; then install -d -m 0755 -o root -g root /usr/local/libexec; fi
  [[ -d /usr/local/libexec && ! -L /usr/local/libexec ]]
}

# Step 2 and 5. Profile inventory, AppArmor and userns knobs, and the two
# trees the root step may write. One sorted line per item; any read error
# stops the job.
r7_snapshot() {
  local out=$1 list=$1.paths d name mode sha f value path type meta sum
  find /usr/local/libexec /etc/apparmor.d -xdev -print0 > "$list"
  {
    for d in /sys/kernel/security/apparmor/policy/profiles/*/; do
      name=$(< "${d}name")
      mode=$(< "${d}mode")
      sha=-
      if [[ -e ${d}raw_sha256 ]]; then sha=$(< "${d}raw_sha256"); fi
      printf 'profile %s %s %s\n' "$name" "$mode" "$sha"
    done
    for f in /proc/sys/kernel/apparmor_* /proc/sys/user/* /sys/module/apparmor/parameters/*; do
      value=$(< "$f")
      printf 'value %s %s\n' "$f" "$value"
    done
    while IFS= read -r -d '' path; do
      if [[ -L $path ]]; then type=l; elif [[ -d $path ]]; then type=d; elif [[ -f $path ]]; then type=f; else type=o; fi
      meta=$(stat -c '%u:%g %a %h' -- "$path")
      sum=-
      if [[ $type == f ]]; then sum=$(sha256sum < "$path"); sum=${sum%% *}; fi
      # A directory's link count follows its subdirectories; it is not an effect.
      if [[ $type == d ]]; then meta="${meta% *} -"; fi
      printf 'tree %s %s %s %s\n' "$type" "$meta" "$path" "$sum"
    done < "$list"
  } | LC_ALL=C sort > "$out"
  rm -- "$list"
}

# S1 as the reviewed root step must leave it: S0 plus exactly these lines.
# usage: r7_expected_s1 <role> <S0> <launcher sha256> <compiled sha256 per name>
r7_expected_s1() {
  local role=$1 s0=$2 launcher=$3 names name text
  shift 3
  names=$(r7_expected_names "$role")
  [[ $launcher =~ ^[0-9a-f]{64}$ ]]
  {
    cat -- "$s0"
    printf 'tree d 0:0 755 - /usr/local/libexec/iii -\n'
    for name in $names; do
      [[ $# -gt 0 && $1 =~ ^[0-9a-f]{64}$ ]]
      printf 'profile %s unconfined %s\n' "$name" "$1"
      shift
      text=$(r7_profile_text "$name" | sha256sum)
      printf 'tree f 0:0 644 1 /etc/apparmor.d/%s %s\n' "$name" "${text%% *}"
      printf 'tree f 0:0 755 1 /usr/local/libexec/iii/%s %s\n' "$name" "$launcher"
    done
    [[ $# == 0 ]]
  } | LC_ALL=C sort
}

# Fixed counts per section, never the lines (no host profile list in logs).
r7_effects_diff() {
  local section changed out=()
  for section in profile value tree; do
    changed=$(diff -- <(grep "^$section " "$1" || :) <(grep "^$section " "$2" || :) | grep -c '^[<>] ' || :)
    out+=("$section=$changed")
  done
  printf '%s\n' "${out[*]}"
}

# Step 5. The kernel shows `<unknown>` as the attachment of a path profile on
# 7.0, so the controller compiles each reviewed text itself (no load) and
# requires the loaded raw_sha256 to equal that output.
r7_effects() {
  local role=$1 s0=$2 s1=$3 name out launcher hashes=() expected=$base/s1.expected
  out=$(sha256sum < "$base/adapter/iii-jail")
  launcher=${out%% *}
  install -d -m 0700 "$base/expected"
  for name in $(r7_expected_names "$role"); do
    r7_profile_text "$name" > "$base/expected/$name"
    out=$(apparmor_parser -S "$base/expected/$name" | sha256sum)
    hashes+=("${out%% *}")
  done
  r7_expected_s1 "$role" "$s0" "$launcher" "${hashes[@]}" > "$expected"
  if ! cmp -s -- "$expected" "$s1"; then
    printf 'R7 root step effects: differ; %s\n' "$(r7_effects_diff "$expected" "$s1")" >&2
    return 1
  fi
  printf 'R7 root step effects: exact (%s)\n' "$role"
}

# Step 4. The product command and arguments, as UID 0, in a unit that can
# change only AppArmor policy and the two product folders.
r7_root_step() {
  r7_unit root-step systemd-run --quiet --wait --collect --service-type=exec --unit=r7-root-step \
    -p NoNewPrivileges=yes -p CapabilityBoundingSet=CAP_MAC_ADMIN \
    -p ProtectSystem=strict -p 'ReadWritePaths=/usr/local/libexec /etc/apparmor.d /sys/kernel/security/apparmor' \
    -p 'ReadOnlyPaths=/proc/sys /sys/module' -p ProtectHome=yes -p ProtectProc=invisible \
    -p PrivateNetwork=yes -p PrivateTmp=yes -p ProtectKernelModules=yes -p RestrictSUIDSGID=yes \
    -p RestrictNamespaces=yes -p RuntimeMaxSec=60 -p KillMode=control-group -p TimeoutStopSec=5 \
    -p StandardOutput=null -p StandardError=null \
    /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin "$base/adapter/iii-jail" install
  unit_gone r7-root-step
}

# One run of the trusted fixture F as r7accept, with the acceptance device
# policy and no-new-privileges set before exec, at a neutral or product path.
# usage: r7_control <id> <denied|granted|no-grant> <path in image> <jail|vmm> <profile> [probe|change-onexec]
r7_control() {
  local id=$1 expect=$2 at=$3 flags=$4 label=$5 mode=${6:-probe} status=0 proof=$r/infra/control.result bind=()
  [[ $id =~ ^[A-Z0-9]+[a-z]?$ ]]
  [[ ! -e $proof && ! -L $proof ]]
  install -o r7accept -g r7accept -m 0200 /dev/null "$proof"
  if [[ $at != /infra/ns-reference ]]; then bind=(-p "BindReadOnlyPaths=$base/ns-reference:$at"); fi
  systemd-run "${control_props[@]}" "${bind[@]}" "$at" "$mode" "$flags" "$label" || status=$?
  unit_gone r7-control
  r7_control_verdict "$id" "$expect" "$status" "$proof"
  rm -- "$proof"
}

# NC7 (reference only): the base launcher's own probe, from a given file.
# usage: r7_jail_probe <id> <refused|works> <path in image> <host file>
r7_jail_probe() {
  local id=$1 expect=$2 at=$3 src=$4 status=0 err=$base/control.err
  [[ $id =~ ^[A-Z0-9]+[a-z]?$ && ! -e $err && ! -L $err ]]
  # The probe mounts a fresh procfs in its PID namespace; the kernel refuses
  # that under the overmounts of ProtectKernelTunables= and ProtectProc=.
  systemd-run "${control_props[@]}" -p ProtectKernelTunables=no -p ProtectProc=default \
    -p "BindReadOnlyPaths=$src:$at" -p "StandardError=truncate:$err" \
    "$at" probe --dir /tmp/r7-probe || status=$?
  unit_gone r7-control
  r7_probe_verdict "$id" "$expect" "$status" "$err"
  rm -- "$err"
}

# Tasks on the whole host whose real, effective, saved or fs UID is listed.
r7_survivors() {
  local -A want=()
  local id f line n=0 a b c d
  for id in "$@"; do [[ $id =~ ^[0-9]+$ ]]; want[$id]=1; done
  for f in /proc/[0-9]*/task/[0-9]*/status; do
    line=$(grep -m1 '^Uid:' "$f" 2>/dev/null) || continue
    read -r _ a b c d <<< "$line"
    if [[ -n ${want[$a]:-} || -n ${want[$b]:-} || -n ${want[$c]:-} || -n ${want[$d]:-} ]]; then n=$((n + 1)); fi
  done
  echo "$n"
}

# NC6: the scan finds a trusted sleeper, then nothing once its unit is gone.
r7_survivor_control() {
  local uid found
  uid=$(id -u r7accept)
  systemd-run --quiet --collect --service-type=exec --unit=r7-sleeper -p "RootDirectory=$r" -p User=r7accept \
    -p Group=r7accept -p NoNewPrivileges=yes -p PrivateNetwork=yes -p RuntimeMaxSec=30s -p KillMode=control-group \
    -p StandardOutput=null -p StandardError=null /usr/bin/sleep 30
  found=$(r7_survivors "$uid")
  systemctl stop r7-sleeper.service
  unit_gone r7-sleeper
  printf 'R7 control NC6: survivor scan found=%s; after=%s\n' "$found" "$(r7_survivors "$uid")"
  [[ $found -ge 1 && $(r7_survivors "$uid") == 0 ]]
}
