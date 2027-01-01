//! Checks on the skills the ade worker ships.

fn skill(rel: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("skills")
        .join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// `ade::ui-manifest` lists script assets, not page registrations (a page
/// registers itself through `host.pages.register` when its script loads), so
/// the check before reporting a page URL is the script asset, then the page
/// rendering.
#[test]
fn mcp_rules_check_the_page_script_asset_then_the_page() {
    let body = skill("for-mcp-agents.md").replace('\n', " ");
    assert!(
        !body.contains("lists the page before"),
        "asks the manifest for a page id"
    );
    assert!(
        body.contains("`ade::ui-manifest` lists the page's script asset"),
        "{body}"
    );
    assert!(body.contains("mywork/page.js"), "no asset example");
    assert!(body.contains("renders"), "no check that the page renders");
}

/// The iii app doesn't show an ADE page, so a person who is there would get
/// one they can't see. Every skill an agent may start a page from says it, and
/// the contract names what the ADE and the apps write in
/// `metadata.surface`.
#[test]
fn skills_settle_where_a_new_page_opens() {
    let contract = skill("injectable-ui.md").replace('\n', " ");
    let before = contract.split("## How it works").next().unwrap();
    for needed in [
        "## Where the person opens it",
        "session::get",
        "`console`",
        "`android`, `apple`, `desktop`",
        "`native-ui`",
        "iii/app-skills",
    ] {
        assert!(before.contains(needed), "injectable-ui lacks {needed}");
    }
    for rel in ["SKILL.md", "for-mcp-agents.md", "iii-node/index.md"] {
        let body = skill(rel);
        assert!(body.contains("The iii app"), "{rel}");
        assert!(
            body.contains("Where the person opens it") || body.contains("`iii-native-ui`"),
            "{rel} doesn't say where to go"
        );
    }
}
