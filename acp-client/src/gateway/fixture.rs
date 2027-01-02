//! Run an agent with the same settings a gateway chat gets, against the local
//! fixture alone. This checks the agent's own modes without enabling new ones.
use std::collections::BTreeMap;

use tempfile::TempDir;

use super::{Model, Speaks, WORD, profile};
use crate::config::AgentEntry;

pub fn asking_profile(entry: &AgentEntry, home: &TempDir, port: u16) -> BTreeMap<String, String> {
    let kind = profile::Kind::of(entry).expect("agent with a gateway profile");
    let url = format!("http://127.0.0.1:{port}");
    let model = Model {
        id: "m".into(),
        name: "Local".into(),
        window: 128_000,
        longest: Some(8192),
        sees: false,
        efforts: Vec::new(),
        usual: None,
        speaks: Speaks::Chat,
        antigravity: false,
    };
    let models = (kind.prepare)(home.path(), &BTreeMap::new(), &url, &[model]).unwrap();
    let mut env = BTreeMap::from([(WORD.to_owned(), "local-only".to_owned())]);
    let root = home.path().to_str().unwrap().to_owned();
    (kind.launch)(&mut env, root, &models[0], &url);
    env
}
