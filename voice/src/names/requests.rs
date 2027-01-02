//! One process-wide source, as in Voice. Check both the words selected for
//! live speech and the clean-up, and what the recording endpoint actually sees.
#[path = "../../tests/common/mod.rs"]
mod common;

use super::*;
use crate::configuration::apply_config;
use crate::router;
use common::Bus;
use iii_sdk::{InitOptions, register_worker};
use tokio::time::{sleep, timeout};

const PROVIDERS: &str = "router::provider::list";
const MODEL: &str = "sherpa::drizzle";
const PROJECT: &str = "Lake Ember";
const PHRASE: &str = "unfold the moonchart";

async fn record(bus: &Bus, iii: &IIIClient, cfg: &WorkerConfig) -> Value {
    router::transcribe(iii, cfg, &[0.0; 1600], None)
        .await
        .unwrap();
    bus.asked("router::transcribe").pop().unwrap()
}

async fn tidied(cfg: &WorkerConfig) -> Vec<String> {
    let names = for_clean_up(cfg, None).await;
    assert!(!names.iter().any(|name| name == PHRASE));
    names
}

#[tokio::test]
async fn each_request_checks_its_own_destination() {
    let (bus, url) = Bus::start(json!({})).await;
    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    let mut cfg = WorkerConfig::default();
    cfg.stt.listen_for_names = true;
    cfg.stt.router.model = MODEL.into();
    let cell: ConfigCell = Arc::default();
    apply_config(&cell, cfg.clone()).await;
    bus.answer(
        PROJECTS_FN,
        json!({"projects":[{"name":PROJECT, "folders":["/sky"]}]}),
    );
    bus.answer(SKILLS_FN, json!({"skills":[{"phrases":[PHRASE]}]}));
    bus.answer(
        "router::transcribe",
        json!({"provider":"sherpa","model":"drizzle","text":"sky"}),
    );
    install(iii.clone(), cell.clone()).await;
    timeout(Duration::from_secs(5), async {
        while SOURCE.get().unwrap().current(&[]).projects.is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    // `relay` has an address on this machine and passes everything on to a
    // service: the router can't see that, and calls it local.
    let listed = |place: &str| {
        json!({"providers":[
            {"id":"sherpa","locality":place,"configured":true,"available":true},
            {"id":"relay","locality":"local","configured":true,"available":true},
            {"id":"rainwire","locality":"remote"}
        ]})
    };
    bus.answer(PROVIDERS, listed("local"));
    let here = record(&bus, &iii, &cfg).await;
    assert_eq!(here["provider"], "sherpa");
    assert_eq!(here["terms"], json!([PROJECT, PHRASE]));
    assert_eq!(
        for_live_words(&iii, &cfg, None).await.words,
        [PROJECT, PHRASE]
    );
    // No chat model is known to run here.
    assert!(tidied(&cfg).await.is_empty());

    for other in ["rainwire::drizzle", "relay::drizzle", "drizzle"] {
        cfg.stt.router.model = other.into();
        assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
        assert!(for_live_words(&iii, &cfg, None).await.words.is_empty());
    }
    cfg.stt.router.model = MODEL.into();
    for other in ["rainwire", "relay"] {
        cfg.stt.router.only = Some(other.into());
        assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
    }
    cfg.stt.router.only = None;

    // The list alone is not enough either: the router has to agree each time.
    for reply in [
        listed("remote"),
        listed("unknown"),
        json!({"providers":[{"id":"sherpa"}]}),
        json!({"providers":false}),
        json!({"providers":[]}),
    ] {
        bus.answer(PROVIDERS, reply);
        assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
    }
    bus.fail(PROVIDERS, PROJECT);
    assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
    bus.answer(PROVIDERS, listed("local"));
    bus.slows(PROVIDERS, Duration::from_secs(3));
    let late = timeout(Duration::from_secs(1), record(&bus, &iii, &cfg))
        .await
        .unwrap();
    assert!(late.get("terms").is_none());
    bus.slows(PROVIDERS, Duration::ZERO);

    // With the permission they go to whoever listens, and nobody is asked.
    cfg.stt.router.model = "relay::drizzle".into();
    cfg.stt.names_may_leave = true;
    apply_config(&cell, cfg.clone()).await;
    let before = bus.asked(PROVIDERS).len();
    assert_eq!(
        record(&bus, &iii, &cfg).await["terms"],
        json!([PROJECT, PHRASE])
    );
    assert_eq!(
        for_live_words(&iii, &cfg, None).await.words,
        [PROJECT, PHRASE]
    );
    assert_eq!(tidied(&cfg).await, [PROJECT]);
    assert_eq!(bus.asked(PROVIDERS).len(), before);
    // Exclusions take effect even with warm lists, an earlier session and
    // explicit permission to send names off the machine.
    let mut filtered = cfg.clone();
    filtered.stt.names_leave_out = vec!["/sky".into()];
    apply_config(&cell, filtered).await;
    assert_eq!(record(&bus, &iii, &cfg).await["terms"], json!([PHRASE]));
    assert!(tidied(&cfg).await.is_empty());
    assert_eq!(for_live_words(&iii, &cfg, None).await.words, [PHRASE]);
    let mut revoked = cfg.clone();
    revoked.stt.names_may_leave = false;
    apply_config(&cell, revoked).await;
    assert!(for_live_words(&iii, &cfg, None).await.words.is_empty());
    assert!(tidied(&cfg).await.is_empty());
    iii.shutdown_async().await;
}
