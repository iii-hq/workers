#!/bin/bash
# Diagnostic exit statuses; not authorization or evidence of a successful run.
# Only code selected by a reviewed wrapper is converted into a public label.
r7_failure_label() {
  case "$1:$2" in
    peer:31) echo peer-identity;; peer:32) echo peer-compile;;
    deps:31) echo deps-identity;; deps:33) echo deps-dns;;
    deps:34) echo deps-venv;; deps:35) echo deps-install;;
    build:40) echo build-identity;; build:41) echo toolchain-dns;;
    build:42) echo toolchain-download;; build:43) echo toolchain-install;;
    build:44) echo checkout-init;; build:45) echo checkout-fetch;;
    build:46) echo checkout-verify;; build:47) echo cargo-fetch;;
    build:48) echo guest-init-build;; build:49) echo adapter-build;;
    build:50) echo adapter-copy;; build:51) echo harness-build;;
    build:52) echo harness-selection;; build:53) echo harness-copy;;
    build:54) echo test-inventory;; build:55) echo jail-copy;;
    accept:60) echo acceptance-namespace;; accept:61) echo acceptance-cgroup;;
    accept:62) echo acceptance-placement;; accept:63) echo acceptance-identity;;
    accept:70) echo verifier-setup;; accept:71) echo verifier-placement;;
    accept:72) echo start-command;; accept:73) echo peer-challenge;;
    accept:74) echo file-effects;; accept:75) echo stop-receipt;;
    accept:76) echo cleanup-witness;; accept:77) echo harness-completion;;
    accept:78) echo ready-frame-header;; accept:79) echo ready-frame-body;;
    accept:80) echo ready-receipt-identity;; accept:81) echo ready-cgroup-witness;;
    # Private start-failed codes 1-24 are translated by the base to statuses 90-113.
    # These labels name candidate reports, not independently observed failure locations.
    accept:90) echo reported-manager-request;; accept:91) echo reported-authorization;;
    accept:92) echo reported-source-admission;; accept:93) echo reported-file-grant;;
    accept:94) echo reported-folder-enrollment;; accept:95) echo reported-boundary-selection;;
    accept:96) echo reported-generation-reservation;; accept:97) echo reported-build-admission;;
    accept:98) echo reported-staging;; accept:99) echo reported-private-handoff;;
    accept:100) echo reported-process-spawn;; accept:101) echo reported-backend-install;;
    accept:102) echo reported-release;; accept:103) echo reported-manager-transport;;
    accept:104) echo reported-receipt-mismatch;; accept:105) echo reported-boot-assets;;
    accept:106) echo reported-cgroup-placement;; accept:107) echo reported-namespace-setup;;
    accept:108) echo reported-private-mounts;; accept:109) echo reported-network-setup;;
    accept:110) echo reported-vmm-setup;; accept:111) echo reported-guest-install;;
    accept:112) echo reported-lifeline-loss;; accept:113) echo reported-unclassified;;
    *) echo unclassified;;
  esac
}

r7_unit() {
  local unit=$1 status label
  shift
  printf 'R7 unit start: %s\n' "$unit"
  if "$@"; then
    printf 'R7 unit completed: %s\n' "$unit"
  else
    status=$?
    label=$(r7_failure_label "$unit" "$status")
    printf 'R7 unit failed: %s; phase=%s; status=%d\n' "$unit" "$label" "$status" >&2
    return "$status"
  fi
}

# Fixed categories for one run of the trusted fixture F (ns-reference.c).
# Status = label base (70 exact, 80 different, 90 unreadable, 110 component,
# 120 bare "unconfined") + the first namespace step not done (0-4; 5 = all).
r7_control_profile() {
  case $1 in
    7[0-5]) echo expected;; 8[0-5]) echo different;; 9[0-5]) echo unreadable;;
    11[0-5]) echo expected-component;; 12[0-5]) echo bare-unconfined;;
    56|57) echo change-refused;; *) echo unknown;;
  esac
}

r7_control_phase() {
  case $1 in
    7[0-5]|8[0-5]|9[0-5]|11[0-5]|12[0-5])
      case ${1: -1} in
        0) echo namespace-create;; 1) echo setgroups-deny;; 2) echo uid-map;;
        3) echo gid-map;; 4) echo map-readback;; 5) echo maps-complete;;
      esac;;
    56) echo change-onexec;; 57) echo change-exec;; 51) echo identity-or-invocation;; 52) echo fixture-exec;;
    55) echo result-record;; *) echo unclassified;;
  esac
}

# Only a status with its exact R7N1 record from inside F counts.
#   denied   label is exactly the expected one ("unconfined"); userns refused
#   granted  label is exactly the expected profile; all maps written
#   no-grant change_onexec or its exec refused, or userns refused under any label
r7_control_verdict() {
  local id=$1 expect=$2 status=$3 proof=$4 profile phase record=mismatch ok=false
  profile=$(r7_control_profile "$status")
  phase=$(r7_control_phase "$status")
  if [[ $profile != unknown && -f $proof && ! -L $proof ]] && cmp -s -- "$proof" <(printf 'R7N1:%s' "$status"); then
    record=match
    case $expect:$status in
      denied:70|denied:71|granted:75|no-grant:5[67]|no-grant:[789][01]|no-grant:1[12][01]) ok=true;;
    esac
  fi
  printf 'R7 control %s: profile=%s; phase=%s; record=%s; expected=%s; passed=%s\n' \
    "$id" "$profile" "$phase" "$record" "$expect" "$ok"
  [[ $ok == true ]]
}

# NC7: only the launcher's exit status and the fixed prefix of its first
# stderr line are read; the line itself is never printed.
r7_probe_verdict() {
  local id=$1 expect=$2 status=$3 err=$4 line='' seen=other ok=false
  if [[ -f $err && ! -L $err ]]; then IFS= read -r line < "$err" || :; fi
  if [[ $status == 0 ]]; then
    seen=works
  elif [[ $line == 'iii-jail: unshare(user, mount, net, pid, ipc, uts): '* ]]; then
    seen=refused-at-unshare
  elif [[ $line == 'iii-jail: write /proc/self/setgroups: '* ]]; then
    seen=refused-at-setgroups
  fi
  case $expect:$seen in works:works|refused:refused-at-unshare|refused:refused-at-setgroups) ok=true;; esac
  printf 'R7 control %s: launcher=%s; expected=%s; passed=%s\n' "$id" "$seen" "$expect" "$ok"
  [[ $ok == true ]]
}
