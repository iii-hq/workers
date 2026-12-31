use super::*;

#[tokio::test]
async fn a_rotation_commits_only_after_the_key_and_invalidates_waiting_data() {
    let (world, keeper, id) = setup(schedule()).await;
    let before = keeper.get(&id).unwrap().definition;
    let rotate = || Wanted {
        webhook: generation("b"),
        ..Default::default()
    };
    world.serves("secrets::get", Duration::ZERO, Ok(Value::Null));
    assert_eq!(
        code(keeper.update(&id, None, rotate()).await),
        "INVALID_WEBHOOK"
    );
    assert_eq!(keeper.get(&id).unwrap().definition, before);
    assert!(world.calls_of("secrets::delete").is_empty());
    provision(&world);
    accept(&keeper, &id).await;
    let after = keeper
        .update(&id, None, rotate())
        .await
        .unwrap()
        .kept
        .definition;
    let old = before.webhook.as_ref().unwrap();
    let new = after.webhook.as_ref().unwrap();
    assert_eq!(old.endpoint, new.endpoint);
    assert_ne!(old.name(&id), new.name(&id));
    until("skipped", || log(&keeper, &id).totals.skipped == 1).await;
    assert!(world.calls_of(SEND).is_empty());
    assert_eq!(
        world.calls_of("secrets::delete")[0].payload["name"],
        old.name(&id).unwrap()
    );
    keeper.kill();
}

#[tokio::test]
async fn only_a_person_can_change_a_webhook_schedule() {
    let world = World::new();
    let keeper = start(&world).await;
    provision(&world);
    let mut off = schedule();
    off.webhook = None;
    let id = create(&keeper, off).await;
    let stale = start(&world).await;
    let change = || Wanted {
        webhook: generation("a"),
        ..Default::default()
    };
    let denied = "WEBHOOK_PERSON_REQUIRED";
    crate::manage::FROM_THE_PERSON
        .scope(false, async {
            assert_eq!(
                code(keeper.create(None, schedule(), "app".into()).await),
                denied
            );
            assert_eq!(code(keeper.update(&id, None, change()).await), denied);
        })
        .await;
    keeper.update(&id, None, change()).await.unwrap();
    let ask = Ask {
        at: now_ms(),
        undo: false,
        by: Asker {
            name: None,
            session_id: None,
        },
    };
    crate::manage::FROM_THE_PERSON
        .scope(false, async {
            // Without State nobody can say whether it's a webhook by now.
            world.state_is(StateIs::Mute);
            let unsure = stale.skip(&id, &ask).await;
            assert_eq!(code(unsure), codes::STORE_UNAVAILABLE);
            world.state_is(StateIs::Up);
            until("State is back", || {
                stale.store() == Store::Ready && keeper.store() == Store::Ready
            })
            .await;
            assert_eq!(code(stale.skip(&id, &ask).await), denied);
            assert_eq!(code(stale.run_now(&id, None).await), denied);
            assert_eq!(code(keeper.pause(&id).await), denied);
            assert_eq!(code(keeper.resume(&id, None).await), denied);
            assert_eq!(code(keeper.delete(&id).await), denied);
            for wanted in [
                wanted(HOURLY),
                Wanted {
                    webhook: Some(None),
                    ..Default::default()
                },
            ] {
                assert_eq!(code(keeper.update(&id, None, wanted).await), denied);
            }
        })
        .await;
    keeper
        .update(
            &id,
            None,
            Wanted {
                webhook: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    until("key removed", || {
        !world.calls_of("secrets::delete").is_empty()
    })
    .await;
    keeper.kill();
    stale.kill();
}

fn call(name: Option<&str>, metadata: Option<Value>) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "cron::schedules::update".into(),
        invocation_id: "inv".into(),
        caller: Some(iii_sdk::Caller {
            worker_id: Some("c-1".into()),
            worker_name: name.map(str::to_owned),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata,
        traceparent: None,
        baggage: None,
    }
}

async fn is_the_person(keeper: &Arc<Keeper>, call: iii_sdk::InvocationCtx) -> bool {
    iii_sdk::scope(call, keeper.is_called_by_the_person()).await
}

fn rename() -> Wanted {
    Wanted {
        name: Some("Renamed".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn another_worker_cannot_change_a_webhook_schedule() {
    let (world, keeper, id) = setup(schedule()).await;
    let ask = Ask {
        at: now_ms(),
        undo: false,
        by: Asker {
            name: Some("acme-sync".into()),
            session_id: None,
        },
    };
    let person = is_the_person(&keeper, call(Some("acme-sync"), None)).await;
    let denied = "WEBHOOK_PERSON_REQUIRED";
    crate::manage::FROM_THE_PERSON
        .scope(person, async {
            let made = keeper.create(None, schedule(), "acme-sync".into()).await;
            assert_eq!(code(made), denied);
            assert_eq!(code(keeper.update(&id, None, rename()).await), denied);
            assert_eq!(code(keeper.pause(&id).await), denied);
            assert_eq!(code(keeper.resume(&id, None).await), denied);
            assert_eq!(code(keeper.skip(&id, &ask).await), denied);
            assert_eq!(code(keeper.run_now(&id, None).await), denied);
            assert_eq!(code(keeper.delete(&id).await), denied);
        })
        .await;
    assert_eq!(keeper.get(&id).unwrap().definition.revision, 1);
    assert!(world.calls_of(SEND).is_empty());
    keeper.kill();
}

#[tokio::test]
async fn the_persons_apps_change_a_webhook_schedule() {
    for app in [
        "ide-android-1",
        "ide-apple-1",
        "iii-desktop-1",
        "browser:page",
    ] {
        let (_world, keeper, id) = setup(schedule()).await;
        let person = is_the_person(&keeper, call(Some(app), None)).await;
        crate::manage::FROM_THE_PERSON
            .scope(person, async {
                let made = keeper.create(None, schedule(), app.into()).await;
                assert!(made.is_ok(), "{app}");
                assert!(keeper.update(&id, None, rename()).await.is_ok(), "{app}");
                assert!(keeper.pause(&id).await.is_ok(), "{app}");
                assert!(keeper.resume(&id, None).await.is_ok(), "{app}");
                assert!(keeper.run_now(&id, None).await.is_ok(), "{app}");
                assert!(keeper.delete(&id).await.is_ok(), "{app}");
            })
            .await;
        keeper.kill();
    }
}

#[tokio::test]
async fn an_agents_call_and_an_unknown_connection_are_not_the_persons() {
    let (world, keeper, _) = setup(schedule()).await;
    let stamped = json!({ (crate::reader::SESSION_STAMP): "s_1" });
    assert!(!is_the_person(&keeper, call(Some("browser:page"), Some(stamped))).await);
    // The first call of a program can overtake its name.
    for (name, person) in [("browser:page", true), ("acme-sync", false)] {
        let listed = json!({ "workers": [{ "id": "c-1", "name": name }] });
        world.serves("engine::workers::list", Duration::ZERO, Ok(listed));
        assert_eq!(is_the_person(&keeper, call(None, None)).await, person);
    }
    let nobody = json!({ "workers": [] });
    world.serves("engine::workers::list", Duration::ZERO, Ok(nobody));
    assert!(!is_the_person(&keeper, call(None, None)).await);
    keeper.kill();
}

#[tokio::test]
async fn sweep_keeps_current_and_staged_keys_and_retries_after_a_failed_listing() {
    let (world, keeper, id) = setup(schedule()).await;
    let name = |letter: &str| format!("CRON_WEBHOOK_{id}_{}", letter.repeat(64));
    let meta = |letter: &str, at: DateTime<Utc>| json!({"name":name(letter),"consumers":["cron"],"store":"vault","created_at":at.to_rfc3339()});
    let old = Utc::now() - TimeDelta::hours(2);
    world.serves(
        "secrets::list",
        Duration::ZERO,
        Ok(json!({"secrets":[meta("a",old),meta("b",old),meta("c",Utc::now())]})),
    );
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(3601)).await;
    until("orphan removed", || {
        !world.calls_of("secrets::delete").is_empty()
    })
    .await;
    let calls = world.calls_of("secrets::delete");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].payload["name"], name("b"));
    keeper.kill();
}

#[tokio::test]
async fn deleting_a_broken_schedule_retires_its_key() {
    let (world, keeper, id) = setup(schedule()).await;
    let mut broken = world.on_disk(SCHEDULES, &id);
    keeper.kill();
    broken["expression"] = json!("unknown");
    lock(&world.stored).insert((SCHEDULES.to_owned(), id.clone()), broken);
    let keeper = start(&world).await;
    let listed = world.calls_of("secrets::list").len();
    keeper.delete(&id).await.unwrap();
    until("sweep after deletion", || {
        world.calls_of("secrets::list").len() > listed
            && !world.calls_of("secrets::delete").is_empty()
    })
    .await;
    assert_eq!(
        world.calls_of("secrets::delete")[0].payload["name"],
        format!("CRON_WEBHOOK_{id}_{}", "a".repeat(64))
    );
    keeper.kill();
}
