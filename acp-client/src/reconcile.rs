//! The functions the worker has registered, and the diff that brings them to
//! a wanted set. Copied from `mcp-client/src/reconcile.rs` (`plan`,
//! `Registry`), with the handler carried in `Wanted`.

use std::collections::BTreeMap;

use tokio::sync::Mutex;

use crate::host::{FunctionDef, Handler, Host, Registration};

pub struct Wanted {
    pub def: FunctionDef,
    pub handler: Handler,
}

pub type WantedSet = BTreeMap<String, Wanted>;

/// What a reconcile does, each list in id order.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub remove: Vec<String>,
    pub change: Vec<String>,
    pub add: Vec<String>,
}

pub fn plan(old: &BTreeMap<String, FunctionDef>, new: &BTreeMap<String, FunctionDef>) -> Plan {
    let mut plan = Plan::default();
    for (id, old_def) in old {
        match new.get(id) {
            None => plan.remove.push(id.clone()),
            Some(new_def) if new_def != old_def => plan.change.push(id.clone()),
            Some(_) => {}
        }
    }
    plan.add = new
        .keys()
        .filter(|id| !old.contains_key(*id))
        .cloned()
        .collect();
    plan
}

type Entry = (FunctionDef, Box<dyn Registration>);

#[derive(Default)]
pub struct Registry {
    live: Mutex<BTreeMap<String, Entry>>,
}

impl Registry {
    /// Makes the registered set match `wanted`. An unchanged definition keeps
    /// its handler. Registering a live id panics in the SDK, so a change
    /// unregisters before it registers.
    pub async fn apply(&self, host: &dyn Host, wanted: WantedSet) -> Plan {
        let mut live = self.live.lock().await;
        let old = live
            .iter()
            .map(|(id, (def, _))| (id.clone(), def.clone()))
            .collect();
        let new = wanted
            .iter()
            .map(|(id, w)| (id.clone(), w.def.clone()))
            .collect();
        let plan = plan(&old, &new);
        for id in &plan.remove {
            if let Some((_, registration)) = live.remove(id) {
                registration.unregister();
            }
        }
        for id in plan.change.iter().chain(&plan.add) {
            if let Some((_, registration)) = live.remove(id) {
                registration.unregister();
            }
            let w = &wanted[id];
            let registration = host.register(&w.def, w.handler.clone());
            live.insert(id.clone(), (w.def.clone(), registration));
        }
        plan
    }

    /// Unregisters every function of this registry.
    pub async fn clear(&self) {
        for (_, (_, registration)) in std::mem::take(&mut *self.live.lock().await) {
            registration.unregister();
        }
    }

    pub async fn ids(&self) -> Vec<String> {
        self.live.lock().await.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn def(id: &str, description: &str) -> (String, FunctionDef) {
        let def = FunctionDef {
            id: id.into(),
            description: description.into(),
            request_format: json!({}),
            response_format: json!({}),
            metadata: json!({"internal": true}),
        };
        (id.into(), def)
    }

    #[test]
    fn plan_splits_remove_change_add_in_id_order() {
        let old = BTreeMap::from([
            def("b::gone", "x"),
            def("a::gone", "x"),
            def("c::same", "x"),
            def("e::changed", "x"),
            def("d::changed", "x"),
        ]);
        let new = BTreeMap::from([
            def("c::same", "x"),
            def("e::changed", "y"),
            def("d::changed", "y"),
            def("g::added", "x"),
            def("f::added", "x"),
        ]);
        assert_eq!(
            plan(&old, &new),
            Plan {
                remove: vec!["a::gone".into(), "b::gone".into()],
                change: vec!["d::changed".into(), "e::changed".into()],
                add: vec!["f::added".into(), "g::added".into()],
            }
        );
    }
}
