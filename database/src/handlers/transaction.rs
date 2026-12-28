//! `database::transaction` — atomic sequence of statements.

use super::AppState;
use super::tx_sql_guard::is_transaction_control_sql;
use crate::driver::{self, Isolation, TxStatement};
use crate::handlers::query::err_to_str;
use crate::pool::Pool;
use crate::value::JsonParam;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
pub struct TxReq {
    /// Logical database name. Optional — omitting it targets the sole
    /// configured database, or `primary` when several are configured.
    #[serde(default)]
    pub db: Option<String>,
    pub statements: Vec<TxStmtReq>,
    #[serde(default)]
    pub isolation: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct TxStmtReq {
    /// One statement. A `RETURNING` clause in the SQL (SQLite, Postgres)
    /// puts the rows in this step's `results[].rows` and on the
    /// `database::on-row-changed` event fired for it after commit.
    #[serde(alias = "query")]
    pub sql: String,
    #[serde(default, deserialize_with = "crate::handlers::lenient_params")]
    pub params: Vec<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TxStepResp {
    pub affected_rows: u64,
    pub rows: Vec<Vec<Value>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TxResp {
    pub committed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<TxStepResp>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

/// Extract the per-statement index from a driver error if and only if it is
/// a `DriverError` carrying one. Non-step failures (pool acquire timeout,
/// connection-level errors, multi-statement guard hits *without* an index,
/// `UnknownDb`, `ConfigError`, etc.) yield `None` so the wire envelope's
/// `failed_index` stays absent rather than falsely pointing at step 0.
fn failed_index_of(e: &crate::error::DbError) -> Option<usize> {
    match e {
        crate::error::DbError::DriverError { failed_index, .. } => *failed_index,
        _ => None,
    }
}

pub async fn handle_transaction(state: &AppState, req: TxReq) -> Result<TxResp, String> {
    let db = state.resolve_db(req.db).await.map_err(err_to_str)?;
    let pool = state.pool(&db).await.map_err(err_to_str)?;

    let isolation = match req.isolation.as_deref() {
        Some("read_committed") => Some(Isolation::ReadCommitted),
        Some("repeatable_read") => Some(Isolation::RepeatableRead),
        Some("serializable") => Some(Isolation::Serializable),
        Some(other) => {
            return Err(err_to_str(crate::error::DbError::InvalidParam {
                index: 0,
                reason: format!("unknown isolation `{other}`"),
            }));
        }
        None => None,
    };

    let mut stmts: Vec<TxStatement> = Vec::with_capacity(req.statements.len());
    for (i, s) in req.statements.into_iter().enumerate() {
        // Same handler-boundary guards as the interactive surface
        // (transaction_execute.rs): drivers diverge on empty SQL (postgres
        // no-ops, sqlite/mysql error), and embedded transaction-control SQL
        // would finalize the worker-managed transaction mid-batch, silently
        // breaking the atomicity contract while reporting committed:false.
        if s.sql.trim().is_empty() {
            return Err(err_to_str(crate::error::DbError::InvalidParam {
                index: i,
                reason: "empty SQL statement".into(),
            }));
        }
        if is_transaction_control_sql(&s.sql) {
            return Err(err_to_str(crate::error::DbError::InvalidParam {
                index: i,
                reason: "transaction-control SQL (BEGIN/START TRANSACTION/COMMIT/ROLLBACK/\
                        SAVEPOINT/RELEASE/END/SET TRANSACTION, including comment-prefixed \
                        forms) is not allowed inside an atomic batch; the worker issues \
                        BEGIN/COMMIT/ROLLBACK itself"
                    .into(),
            }));
        }
        crate::handlers::reject_session_prepared_at(i, &s.sql).map_err(err_to_str)?;
        let params = JsonParam::from_json_slice(&s.params).map_err(err_to_str)?;
        stmts.push(TxStatement { sql: s.sql, params });
    }

    // Kept for the row-changed announcement: `stmts` is moved into the driver.
    let sql_texts: Vec<String> = stmts.iter().map(|s| s.sql.clone()).collect();

    let result = match &pool {
        Pool::Sqlite(p) => driver::sqlite::transaction(p, stmts, isolation).await,
        Pool::Postgres(p) => driver::postgres::transaction(p, stmts, isolation).await,
        Pool::Mysql(p) => driver::mysql::transaction(p, stmts, isolation).await,
    };

    match result {
        Ok(steps) => {
            // Committed as a unit — announce each statement that changed rows,
            // in statement order. Nothing is announced for a batch that rolled
            // back: those rows do not exist.
            for (stmt, step) in sql_texts.iter().zip(steps.iter()) {
                let returned_rows =
                    crate::handlers::query_rows_to_objects(&step.columns, step.rows.clone());
                state
                    .emit_row_change(&db, stmt, step.affected_rows, Some(&returned_rows))
                    .await;
            }
            Ok(TxResp {
                committed: true,
                results: Some(
                    steps
                        .into_iter()
                        .map(|s| TxStepResp {
                            affected_rows: s.affected_rows,
                            rows: s
                                .rows
                                .into_iter()
                                .map(|r| r.0.into_iter().map(|v| v.into_json()).collect::<Vec<_>>())
                                .collect::<Vec<_>>(),
                        })
                        .collect(),
                ),
                failed_index: None,
                error: None,
            })
        }
        Err(e) => {
            // Preserve None for non-step failures (pool acquire, BEGIN, etc.)
            // — those errors don't have a specific statement index, and
            // unwrap_or(0) would falsely attribute them to step 0.
            let failed_index = failed_index_of(&e);
            let error_value = serde_json::to_value(&e)
                .unwrap_or_else(|_| json!({"code": "DRIVER_ERROR", "message": e.to_string()}));
            Ok(TxResp {
                committed: false,
                results: None,
                failed_index,
                error: Some(error_value),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PoolConfig;
    use crate::handle::HandleRegistry;
    use crate::handlers::AppState;
    use crate::pool::{Pool, SqlitePool};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio::sync::RwLock;

    fn state() -> AppState {
        let pool = SqlitePool::new("sqlite::memory:", &PoolConfig::default()).unwrap();
        let mut pools = HashMap::new();
        pools.insert("primary".to_string(), Pool::Sqlite(pool));
        AppState {
            pools: Arc::new(RwLock::new(pools)),
            config: Arc::new(RwLock::new(crate::config::WorkerConfig::default())),
            handles: Arc::new(HandleRegistry::new()),
            transactions: crate::transaction::TxRegistry::new(),
            log: iii_helpers::observability::Logger::new(),
            row_changes: None,
            runtime: Default::default(),
        }
    }

    fn tx_req(v: Value) -> TxReq {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn request_accepts_string_params_in_nested_statement() {
        let request = tx_req(json!({
            "db": "primary",
            "statements": [{"sql": "SELECT 1", "params": "[1]"}]
        }));

        assert_eq!(request.statements[0].params, vec![json!(1)]);
    }

    /// Regression: `failed_index` must stay None for non-step failures
    /// (PoolTimeout, UnknownDb, ConfigError, DriverError without an index).
    /// The previous `unwrap_or(0)` falsely attributed every connection-level
    /// failure to "statement 0", confusing wire callers about where things
    /// went wrong.
    #[test]
    fn failed_index_extraction_preserves_none_for_non_step_errors() {
        // DriverError carrying a step index → preserved
        let driver_with_idx = crate::error::DbError::DriverError {
            driver: "sqlite".into(),
            code: None,
            message: "x".into(),
            failed_index: Some(2),
        };
        assert_eq!(failed_index_of(&driver_with_idx), Some(2));

        // DriverError without an index → None (was: Some(0))
        let driver_no_idx = crate::error::DbError::DriverError {
            driver: "sqlite".into(),
            code: None,
            message: "x".into(),
            failed_index: None,
        };
        assert_eq!(failed_index_of(&driver_no_idx), None);

        // Non-DriverError variants → None
        assert_eq!(
            failed_index_of(&crate::error::DbError::UnknownDb {
                db: "x".into(),
                available: vec![]
            }),
            None
        );
        assert_eq!(
            failed_index_of(&crate::error::DbError::PoolTimeout {
                db: "x".into(),
                waited_ms: 100,
            }),
            None
        );
        assert_eq!(
            failed_index_of(&crate::error::DbError::ConfigError {
                message: "x".into(),
            }),
            None
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tx_commits_when_all_succeed() {
        let st = state();
        crate::handlers::execute::handle_execute(
            &st,
            serde_json::from_value(json!({
                "db": "primary",
                "sql": "CREATE TABLE t (n INT)"
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        let resp = handle_transaction(
            &st,
            tx_req(json!({
                "db": "primary",
                "statements": [
                    {"sql": "INSERT INTO t VALUES (?)", "params": [1]},
                    {"sql": "INSERT INTO t VALUES (?)", "params": [2]},
                ]
            })),
        )
        .await
        .unwrap();
        assert!(resp.committed);
        assert_eq!(resp.results.as_ref().unwrap().len(), 2);
        assert!(resp.failed_index.is_none());
        assert!(resp.error.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tx_returns_failed_index_on_rollback() {
        let st = state();
        crate::handlers::execute::handle_execute(
            &st,
            serde_json::from_value(json!({
                "db": "primary",
                "sql": "CREATE TABLE t (n INT NOT NULL)"
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        let resp = handle_transaction(
            &st,
            tx_req(json!({
                "db": "primary",
                "statements": [
                    {"sql": "INSERT INTO t VALUES (?)", "params": [1]},
                    {"sql": "INSERT INTO t VALUES (?)", "params": [null]},
                ]
            })),
        )
        .await
        .unwrap();
        assert!(!resp.committed);
        assert_eq!(resp.failed_index, Some(1));
        let err = resp.error.as_ref().expect("error should be present");
        assert!(
            err.is_object(),
            "error should be a structured object, got {err:?}"
        );
        assert_eq!(err["code"], "DRIVER_ERROR");
        assert_eq!(err["driver"], "sqlite");
        assert_eq!(err["failed_index"], 1);
        assert!(resp.results.is_none());
    }

    #[test]
    fn tx_resp_skips_none_fields_on_wire() {
        // Wire-format invariant: success shape has no `failed_index`/`error`,
        // failure shape has no `results`. Verifies the
        // skip_serializing_if = "Option::is_none" attributes are wired up.
        let success = TxResp {
            committed: true,
            results: Some(vec![]),
            failed_index: None,
            error: None,
        };
        let v = serde_json::to_value(&success).unwrap();
        assert!(v.get("failed_index").is_none());
        assert!(v.get("error").is_none());
        assert!(v.get("results").is_some());

        let failure = TxResp {
            committed: false,
            results: None,
            failed_index: Some(0),
            error: Some(json!({"code": "DRIVER_ERROR"})),
        };
        let v = serde_json::to_value(&failure).unwrap();
        assert!(v.get("results").is_none());
        assert!(v.get("failed_index").is_some());
        assert!(v.get("error").is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tx_rejects_transaction_control_sql_with_statement_index() {
        let st = state();
        let err = handle_transaction(
            &st,
            tx_req(json!({
                "db": "primary",
                "statements": [
                    {"sql": "INSERT INTO t VALUES (1)"},
                    {"sql": "COMMIT"},
                ]
            })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("INVALID_PARAM"), "got: {err}");
        assert!(err.contains("transaction-control"), "got: {err}");
        assert!(err.contains("\"index\":1"), "got: {err}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tx_rejects_empty_statement() {
        let st = state();
        let err = handle_transaction(
            &st,
            tx_req(json!({
                "db": "primary",
                "statements": [{"sql": "   "}]
            })),
        )
        .await
        .unwrap_err();
        assert!(err.contains("INVALID_PARAM"), "got: {err}");
        assert!(err.contains("empty SQL"), "got: {err}");
    }
}
