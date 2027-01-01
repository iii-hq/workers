use super::{
    Features,
    runtime::{Stack, call},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use tokio::time::{Duration, Instant, sleep, timeout};

const FLAGS: &[(&str, &[&str])] = &[
    ("stop", &["harness::cancel"]),
    ("steer", &["harness::steer"]),
    ("model", &["harness::models"]),
    ("switch_from", &["harness::release"]),
    (
        "permissions",
        &[
            "permissions::list",
            "permissions::remove",
            "permissions::retry-relay",
        ],
    ),
    ("side_chats", &["permissions::check"]),
    (
        "background",
        &[
            "background::list",
            "background::read",
            "background::stop",
            "background::on-changed",
        ],
    ),
];

pub(super) async fn check(stack: &mut Stack, id: &str) -> Result<Features> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let describe = format!("{id}::harness::describe");
    let row = loop {
        let ids = stack.functions().await?;
        if ids.contains(&describe) {
            let desc = timeout(
                Duration::from_secs(3),
                call(&stack.client, &describe, json!({})),
            )
            .await
            .context("describe took more than three seconds")??;
            ensure!(
                desc["id"] == id,
                "the described id must match the function namespace"
            );
            let list = call(&stack.client, "harness::harnesses::list", json!({})).await?;
            let row = list["harnesses"]
                .as_array()
                .context("no picker list")?
                .iter()
                .find(|v| v["id"] == id);
            if let Some(row) = row
                && row["state"] == "ready"
                && ids.contains(&format!("{id}::harness::turn"))
            {
                break row.clone();
            }
            if Instant::now() >= deadline {
                ensure!(
                    ids.contains(&format!("{id}::harness::turn")),
                    "register {id}::harness::turn to receive chats"
                );
                ensure!(
                    row.is_some(),
                    "the agent never appeared in the picker. Check its name and state"
                );
                bail!("the agent isn't ready for chats (state {})", desc["state"])
            }
        } else if Instant::now() >= deadline {
            bail!("missing {describe}. Use the same namespace as the agent id")
        }
        sleep(Duration::from_millis(100)).await;
    };
    // The first list can predate the last registrations, even on a ready worker.
    let ids = stack.functions().await?;
    let has = |suffix: &str| ids.contains(&format!("{id}::{suffix}"));
    let flag = |key: &str| row["capabilities"][key] == true;
    for &(key, functions) in FLAGS {
        if flag(key) {
            for suffix in functions {
                ensure!(
                    has(suffix),
                    "the agent offers {key} but {id}::{suffix} is missing"
                )
            }
        }
    }
    if flag("model") {
        let list = call(
            &stack.client,
            "harness::harnesses::models",
            json!({"harness":id}),
        )
        .await?;
        ensure!(
            list["models"]
                .as_array()
                .is_some_and(|models| !models.is_empty()),
            "the agent offers model choice but the picker has no readable models"
        )
    }
    Ok(Features {
        stop: flag("stop"),
        steer: flag("steer"),
        answer: has("harness::answer"),
        attachments: flag("attachments"),
        effort: flag("effort"),
        switch_from: flag("switch_from"),
        switch_to: flag("switch_to"),
    })
}
