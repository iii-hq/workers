// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Platform-specific utilities for VM execution (macOS code signature).
//!
//! On macOS the adapter runs with the hardened runtime and one entitlement,
//! `com.apple.security.hypervisor`. It loads no dylib of its own (the guest
//! kernel is linked in, `firmware::static_kernel`), so it has no
//! `disable-library-validation`, and macOS ignores `DYLD_INSERT_LIBRARIES`
//! and the other `DYLD_*` variables for it. The release signs it so at build
//! time (`.deploy/workers.yaml` `macos_entitlements`, this same file); an
//! unsigned dev build signs itself so on its first VM start.

// Gated to match its only consumer below. Ungated, this import is "unused"
// on every non-macOS build — and removing it on that evidence (as a review
// cleanup did) breaks exactly the builds that Linux-hosted checks never
// compile. cfg-gated code needs cfg-gated imports.
#[cfg(target_os = "macos")]
use anyhow::{Context, Result};

/// The adapter's entitlements, as the release signs them.
#[cfg(any(target_os = "macos", test))]
const ENTITLEMENTS: &str = include_str!("../../../entitlements.plist");

/// `CS_RUNTIME`: the hardened runtime flag of a code directory.
#[cfg(any(target_os = "macos", test))]
const CS_RUNTIME: u32 = 0x0001_0000;
/// `CS_ADHOC`: an ad hoc signature (no certificate).
#[cfg(any(target_os = "macos", test))]
const CS_ADHOC: u32 = 0x0000_0002;
/// `CS_LINKER_SIGNED`: the signature the linker adds to an arm64 build.
#[cfg(any(target_os = "macos", test))]
const CS_LINKER_SIGNED: u32 = 0x0002_0000;

/// The system `codesign`, by its absolute path: never one that `PATH`
/// (the engine's or the user's environment) puts first.
#[cfg(any(target_os = "macos", test))]
const CODESIGN: &str = "/usr/bin/codesign";

/// The flags of the `CodeDirectory` line of `codesign -d --verbose=1`
/// (`info`, its stderr); `None` when there is no such line.
#[cfg(any(target_os = "macos", test))]
fn code_directory_flags(info: &str) -> Option<u32> {
    info.lines()
        .filter(|line| line.starts_with("CodeDirectory "))
        .flat_map(str::split_whitespace)
        .filter_map(|word| word.strip_prefix("flags=0x"))
        .filter_map(|hex| hex.split('(').next())
        .find_map(|hex| u32::from_str_radix(hex, 16).ok())
}

/// The `<key>` and value of each entry of an XML plist dict, in order; a
/// value without its whitespace (`<true/>`).
#[cfg(any(target_os = "macos", test))]
fn plist_entries(xml: &str) -> Vec<(&str, String)> {
    xml.split("<key>")
        .skip(1)
        .filter_map(|rest| {
            let (key, value) = rest.split_once("</key>")?;
            let value = value.split("</dict>").next().unwrap_or_default();
            Some((key.trim(), value.split_whitespace().collect()))
        })
        .collect()
}

/// Whether `codesign -d --verbose=1 --entitlements - --xml` shows the
/// signature the adapter needs: the flags of its `CodeDirectory` line have
/// the hardened runtime (`info`, the stderr), and its entitlements
/// (`entitlements`, the stdout) are exactly [`ENTITLEMENTS`]. An extra one
/// could undo the runtime (`allow-dyld-environment-variables`,
/// `disable-library-validation`).
#[cfg(any(target_os = "macos", test))]
fn signed_as_needed(info: &str, entitlements: &str) -> bool {
    let runtime = code_directory_flags(info).is_some_and(|flags| flags & CS_RUNTIME != 0);
    runtime && plist_entries(entitlements) == plist_entries(ENTITLEMENTS)
}

/// What the self-sign does with a binary whose signature is not as needed
/// (`info`: its `codesign -d` stderr; `None`: not signed).
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq, Eq)]
enum Resign {
    /// Sign it ad hoc, in place: it is unsigned, linker-signed or ad hoc
    /// (a dev build, or an older adapter's ad hoc signature).
    Yes,
    /// Refuse the VM start: a signature with a certificate (a Developer ID
    /// build) is never replaced by an ad hoc one.
    No(String),
}

#[cfg(any(target_os = "macos", test))]
fn resign(info: Option<&str>) -> Resign {
    let Some(info) = info else {
        return Resign::Yes;
    };
    match code_directory_flags(info) {
        Some(flags) if flags & (CS_ADHOC | CS_LINKER_SIGNED) != 0 => Resign::Yes,
        _ => Resign::No(
            "the adapter binary has a signature with a certificate, but not the hardened \
             runtime with exactly the com.apple.security.hypervisor entitlement; it is not \
             signed again in place: install an adapter signed so"
                .into(),
        ),
    }
}

/// Writes `bytes` to a new file at `path`, 0600; never through a link or
/// into a file that is already there (a stale one of this pid is removed).
#[cfg(target_os = "macos")]
fn write_new(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let open = || {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
    };
    let mut file = match open() {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(path)?;
            open()?
        }
        file => file?,
    };
    file.write_all(bytes)
}

/// The signature of `binary`: (code directory info, entitlements XML), or
/// `None` when it is not signed.
#[cfg(target_os = "macos")]
fn signature(binary: &std::path::Path) -> Result<Option<(String, String)>> {
    let output = std::process::Command::new(CODESIGN)
        .args(["-d", "--verbose=1", "--entitlements", "-", "--xml"])
        .arg(binary)
        .output()
        .context("failed to run codesign")?;
    let info = String::from_utf8_lossy(&output.stderr).into_owned();
    read_signature(output.status.success(), info, || {
        String::from_utf8_lossy(&output.stdout).into_owned()
    })
}

/// [`signature`] from the `codesign -d` result. Only "not signed at all"
/// is no signature: any other failure (an unreadable file, a signature it
/// cannot parse) is an error, so a signed binary is never signed again.
#[cfg(any(target_os = "macos", test))]
fn read_signature(
    ok: bool,
    info: String,
    entitlements: impl FnOnce() -> String,
) -> anyhow::Result<Option<(String, String)>> {
    if ok {
        return Ok(Some((info, entitlements())));
    }
    if info.contains("code object is not signed at all") {
        return Ok(None);
    }
    anyhow::bail!(
        "codesign cannot read the adapter's signature: {}",
        info.trim()
    )
}

/// Ensure the binary is signed with the hardened runtime and only the
/// hypervisor entitlement (macOS only). An unsigned, linker-signed or ad hoc
/// binary signed otherwise (a dev build, or an older adapter's
/// `disable-library-validation`) is signed again, ad hoc, in place; one with
/// a certificate is refused ([`resign`]). An error means the binary is not
/// signed so: the caller starts no VM.
#[cfg(target_os = "macos")]
pub fn ensure_macos_entitlements(binary: &std::path::Path) -> Result<()> {
    use std::process::Command;

    let found = signature(binary)?;
    if found
        .as_ref()
        .is_some_and(|(info, ents)| signed_as_needed(info, ents))
    {
        return Ok(());
    }
    if let Resign::No(why) = resign(found.as_ref().map(|(info, _)| info.as_str())) {
        anyhow::bail!(why);
    }

    let plist_path =
        std::env::temp_dir().join(format!("iii-vm-entitlements.{}.plist", std::process::id()));
    write_new(&plist_path, ENTITLEMENTS.as_bytes())?;
    let status = Command::new(CODESIGN)
        .args([
            "--sign",
            "-",
            "--force",
            "--options",
            "runtime",
            "--entitlements",
        ])
        .arg(&plist_path)
        .arg(binary)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let _ = std::fs::remove_file(&plist_path);
    let status = status.context("failed to run codesign")?;
    if !status.success() {
        anyhow::bail!("codesign exited with {}", status);
    }
    if !signature(binary)?.is_some_and(|(info, ents)| signed_as_needed(&info, &ents)) {
        anyhow::bail!(
            "codesign did not sign with the hardened runtime and the hypervisor entitlement"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review G6 L3: only "not signed at all" is an unsigned adapter; any
    /// other `codesign -d` failure is an error, never a reason to sign again.
    #[test]
    fn only_an_unsigned_binary_has_no_signature() {
        let unsigned = "/x/sandbox-libkrun: code object is not signed at all\n";
        assert!(
            read_signature(false, unsigned.into(), String::new)
                .unwrap()
                .is_none()
        );
        let broken = "/x/sandbox-libkrun: invalid signature (code or signature have been modified)";
        let err = read_signature(false, broken.into(), String::new).unwrap_err();
        assert!(err.to_string().contains("invalid signature"), "{err}");
        let (info, ents) = read_signature(true, "CodeDirectory".into(), || HV.into())
            .unwrap()
            .unwrap();
        assert_eq!((info.as_str(), ents.as_str()), ("CodeDirectory", HV));
    }

    const HV: &str = "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
        <key>com.apple.security.hypervisor</key><true/></dict></plist>";

    /// The release and the dev self-sign use one file: the hypervisor
    /// entitlement only. With the kernel linked in, nothing needs
    /// `disable-library-validation`.
    #[test]
    fn the_adapter_has_the_hypervisor_entitlement_only() {
        assert_eq!(
            plist_entries(ENTITLEMENTS),
            [("com.apple.security.hypervisor", "<true/>".to_string())]
        );
        assert!(!ENTITLEMENTS.contains("disable-library-validation"));
    }

    #[test]
    fn the_signature_needs_the_runtime_and_exact_entitlements() {
        let runtime = "Executable=/x\nCodeDirectory v=20500 size=9 flags=0x10002(adhoc,runtime) \
                       hashes=1+7\n";
        let linker = "CodeDirectory v=20400 size=9 flags=0x20002(adhoc,linker-signed) hashes=1+0\n";
        let plain = "CodeDirectory v=20400 size=9 flags=0x2(adhoc) hashes=1+7\n";
        assert!(signed_as_needed(runtime, HV));
        assert!(!signed_as_needed(linker, HV));
        assert!(!signed_as_needed(plain, HV));
        assert!(!signed_as_needed(runtime, ""));
        // Only the CodeDirectory line counts, not a path that looks like flags.
        let path = format!("Executable=/a/flags=0x10000 b/sandbox-libkrun\n{plain}");
        assert!(!signed_as_needed(&path, HV));
        for extra in [
            "com.apple.security.cs.disable-library-validation",
            "com.apple.security.cs.allow-dyld-environment-variables",
        ] {
            let more = HV.replace("</dict>", &format!("<key>{extra}</key><true/></dict>"));
            assert!(!signed_as_needed(runtime, &more), "{extra}");
        }
        assert!(!signed_as_needed(
            runtime,
            &HV.replace("<true/>", "<false/>")
        ));
        // codesign prints the plist with line breaks and indents.
        let pretty = "<plist>\n<dict>\n\t<key>com.apple.security.hypervisor</key>\n\t<true/>\n</dict>\n</plist>\n";
        assert!(signed_as_needed(runtime, pretty));
    }

    /// Review G6 L3: `codesign` by its absolute path, never from `PATH`.
    #[test]
    fn codesign_runs_by_its_absolute_path() {
        assert_eq!(CODESIGN, "/usr/bin/codesign");
        let source = include_str!("platform.rs");
        let call = ["Command::new(", "\"codesign\")"].concat();
        assert!(!source.contains(&call), "a codesign call by name");
    }

    /// Review G6 L3: only an unsigned, linker-signed or ad hoc binary is
    /// signed again; a certificate signature (Developer ID) is refused.
    #[test]
    fn only_an_ad_hoc_or_missing_signature_is_replaced() {
        assert_eq!(resign(None), Resign::Yes);
        for info in [
            "CodeDirectory v=20400 size=9 flags=0x20002(adhoc,linker-signed) hashes=1+0\n",
            "CodeDirectory v=20400 size=9 flags=0x2(adhoc) hashes=1+7\n",
            "CodeDirectory v=20500 size=9 flags=0x10002(adhoc,runtime) hashes=1+7\n",
        ] {
            assert_eq!(resign(Some(info)), Resign::Yes, "{info}");
        }
        for info in [
            "Executable=/x\nCodeDirectory v=20500 size=9 flags=0x10000(runtime) hashes=1+7\n",
            "CodeDirectory v=20400 size=9 flags=0x0(none) hashes=1+7\n",
            // No CodeDirectory line: no proof that it is ad hoc.
            "Executable=/a/flags=0x2 b\n",
        ] {
            assert!(matches!(resign(Some(info)), Resign::No(_)), "{info}");
        }
    }
}
