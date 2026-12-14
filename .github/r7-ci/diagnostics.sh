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
