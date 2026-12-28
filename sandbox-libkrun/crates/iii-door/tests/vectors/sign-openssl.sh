#!/usr/bin/env bash
# Writes the `.iii-sig` file of PAYLOAD to stdout, with stock tools only
# (openssl, printf, cut, od, tr, tail): the commands the release `sign` job
# and the CI test lanes run inline (they run no repository code).
# See ../../DESIGN-NOTES.md, "Signing with openssl".
#
# Usage: sign-openssl.sh <ed25519 key.pem> <payload> <vmm|jail> <x86_64|aarch64> <epoch>
set -euo pipefail
key=$1 payload=$2 role=$3 arch=$4 epoch=$5
case $role in vmm | jail) ;; *) echo "bad role: $role" >&2; exit 2 ;; esac
case $arch in x86_64 | aarch64) ;; *) echo "bad arch: $arch" >&2; exit 2 ;; esac
[[ $epoch =~ ^(0|[1-9][0-9]{0,9})$ ]] && ((epoch <= 4294967295)) || { echo "bad epoch: $epoch" >&2; exit 2; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Key id: the first 16 hex of sha256 over the 32 raw public key bytes (the
# last 32 bytes of the SubjectPublicKeyInfo DER).
keyid=$(openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | openssl dgst -sha256 -r | cut -c1-16)

# Signed message: "iii-door/v1\0" role "\0" arch "\0" epoch (u32 BE) sha256(payload).
{
  printf 'iii-door/v1\0%s\0%s\0' "$role" "$arch"
  printf "$(printf '\\%03o\\%03o\\%03o\\%03o' $((epoch >> 24 & 255)) $((epoch >> 16 & 255)) $((epoch >> 8 & 255)) $((epoch & 255)))"
  openssl dgst -sha256 -binary "$payload"
} >"$tmp/message"

# Ed25519 (pure, deterministic): the same bytes on every run.
openssl pkeyutl -sign -rawin -inkey "$key" -in "$tmp/message" -out "$tmp/sig"
sig=$(openssl base64 -A -in "$tmp/sig")

printf 'iii-sig v1\nrole %s\narch %s\nepoch %s\nkey %s\nsig %s\n' "$role" "$arch" "$epoch" "$keyid" "$sig"
