#!/bin/bash
# Diagnostic exit statuses; not authorization or evidence of a successful run.
# Only code selected by a reviewed wrapper is converted into a public label.
pt_failure_label() {
  case "$1:$2" in
    peer:31) echo peer-identity;; peer:32) echo peer-compile;;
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
    accept:64) echo acceptance-seccomp;;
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

# Every check key execute.py can name: the slug of each base Check/require()
# literal, then the allow-listed exception classes. test_platform_stage_diagnostics
# keeps this list equal to the verifier.
pt_accept_checks=(
  a-process-has-its-root-in-a-host-folder-after-stop a-process-holds-a-host-file-open-after-stop
  a-process-maps-a-host-file-after-stop a-process-of-the-unit-could-not-be-inspected
  a-process-runs-in-another-mount-namespace-after-stop
  a-process-works-in-a-host-folder-after-stop
  all-captured-processes-exited-before-stop candidate-reported-startup-failure
  duplicate-evidence-key early-end-of-evidence expected-one-new-sealed-leaf granted-file-mode-or-owner-changed
  host-file-replaced-during-the-run host-tree-changed host-tree-differs-from-the-peer-view incomplete-fixture-write
  ineligible-disposable-exact-project ineligible-host-tree invalid-evidence-metadata invalid-evidence-metadata-length
  invalid-peer-result invalid-startup-refusal jail-build-leaf-left-at-placement
  missing-exact-successful-test missing-expected-boundary-receipt
  more-than-one-write-after-the-move no-definite-child-exit no-jail-build-before-placement
  no-live-observation-before-stop open-file-limit-below-the-file-cap
  original-processes-or-sealed-leaf-survived-stop outside-tree-changed
  peer-did-not-observe-original-ro-file peer-did-not-observe-original-rw-file
  peer-did-not-observe-the-authorized-original-bytes peer-did-not-read-back-the-write
  peer-did-not-read-every-granted-file peer-did-not-read-the-granted-bytes
  peer-did-not-read-the-granted-object-again peer-reported-a-failed-step peer-step-not-on-the-host peer-survived-stop
  peer-view-differs-from-the-host-tree
  qualification-needs-an-unused-delegated-parent ready-leaf-has-no-live-processes run-created-a-forbidden-object
  sealed-leaf-disappeared-or-changed sealed-leaf-is-not-live
  unexpected-acceptance-identity-or-scenario unexpected-cgroup-membership
  unexpected-kernel-record unexpected-peer-result unexpected-placement
  unexpected-replacement-leaf unexpected-sealed-leaf-name unexpected-witness-length
  unlisted-listener-received-traffic witness-bytes-changed
  wrong-architecture wrong-scenario wrong-start-receipt wrong-stop-receipt
  exception-brokenpipeerror exception-connectionabortederror exception-connectionrefusederror
  exception-connectionreseterror exception-error exception-fileexistserror
  exception-filenotfounderror exception-jsondecodeerror exception-keyerror exception-oserror
  exception-other exception-permissionerror exception-timeouterror exception-timeoutexpired
  exception-typeerror exception-unicodedecodeerror exception-valueerror
)

# Every step key: none, the verifier's own steps, the peer's steps
# (witness.PEER_STEPS, by code or name) and other for an unknown one. Kept
# equal by the same test.
pt_accept_steps=(
  none other read-a read-b refuse-write-a hide-sibling write-request held-inode-pwrite
  refuse-write-b reread-request reread-b
  open-rw-b refuse-truncate-b refuse-append-b refuse-chmod-b refuse-utimes-b
  refuse-fallocate-b refuse-shared-map-b
  read-file refuse-write-file files-request write-file reread-file select-lane seed
  ro-tree ro-hidden ro-create ro-mkdir ro-unlink ro-rename ro-chmod ro-truncate ro-open-write
  rw-create rw-mkdir rw-write rw-fsync rw-truncate rw-rename-file rw-rename-dir rw-unlink rw-rmdir
  rw-setid rw-symlink rw-link rw-mkfifo rw-reserved rw-shared-write rw-shared-read
  move-open move-step1 move-wait move-write move-gone rw-tree big-read big-write big-fsync
  folders-tree folder-rw folder-ro cross-rename contract-b write-b live-read live-wait live-reread live-new groups
  held-inode-bytes unchanged-mode-b unchanged-held-b unchanged-granted unchanged-replacement unchanged-a
  unchanged-sibling unchanged-guard deny-listener leaf-alive unchanged-after-stop move-out host-tree live-update drain
  build-leaf
)

# The verifier's one-line summary of a failed acceptance run (execute.py, on
# a descriptor that only the verifier holds). Printed only when every byte is
# printable ASCII, the line has the fixed keys and allow-listed values, and
# its phase equals the unit status; otherwise `unavailable`, never the bytes.
# A diagnostic, not evidence. execute.py is not dumpable, so the same-UID
# candidate cannot open its fd 3 through /proc; this check is the second guard.
# A second line, the drain check's facts on a process it could not inspect
# (`drain pid=... cmdline=...`, escaped by witness.py, no `#`), is printed
# after the record only when the record is printed.
# usage: pt_accept_detail <file> <unit status>
pt_accept_detail() {
  local LC_ALL=C record='' note='' second=no size
  local re='^phase=([0-9]{2,3}) check=([a-z0-9]+(-[a-z0-9]+)*) step=([a-z0-9]+(-[a-z0-9]+)*) harness=(none|running|exit:[0-9]{1,3}|signal:[0-9]{1,2}) transcript=(absent|ok|failed|other) bytes=[0-9]{1,6}$'
  local note_re='^drain( [a-z]+=[!-~]+){1,8}$'
  if [[ -f $1 && ! -L $1 ]]; then
    size=$(stat -c %s -- "$1")
    if (( size > 0 && size <= 930 )) && [[ $(tr -d ' -~\n' < "$1" | wc -c) == 0 && $(wc -l < "$1") -le 2 ]]; then
      local extra=''
      {
        IFS= read -r record || true
        # A second line, even an empty one, must be a note.
        if IFS= read -r note || [[ -n $note ]]; then second=yes; fi
        IFS= read -r extra || true
      } < "$1"
      [[ -z $extra ]] || record=''
      (( ${#record} <= 160 )) || record=''
      # A second line that is not a note makes the whole file unavailable.
      [[ $second == no || ( ${#note} -le 768 && $note =~ $note_re && $note != *'#'* ) ]] || record=''
    fi
  fi
  local phase='' check='' step='' known=no named=no item
  if [[ $record =~ $re ]]; then
    phase=${BASH_REMATCH[1]} check=${BASH_REMATCH[2]} step=${BASH_REMATCH[4]}
  fi
  for item in "${pt_accept_checks[@]}"; do
    [[ $item != "$check" ]] || known=yes
  done
  for item in "${pt_accept_steps[@]}"; do
    [[ $item != "$step" ]] || named=yes
  done
  # A note belongs to the drain check only.
  [[ $second == no || ( $check == a-process-of-the-unit-could-not-be-inspected && $step == drain ) ]] || known=no
  if [[ $known == yes && $named == yes && $phase == "$2" ]]; then
    printf 'Platform accept detail (diagnostic, not evidence): %s\n' "$record"
    [[ $second == no ]] || printf 'Platform accept note (unit process facts, not evidence): %s\n' "$note"
  else
    printf 'Platform accept detail: unavailable\n'
  fi
}

# The failing test's panic or `Error:` lines that execute.py picked from the
# harness transcript (fd 4). Untrusted candidate text, never parsed: at most
# 2 lines and 300 bytes; bytes outside ' '..'~' are dropped and `#` becomes
# `\x23`, so no line holds `##[` (the runner parses that anywhere in a line);
# the fixed prefix keeps `::` and `Platform ` out of column 0.
# usage: pt_accept_panic <file>
pt_accept_panic() {
  local LC_ALL=C text line left=300 n=0
  [[ -f $1 && ! -L $1 ]] || return 0
  text=$(head -c 1024 -- "$1" | tr -cd ' -~\n' | sed 's/#/\\x23/g') || return 0
  while (( n < 2 && left > 0 )) && IFS= read -r line; do
    [[ -n $line ]] || continue
    line=${line:0:left}
    left=$(( left - ${#line} ))
    n=$(( n + 1 ))
    printf 'Platform accept panic (candidate text, not evidence): %s\n' "$line"
  done <<< "$text"
}

pt_unit() {
  local unit=$1 status label
  shift
  printf 'Platform unit start: %s\n' "$unit"
  if "$@"; then
    printf 'Platform unit completed: %s\n' "$unit"
  else
    status=$?
    label=$(pt_failure_label "$unit" "$status")
    printf 'Platform unit failed: %s; phase=%s; status=%d\n' "$unit" "$label" "$status" >&2
    return "$status"
  fi
}

# Fixed categories for one run of the trusted fixture F (ns-reference.c).
# Status = label base (70 exact, 80 different, 90 unreadable, 110 component,
# 120 bare "unconfined") + the first namespace step not done (0-4; 5 = all).
pt_control_profile() {
  case $1 in
    7[0-5]) echo expected;; 8[0-5]) echo different;; 9[0-5]) echo unreadable;;
    11[0-5]) echo expected-component;; 12[0-5]) echo bare-unconfined;;
    56|57) echo change-refused;; *) echo unknown;;
  esac
}

pt_control_phase() {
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

# Only a status with its exact PTN1 record from inside F counts.
#   denied   label is exactly the expected one ("unconfined"); userns refused
#   granted  label is exactly the expected profile; all maps written
#   no-grant change_onexec or its exec refused, or userns refused under any label
pt_control_verdict() {
  local id=$1 expect=$2 status=$3 proof=$4 profile phase record=mismatch ok=false
  profile=$(pt_control_profile "$status")
  phase=$(pt_control_phase "$status")
  if [[ $profile != unknown && -f $proof && ! -L $proof ]] && cmp -s -- "$proof" <(printf 'PTN1:%s' "$status"); then
    record=match
    case $expect:$status in
      denied:70|denied:71|granted:75|no-grant:5[67]|no-grant:[789][01]|no-grant:1[12][01]) ok=true;;
    esac
  fi
  printf 'Platform control %s: profile=%s; phase=%s; record=%s; expected=%s; passed=%s\n' \
    "$id" "$profile" "$phase" "$record" "$expect" "$ok"
  [[ $ok == true ]]
}

# NC7: only the launcher's exit status and the fixed prefix of its first
# stderr line are read; the line itself is never printed.
pt_probe_verdict() {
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
  printf 'Platform control %s: launcher=%s; expected=%s; passed=%s\n' "$id" "$seen" "$expect" "$ok"
  [[ $ok == true ]]
}
