---
name: iii-storage
description: Uploads files to the storage of the iii engine on this machine and gives the user links to them, an iii://storage/... link that opens the file in the iii app's Storage (tapped in the app's terminal or chat) and a signed download link. Use it whenever you send, share, upload, deliver or hand over a file for the user to see, review or download (a screenshot, a recording, a report, a build, a log, an archive), when the user asks to put a file in a storage bucket, or for a new link to a file already uploaded. Finds the engine and its buckets by itself; nothing to configure.
---

# iii storage: hand the user a file

The iii engine's `storage` worker keeps files in **buckets** (a folder on the engine's machine, or S3, R2 or GCS).
You upload a file there with a signed upload link, check it arrived whole, and give the user two links:

- **`iii://storage/<bucket>/<key>`**: tapped in the iii app's terminal or chat, it opens the file in the app's
  Storage, with its preview. It never expires, and it opens only in the iii app connected to the same engine.
- **a signed download link**, valid for 24 hours, for a browser or another program.

Every command below works in bash (3.2 or later) and zsh, on Linux and macOS. Copy each block whole and change only
the lines at its top that say so, keeping each value in single quotes (a `'` inside a value is written `'\''`).

This skill hands the user a file. For a backend whose users upload and download their own files (signed URLs handed
out by a domain function, never the bytes through the engine), use the `iii-backend` skill.

## What you need

```bash
# Check the tools.
for tool in iii jq curl; do command -v "$tool" >/dev/null 2>&1 || echo "missing: $tool"; done
```

If something is missing, tell the user what and how to install it, and install it only when they agree:

- `iii`: `curl -fsSL https://install.iii.dev/iii/main/install.sh | sh` (then `~/.local/bin` must be on `PATH`).
- `jq`: macOS 15 and later ship `/usr/bin/jq`; otherwise `brew install jq`, `sudo apt-get install -y jq` or
  `sudo dnf install -y jq`.
- `curl`: macOS ships it; `sudo apt-get install -y curl` or `sudo dnf install -y curl`.

## 1. Find the engine

Use the first of these that applies, then keep that engine for the rest of the conversation:

1. **The user named one** (a port, a `ws://` address, a project): use that one only. Check it in step 2; if it does
   not answer or has no storage, say so and stop. Never fall back to another engine on your own.
2. Otherwise run the block below. It tries iii's default address, `ws://127.0.0.1:49134`, and keeps it when the
   storage worker answers there. Else it asks `iii ps --json` for every engine on this machine and drops those
   that answer without a storage worker: one left is used; with several, the one whose compose project holds the
   current folder; when any engine did not answer at all, or nothing settles it, it lists them for the user.

Do not rely on `III_URL`: the iii app's terminal removes it, and a stray one points elsewhere. Always pass
`--engine`.

```bash
# Find the engine that runs the storage worker.
NEED=storage::listBuckets
HERE=$(pwd -P)  # an engine whose compose project holds this folder is the one, when several answer
probe() {  # prints ok, absent (the engine answers but runs no such function) or why it did not answer
  r=$(iii --no-update-check trigger "$NEED" --engine "$1" --timeout-ms "$2" </dev/null 2>&1 >/dev/null) && { echo ok; return; }
  case "$r" in (*function_not_found*) echo absent; return ;; esac
  r=$(printf '%s\n' "$r" | sed -n '/^Error: /,$p' | sed '1s/^Error: //')
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  r=$(printf '%s\n' "${m:-$r}" | head -1 | cut -c1-160); echo "${r:-no answer}"
}
default=$(probe ws://127.0.0.1:49134 5000)
if [ "$default" = ok ]; then
  echo "engine: ws://127.0.0.1:49134 (the default port)"
elif ! ps=$(iii --no-update-check ps --json </dev/null 2>&1) || ! rows=$(printf '%s\n' "$ps" |
    jq -r '.[] | select(.kind == "engine") | .pid as $p | (.compose_file // "-") as $c
      | ((.ports // []) | if length == 0 then ["-"] else . end)[] | "\($p)\t\(.)\t\($c)"' 2>/dev/null); then
  echo "error: could not list the engines on this machine (iii ps --json): $(printf '%s\n' "$ps" | head -1 | cut -c1-160)"
else
  seen=$(printf '%s\n' "$rows" | while IFS=$'\t' read -r pid port compose; do
      [ -n "$pid" ] || continue
      if [ "$port" = - ]; then r='its port is unknown'
      elif [ "$port" = 49134 ]; then r=$default
      else r=$(probe "ws://127.0.0.1:$port" 10000); fi
      [ "$r" = absent ] || printf '%s\t%s\t%s\t%s\n' "$pid" "$port" "$compose" "$r"
    done | awk -F'\t' '$4 == "ok" { if (!($1 in ok)) print; ok[$1] = 1; next } !($1 in other) { other[$1] = $0 }
      END { for (p in other) if (!(p in ok)) print other[p] }')
  found=$(printf '%s\n' "$seen" | awk -F'\t' '$4 == "ok"')
  unsure=$(printf '%s\n' "$seen" | awk -F'\t' 'NF && $4 != "ok"')
  mine=$(printf '%s\n' "$found" | while IFS=$'\t' read -r pid port compose r; do
    [ -n "$HERE" ] && [ -n "$pid" ] && [ "$compose" != - ] || continue
    case "$HERE/" in ("${compose%/*}/"*) printf '%s\t%s\n' "$port" "$compose" ;; esac
  done)
  if [ -z "$found$unsure" ]; then
    echo "none: no engine on this machine answers $NEED"
  elif [ -z "$unsure" ] && [ "$(printf '%s\n' "$found" | grep -c .)" = 1 ]; then
    printf '%s\n' "$found" | while IFS=$'\t' read -r pid port compose r; do echo "engine: ws://127.0.0.1:$port (compose: $compose)"; done
  elif [ -z "$unsure" ] && [ "$(printf '%s\n' "$mine" | grep -c .)" = 1 ]; then
    printf '%s\n' "$mine" | while IFS=$'\t' read -r port compose; do echo "engine: ws://127.0.0.1:$port (the compose project of this folder: $compose)"; done
  else
    echo "ask: more than one engine could be the one; ask the user which to use:"
    printf '%s\n' "$found" "$unsure" | while IFS=$'\t' read -r pid port compose r; do
      [ -n "$pid" ] || continue
      if [ "$r" = ok ]; then note="answers $NEED"; else note="did not answer: $r"; fi
      if [ "$port" = - ]; then where="engine pid $pid"; else where="ws://127.0.0.1:$port"; fi
      echo "  $where  compose: $compose  ($note)"
    done
  fi
fi
```

- `engine: <address>`: use that address as `ENGINE` below.
- `ask: ...`: show the user the list (address, compose project, and whether it answered) and ask which engine.
  Never pick one yourself: an engine that did not answer in time may be the right one, busy or starting.
- `none: ...`: tell the user that no engine on this machine runs the storage worker (the iii app's Storage tab
  offers to install it), and stop. Do not install workers or start engines yourself.
- `error: ...`: the engines on this machine could not be listed. Say so (with the reason), ask the user for the
  engine's address, and check it in step 2.

## 2. Pick the bucket

```bash
# List the buckets.
ENGINE='<the engine address from step 1>'
err=$(mktemp "${TMPDIR:-/tmp}/iii-storage.XXXXXX") || exit 1
if list=$(iii --no-update-check trigger storage::listBuckets --engine "$ENGINE" --timeout-ms 10000 </dev/null 2>"$err"); then
  printf '%s\n' "$list" |
    jq -r 'if (.buckets | length) == 0 then "none: the storage worker has no bucket" else .buckets[]
      | "\(.name)\t\(.provider)\t\(if .error then "unavailable: \(.error)" elif .direct_downloads == false then "no signed links" else "ok" end)" end'
else
  r=$(sed -n '/^Error: /,$p' "$err" | sed '1s/^Error: //'); [ -n "$r" ] || r=$(cat "$err")
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  echo "error: $(printf '%s' "${m:-$r}" | head -c 400)"
fi
rm -f "$err"
```

Each line is a bucket's name, its provider and whether it can take the file (`ok`), or `none:`, or `error:` (the
engine did not answer, or has no storage worker: say so and stop). Then:

- **The user named a bucket:** use it if it is listed and `ok`; otherwise say what the list shows and stop.
- **One `ok` bucket:** use it.
- **Several:** list them (name and provider) and ask which one. Never pick one yourself, and never take a bucket
  for public because of its name or provider.
- **None** (or none `ok`): stop and explain. The storage has no bucket that can take the file; the user adds one in
  the iii app (Storage, **New bucket**) or the iii console's Storage page, or in the storage worker's
  configuration (the `storage` entry, a `buckets:` map: `provider: local` keeps files in a folder on the engine's
  machine). Show the `unavailable:` reason if there is one. Adding or changing buckets is the user's call: never
  do it yourself.

Remember the engine and the bucket for the rest of the conversation unless the user picks others.

## 3. Before you upload

1. **Look at what you send.** Read the text, view the image, check a video's frames. You answer for it.
2. **No secrets.** Never upload `.env` files, private keys, tokens, passwords, credentials, production database
   dumps or personal data. The upload block refuses the obvious file names and stops when a text file contains
   something shaped like a key or token (it prints only line numbers); the rest is your judgement. If the user
   needs the content, give them a copy without the secret. A match that is not a secret (an example, a
   placeholder): show the user the lines and upload only when they say so.
3. **A folder becomes one file**, unless each file needs its own link (then upload them together, step 4): the
   block below checks every file of the folder first (the names and the text) and packs it only when nothing
   looks like a secret. The upload block checks every archive again (`.tar`, `.tar.gz`, `.tgz`, `.zip`…), the
   names and the contents of its members, so an archive the user hands you is checked too.
4. **A name that says what it is:** `login-error.png`, not `img1.png`; `q3-report.md`, not `out.md`. The upload
   removes accents and spaces from the name (`Résumé final.pdf` becomes `Resume-final.pdf`).
5. **Where it goes.** The key is `<project>/<YYYY-MM-DD>/<file>`: `<project>` is the name of the git repository of
   the current folder (inside a git worktree, the main checkout's name), else `files`. When the user asks for a
   folder, set `FOLDER` (`reports/q3`); it replaces `<project>/<YYYY-MM-DD>`.
6. **Never overwrite.** A key that exists is never replaced: the new file gets `-2`, `-3`… before its extension.
   A new version of a file is a new key, so any reference to it (a link in a document) changes too. The check
   happens just before the upload, and the storage worker's signed upload has no "only if absent" condition: two
   uploads of the same name into the same folder at the same moment can both find the key free, and the later one
   replaces the earlier. Never run two uploads of the same name at once.

```bash
# Pack a folder into one archive.
FOLDER_TO_PACK='<the folder>'
NAME='<a short name for the archive, without .tar.gz>'

case "$FOLDER_TO_PACK$NAME" in (*'<'*) echo "stopped: fill in FOLDER_TO_PACK and NAME first"; exit 1 ;; esac
case "$NAME" in (*/* | .* | -*) echo "stopped: NAME is a plain name, like q3-report"; exit 1 ;; esac
out="${TMPDIR:-/tmp}"; out="${out%/}/$NAME.tar.gz"
[ ! -e "$out" ] && [ ! -L "$out" ] || { echo "stopped: $out exists; pick another NAME"; exit 1; }
secret_name() {  # a file whose name alone says it holds a secret
  case "$(printf '%s' "${1##*/}" | tr '[:upper:]' '[:lower:]')" in
    (.env | .env.* | *.pem | *.key | *.p12 | *.pfx | *.jks | *.keystore | *.kdbx | *.ovpn | id_rsa* | id_dsa* | \
    id_ecdsa* | id_ed25519* | .netrc | .npmrc | .pypirc | .pgpass | .git-credentials | credentials | credentials.json | \
    *.dump) return 0 ;;
  esac
  return 1
}
scan() {  # text shaped like a private key or an API token (grep's own options and files go last)
  LC_ALL=C grep -IE -e '-----BEGIN ([A-Z]+ )*PRIVATE KEY' -e 'AKIA[0-9A-Z]{16}' \
    -e '(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36}' -e 'github_pat_[A-Za-z0-9_]{20,}' -e 'glpat-[A-Za-z0-9_-]{20}' \
    -e 'xox[abprs]-[A-Za-z0-9-]{10,}' -e '(^|[^A-Za-z0-9_-])sk-[A-Za-z0-9_-]{20,}' -e 'AIza[0-9A-Za-z_-]{35}' "$@"
}
( cd -- "$FOLDER_TO_PACK" || { echo "stopped: $FOLDER_TO_PACK is not a folder"; exit 1; }
  names=$(find . -name .git -prune -o -type f -print | while IFS= read -r m; do
    secret_name "$m" && printf '%s\n' "${m#./}"; done | head -5 | paste -sd ' ' -)
  [ -z "$names" ] || { echo "refused: the folder holds secret files ($names); nothing was packed"; exit 1; }
  hits=$(scan -rl --exclude-dir=.git -- .); [ $? -le 1 ] || { echo "stopped: could not read every file of the folder"; exit 1; }
  hits=$(printf '%s\n' "$hits" | sed 's|^\./||' | head -5 | paste -sd ' ' -)
  [ -z "$hits" ] || { echo "refused: these files have what looks like a key or token: $hits; nothing was packed"; exit 1; }
  tar -czf "$out" --exclude .git . || { rm -f "$out"; echo "stopped: tar failed"; exit 1; }
  echo "archive: $out ($(tar -tzf "$out" | grep -vc '/$') files)"
)
```

It prints the archive's path: upload that file (step 4). On `refused:`, see step 3.2: never pack a secret.

## 4. Upload

Set the lines at the top, then run the block. It handles one or more files.

```bash
# Upload files to the iii engine's storage.
ENGINE='<the engine address from step 1>'
BUCKET='<the bucket from step 2>'
FOLDER=''      # empty: <project>/<YYYY-MM-DD>; or the folder the user asked for
PUBLIC=''      # empty; or the bucket's public base URL, only when the user gave it
set -- '<file>'    # the files to upload: set -- 'a.png' 'b.pdf'

case "$ENGINE$BUCKET$*" in (*'<'*) echo "stopped: fill in ENGINE, BUCKET and the files first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-storage.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms 20000 </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 400; }
clean() {
  s=$(printf '%s' "$1" | perl -CSA -MUnicode::Normalize -ne 'print NFD($_) =~ s/\pM//gr' 2>/dev/null) || s=$1
  t=$(printf '%s' "$s" | iconv -f UTF-8 -t ASCII//TRANSLIT 2>/dev/null) && s=$t
  printf '%s' "$s" | LC_ALL=C sed -E 's/[^A-Za-z0-9._-]+/-/g; s/-+/-/g; s/-*[.]-*/./g; s/^[-.]+//; s/[-.]+$//'
}
iii_link() {
  jq -rn --arg b "$1" --arg k "$2" '[$b] + (if $k == "" then [] else ($k | split("/")) end)
    | map(@uri | gsub("!"; "%21") | gsub("\\*"; "%2A") | gsub("\u0027"; "%27") | gsub("\\("; "%28") | gsub("\\)"; "%29"))
    | "iii://storage/" + join("/") | if endswith(".") then .[:-1] + "%2E" else . end'
}

secret_name() {  # a file whose name alone says it holds a secret
  case "$(printf '%s' "${1##*/}" | tr '[:upper:]' '[:lower:]')" in
    (.env | .env.* | *.pem | *.key | *.p12 | *.pfx | *.jks | *.keystore | *.kdbx | *.ovpn | id_rsa* | id_dsa* | \
    id_ecdsa* | id_ed25519* | .netrc | .npmrc | .pypirc | .pgpass | .git-credentials | credentials | credentials.json | \
    *.dump) return 0 ;;
  esac
  return 1
}
scan() {  # text shaped like a private key or an API token (grep's own options and files go last)
  LC_ALL=C grep -IE -e '-----BEGIN ([A-Z]+ )*PRIVATE KEY' -e 'AKIA[0-9A-Z]{16}' \
    -e '(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36}' -e 'github_pat_[A-Za-z0-9_]{20,}' -e 'glpat-[A-Za-z0-9_-]{20}' \
    -e 'xox[abprs]-[A-Za-z0-9-]{10,}' -e '(^|[^A-Za-z0-9_-])sk-[A-Za-z0-9_-]{20,}' -e 'AIza[0-9A-Za-z_-]{35}' "$@"
}

for f in "$@"; do  # a name that starts with - must never read as an option
  case "$f" in (-*) f="./$f" ;; esac
  set -- "$@" "$f"; shift
done
for f in "$@"; do
  [ -f "$f" ] || { echo "stopped: $f is not a file (pack a folder into one archive first)"; exit 1; }
  [ -r "$f" ] || { echo "stopped: cannot read $f"; exit 1; }
  ! secret_name "$f" || { echo "refused: $f looks like a secret file; nothing was uploaded"; exit 1; }
  hits=$(scan -n -- "$f"); [ $? -le 1 ] || { echo "stopped: could not read $f to check it"; exit 1; }
  lines=$(printf '%s\n' "$hits" | cut -d: -f1 | head -5 | paste -sd ' ' -)
  [ -z "$lines" ] || { echo "refused: $f has what looks like a key or token on line(s) $lines; nothing was uploaded"; exit 1; }
  case "$(printf '%s' "$f" | tr '[:upper:]' '[:lower:]')" in
    (*.tar | *.tar.* | *.tgz | *.tbz | *.tbz2 | *.txz)
      members=$(tar -tf "$f" 2>/dev/null) && body() { tar -xOf "$f"; } ;;
    (*.zip)
      command -v unzip >/dev/null || { echo "stopped: unzip is needed to check $f"; exit 1; }
      members=$(unzip -Z1 "$f" 2>/dev/null) && body() { unzip -p "$f"; } ;;
    (*) continue ;;
  esac || { echo "stopped: could not list the files inside $f"; exit 1; }
  names=$(printf '%s\n' "$members" | while IFS= read -r m; do
    [ -n "$m" ] && secret_name "$m" && printf '%s\n' "${m#./}"; done | head -5 | paste -sd ' ' -)
  [ -z "$names" ] || { echo "refused: $f holds secret files ($names); nothing was uploaded"; exit 1; }
  if body 2>/dev/null | scan -aq; then
    echo "refused: a file inside $f has what looks like a key or token; nothing was uploaded"; exit 1
  fi
done

if [ -n "$FOLDER" ]; then
  dir=$(printf '%s\n' "$FOLDER" | tr '/' '\n' | while IFS= read -r part; do
    part=$(clean "$part"); [ -n "$part" ] && printf '%s/' "$part"; done)
else
  top=$(git worktree list --porcelain 2>/dev/null | sed -n '1s/^worktree //p')
  case "$top" in (*/.bare | */.git) top=${top%/*} ;; esac
  project=$(clean "$(basename "${top:-files}" .git)" | tr '[:upper:]' '[:lower:]')
  dir="${project:-files}/$(date +%F)/"
fi

for f in "$@"; do
  name=$(clean "$(basename "$f")"); name=${name:-file}
  case "$name" in (*.tar.?*) ext=".tar.${name##*.tar.}" ;; (?*.*) ext=".${name##*.}" ;; (*) ext="" ;; esac
  base=${name%"$ext"}; key="$dir$name"; n=2
  while :; do
    out=$(iii_ storage::headObject "$(jq -nc --arg b "$BUCKET" --arg k "$key" '{bucket: $b, key: $k}')") || {
      case "$out" in (*OBJECT_NOT_FOUND*) break ;; esac
      echo "stopped: could not check $key: $(why "$out")"; exit 1; }
    key="$dir$base-$n$ext"; n=$((n + 1))
  done
  case "$(printf '%s' "$name" | tr '[:upper:]' '[:lower:]')" in
    (*.md) ctype='text/markdown; charset=utf-8' ;;
    (*.txt | *.log) ctype='text/plain; charset=utf-8' ;;
    (*.csv) ctype='text/csv; charset=utf-8' ;;
    (*.json) ctype='application/json' ;;
    (*.html | *.htm) ctype='text/html; charset=utf-8' ;;
    (*.svg) ctype='image/svg+xml' ;;
    (*.webp) ctype='image/webp' ;;
    (*.webm) ctype='video/webm' ;;
    (*.mp4) ctype='video/mp4' ;;
    (*) ctype=$(file -b --mime-type "$f" 2>/dev/null); [ -n "$ctype" ] || ctype='application/octet-stream' ;;
  esac
  out=$(iii_ storage::presignUrl "$(jq -nc --arg b "$BUCKET" --arg k "$key" --arg t "$ctype" \
    '{bucket: $b, key: $k, method: "PUT", content_type: $t, expires_in_seconds: 3600}')") ||
    { echo "stopped: no upload link for $key: $(why "$out")"; exit 1; }
  curl -sS --fail --connect-timeout 30 --speed-limit 1 --speed-time 120 -X PUT -H "Content-Type: $ctype" -T "$f" \
    -o /dev/null "$(printf '%s' "$out" | jq -r .url)" ||
    { echo "stopped: the upload of $f failed"; exit 1; }
  bytes=$(wc -c <"$f" | tr -d ' ')
  out=$(iii_ storage::headObject "$(jq -nc --arg b "$BUCKET" --arg k "$key" '{bucket: $b, key: $k}')") ||
    { echo "stopped: $f was sent but $key is not in the bucket: $(why "$out")"; exit 1; }
  stored=$(printf '%s' "$out" | jq -r .size)
  [ "$stored" = "$bytes" ] || { echo "stopped: the upload of $f is incomplete: $key in $BUCKET holds $stored bytes," \
    "the file has $bytes. That key now holds a broken copy: tell the user, and delete it only if they say so"; exit 1; }
  out=$(iii_ storage::presignUrl "$(jq -nc --arg b "$BUCKET" --arg k "$key" \
    '{bucket: $b, key: $k, method: "GET", expires_in_seconds: 86400}')") ||
    { echo "stopped: $key was uploaded, but no download link: $(why "$out")"; exit 1; }
  echo "uploaded: $f ($bytes bytes, size checked in the bucket)"
  echo "bucket: $BUCKET"
  echo "key: $key"
  echo "signed link, valid until $(printf '%s' "$out" | jq -r '.expires_at | sub("\\.[0-9]+"; "") | sub("T"; " ") | sub(":[0-9]+Z$"; " UTC")'):"
  printf '%s' "$out" | jq -r .url
  echo "iii app link:"
  iii_link "$BUCKET" "$key"
  if [ -n "$PUBLIC" ]; then
    echo "public URL:"
    echo "${PUBLIC%/}/$key"
    code=$(curl -sS -o /dev/null -I -w '%{http_code}' --max-time 15 "${PUBLIC%/}/$key" 2>/dev/null)
    [ "$code" = 200 ] && echo "the public URL answers 200" || echo "warning: the public URL answered ${code:-nothing}; check the bucket's public address with the user"
  fi
done
```

## 5. Tell the user

Say what the file is and what they should check in it. Then give, each on a line of its own with nothing around it
(no backticks, brackets or bold: the user taps links in the iii app's terminal, and a mark next to a link breaks
it):

- the key;
- the `iii://storage/...` link, saying it opens the file in the iii app's Storage on this engine;
- the signed link and when it stops working (in the user's time zone). A local bucket's signed link opens only where
  its address is reachable: `127.0.0.1` means the engine's machine only; the `iii://` link is the one for a phone.

When the user asks for changes, upload the new version under the same name: it gets `-2`, and you give the new links.

With `PUBLIC` set (only when the user gave you the bucket's public base URL), the file is on the internet as soon as it
is uploaded: upload there only what the user asked to publish, use the public URL where it is needed (a post, a
page; never the `iii://` link there), and still give the user the `iii://` link.

## A new link for a file already uploaded

Signed links expire after 24 hours, and a local bucket's links stop working when its worker restarts. For a fresh one:

```bash
# A new link for a file already in the bucket.
ENGINE='<the engine address>'
BUCKET='<the bucket>'
KEY='<the key>'

case "$ENGINE$BUCKET$KEY" in (*'<'*) echo "stopped: fill in ENGINE, BUCKET and KEY first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-storage.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms 20000 </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 400; }
out=$(iii_ storage::headObject "$(jq -nc --arg b "$BUCKET" --arg k "$KEY" '{bucket: $b, key: $k}')") ||
  { echo "stopped: no $KEY in $BUCKET: $(why "$out")"; exit 1; }
echo "key: $KEY ($(printf '%s' "$out" | jq -r .size) bytes)"
out=$(iii_ storage::presignUrl "$(jq -nc --arg b "$BUCKET" --arg k "$KEY" \
  '{bucket: $b, key: $k, method: "GET", expires_in_seconds: 86400}')") ||
  { echo "stopped: no link for $KEY: $(why "$out")"; exit 1; }
echo "signed link, valid until $(printf '%s' "$out" | jq -r '.expires_at | sub("\\.[0-9]+"; "") | sub("T"; " ") | sub(":[0-9]+Z$"; " UTC")'):"
printf '%s' "$out" | jq -r .url
echo "iii app link:"
jq -rn --arg b "$BUCKET" --arg k "$KEY" '[$b] + (if $k == "" then [] else ($k | split("/")) end)
  | map(@uri | gsub("!"; "%21") | gsub("\\*"; "%2A") | gsub("\u0027"; "%27") | gsub("\\("; "%28") | gsub("\\)"; "%29"))
  | "iii://storage/" + join("/") | if endswith(".") then .[:-1] + "%2E" else . end'
```

To see what is in a folder of the bucket:
`iii --no-update-check trigger storage::listObjects --json '{"bucket":"<bucket>","prefix":"<folder>/","delimiter":"/"}' --engine "<engine>" </dev/null | jq -r '.common_prefixes[], (.objects[] | "\(.key)\t\(.size)")'`

## Deleting

Nothing is deleted from a bucket unless the user asks for that file. Then, for that one key:
`iii --no-update-check trigger storage::deleteObject --json '{"bucket":"<bucket>","key":"<key>"}' --engine "<engine>" </dev/null`

## When something fails

| Output | What to do |
|---|---|
| `missing: iii`, `jq` or `curl` | Tell the user how to install it (top of this skill); go on once it is there. |
| `none: no engine ... answers storage::listBuckets` | No engine here runs the storage worker. Tell the user (the iii app's Storage tab installs it) and stop. |
| `ask: ...` | Ask the user which engine; never guess, even when only one of them answered. |
| `Timed out waiting for the engine` | The engine is not running at that address. Tell the user; do not upload anywhere else on your own. |
| `function_not_found` | That engine does not run the storage worker. |
| `UNKNOWN_BUCKET` | No such bucket on that engine: list the buckets again (step 2). |
| `BUCKET_UNAVAILABLE` | The bucket is configured but cannot be used (its credentials or settings). Show the user the reason. |
| `PRESIGN_UNSUPPORTED` | That bucket gives no signed links (a GCS bucket without signing credentials). Ask the user for another bucket. |
| `refused: ... secret` | Do not upload it. Give the user a copy without the secret, or ask them about the lines it names. |
| `stopped: the upload of ... failed` | Nothing new is in the bucket under that name. Run the block once more; if it fails again, tell the user with the message. A single upload to S3 or R2 takes at most 5 GiB: compress or split larger files. |
| `stopped: the upload of ... is incomplete` | The key it names holds a broken copy. Tell the user which key, and ask before deleting it (Deleting, above); then upload again (after the delete, the file gets that key back; without it, the next one is `-2`). |
| `error: could not list the engines` | Tell the user the engines on this machine could not be listed, with the reason, and ask for the engine's address. |
| `warning: the public URL answered ...` | The file is in the bucket, but the public address does not serve it. Check the address with the user before using it. |
| `401` on a signed link | It expired or the storage worker restarted: make a new one (above). |
