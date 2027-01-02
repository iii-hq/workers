//! What is noted of a device on its way that nobody waits for any more.

use super::*;
use crate::models::Platform;
use crate::pool::Pool;
use crate::source::Token;

const ID: &str = "mac/a";

struct Folder(PathBuf);

impl Folder {
    fn notes(&self) -> PathBuf {
        self.0.join("leases.json")
    }

    fn note(&self) -> serde_json::Value {
        let notes = std::fs::read(self.notes()).unwrap();
        let notes: serde_json::Value = serde_json::from_slice(&notes).unwrap();
        notes[ID]["what"].clone()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test(start_paused = true)]
async fn one_that_was_given_up_is_noted_as_such_until_its_source_settled_it() {
    let name = format!("devices-given-up-{}", std::process::id());
    let folder = Folder(std::env::temp_dir().join(name));
    let leases = Leases::new(folder.notes(), Box::new(|_| {}));
    let pool = Pool::new("Mac", "http://127.0.0.1:1", Token::new("t".into()));
    let source = Arc::new(Source::Pool(pool.unwrap()));
    let coming = Coming {
        source: "mac".into(),
        client: source.clone(),
        model: Model {
            platform: Platform::Ios,
            name: "iPhone 17 Pro".into(),
            version: "27.0".into(),
            id: None,
            running: false,
            phone: false,
            closed_to_us: None,
        },
        owner: None,
        stage: Stage::Asking,
        request: Some("req_1".into()),
        again: false,
        unwanted: false,
        asked: SystemTime::now(),
        changed: Instant::now(),
    };
    leases.state().coming.insert(ID.into(), coming);
    leases.write_down(&leases.state());
    assert_eq!(folder.note()["coming"]["unwanted"], false);

    let mut misses = MISSES - 1;
    let why = "the pool is away".to_string();
    assert!(leases.missed(ID, &source, &mut misses, why.clone()).await);
    assert_eq!(folder.note()["coming"]["unwanted"], true);
    assert_eq!(leases.coming()[0].1.stage, Stage::Failed(why));

    // Somebody puts the reason away. The pool is still asked for it.
    assert_eq!(leases.close(ID).await, Ok(true));
    assert!(leases.coming().is_empty());
    leases.write_down(&leases.state());
    assert_eq!(folder.note()["coming"]["unwanted"], true);

    leases.forget(ID);
    assert!(folder.note().is_null());
    assert!(leases.coming().is_empty() && leases.state().coming.is_empty());
}
