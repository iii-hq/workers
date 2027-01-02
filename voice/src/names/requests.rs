//! One process-wide source, as in Voice. Check both the words selected for
//! live speech and what the recording and clean-up endpoints actually see.
#[path = "../../tests/common/mod.rs"]
mod common;

use super::*;
use crate::cleanup::{Leave, Vocabulary, polish_using};
use crate::configuration::apply_config;
use crate::router;
use common::Bus;
use iii_sdk::{InitOptions, register_worker};
use tokio::time::{sleep, timeout};

const PROVIDERS: &str = "router::provider::list";
const MODEL: &str = "skyear::drizzle";
const PROJECT: &str = "Lake Ember";
const PHRASE: &str = "unfold the moonchart";

async fn record(bus: &Bus, iii: &IIIClient, cfg: &WorkerConfig) -> Value {
    router::transcribe(iii, cfg, &[0.0; 1600], None)
        .await
        .unwrap();
    bus.asked("router::transcribe").pop().unwrap()
}

async fn tidy(bus: &Bus, iii: &IIIClient, cfg: &WorkerConfig, leave: &Leave) -> Value {
    let raw = "a pale sky over the hills";
    bus.answer(
        "router::complete",
        json!({"message":{"stop_reason":"end", "content":raw}}),
    );
    polish_using(
        iii,
        cfg,
        raw,
        &[],
        Vocabulary::Dictation { language: None },
        leave,
    )
    .await
    .unwrap();
    let asked = bus.asked("router::complete").pop().unwrap();
    assert!(!asked.to_string().contains(PHRASE));
    asked
}

#[tokio::test]
async fn each_request_checks_its_own_destination() {
    let (bus, url) = Bus::start(json!({})).await;
    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    let mut cfg = WorkerConfig::default();
    cfg.stt.listen_for_names = true;
    cfg.stt.router.model = MODEL.into();
    cfg.stt.cleanup.model = MODEL.into();
    let cell: ConfigCell = Arc::default();
    apply_config(&cell, cfg.clone()).await;
    bus.answer(
        PROJECTS_FN,
        json!({"projects":[{"name":PROJECT, "folders":["/sky"]}]}),
    );
    bus.answer(SKILLS_FN, json!({"skills":[{"phrases":[PHRASE]}]}));
    bus.answer(
        "router::transcribe",
        json!({"provider":"skyear","model":"drizzle","text":"sky"}),
    );
    install(iii.clone(), cell.clone()).await;
    timeout(Duration::from_secs(5), async {
        while SOURCE.get().unwrap().current(&[]).projects.is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let listed = |place: &str| {
        json!({"providers":[
            {"id":"skyear","locality":place,"configured":true,"available":true,"default_model":"drizzle"},
            {"id":"rainwire","locality":"remote"}
        ]})
    };
    bus.answer(PROVIDERS, listed("local"));
    let here = record(&bus, &iii, &cfg).await;
    assert_eq!(here["provider"], "skyear");
    assert_eq!(here["terms"], json!([PROJECT, PHRASE]));
    assert_eq!(
        for_live_words(&iii, &cfg, None).await.words,
        [PROJECT, PHRASE]
    );

    // Both the provider selection and the locality of the same id can change.
    cfg.stt.router.model = "rainwire::drizzle".into();
    assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
    assert!(for_live_words(&iii, &cfg, None).await.words.is_empty());
    let leave = Leave::default();
    let local = tidy(&bus, &iii, &cfg, &leave).await;
    assert!(local.to_string().contains(PROJECT));
    assert_eq!(local["local_only"], true);
    let agreed = Leave {
        agreed: Some(vec!["skyear".into()]).into(),
        ..Leave::default()
    };
    let before = bus.asked(PROVIDERS).len();
    assert!(
        tidy(&bus, &iii, &cfg, &agreed)
            .await
            .to_string()
            .contains(PROJECT)
    );
    assert_eq!(bus.asked(PROVIDERS).len(), before + 1);
    cfg.stt.cleanup.model.clear();
    let before = bus.asked(PROVIDERS).len();
    assert!(
        tidy(&bus, &iii, &cfg, &leave)
            .await
            .to_string()
            .contains(PROJECT)
    );
    assert_eq!(bus.asked(PROVIDERS).len(), before + 1);
    cfg.stt.cleanup.model = MODEL.into();
    cfg.stt.router.model = MODEL.into();
    for reply in [
        listed("remote"),
        listed("unknown"),
        json!({"providers":[{"id":"skyear"}]}),
        json!({"providers":false}),
        json!({"providers":[]}),
    ] {
        bus.answer(PROVIDERS, reply);
        assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
        assert!(
            !tidy(&bus, &iii, &cfg, &leave)
                .await
                .to_string()
                .contains(PROJECT)
        );
    }
    assert!(
        !tidy(&bus, &iii, &cfg, &agreed)
            .await
            .to_string()
            .contains(PROJECT)
    );
    bus.fail(PROVIDERS, PROJECT);
    assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
    bus.answer(PROVIDERS, listed("local"));
    bus.slows(PROVIDERS, Duration::from_secs(3));
    let late = timeout(Duration::from_secs(1), record(&bus, &iii, &cfg))
        .await
        .unwrap();
    assert!(late.get("terms").is_none());
    assert!(
        !tidy(&bus, &iii, &cfg, &leave)
            .await
            .to_string()
            .contains(PROJECT)
    );
    bus.slows(PROVIDERS, Duration::ZERO);
    cfg.stt.router.only = Some("rainwire".into());
    assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());
    cfg.stt.router.only = None;
    cfg.stt.router.model = "drizzle".into();
    assert!(record(&bus, &iii, &cfg).await.get("terms").is_none());

    bus.answer(PROVIDERS, listed("remote"));
    cfg.stt.router.model = MODEL.into();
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
    assert!(
        tidy(&bus, &iii, &cfg, &leave)
            .await
            .to_string()
            .contains(PROJECT)
    );
    assert_eq!(bus.asked(PROVIDERS).len(), before);
    // Exclusions take effect even with warm lists, an earlier session and
    // explicit permission to send names off the machine.
    let mut filtered = cfg.clone();
    filtered.stt.names_leave_out = vec!["/sky".into()];
    apply_config(&cell, filtered).await;
    assert_eq!(record(&bus, &iii, &cfg).await["terms"], json!([PHRASE]));
    assert!(
        !tidy(&bus, &iii, &cfg, &leave)
            .await
            .to_string()
            .contains(PROJECT)
    );
    assert_eq!(for_live_words(&iii, &cfg, None).await.words, [PHRASE]);
    let mut revoked = cfg.clone();
    revoked.stt.names_may_leave = false;
    apply_config(&cell, revoked).await;
    assert!(for_live_words(&iii, &cfg, None).await.words.is_empty());
    iii.shutdown_async().await;
}
