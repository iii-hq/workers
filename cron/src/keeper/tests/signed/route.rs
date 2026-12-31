//! Exercise the real HTTP listener and inspect the bytes the sender gets.
use super::*;
use iii_http::config::{RestApiConfig, WebhookListenerConfig};

async fn post(url: &str, raw: &str, valid: bool) -> u16 {
    let answer = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
        .post(url)
        .header("Content-Type", "application/json")
        .header(
            "X-Hub-Signature-256",
            signature(if valid { raw } else { "{}" }),
        )
        .header("X-GitHub-Event", "issues")
        .body(raw.to_owned())
        .send()
        .await
        .unwrap();
    let status = answer.status().as_u16();
    assert!(answer.bytes().await.unwrap().is_empty());
    status
}

#[tokio::test]
async fn only_signed_objects_are_accepted_over_http() {
    let (world, keeper, id) = setup(schedule()).await;
    let d = keeper.get(&id).unwrap().definition;
    let engine = fake_engine::FakeEngine::start().await;
    let http = iii_http::boot::start(
        engine.iii.clone(),
        RestApiConfig {
            host: "127.0.0.1".into(),
            port: 0,
            webhook_listener: Some(WebhookListenerConfig {
                port: 0,
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let (_receiver, route) = crate::boot::register_webhook(&engine.iii, keeper.keeper.clone());
    let observer = json!({"id":route.id(),"target":webhook::RECEIVE,"filters":{},"args":{"method":"POST","path":webhook::ROUTE,"public_webhook":true}});
    assert!(
        engine
            .add_observer("http::on-request", observer)
            .await
            .is_none()
    );
    let addr = http.current_webhook_addr().await.unwrap();
    let url = format!(
        "http://{addr}/webhooks/cron/{}",
        d.webhook.as_ref().unwrap().endpoint
    );
    let raw = "{ \"title\": \"café\", \"ignored\": \"never-store\" }\r\n";
    world.serves("secrets::get", Duration::ZERO, Ok(Value::Null));
    assert_eq!(post(&url, raw, true).await, 404);
    assert!(log(&keeper, &id).deliveries.is_empty());
    provision(&world);
    assert_eq!(post(&url, raw, false).await, 404);
    let too_big = format!("{{}}{}", " ".repeat(256 * 1024 - 1));
    assert_eq!(post(&url, &too_big, true).await, 404);
    assert_eq!(post(&url, "[]", true).await, 404);
    let deep = format!("{{\"x\":{}0{}}}", "[".repeat(32), "]".repeat(32));
    assert_eq!(post(&url, &deep, true).await, 404);
    assert!(log(&keeper, &id).deliveries.is_empty());
    assert_eq!(post(&url, raw, true).await, 202);
    assert_eq!(post(&url, raw, true).await, 202);
    assert_eq!(log(&keeper, &id).deliveries.len(), 1);
    let stored = world.on_disk(&runs_of(&id), &id).to_string();
    assert!(stored.contains("café") && !stored.contains("never-store") && !stored.contains(KEY));
    assert!(!json!(d.as_ref()).to_string().contains(KEY));
    assert!(
        !engine
            .calls_of(webhook::RECEIVE)
            .iter()
            .any(|v| v.to_string().contains(KEY))
    );
    http.shutdown().await;
    engine.shutdown().await;
    keeper.kill();
}
