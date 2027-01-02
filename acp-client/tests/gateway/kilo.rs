use super::*;

const INLINE: &str = "KILO_CONFIG_CONTENT";
const OWN: &str =
    r#"{"permission":{"edit":"deny","bash":"allow"},"provider":{"mine":{"name":"Mine"}}}"#;

async fn start_kilo(mode: &str, gate: Value, later: bool) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("kilo");
    entry["args"] = json!(["acp"]);
    entry["env"] = json!({INLINE:OWN});
    let mut script = opencode_2();
    let listed = |given: bool, extra: bool| {
        let rule = |k: &str, p: &str, a: &str| json!({"permission":k,"pattern":p,"action":a});
        let mut rules = vec![rule("edit", "*", "deny"), rule("bash", "*", "allow")];
        if given {
            rules.extend([
                rule("edit *", "*", "deny"),
                rule("bash *", "*", "ask"),
                rule("task *", "code", "deny"),
            ]);
        }
        if extra {
            rules.push(rule("bash", "*", "allow"));
        }
        json!({"agent list":format!("code (primary)\n  {}\n",json!(rules))})
    };
    script["prints"] = listed(false, false);
    script["prints_given"] = listed(true, false);
    script["prints_gateway"] = listed(true, later);
    script["answers"]["initialize"]["result"]["agentInfo"] =
        json!({"name":"Kilo","version":"7.11.5"});
    let top = json!({"gateway":gate,"auto_allow":"chat","protocol_v2":false});
    let s = boot_with(script, entry, top, fast_run(), None).await;
    let settings = json!({"settings":{"mode":mode},"source":"stored"});
    s.host.answer_with(GATE, move |_| Ok(settings.clone()));
    (dir, s)
}

#[tokio::test]
async fn kilo_gets_the_gateway_beside_its_own_provider_and_obeys_the_chat() {
    for mode in ["manual", "auto", "full"] {
        let (_dir, s) = start_kilo(mode, gateway(), false).await;
        let listed = s.manager.models("fake").await.unwrap();
        let rows = listed["models"].as_array().unwrap();
        assert_eq!(
            rows.iter().find(|row| row["id"] == ASTRA).unwrap()["context_window"],
            272000
        );
        let done = run(&s).await;
        assert_eq!(done["status"], "completed", "{done}");
        let env = chat_env(&s);
        let given: Value = serde_json::from_str(env[INLINE].as_str().unwrap()).unwrap();
        assert_eq!(given["provider"]["mine"]["name"], "Mine");
        assert_eq!(given["permission"]["bash"], "allow");
        let rules = &given["mode"]["code"]["permission"];
        if mode == "full" {
            assert!(rules.is_null());
        } else {
            assert_eq!(rules["bash *"]["*"], "ask");
            assert_eq!(rules["edit *"]["*"], "deny");
        }
        assert!(env.get(KEY_ENV).is_none() && env.get(SETTINGS).is_none());
        assert!(env.as_object().unwrap().values().all(|v| v != KEY));
        let word = env[WORD].as_str().unwrap();
        assert!(word.starts_with("iii-"));
        assert!(!env[INLINE].as_str().unwrap().contains(KEY));
        assert!(!env[INLINE].as_str().unwrap().contains(word));
        let provider = &given["provider"]["iii-gateway"];
        assert_eq!(provider["options"]["apiKey"], "{env:III_GATEWAY_WORD}");
        let base = provider["options"]["baseURL"].as_str().unwrap();
        assert!(base.starts_with("http://127.0.0.1:"));
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let answer = client
            .post(format!("{base}/responses"))
            .bearer_auth(word)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 200);
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn kilo_keeps_the_rules_without_the_models_when_the_last_check_or_gateway_fails() {
    for gate in [
        gateway(),
        json!({"url":"http://127.0.0.1:9","key_env":KEY_ENV}),
        json!({"url":"http://127.0.0.1:9","key_env":"NOBODY_HAS_SET_THIS"}),
    ] {
        let (_dir, s) = start_kilo("manual", gate, true).await;
        let done = run(&s).await;
        assert_eq!(done["status"], "completed", "{done}");
        let env = chat_env(&s);
        let given: Value = serde_json::from_str(env[INLINE].as_str().unwrap()).unwrap();
        assert!(env.get(WORD).is_none());
        assert!(given["provider"].get("iii-gateway").is_none());
        assert_eq!(given["provider"]["mine"]["name"], "Mine");
        assert_eq!(given["mode"]["code"]["permission"]["bash *"]["*"], "ask");
        s.manager.shutdown().await;
    }
}
