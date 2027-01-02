#!/bin/bash
# Makes a Linux machine ready for run.py: a plain user `ci`, CI's pinned tools, both repositories at a commit, and the programs the
# suites need. Run it as root; again is fine. Everything is under $SUITES_WORK (/work).
#
#   III=<clone of iii-hq/iii> WORKERS=<clone of iii-hq/workers> bash setup.sh [engine] [workers] [iiic] [iii]
#
# Without names: all four. `engine`: both repositories and the engine. `workers`: the original workers that others need.
# `iiic`: the compiler. `iii`: every worker written in iii.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
W=${SUITES_WORK:-/work} III=${III:?a clone of iii-hq/iii} WORKERS=${WORKERS:-$(git -C "$here" rev-parse --show-toplevel)}
parts=" ${*:-engine workers iiic iii} "
wants() { [[ $parts == *" $1 "* ]]; }
ci() { local d=$1; shift; setpriv --reuid ci --regid ci --init-groups env -u BASH_ENV -u RUSTUP_TOOLCHAIN -u npm_config_userconfig bash -c '. '"$W"'/env.sh; cd "$0" && exec "$@"' "$d" "$@"; }
get() { # get <url> <sha256> <folder> [levels]: an archive whose content is known
  [[ -d $3 ]] && return; local f; f=$(mktemp); curl -fsSL "$1" -o "$f"; echo "$2  $f" | sha256sum -c --quiet
  mkdir -p "$3"; if [[ $1 == *.zst ]]; then tar --zstd -xf "$f" -C "$3" --strip-components="${4:-0}"; else tar -xzf "$f" -C "$3" --strip-components="${4:-0}"; fi; rm "$f"
}

command -v zstd ip bats rg mold glslc >/dev/null || { apt-get update -qq; DEBIAN_FRONTEND=noninteractive apt-get install -y -qq zstd iproute2 zsh bats ripgrep libcap-ng-dev libvulkan-dev glslc spirv-headers musl-tools mold lld shellcheck jq redis-server tmux >/dev/null; }
id ci >/dev/null 2>&1 || useradd -m -d "$W" -s /bin/bash ci
getent group docker >/dev/null && usermod -aG docker ci
mkdir -p "$W"/{bin,bins/in-iii,ca,logs,results,run,tools}
cat "${SSL_CERT_FILE:-/etc/ssl/certs/ca-certificates.crt}" > "$W/ca/ca.crt"; chmod 644 "$W/ca/ca.crt"
sed "s#/work#$W#g" "$here/env.sh" > "$W/env.sh"
printf '#!/bin/sh\nexec corepack pnpm "$@"\n' > "$W/bin/pnpm"; chmod 755 "$W/bin/pnpm"
[[ -x $W/bin/sccache ]] || { curl -fsSL https://github.com/mozilla/sccache/releases/download/v0.12.0/sccache-v0.12.0-x86_64-unknown-linux-musl.tar.gz | tar xz -C "$W/tools"; cp "$W"/tools/sccache-*/sccache "$W/bin/"; }
get https://github.com/leanprover/lean4/releases/download/v4.27.0/lean-4.27.0-linux.tar.zst 056e2dc8564fc064a801e69f3eb18c044b9b546bc8b0e5a2c00247f8a1cb8ce6 "$W/tools/lean" 1
get https://github.com/kovalang-org/kova/releases/download/v0.4.0/kova-linux-x86_64.tar.gz 6cf486d2678b7af98aba94a5cf06483afbecd9723443c649418a06c6bb0f97a9 "$W/tools/kova" 1
get https://github.com/anomalyco/blood/releases/download/v0.0.23/blood-0.0.23-linux-x86_64.tar.gz 22bc7b4896607dfc0d69dab91db54416b94367b81646e77d12054f682866ec9a "$W/tools/blood"
[[ -x $W/tools/pwsh/pwsh ]] || { mkdir -p "$W/tools/pwsh"; curl -fsSL https://github.com/PowerShell/PowerShell/releases/download/v7.5.4/powershell-7.5.4-linux-x64.tar.gz | tar xz -C "$W/tools/pwsh"; chmod +x "$W/tools/pwsh/pwsh"; }
[[ -x $W/tools/git/bin/git ]] || { curl -fsSL https://github.com/git/git/archive/refs/tags/v2.47.1.tar.gz | tar xz -C "$W/tools"; make -s -C "$W/tools/git-2.47.1" -j"$(nproc)" prefix="$W/tools/git" NO_CURL=1 NO_GETTEXT=1 NO_TCLTK=1 NO_PERL=1 NO_PYTHON=1 NO_EXPAT=1 install; }
[[ -x $W/bin/actionlint ]] || curl -fsSL https://github.com/rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_linux_amd64.tar.gz | tar xz -C "$W/bin" actionlint
ln -sf "$W/tools/kova/kova" "$W/tools/blood/blood" "$W/tools/pwsh/pwsh" "$W/bin/"
for p in uv bun; do [[ -x $W/bin/$p ]] || cp -L "$(readlink -f "$(command -v $p)")" "$W/bin/$p"; done
[[ -n ${CHROMIUM:-} || -e $W/bin/chromium ]] || CHROMIUM=$(readlink -f /opt/pw-browsers/chromium || true)
[[ -z ${CHROMIUM:-} ]] || ln -sfn "$CHROMIUM" "$W/bin/chromium"
for r in iii:"$III" workers:"$WORKERS"; do # what is committed there, not what lies in the folder
  n=${r%%:*} from=${r#*:}; [[ -d $W/$n/.git ]] || git clone -q --no-hardlinks "$from" "$W/$n"
  git -c safe.directory='*' -C "$W/$n" fetch -q "$from" HEAD; git -c safe.directory='*' -C "$W/$n" checkout -q --force --detach FETCH_HEAD
done
chown -R ci:ci "$W/iii" "$W/workers"; find "$W" -maxdepth 2 -not -user ci -not -path "$W/run/*" -exec chown -h ci:ci {} +
[[ -x $W/tools/gcs/fake-gcs-server ]] || { mkdir -p "$W/tools/gcs"; curl -fsSL https://github.com/fsouza/fake-gcs-server/releases/download/v1.52.2/fake-gcs-server_1.52.2_Linux_amd64.tar.gz | tar xz -C "$W/tools/gcs"; }
sherpa=sherpa-onnx-v1.13.7-linux-x64-static-no-tts-lib.tar.bz2
[[ -f $W/tools/sherpa/$sherpa ]] || curl -fsSL --create-dirs -o "$W/tools/sherpa/$sherpa" "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.7/$sherpa"
[[ -d $W/harness-e2e ]] || ci "$W" git clone -q --depth 1 https://github.com/iii-hq/harness-e2e "$W/harness-e2e"
[[ -d $W/tools/claude-plugin ]] || ci "$W" git clone -q --depth 1 https://github.com/iii-hq/agent-plugins-claude "$W/tools/claude-plugin"
[[ -x $W/.cargo/bin/rustup ]] || { curl -fsSL https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init -o "$W/bin/rustup-init"; chmod 755 "$W/bin/rustup-init"; ci "$W" "$W/bin/rustup-init" -y -t x86_64-unknown-linux-musl --no-modify-path --profile minimal --default-toolchain 1.97.1 -c clippy,rustfmt; }

if wants engine; then
  ci "$W/iii" corepack pnpm install --frozen-lockfile
  ci "$W/iii" cargo build --locked -p iii --all-features
  install -o ci "$W/iii/target/debug/iii" "$W/bins/iii-debug"; cp -p "$W/bins/iii-debug" "$W/bins/iii"
fi
if wants workers; then
  ci "$W/workers" corepack pnpm install --frozen-lockfile
  ci "$W/workers" corepack pnpm -r --no-bail --workspace-concurrency=3 run build || echo "some frontends do not build; the suites that need them will say so"
  ci "$W/workers" .github/scripts/harness_stack_build.sh --profile ci --bin-dir "$W/bins" $(cat "$here/programs.txt")
  # For musl it has no ONNX Runtime in it, which comes from a host that not every network lets through.
  ci "$W/workers" env CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 cargo build --locked --release --target x86_64-unknown-linux-musl --manifest-path iii-directory/Cargo.toml --target-dir target/directory
  ci "$W/workers" cp target/directory/x86_64-unknown-linux-musl/release/iii-directory "$W/bins/"; rm -rf "$W/workers/target"
fi
if wants iiic; then ci "$W/iii/lang" bash "$here/iiic.sh" "$W"; fi
if wants iii; then ci "$W/workers" bash "$here/in-iii.sh" "$W"; fi
