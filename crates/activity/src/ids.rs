//! Activity ids are minted by the provider, without asking the control plane
//! (ARCHITECTURE §1.1.1), so a provider can put the id of an activity it just
//! created in the baggage before the control plane knows about it.

/// `"<namespace>:<provider>:<kind>:<external_id>"`.
///
/// Readers treat the result as opaque: they never split it, because
/// `external_id` may itself contain `:`. `provider`, `kind` and `external_id`
/// travel in their own fields.
pub fn activity_id(namespace: &str, provider: &str, kind: &str, external_id: &str) -> String {
    format!("{namespace}:{provider}:{kind}:{external_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_the_four_parts() {
        assert_eq!(
            activity_id("default", "shell", "shell.job", "job-1"),
            "default:shell:shell.job:job-1"
        );
    }

    #[test]
    fn an_external_id_with_colons_is_kept_whole() {
        assert_eq!(
            activity_id("default", "workflow", "workflow.node", "r_1:build"),
            "default:workflow:workflow.node:r_1:build"
        );
    }
}
