//! Whether the size of a download was said to the person who allows it.
//!
//! The person's own screens have it on the button. Whoever else asks says it
//! in the call: then it is in the question the person is asked about that
//! call, beside the model.

use crate::memory;
use crate::models::ModelSpec;
use crate::problem::Problem;

/// How the person's screens are called on the engine: the ADE's page, the iii
/// app on phones, tablets and Macs, and the one for desktops.
const SCREENS: [&str; 3] = ["browser:", "ide-", "iii-desktop-"];

/// Whether the call being answered comes from one of the person's screens. The
/// harness calls for its agents and `iii call` for whoever types it, an agent
/// of Claude Code or Codex too: neither is one, nor is a call without a name.
pub fn is_calling() -> bool {
    let caller = iii_sdk::current_invocation().and_then(|invocation| invocation.caller);
    is_screen(caller.and_then(|caller| caller.worker_name).as_deref())
}

fn is_screen(name: Option<&str>) -> bool {
    name.is_some_and(|name| SCREENS.iter().any(|screen| name.starts_with(screen)))
}

/// An error unless `size` is that of the `bytes` that `spec` brings. `again` is
/// what the call says of the model, when it has to say that too.
pub fn size_was_said(
    size: Option<&str>,
    spec: &ModelSpec,
    bytes: u64,
    again: Option<&str>,
) -> Result<(), Problem> {
    let whole = memory::said(bytes);
    let plain = |size: &str| size.replace(' ', "").to_lowercase();
    if size.is_some_and(|size| plain(size) == plain(&whole)) {
        return Ok(());
    }
    let id = again.map(|id| format!("id \"{id}\" and "));
    Err(Problem {
        size_bytes: Some(bytes),
        model: Some(spec.into()),
        ..Problem::new(
            "size_not_said",
            format!(
                "{} takes a download of {whole}. Call again with {}size \"{whole}\", so that who \
                 allows the call sees it. Nothing was downloaded.",
                spec.name,
                id.unwrap_or_default(),
            ),
            &[],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models;

    #[test]
    fn the_persons_screens_are_known_by_name_and_nobody_else() {
        for screen in [
            "browser:387093df",
            "ide-android-1a2b-3c4d5e6f",
            "ide-ios-1a2b-3c4d5e6f",
            "ide-mac-1a2b-3c4d5e6f",
            "iii-desktop-1a2b3c4d",
        ] {
            assert!(is_screen(Some(screen)), "{screen}");
        }
        for other in ["harness", "iii-cli:call", "fp", "mesh", "browser", "helper"] {
            assert!(!is_screen(Some(other)), "{other}");
        }
        assert!(!is_screen(None));
    }

    #[test]
    fn only_the_size_that_comes_is_a_yes_to_it() {
        let tiny = models::find("whisper-tiny").unwrap();
        let bytes = 77_700_000;
        for size in ["78 MB", "78MB", " 78 mb"] {
            assert!(
                size_was_said(Some(size), tiny, bytes, None).is_ok(),
                "{size}"
            );
        }
        for size in [
            None,
            Some(""),
            Some("78"),
            Some("8 MB"),
            Some("780 MB"),
            Some("78 GB"),
        ] {
            let refused = size_was_said(size, tiny, bytes, Some(tiny.id)).unwrap_err();
            assert_eq!(refused.code, "size_not_said");
            assert_eq!(refused.size_bytes, Some(bytes));
            for says in [tiny.name, "id \"whisper-tiny\"", "size \"78 MB\""] {
                assert!(
                    refused.message.contains(says),
                    "{says}: {}",
                    refused.message
                );
            }
        }
    }
}
