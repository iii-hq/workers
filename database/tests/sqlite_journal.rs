//! An entry with a `journal` keeps the refusals of every pooled connection,
//! and adds its own.

use database::config::DatabaseConfig;
use database::pool::{self, Pool};

#[tokio::test(flavor = "multi_thread")]
async fn a_journal_adds_a_refusal_and_drops_none() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.db");
    for journal in [false, true] {
        let mut entry = DatabaseConfig::from_url(format!("sqlite:{}", db.display()));
        entry.journal = journal.then(|| format!("{}-journal", db.display()));
        let Pool::Sqlite(pool) = pool::build("app", &entry).await.unwrap() else {
            panic!("a sqlite pool");
        };
        let conn = pool.acquire().await.unwrap();
        for (sql, refused) in [
            ("PRAGMA writable_schema = ON", true),
            ("PRAGMA trusted_schema = OFF", true),
            ("DETACH DATABASE nope", true),
            ("PRAGMA journal_mode = MEMORY", journal),
            ("PRAGMA journal_mode", false),
        ] {
            let result = conn.with(|c| c.execute_batch(sql));
            let denied = result.is_err_and(|e| e.to_string().contains("not authorized"));
            assert_eq!(denied, refused, "{sql}, with a journal: {journal}");
        }
    }
}
