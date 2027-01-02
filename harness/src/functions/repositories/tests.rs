use super::*;

fn project(id: &str, folders: &[&str], settings: Value) -> Project {
    serde_json::from_value(json!({
        "id": id, "name": id, "color": "teal", "folders": folders,
        "repositories": settings, "created_at_ms": 0, "updated_at_ms": 0
    }))
    .unwrap()
}

fn request(host: &str, repository: &str) -> RepositorySettingsRequest {
    RepositorySettingsRequest {
        host: host.into(),
        repository: repository.into(),
    }
}

async fn settings(projects: Vec<Project>) -> Result<Value, HarnessError> {
    let all = RepositoriesConfig {
        remove_agent_credits: false,
        merge_method: Some(MergeMethod::Merge),
    };
    let repo = request("github.com", "quay/ferry");
    let result = resolve(&all, projects, Instant::now() + BUDGET, |path| {
        let repo = &repo;
        async move {
            let reply = match path.as_str() {
                "/fork" => json!({
                    "host": "github.com", "repository": "mira/ferry",
                    "remotes": [
                        {"name":"origin", "host":"github.com", "repository":"mira/ferry"},
                        {"name":"upstream", "host":"SSH.GitHub.COM", "repository":"Quay/FERRY"}
                    ]
                }),
                "/old" => json!({"host":"github.com", "repository":"quay/ferry"}),
                "/other" => json!({"host":"gitlab.com", "repository":"quay/ferry"}),
                "/empty" => json!({"host":null, "repository":null}),
                "/unsearched" => json!({"host":null, "repository":null, "remotes":[]}),
                "/work" | "/partial" | "/miss" | "/none" => json!({
                    "host":null, "repository":null, "remotes":[],
                    "below":{
                        "remotes":[{"name":"upstream", "host":"github.com",
                            "repository": if matches!(path.as_str(), "/work" | "/partial") {
                                "quay/ferry"
                            } else {
                                "quay/tides"
                            }
                        }],
                        "more": matches!(path.as_str(), "/partial" | "/miss")
                    }
                }),
                "/gone" | "/failed" => {
                    let code = if path == "/gone" {
                        "FOLDER_GONE"
                    } else {
                        "GIT_FAILED"
                    };
                    return repo.in_folder(Err(Error::Remote {
                        code: code.into(),
                        message: "could not read the folder".into(),
                        stacktrace: None,
                    }));
                }
                "/broken" => json!({}),
                "/away" => return None,
                "/slow" => return std::future::pending().await,
                _ => panic!("unexpected folder {path}"),
            };
            repo.in_folder(Ok(reply))
        }
    })
    .await?;
    Ok(serde_json::to_value(result).unwrap())
}

#[tokio::test]
async fn nothing_is_asked_without_project_settings() {
    let answer = settings(vec![
        project("a", &["/unused"], Value::Null),
        project(
            "b",
            &["/unused"],
            json!({"merge_method":"later", "other":1}),
        ),
    ])
    .await
    .unwrap();
    assert_eq!(
        answer,
        json!({"remove_agent_credits":false, "merge_method":"merge"})
    );
}

#[tokio::test]
async fn a_project_can_keep_credits_without_choosing_a_merge_method() {
    let answer = resolve(
        &RepositoriesConfig::default(),
        vec![project(
            "a",
            &["/old"],
            json!({"remove_agent_credits":false}),
        )],
        Instant::now() + BUDGET,
        |_| async { Some(true) },
    )
    .await
    .unwrap();
    let wire = serde_json::to_value(answer).unwrap();
    assert_eq!(wire["remove_agent_credits"], false);
    assert_eq!(wire.get("merge_method"), Some(&Value::Null));
}

#[tokio::test]
async fn upstream_of_a_fork_counts_and_only_the_project_field_changes() {
    let answer = settings(vec![
        project("a", &["/unused"], json!({})),
        project("b", &["/fork"], json!({"merge_method":"rebase"})),
    ])
    .await
    .unwrap();
    assert_eq!(
        answer,
        json!({
            "remove_agent_credits":false, "merge_method":"rebase", "project":{"id":"b","name":"b"}
        })
    );
}

#[tokio::test]
async fn an_older_ide_tells_only_origin() {
    let own = json!({"remove_agent_credits":true});
    let answer = settings(vec![project("a", &["/old"], own.clone())])
        .await
        .unwrap();
    assert_eq!(answer["remove_agent_credits"], true);
    assert_eq!(answer["merge_method"], "merge");
    let other = settings(vec![project("a", &["/other", "/gone"], own)])
        .await
        .unwrap();
    assert_eq!(
        other,
        json!({"remove_agent_credits":false, "merge_method":"merge"})
    );
}

#[tokio::test]
async fn a_match_below_counts_even_when_the_search_is_incomplete() {
    let own = json!({"merge_method":"squash"});
    for path in ["/work", "/partial"] {
        let answer = settings(vec![project("a", &[path], own.clone())])
            .await
            .unwrap();
        assert_eq!(answer["merge_method"], "squash");
        assert_eq!(answer["project"]["id"], "a");
    }
    let answer = settings(vec![project("a", &["/none"], own)]).await.unwrap();
    assert_eq!(answer["merge_method"], "merge");
    assert!(answer.get("project").is_none());
}

#[tokio::test]
async fn a_deleted_folder_cannot_overrule_a_match() {
    let answer = settings(vec![
        project("a", &["/gone"], json!({"merge_method":"rebase"})),
        project("b", &["/work"], json!({"merge_method":"squash"})),
    ])
    .await
    .unwrap();
    assert_eq!(answer["project"]["id"], "b");
    assert_eq!(answer["merge_method"], "squash");
}

#[test]
fn the_whole_gitlab_path_counts() {
    let remote = json!({"host":"git.example.com", "repository":"Team/Sub/Engine"});
    let matches = |path| request("git.example.com", path).matches(&remote);
    assert_eq!(matches("team/sub/engine"), Some(true));
    assert_eq!(matches("other/sub/engine"), Some(false));
    assert_eq!(matches("sub/engine"), Some(false));
}

#[test]
fn a_port_does_not_change_the_host() {
    let repo = request("Git.Example.com:8443", "team/sub/engine");
    let on = |host: &str| repo.matches(&json!({"host":host, "repository":"team/sub/engine"}));
    assert_eq!(on("git.example.com"), Some(true));
    assert_eq!(on("lab.example.com"), Some(false));
    assert_eq!(on("work"), Some(true));
}

#[tokio::test]
async fn only_fields_all_matching_projects_set_alike_override_chat() {
    let first = json!({"remove_agent_credits":true, "merge_method":"squash"});
    for second in [
        json!({"remove_agent_credits":true, "merge_method":"rebase"}),
        json!({"remove_agent_credits":true}),
    ] {
        let answer = settings(vec![
            project("a", &["/fork"], first.clone()),
            project("b", &["/old"], second),
        ])
        .await
        .unwrap();
        assert_eq!(
            answer,
            json!({"remove_agent_credits":true, "merge_method":"merge"})
        );
    }
}

#[tokio::test]
async fn an_unread_folder_matters_only_if_it_can_change_a_setting() {
    let own = json!({"merge_method":"squash"});
    for path in [
        "/away",
        "/broken",
        "/failed",
        "/empty",
        "/unsearched",
        "/miss",
    ] {
        let error = settings(vec![project("a", &[path], own.clone())])
            .await
            .unwrap_err();
        assert_eq!(
            error.rejected_code().as_deref(),
            Some("repository_settings_unavailable")
        );
    }
    let same = json!({"merge_method":"merge"});
    let answer = settings(vec![project("a", &["/away"], same.clone())])
        .await
        .unwrap();
    assert_eq!(answer["merge_method"], "merge");

    let known = project("b", &["/away", "/old"], own.clone());
    let answer = settings(vec![known.clone()]).await.unwrap();
    assert_eq!(answer["merge_method"], "squash");
    let answer = settings(vec![known.clone(), project("a", &["/away"], own)])
        .await
        .unwrap();
    assert_eq!(answer["merge_method"], "squash");
    assert!(answer.get("project").is_none());
    // Even an explicit choice of the Chat setting can break an agreement.
    assert!(
        settings(vec![known, project("a", &["/away"], same)])
            .await
            .is_err()
    );
}

#[tokio::test(start_paused = true)]
async fn all_folders_share_four_seconds() {
    let start = Instant::now();
    let paths = ["/slow"; READS_AT_ONCE + 1];
    let error = settings(vec![project("a", &paths, json!({"merge_method":"rebase"}))])
        .await
        .unwrap_err();
    assert_eq!(
        error.rejected_code().as_deref(),
        Some("repository_settings_unavailable")
    );
    assert_eq!(start.elapsed(), Duration::from_secs(4));

    let answer = settings(vec![project(
        "a",
        &["/slow", "/old"],
        json!({"merge_method":"squash"}),
    )])
    .await
    .unwrap();
    assert_eq!(answer["merge_method"], "squash");
}
