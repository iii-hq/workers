use super::*;
use serde_json::json;
use std::time::Duration;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path, query_param},
};

fn cache() -> RegistryCache {
    RegistryCache::new(Duration::from_secs(60))
}

fn with_caller(mut input: serde_json::Value) -> serde_json::Value {
    input["_caller_worker_id"] = json!("8370778f-1f40-4fb3-90dd-2da3020e6b41");
    input
}

#[test]
fn caller_metadata_initial_list() {
    for payload in [json!({}), with_caller(json!({}))] {
        let input: ListInput = serde_json::from_value(payload).unwrap();
        assert!(input.search.is_none() && input.cursor.is_none());
    }
}

#[test]
fn caller_metadata_search_with_cursor() {
    let query = json!({"search":"pull", "cursor":"x+/=&"});
    for payload in [query.clone(), with_caller(query)] {
        let input: ListInput = serde_json::from_value(payload).unwrap();
        assert_eq!(input.search.as_deref(), Some("pull"));
        assert_eq!(input.cursor.as_deref(), Some("x+/=&"));
    }
    assert!(serde_json::from_value::<ListInput>(with_caller(json!({"cursor":1}))).is_err());
}

#[test]
fn caller_metadata_versioned_info() {
    let query = json!({"kit":"tacoda/ghola", "version":"0.1.0"});
    for payload in [query.clone(), with_caller(query)] {
        let input: InfoInput = serde_json::from_value(payload).unwrap();
        assert_eq!(input.kit, "tacoda/ghola");
        assert_eq!(input.version.as_deref(), Some("0.1.0"));
    }
    assert!(serde_json::from_value::<InfoInput>(with_caller(json!({}))).is_err());
}

#[tokio::test]
async fn list_forwards_search_and_opaque_cursor_and_caches_pages_separately() {
    let server = MockServer::start().await;
    let base = server.uri();
    let cache = cache();
    for (cursor, more) in [(Some("x+/=&"), false), (None, true)] {
        let mut mock = Mock::given(method("GET"))
            .and(path("/k"))
            .and(query_param("search", "pull & push"));
        if let Some(c) = cursor {
            mock = mock.and(query_param("cursor", c));
        }
        let rows = if more {
            json!([{"id":"tacoda/ghola","name":"ghola","author":{"handle":"tacoda"},"version":"0.1.0","tags":["pull-requests"],"counts":{"agents":1,"workers":28,"skills":2}}])
        } else {
            json!([])
        };
        mock.respond_with(ResponseTemplate::new(200).set_body_json(json!({"kits":rows,"pagination":{"has_more":more,"page_size":20,"next_cursor":more.then_some("x+/=&")}}))).expect(1).mount(&server).await;
    }
    for _ in 0..2 {
        let first = list(
            &base,
            5000,
            &cache,
            ListInput {
                search: Some(" pull & push ".into()),
                cursor: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(first.kits[0].counts.workers, 28);
        assert_eq!(first.pagination.page_size, 20);
        let last = list(
            &base,
            5000,
            &cache,
            ListInput {
                search: Some("pull & push".into()),
                cursor: first.pagination.next_cursor,
            },
        )
        .await
        .unwrap();
        assert!(!last.pagination.has_more && last.kits.is_empty());
    }
}

#[tokio::test]
async fn selected_release_changes_contents_and_is_cached_per_version() {
    let server = MockServer::start().await;
    let base = server.uri();
    let reg = HttpKitRegistry::new(&base, 5000, Some("0.28.0".into()));
    let cache = cache();
    Mock::given(path("/k/acme/team/versions"))
        .and(query_param("iii_version", "0.28.0"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"versions":[{"version":"2.0.0"},{"version":"1.0.0"}]})),
        )
        .mount(&server)
        .await;
    for (tag, v) in [("latest", "2.0.0"), ("stable", "2.0.0"), ("1.0.0", "1.0.0")] {
        Mock::given(path("/k/acme/team")).and(query_param("version",tag)).and(query_param("iii_version","0.28.0")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"kit":{"id":"acme/team","version":v,"agents":[{"id":v}],"skills":[{"title":v}],"workers":[{"range":v}]}}))).expect(1).mount(&server).await;
        for _ in 0..2 {
            let data = info(
                &base,
                &reg,
                &cache,
                InfoInput {
                    kit: "acme/team".into(),
                    version: (tag != "latest").then(|| tag.into()),
                },
            )
            .await
            .unwrap();
            assert_eq!(data.versions.len(), 2);
            assert_eq!(data.kit.version, v);
            assert_eq!(data.kit.agents[0].id, v);
            assert_eq!(data.kit.skills[0].title.as_deref(), Some(v));
            assert_eq!(data.kit.workers[0].range, v);
        }
    }
}

#[tokio::test]
async fn rejects_invalid_releases_before_fetching_versions_or_caching() {
    let server = MockServer::start().await;
    let base = server.uri();
    let reg = HttpKitRegistry::new(&base, 5000, None);
    let cache = cache();
    Mock::given(path("/k/acme/team/versions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"versions": []})))
        .expect(0)
        .mount(&server)
        .await;
    for (requested, returned) in [("1.0.0", "garbage"), ("latest", "bad"), ("2.0.0", "1.0.0")] {
        Mock::given(path("/k/acme/team"))
            .and(query_param("version", requested))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "kit": {"id": "acme/team", "version": returned}
            })))
            .expect(2)
            .mount(&server)
            .await;
        for _ in 0..2 {
            let input = InfoInput {
                kit: "acme/team".into(),
                version: Some(requested.into()),
            };
            let err = info(&base, &reg, &cache, input).await.unwrap_err();
            assert!(err.starts_with("D520"), "{err}");
        }
    }
}

#[tokio::test]
async fn rejects_bad_ids_and_preserves_registry_errors() {
    let server = MockServer::start().await;
    let base = server.uri();
    let reg = HttpKitRegistry::new(&base, 5000, None);
    let cache = cache();
    Mock::given(path("/k/acme/new"))
        .respond_with(
            ResponseTemplate::new(409).set_body_json(json!({"code":"incompatible_engine"})),
        )
        .mount(&server)
        .await;
    for (kit, code) in [
        ("../team", "D511"),
        ("acme/missing", "D510"),
        ("acme/new", "D521"),
    ] {
        let err = info(
            &base,
            &reg,
            &cache,
            InfoInput {
                kit: kit.into(),
                version: None,
            },
        )
        .await
        .unwrap_err();
        assert!(err.starts_with(code), "{err}");
    }
    assert!(
        list(&base, 5000, &cache, ListInput::default())
            .await
            .unwrap_err()
            .starts_with("D520")
    );
}
