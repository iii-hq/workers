# iii-door: frozen interfaces and design notes

Source: `signed-door-design.md` (sections 1-12; section 12 overrides earlier sections) and its security review (`design-review.md`). This file records the interfaces that the skeleton commit freezes, the answers to the review's list "Ambiguities an implementer would have to guess", and the calls this skeleton made where the design is silent. The code is the reference: each item names its module.

## 1. Frozen formats

| Item | Value | Code |
|---|---|---|
| Invocation grammar | `iii-door v1 <vmm\|jail> <payload-fd> <sig-fd\|-> -- <mode> [arg…]`, `iii-door v1 check <vmm\|jail> <payload-fd> <sig-fd\|->`, `iii-door --abi`, `iii-door install [--trust-key <file>]… [--trust-dev-key] [--trust-build <folder>]`, `iii-door uninstall` | `cli` |
| Roles | `vmm` → `sandbox-libkrun`, argv[1] `__sealed-vmm` only, payload argc 2, empty env, x86_64 only, no copy. `jail` → `iii-jail`, argv[1] `__managed-v1`/`run`/`build`/`probe`, env passed, x86_64 + aarch64, private copy | `role` |
| Signed message | `"iii-door/v1\0" ‖ role ‖ "\0" ‖ arch ‖ "\0" ‖ epoch u32 BE ‖ sha256(payload)` (60 or 61 bytes for `jail`, 59 or 60 for `vmm`) | `message` |
| Signature file | `<binary>.iii-sig`, 6 lines: `iii-sig v1`, `role <r>`, `arch <a>`, `epoch <decimal>`, `key <16 hex>`, `sig <88 base64>`, each with LF, nothing else, ≤ 1 KiB | `sigfile` |
| Key id | first 16 lowercase hex digits of `sha256(32 raw public key bytes)` | `keys::KeyId::of` |
| Trust file | `/usr/local/libexec/iii/iii-door.trust`: `#` comments, empty lines, `key <id> <64 hex>`, `pin <role> <64 hex>` | `trust` |
| Dev key | `<passwd home>/.config/iii/dev-key` (64 hex seed + LF, 0600), `dev-key.pub` (64 hex + LF, 0644); override `III_DEV_SIGNING_KEY` (adapter only) | `devkey` |
| `--abi` | `iii-door 1 rev <n> epoch-min <m> keys <id,id…\|->` + LF; compiled release ids only | `abi` |
| Errors | stderr `iii-door: <token>: <text>`; exit 1 install, 2 usage/entry, 3 any `check` refusal, 4 payload, 5 trust/signature, 6 execveat | `error` |
| Paths | door `/usr/local/libexec/iii/iii-door` root 0711, trust file root 0644, folder root 0755, profile `/etc/apparmor.d/iii-door` (`PROFILE_TEXT`), `apparmor_parser` at `/usr/sbin/apparmor_parser` | `paths` |
| Release keys | `keys/release-<id>.pub` (64 hex + LF); `keys/.gitkeep` is the only other file; `build.rs` refuses anything else (symlinks and the test-only key included) and checks the id (`build/keyfiles.rs`) | `keys`, `build.rs` |
| Epoch | `EPOCH`: one decimal u32 + LF, starts at 1 | `keys::EPOCH_MIN` |
| Revisions | `DOOR_ABI = 1`, `DOOR_REV = 1`; adapter `sealed::door::MIN_DOOR_REV = 1` | `lib.rs` |
| Embed | `scripts/build-init.sh` builds `iii-door` (static musl) beside `iii-init`/`iii-jail`; `iii_filesystem::init::DOOR_BYTES` (cfg `has_door_binary`, Linux host + `embed-init`) | `crates/iii-filesystem` |
| Dev self-sign cfg | `door_dev_sign`, set by the adapter's `build.rs` unless `III_RELEASE_BUILD=1`; `deployment_train.py build()` must set `III_RELEASE_BUILD=1` in cargo's env | `sandbox-libkrun/build.rs` |

Hex is lowercase everywhere; uppercase is refused. Text files are ASCII (the trust file allows UTF-8 in comments), LF only, final LF required.

## 2. Signing with openssl

The CI sign job and the test lanes run these stock commands inline (they run no repository code). `tests/vectors/sign-openssl.sh` holds the same commands; `tests/vectors.rs` checks that its output is the vector file and that `ed25519-dalek` makes the same signature bytes.

```sh
# Key pair (CI: one per job; owner: once, offline, for the release key)
openssl genpkey -algorithm ed25519 -out key.pem
# Public key file (65 bytes) for `install --trust-key <file>` and keys/release-<id>.pub
openssl pkey -in key.pem -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n' > key.pub; echo >> key.pub
# Key id
keyid=$(openssl pkey -in key.pem -pubout -outform DER | tail -c 32 | openssl dgst -sha256 -r | cut -c1-16)
# Signed message for PAYLOAD, ROLE, ARCH, EPOCH
{ printf 'iii-door/v1\0%s\0%s\0' "$ROLE" "$ARCH"
  printf "$(printf '\\%03o\\%03o\\%03o\\%03o' $((EPOCH>>24&255)) $((EPOCH>>16&255)) $((EPOCH>>8&255)) $((EPOCH&255)))"
  openssl dgst -sha256 -binary "$PAYLOAD"; } > message
# Signature (pure Ed25519, deterministic) and the file
openssl pkeyutl -sign -rawin -inkey key.pem -in message -out sig
printf 'iii-sig v1\nrole %s\narch %s\nepoch %s\nkey %s\nsig %s\n' \
  "$ROLE" "$ARCH" "$EPOCH" "$keyid" "$(openssl base64 -A -in sig)" > "$PAYLOAD.iii-sig"
```

A dev key seed (65-byte file) as PEM: `{ printf 302e020100300506032b657004220420; head -c 64 dev-key; } | xxd -r -p | openssl pkey -inform DER -out key.pem`.

Test vectors (`tests/vectors/`, TEST ONLY key, never trusted anywhere): `test-only-key.pem` (openssl PEM), `test-only-key` and `test-only-key.pub` (dev key form), `payload`, `payload.message.hex` (role `jail`, arch `x86_64`, epoch 1), `payload.iii-sig`, `iii-door.trust` (the test key and a `jail` pin of `payload`).

## 3. Answers to the review's ambiguity list

1. **What the door hashes.** `pread` over `[0, st_size)`, `st_size` from one `fstat` after the seal check; never the shared offset; the ELF header comes from the same pass; role `jail` hashes the door's own copy, not the caller's descriptor. `check` and exec run the same `exec::admit` (section 12 "Door entry" M1, "Payload memory" H2; `payload`, `exec`).
2. **"Under the door" for `iii-jail`.** Kernel state only: the label in `/proc/self/attr/apparmor/current`, else `/proc/self/attr/current`; its name (the text before ` (`) equals `iii-door` (`paths::PROFILE_NAME`, `paths::LABEL_FILES`). Never argv or env (section 12 "Launcher filter" M2).
3. **Trust file rules.** `install` replaces the file and prints the removed lines. Id = `KeyId::of(key)`; the line's id must match it, must not equal a compiled release id or the test-only id (`keys::TEST_ONLY_KEY_ID`), and must not repeat. `#` (first byte) and empty lines are allowed; no control character other than LF anywhere (C1 included), and no zero-width, bidi, line separator or BOM character, comments included. A `key` must be a canonical, torsion-free Ed25519 point (`verify::valid_public_key`). Several pins per role are allowed; the same pin twice is refused. Any other line refuses the whole file. An absent file means release keys only. The file and its folders must be root-owned without group/other write (section 3, section 12 "Install" L4, L5, M4; `trust`, `paths::check_root_path`).
4. **Formats.** Signature file: LF only, final LF required, nothing after line 6, standard base64 padded (88 characters, canonical), epoch canonical decimal u32, lowercase hex. Dev key: 64 lowercase hex of the 32-byte seed + LF (0600); public 64 lowercase hex + LF; its id is made as for every key (section 12 "Signature file format"; `sigfile`, `devkey`).
5. **Sign job inputs.** Role from the file name (`Role::payload_file`: `sandbox-libkrun` → `vmm`, `iii-jail` → `jail`); arch from the first part of the target triple (`Arch::from_target_triple`); `vmm` for x86_64 only; epoch from `git show <source_sha>:sandbox-libkrun/crates/iii-door/EPOCH`. The per-target build job uploads the raw `sandbox-libkrun` and the musl `iii-jail` (the bytes embedded as `JAIL_BYTES`) as a separate artifact. The sign job never extracts the archive: it rebuilds the tar from the raw bytes plus the `.iii-sig` files (0644) with the normalized rules of `deployment_train.py normalized_tar` (uid 0, mtime 0, binary 0755, others 0644), then rewrites `.sha256` and `build-result.json` (sections 7, 12 "Signing job" M3). The release key signs only bytes built on fresh GitHub-hosted VMs: `deployment_train.py matrix` keeps sandbox-libkrun's Linux units on `workers-release-linux-8core` whatever `vars.RELEASE_LINUX_BUILD_RUNNER` says (`GITHUB_HOSTED_WORKERS`), and `build.yml` `resolve` stops a run whose matrix puts a door unit on another pool.
6. **v2 `iii-jail` install/uninstall.** Removed: `iii-jail install|uninstall` exits 1 and names `sudo <adapter folder>/iii-door install`. `iii-door install` and `uninstall` remove the v1 copies (unload each profile first). Adapters refuse while v1 copies exist (`DoorUnready::V1Leftovers`) (section 12 "Install" M5).
7. **Which bytes a pin uses.** The bytes the door hashes. `jail`: the door's copy of the adapter's memfd of `JAIL_BYTES`; `install --trust-build <folder>` hashes `<folder>/iii-jail`, which the adapter writes from `JAIL_BYTES`; the adapter checks `<folder>/iii-jail == JAIL_BYTES` and reports "pinned build differs" otherwise. `vmm`: `<folder>/sandbox-libkrun`, the same bytes as the adapter's `/proc/self/exe` (section 12 "Pins").
8. **"First thing".** `PR_SET_DUMPABLE 0` is the first statement of `iii_init::jail::main` (process A of every mode; forks inherit it), again in managed PID 1 before the root setup, and the first statement of `main` in the adapter's `main.rs` for `__sealed-vmm` (`cli::undumpable_first`, before `drop_inherited_capabilities`, `capture_early` and `try_vmm_early`); its namespace step in `confined::enter` is dumpable only inside `iii_door::userns::enter_user_ns_scoped_dumpable` (section 12 "Payload memory").
9. **`vmm` on aarch64.** Never signed (`Role::signed_arches`); an aarch64 door's `--trust-build` pins only `jail` (section 12 "Arch").
10. **Owner of the `vmm` memfd.** The long-lived adapter daemon makes one sealed memfd of `/proc/self/exe` at first need and passes it by descriptor to every `__sealed-boot` owner; boot owners never make their own (`sealed::door::vmm_image`). `jail`: one memfd per process; the door copies it anyway (section 12 "Payload memory").
11. **Embedded `DOOR_BYTES` differ from the installed door.** Nothing to say: the adapter never compares bytes. It accepts an installed door that passes `check_root_path`, shows `abi 1`, `rev ≥ MIN_DOOR_REV` and `epoch-min ≥ EPOCH_MIN`, and passes `check`. The embedded bytes serve only `install` (section 5 "Readiness", section 12 M6).
12. **Whose dev key.** `install --trust-dev-key` uses only `SUDO_USER` and its passwd entry. No `SUDO_USER`, or `SUDO_USER=root`: refused (`no-sudo-user`, use `--trust-key`). `sudo -u <user>` gives euid ≠ 0: refused (`not-root`). `$HOME` and `$XDG_*` never choose a path. The adapter uses `III_DEV_SIGNING_KEY` when set (no fallback), else its own uid's passwd home. Only `install --trust-dev-key` creates a key, in the child dropped to `SUDO_USER` (section 12 "Install" D1).
13. **G1 with pins.** Not met: every rebuild needs `sudo … install --trust-build` again. Documented; dev mode is the default for developers (section 12 "Pins").

## 4. Calls this skeleton made

- `<sig-fd>` may be `-` (no signature): only a pin can then admit the payload. Admission order: role `vmm` on aarch64 is refused (`unsupported-arch`), then pin, then signature file parse, then signature (role, arch, epoch, key, verify). The door calls `verify::admit_native` (arch = `Arch::native()`, raw signature bytes parsed only when no pin matches).
- `--abi` lists compiled release ids only and prints `-` when there is none.
- `check` exits 2 only on usage, 3 on every refusal; the token gives the reason. Exec refusals use 2/4/5/6, so a test can tell them apart (after a successful exec the codes are the payload's).
- The adapter needs the installed door's `epoch-min ≥` its own `EPOCH_MIN`: raising `EPOCH` (with a new door) is what asks hosts for the root step again. A door whose `epoch-min` is above the adapter's signature epoch gives `AdapterRevoked` ("upgrade the adapter").
- The adapter never creates a dev key (section 3 said "or by the adapter if absent"): a key that no door trusts is of no use, and creation stays in the dropped child of `install`.
- A release door keeps `install --trust-dev-key` (root's explicit choice). Release adapters never print it.
- Without `SUDO_USER` (R7 runs the step as root with `env -i`), root reads `--trust-key` and `--trust-build` files itself, only when the file and its folders pass `check_root_path`.
- `--trust-build` takes a folder argument (section 4 had none).
- The door checks `vm.memfd_noexec` (2 refuses) and the payload memfd's owner execute bit, so `check` gives the G4 reason the exec would hit.
- Limits: trust file 64 KiB, 64 keys, 64 pins; payload 64 B to 256 MiB.
- The adapter depends on this crate (feature `dev-sign`) for the formats and the dev signer: no second copy of a format.

## 5. Notes for the parallel work

- The door refuses to be dumpable, so `v1` and `v1 check` work only from the installed 0711 copy; tests of those paths need the root step (CI lanes do it). `--abi` works from any copy.
- `MFD_EXEC` exists from Linux 6.3; hosts that need the door run 6.5 or later (Ubuntu 23.10+). An older kernel gives `EINVAL`: retry without the flag.
- R7 `r7_expected_s1` changes to: dir `/usr/local/libexec/iii`, `iii-door` 0711 with the sha256 of `<adapter folder>/iii-door`, `iii-door.trust` 0644, `/etc/apparmor.d/iii-door` 0644 with `PROFILE_TEXT`.
