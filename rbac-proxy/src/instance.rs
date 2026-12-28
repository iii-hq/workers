//! The ids of the functions one proxy registers on its control connection.
//!
//! Function ids are unique per engine namespace, so two proxies on one engine
//! that register the same ids collide: the engine refuses the second one's
//! (`FUNCTION_NAMESPACE_CONFLICT`) while the first is connected, and the
//! second stops ([`crate::claim`]). A proxy started with an instance name
//! (`--instance`, or `RBAC_PROXY_INSTANCE`) registers its functions under
//! `rbac-proxy::<instance>::`; without one it registers today's ids, so an
//! existing deployment is unchanged.
//!
//! The instance name is separate from the configuration id
//! ([`crate::configuration::config_id`]): a supervisor names every entry after
//! its container (`<namespace>-<container>` under Compose), so deriving ids
//! from it would rename the functions of every existing deployment.

/// The prefix of every function the proxy registers.
pub const PREFIX: &str = "rbac-proxy";

/// The longest instance name accepted.
pub const MAX_INSTANCE_LEN: usize = 63;

/// The ids one proxy registers. Every one starts with `rbac-proxy::`, so a
/// rule written for `rbac-proxy::*` covers every instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionIds {
    /// The public health probe.
    pub status: String,
    /// Ends the sessions of one key ([`crate::functions::end_sessions`]).
    pub end_sessions: String,
    /// The target of the proxy's `configuration::on-updated` observer.
    pub on_config_change: String,
    /// The target of the proxy's `engine::on-functions-changed` observer.
    pub on_functions_changed: String,
}

impl Default for FunctionIds {
    /// The ids of a proxy started without an instance name.
    fn default() -> Self {
        Self::under(PREFIX)
    }
}

impl FunctionIds {
    /// The ids for `instance`: today's ids when it is absent or blank, else
    /// `rbac-proxy::<instance>::status` and so on. Surrounding whitespace is
    /// trimmed first; what remains must be lowercase kebab-case or it is
    /// refused, so it can neither add a `::` segment nor carry a glob into a
    /// permission rule.
    pub fn for_instance(instance: Option<&str>) -> Result<Self, String> {
        match instance.map(str::trim).filter(|name| !name.is_empty()) {
            None => Ok(Self::default()),
            Some(name) => {
                validate_instance(name)?;
                Ok(Self::under(&format!("{PREFIX}::{name}")))
            }
        }
    }

    fn under(prefix: &str) -> Self {
        Self {
            status: format!("{prefix}::status"),
            end_sessions: format!(
                "{prefix}::{}",
                crate::functions::end_sessions::END_SESSIONS_VERB
            ),
            on_config_change: format!("{prefix}::on-config-change"),
            on_functions_changed: format!("{prefix}::on-functions-changed"),
        }
    }
}

/// An instance name is lowercase kebab-case (`a-z`, `0-9`, single `-`
/// between them), at most [`MAX_INSTANCE_LEN`] characters.
pub fn validate_instance(name: &str) -> Result<(), String> {
    let kebab = !name.is_empty()
        && name.len() <= MAX_INSTANCE_LEN
        && name.split('-').all(|part| {
            !part.is_empty() && part.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9'))
        });
    if kebab {
        Ok(())
    } else {
        Err(format!(
            "instance name {name:?} must be lowercase kebab-case (a-z, 0-9 and single '-' between them), at most {MAX_INSTANCE_LEN} characters"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_an_instance_the_ids_are_unchanged() {
        for instance in [None, Some(""), Some("   ")] {
            let ids = FunctionIds::for_instance(instance).unwrap();
            assert_eq!(ids.status, "rbac-proxy::status");
            assert_eq!(ids.on_config_change, "rbac-proxy::on-config-change");
            assert_eq!(ids.on_functions_changed, "rbac-proxy::on-functions-changed");
        }
    }

    #[test]
    fn the_default_status_id_is_the_one_in_the_public_catalog() {
        assert_eq!(
            FunctionIds::default().status,
            crate::functions::status::STATUS_ID
        );
    }

    #[test]
    fn an_instance_gets_its_own_ids_under_the_prefix() {
        let ids = FunctionIds::for_instance(Some("clients")).unwrap();
        assert_eq!(ids.status, "rbac-proxy::clients::status");
        assert_eq!(
            ids.on_config_change,
            "rbac-proxy::clients::on-config-change"
        );
        assert_eq!(
            ids.on_functions_changed,
            "rbac-proxy::clients::on-functions-changed"
        );
        assert_eq!(
            FunctionIds::for_instance(Some(" edge-2 ")).unwrap().status,
            "rbac-proxy::edge-2::status"
        );
        // Two instances never share an id, and none is a default id.
        let other = FunctionIds::for_instance(Some("clients-2")).unwrap();
        let default = FunctionIds::default();
        for (a, b) in [
            (&ids.status, &other.status),
            (&ids.on_config_change, &other.on_config_change),
            (&ids.on_functions_changed, &other.on_functions_changed),
            (&ids.status, &default.status),
        ] {
            assert_ne!(a, b);
        }
    }

    #[test]
    fn a_bad_instance_name_is_refused() {
        let long = "a".repeat(MAX_INSTANCE_LEN + 1);
        for bad in [
            "a::b",
            "a:b",
            "*",
            "a*",
            "Clients",
            "a b",
            "a/b",
            "a.b",
            "a_b",
            "-a",
            "a-",
            "a--b",
            "é",
            "a\nb",
            long.as_str(),
        ] {
            let err = FunctionIds::for_instance(Some(bad)).unwrap_err();
            assert!(err.contains("kebab-case"), "{bad:?}: {err}");
        }
        let longest = "a".repeat(MAX_INSTANCE_LEN);
        for good in ["a", "clients", "edge-2", "0", longest.as_str()] {
            assert!(validate_instance(good).is_ok(), "{good:?}");
        }
    }
}
