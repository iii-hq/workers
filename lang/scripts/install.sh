#!/bin/sh
# Installs the iii compiler for this user:  curl -fsSL <place>/install.sh | sh
#   III_LANG_FROM  where the archives are, a URL or a folder      III_LANG_HOME  where it goes, default ~/.iii/lang
set -eu
from=${III_LANG_FROM:-@FROM@}; home=${III_LANG_HOME:-$HOME/.iii/lang}; bin=$HOME/.local/bin
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) t=x86_64-unknown-linux-gnu;; Linux-aarch64|Linux-arm64) t=aarch64-unknown-linux-gnu;;
  Darwin-arm64) t=aarch64-apple-darwin;; Darwin-x86_64) t=x86_64-apple-darwin;;
  *) echo "error: there is no iii compiler for $(uname -sm)" >&2; exit 1;;
esac
new=$(mktemp -d); trap 'rm -rf "$new"' EXIT INT TERM
get() { case $from in http*) curl -fsSL --retry 5 --connect-timeout 10 "$from/$1" -o "$new/$1";; *) cp "$from/$1" "$new/$1";; esac; }
get "lang-$t.tar.gz"; get "lang-$t.sha256"
if command -v sha256sum >/dev/null 2>&1; then sum=$(sha256sum "$new/lang-$t.tar.gz"); else sum=$(shasum -a 256 "$new/lang-$t.tar.gz"); fi
[ "${sum%% *}" = "$(cut -d' ' -f1 "$new/lang-$t.sha256")" ] || { echo "error: the archive is not the one that was released, nothing is installed" >&2; exit 1; }
mkdir -p "$home.new" "$bin"; tar -xzf "$new/lang-$t.tar.gz" -C "$home.new"
"$home.new/lang" learn > /dev/null || { rm -rf "$home.new"; echo "error: the compiler does not run on this machine" >&2; exit 1; }
# The old one goes when the new one is there.
rm -rf "$home.old"; [ ! -e "$home" ] || mv "$home" "$home.old"; mv "$home.new" "$home"; rm -rf "$home.old"
ln -sf "$home/lang" "$bin/iiic"
echo "iiic is in $bin"
case ":$PATH:" in *":$bin:"*) ;; *) echo "add it to your PATH:  export PATH=\"$bin:\$PATH\"";; esac
echo "start with:  iiic new hello && iiic test hello"
