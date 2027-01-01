//! Who signed a program, on a Mac. macOS looks at a program by itself only
//! when a browser fetched it, so iii asks before it starts one it fetched.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

use super::check;
use super::shelf::Signer;

const TOOL: &str = "/usr/bin/codesign";
/// A large program is read whole.
const LIMIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq)]
pub struct Signed {
    pub name: String,
    pub team: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Signature {
    /// Signed with a certificate Apple gave to this name.
    By(Signed),
    /// Not signed, or signed by hand, which anybody can do under any name.
    Nobody,
}

/// Who signed `program`. An error when it was changed after it was signed, or
/// when that can't be told.
pub(super) async fn signature(program: &Path) -> Result<Signature, String> {
    let (fits, said) = ask(&["--verify", "--strict"], program).await?;
    if !fits {
        return match said.contains("code object is not signed at all") {
            true => Ok(Signature::Nobody),
            false => Err("The program doesn't fit its signature: it was changed after its publisher signed it.".into()),
        };
    }
    let apples = ["--verify", "--strict", "-R=anchor apple generic"];
    if !ask(&apples, program).await?.0 {
        return Ok(Signature::Nobody);
    }
    let (displayed, said) = ask(&["--display", "--verbose=4"], program).await?;
    if !displayed {
        return Err("Could not read the program's signature.".into());
    }
    let name = who_signed(&said).ok_or("The program's signature names nobody.")?;
    Ok(Signature::By(Signed {
        name,
        team: team_id(&said),
    }))
}

fn team_id(said: &str) -> Option<String> {
    let mut teams = said
        .lines()
        .filter_map(|l| l.strip_prefix("TeamIdentifier="));
    let id = teams.next()?;
    (teams.next().is_none()
        && id.len() == 10
        && id
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
    .then(|| id.to_owned())
}

/// [`signature`] on a Mac; elsewhere nobody asks who signed a program.
pub fn signer() -> Option<Signer> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    Some(Arc::new(|program| {
        Box::pin(async move {
            Ok(match signature(&program).await? {
                Signature::By(name) => Some(name),
                Signature::Nobody => None,
            })
        })
    }))
}

/// Whether the tool agrees, and what it said.
async fn ask(args: &[&str], program: &Path) -> Result<(bool, String), String> {
    let mut command = Command::new(TOOL);
    // Nothing of the worker's own environment, and its words in English.
    command.env_clear().args(args).arg(program);
    command.stdin(Stdio::null()).kill_on_drop(true);
    let answer = timeout(LIMIT, command.output()).await;
    let answer = answer.map_err(|_| "Checking the program's signature took too long.")?;
    let answer = answer.map_err(|e| format!("Could not check the program's signature: {e}."))?;
    let said = String::from_utf8_lossy(&answer.stderr).into_owned();
    Ok((answer.status.success(), said))
}

/// The name in the certificate that signed, the first of the chain:
/// `Authority=Developer ID Application: Example Inc. (ABCDE12345)`.
fn who_signed(said: &str) -> Option<String> {
    let line = said.lines().find_map(|l| l.strip_prefix("Authority="))?;
    let name = line.split_once(": ").map_or(line, |(_, name)| name);
    Some(check::shown(name, 160)).filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_of_the_chain_is_who_signed() {
        let said = "Executable=/made/up\nIdentifier=agent\nAuthority=Developer ID Application: Example Inc. (ABCDE12345)\nAuthority=Developer ID Certification Authority\nAuthority=Apple Root CA\n";
        assert_eq!(
            who_signed(said).as_deref(),
            Some("Example Inc. (ABCDE12345)")
        );
        let apples_own = "Authority=macOS Software Signing\nAuthority=Apple Root CA\n";
        assert_eq!(
            who_signed(apples_own).as_deref(),
            Some("macOS Software Signing")
        );
        assert_eq!(
            who_signed("Signature=adhoc\nTeamIdentifier=not set\n"),
            None
        );
    }

    #[test]
    fn only_an_explicit_team_identifies_a_signer_across_releases() {
        let said = "Authority=Developer ID Application: Example Inc. (ABCDE12345)";
        assert_eq!(team_id(said), None);
        assert_eq!(team_id("TeamIdentifier=not set"), None);
        assert_eq!(
            team_id("TeamIdentifier=ABCDE12345").as_deref(),
            Some("ABCDE12345")
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_signed_a_changed_and_an_unsigned_program_are_told_apart() {
        let own = Path::new("/usr/bin/true");
        // "macOS Software Signing", without the first word on macOS 15.
        let Ok(Signature::By(name)) = signature(own).await else {
            panic!("Apple signs its own programs");
        };
        assert!(name.name.ends_with("Software Signing"), "{name:?}");

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("script");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        assert_eq!(signature(&script).await, Ok(Signature::Nobody));

        let changed = dir.path().join("changed");
        let mut bytes = std::fs::read(own).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xff;
        std::fs::write(&changed, bytes).unwrap();
        assert!(signature(&changed).await.is_err());
    }
}
