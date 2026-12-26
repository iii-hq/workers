#!/usr/bin/env bash
# The signed door in a CI test job (design §7): an EPHEMERAL Ed25519 key per
# job, made here with openssl. No secret; only the door on this runner trusts
# the key, and the key lives in $RUNNER_TEMP/door-ci-key.
#
#   door_ci.sh install <musl dir> [--dev-key]
#     openssl genpkey ── key.pem ── key.pub ── sudo <musl dir>/iii-door install --trust-key key.pub
#     --dev-key: also this user's dev key (<passwd home>/.config/iii/dev-key),
#     with which a dev build self-signs payloads that have no signature file.
#
#   door_ci.sh sign <musl dir> <path>...
#     <folder>:          <folder>/iii-jail.iii-sig over <musl dir>/iii-jail (role jail)
#     <adapter binary>:  the same in its folder, and on x86_64
#                        <folder>/sandbox-libkrun.iii-sig over the binary (role vmm)
#
# A binary finds a signature beside itself, so sign the folder of each binary
# that runs the door (the adapter's, target/debug/deps for the test binaries)
# after the last build that changes it. The signing commands are the crate's
# tests/vectors/sign-openssl.sh (DESIGN-NOTES.md, "Signing with openssl").
set -euo pipefail

usage() {
  echo "usage: $0 install <musl dir> [--dev-key] | sign <musl dir> <path>..." >&2
  exit 2
}
(( $# >= 2 )) || usage
command=$1 musl=$2
shift 2
repo=$(cd "$(dirname "$0")/../.." && pwd)
crate=$repo/sandbox-libkrun/crates/iii-door
key=${RUNNER_TEMP:?}/door-ci-key
arch=$(uname -m)
case $arch in x86_64 | aarch64) ;; *) echo "the door has no arch $arch" >&2; exit 1 ;; esac
epoch=$(<"$crate/EPOCH")
[[ $epoch =~ ^[1-9][0-9]{0,9}$ ]] || { echo "bad EPOCH: $epoch" >&2; exit 1; }

# The 32 raw bytes at the end of a key's DER, as 64 lowercase hex and LF.
raw_hex() { tail -c 32 | od -An -v -tx1 | tr -d ' \n'; echo; }

sign_one() { # <payload> <role> <signature file>
  bash "$crate/tests/vectors/sign-openssl.sh" "$key/key.pem" "$1" "$2" "$arch" "$epoch" >"$3.tmp"
  chmod 0644 "$3.tmp"
  mv -f "$3.tmp" "$3"
  echo "signed $1 (role $2) into $3"
}

case $command in
  install)
    dev=false
    case ${1-} in '') ;; --dev-key) dev=true ;; *) usage ;; esac
    [[ ! -e $key ]] || { echo "$key already exists: one install per job" >&2; exit 1; }
    (umask 077 && mkdir "$key" && openssl genpkey -algorithm ed25519 -out "$key/key.pem")
    openssl pkey -in "$key/key.pem" -pubout -outform DER | raw_hex >"$key/key.pub"
    if $dev; then
      home=$(getent passwd "$(id -u)" | cut -d: -f6)
      [[ ! -e $home/.config/iii/dev-key ]] || { echo "$home/.config/iii/dev-key already exists" >&2; exit 1; }
      (umask 077 && mkdir -p "$home/.config/iii")
      (umask 077 && openssl pkey -in "$key/key.pem" -outform DER | raw_hex >"$home/.config/iii/dev-key")
      install -m 0644 "$key/key.pub" "$home/.config/iii/dev-key.pub"
    fi
    sudo "$musl/iii-door" install --trust-key "$key/key.pub"
    /usr/local/libexec/iii/iii-door --abi
    cat /usr/local/libexec/iii/iii-door.trust
    ;;
  sign)
    (( $# >= 1 )) || usage
    [[ -f $key/key.pem ]] || { echo "no key: run '$0 install' first" >&2; exit 1; }
    for path in "$@"; do
      if [[ -d $path ]]; then
        sign_one "$musl/iii-jail" jail "$path/iii-jail.iii-sig"
      elif [[ -f $path ]]; then
        sign_one "$musl/iii-jail" jail "$(dirname "$path")/iii-jail.iii-sig"
        if [[ $arch == x86_64 ]]; then
          sign_one "$path" vmm "$(dirname "$path")/sandbox-libkrun.iii-sig"
        fi
      else
        echo "$path is not a folder or a file" >&2
        exit 1
      fi
    done
    ;;
  *) usage ;;
esac
