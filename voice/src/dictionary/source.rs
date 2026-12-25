//! Select the operator's dictionary worker. Merely registering the list
//! function does not grant permission to change transcripts.
use super::{
    Dictionary, Fetch, FetchError, FetchResult, LIST_FN, LIST_TIMEOUT_MS, Store, Verified,
};
use crate::{
    config::{DictionaryConfig, WorkerConfig},
    configuration::ConfigCell,
};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, OnceLock, Weak};

fn owner_id(info: &Value, name: &str, namespace: &str) -> Option<String> {
    let worker = &info["worker"];
    if worker["name"] != name || worker["namespace"] != namespace {
        return None;
    }
    let serves = info["functions"].as_array()?.iter().any(|row| {
        row["function_id"] == LIST_FN && row["namespace"] == namespace && row["worker_name"] == name
    });
    let id = worker["id"].as_str()?.trim();
    (serves && !id.is_empty()).then(|| id.to_owned())
}

async fn fetch_with<F, Fut>(name: &str, namespace: &str, call: F) -> FetchResult
where
    F: Fn(&'static str, &str, Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value, FetchError>>,
{
    // An unnamed connection can appear under a function's first segment
    // in functions::info. Check the named worker's own registry entry.
    let owner = || async {
        let info = call(
            "engine::workers::info",
            "default",
            json!({"name":name, "namespace":namespace}),
        )
        .await
        .map_err(|_| {
            FetchError::Missing(
                "no worker of that name in Voice's namespace, or the engine did not say: \
                 check that it runs, its name in the settings and what Voice may call",
            )
        })?;
        owner_id(&info, name, namespace).ok_or(FetchError::Missing(
            "the worker does not serve dictionary::list in Voice's namespace: \
             name the one that does",
        ))
    };
    let before = owner().await?;
    let reply = call(LIST_FN, namespace, json!({})).await;
    if owner().await? != before {
        return Err(FetchError::Missing(
            "the worker changed or reconnected while the list was read: Voice asks again",
        ));
    }
    Ok(Verified {
        owner: before,
        reply,
    })
}

fn engine_fetch(iii: Arc<IIIClient>, name: String) -> Fetch {
    Arc::new(move || {
        let iii = iii.clone();
        let name = name.clone();
        Box::pin(async move {
            let namespace = iii.namespace().unwrap_or_else(|| "default".into());
            fetch_with(&name, &namespace, |id, target, payload| {
                let request = CallRequest {
                    function_id: id.to_owned(),
                    payload,
                    action: None,
                    timeout_ms: Some(LIST_TIMEOUT_MS),
                }
                .namespace(target);
                let iii = iii.clone();
                async move {
                    iii.call(request).await.map_err(|err| match err {
                        iii_sdk::errors::Error::Remote { code, .. }
                            if code.eq_ignore_ascii_case("function_not_found")
                                || code.eq_ignore_ascii_case("not_found") =>
                        {
                            FetchError::Missing(
                                "dictionary::list answered `not found`: check the worker and what it depends on",
                            )
                        }
                        _ => FetchError::Failed,
                    })
                }
            })
            .await
        })
    })
}

#[derive(Default)]
struct Selection {
    snapshot: Weak<WorkerConfig>,
    store: Option<Arc<Store>>,
}

impl Selection {
    fn for_request(
        &mut self,
        live: &Arc<WorkerConfig>,
        request: &Arc<DictionaryConfig>,
        make: impl FnOnce(String) -> Fetch,
    ) -> Arc<Dictionary> {
        // Config clones made for language selection or key resolution share
        // this identity. An earlier recipient cannot take a newer list.
        if live
            .dictionary
            .as_ref()
            .is_some_and(|setting| Arc::ptr_eq(setting, request))
        {
            self.current(live, make)
        } else {
            Arc::default()
        }
    }

    fn current(
        &mut self,
        cfg: &Arc<WorkerConfig>,
        make: impl FnOnce(String) -> Fetch,
    ) -> Arc<Dictionary> {
        // Replace the store on reload. A late reply can only fill the old
        // store, even when the same worker is disabled and re-enabled.
        if !self.snapshot.ptr_eq(&Arc::downgrade(cfg)) {
            self.snapshot = Arc::downgrade(cfg);
            self.store = cfg
                .dictionary
                .as_ref()
                .map(|d| Store::new(&d.worker, make(d.worker.clone())));
        }
        self.store.as_ref().map(Store::current).unwrap_or_default()
    }
}

struct Source {
    iii: Arc<IIIClient>,
    cfg: ConfigCell,
    selection: Mutex<Selection>,
}

static SOURCE: OnceLock<Source> = OnceLock::new();

/// Shared with transcription backends that hold no engine client.
pub async fn install(iii: Arc<IIIClient>, cfg: ConfigCell) {
    if SOURCE
        .set(Source {
            iii,
            cfg,
            selection: Mutex::default(),
        })
        .is_ok()
    {
        current().await;
    }
}

pub(crate) async fn for_request(request: Option<&Arc<DictionaryConfig>>) -> Arc<Dictionary> {
    let (Some(source), Some(request)) = (SOURCE.get(), request) else {
        return Arc::default();
    };
    let live = source.cfg.read().await;
    let mut selection = source.selection.lock().unwrap_or_else(|e| e.into_inner());
    selection.for_request(&live, request, |name| {
        engine_fetch(source.iii.clone(), name)
    })
}

/// Warm the current configuration on startup and reload.
pub async fn current() -> Arc<Dictionary> {
    let Some(source) = SOURCE.get() else {
        return Arc::default();
    };
    let cfg = source.cfg.read().await;
    let mut selection = source.selection.lock().unwrap_or_else(|e| e.into_inner());
    selection.current(&cfg, |name| engine_fetch(source.iii.clone(), name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, id: &str) -> Value {
        json!({"worker":{"id":id,"name":name,"namespace":"demo"},
            "functions":[{"function_id":LIST_FN,"namespace":"demo","worker_name":name}]})
    }

    #[tokio::test]
    async fn only_the_configured_worker_may_supply_a_list() {
        for (before, after, expected, calls) in [
            (info("other", "1"), info("other", "1"), false, 1),
            (info("words", "1"), info("words", "2"), false, 3),
            (info("words", "1"), info("words", "1"), true, 3),
        ] {
            let steps = Mutex::new(vec![
                ("engine::workers::info", "default", after),
                (LIST_FN, "demo", json!([{"word":"example"}])),
                ("engine::workers::info", "default", before),
            ]);
            let result = fetch_with("words", "demo", |id, target, payload| {
                let (want, namespace, value) = steps.lock().unwrap().pop().unwrap();
                assert_eq!((id, target), (want, namespace));
                if id != LIST_FN {
                    assert_eq!(payload, json!({"name":"words","namespace":"demo"}));
                }
                std::future::ready(Ok(value))
            })
            .await;
            assert_eq!(result.is_ok(), expected);
            assert_eq!(steps.lock().unwrap().len(), 3 - calls);
        }
        assert_eq!(owner_id(&info("words", "1"), "words", "other"), None);
        let mut missing = info("words", "1");
        missing["functions"] = json!([]);
        assert_eq!(owner_id(&missing, "words", "demo"), None);
    }

    #[tokio::test]
    async fn an_old_recognizer_cannot_take_a_new_list_even_for_the_same_worker_name() {
        let mut selected = Selection::default();
        let first = WorkerConfig::from_json(&json!({
            "dictionary":{"worker":"words"},
            "stt":{"backend":"router","router":{"model":"old::model"}}
        }))
        .unwrap();
        let cell = Arc::new(tokio::sync::RwLock::new(Arc::new(first.clone())));
        let mut next = first.clone();
        next.stt.router.model = "new::model".into();
        crate::configuration::apply_config(&cell, next).await;
        let live = cell.read().await.clone();
        let cloned = (*live).clone();
        let new_request = cloned.dictionary.as_ref().unwrap();
        let old_request = first.dictionary.as_ref().unwrap();
        let make = |_: String| -> Fetch {
            Arc::new(|| {
                Box::pin(async {
                    Ok(Verified {
                        owner: "new".into(),
                        reply: Ok(json!([{"word":"new"}])),
                    })
                })
            })
        };
        selected.for_request(&live, new_request, make);
        tokio::task::yield_now().await;
        assert_eq!(
            selected
                .for_request(&live, new_request, make)
                .hints(None)
                .as_deref(),
            Some("new")
        );
        assert!(
            selected
                .for_request(&live, old_request, |_| panic!("old route"))
                .is_empty()
        );
        assert!(
            selected
                .for_request(&Arc::new(WorkerConfig::default()), new_request, |_| panic!(
                    "off"
                ))
                .is_empty()
        );
        assert!(for_request(None).await.is_empty());
    }

    #[tokio::test]
    async fn off_never_fetches_and_reloading_drops_the_old_list() {
        let mut selected = Selection::default();
        let off = Arc::new(WorkerConfig::default());
        assert!(selected.current(&off, |_| panic!("disabled")).is_empty());
        let enabled = |name: &str| {
            Arc::new(WorkerConfig::from_json(&json!({"dictionary":{"worker":name}})).unwrap())
        };
        let first = enabled("words");
        let make = |name: String| -> Fetch {
            Arc::new(move || {
                Box::pin(std::future::ready(Ok(Verified {
                    owner: "worker-id".into(),
                    reply: Ok(json!([{"word":name,"replaces":"test"}])),
                })))
            })
        };
        assert!(selected.current(&first, make).is_empty());
        tokio::task::yield_now().await;
        assert_eq!(selected.current(&first, make).replace("test"), "words");
        assert_eq!(
            selected.current(&enabled("next"), make).replace("test"),
            "test"
        );
        assert!(selected.current(&off, |_| panic!("disabled")).is_empty());
        tokio::task::yield_now().await;
        assert!(selected.current(&off, |_| panic!("disabled")).is_empty());
    }
}
