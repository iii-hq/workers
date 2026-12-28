//! An entry with a `journal`: the value is the file that sqlite uses, and the
//! refusals of every pooled connection stay.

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

/// The check of the key and sqlite agree on the name, also for the characters
/// that a URL would escape.
#[tokio::test(flavor = "multi_thread")]
async fn a_journal_is_the_file_that_sqlite_uses() {
    for name in ["a.db", "my app.db", "my%20app.db", "a#b&c=d.db"] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join(name).display().to_string();
        let mut url = DatabaseConfig::from_url(format!("sqlite:{db}"));
        url.journal = Some(format!("{db}-journal"));
        url.validate("app").unwrap();
        let Pool::Sqlite(pool) = pool::build("app", &url).await.unwrap() else {
            panic!("a sqlite pool");
        };
        let conn = pool.acquire().await.unwrap();
        conn.with(|c| c.execute_batch("CREATE TABLE t (a INT)"))
            .unwrap();
        let mut files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        assert_eq!(files, [name.to_string(), format!("{name}-journal")]);
    }
}
