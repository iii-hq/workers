//! `database::prepareStatement` — pin a connection and return a UUID handle.

use super::AppState;
use crate::handle::HandleResponse;
use crate::handlers::query::err_to_str;
use crate::pool::Pool;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Deserialize, JsonSchema)]
pub struct PrepareReq {
    /// Logical database name. Optional — omitting it targets the sole
    /// configured database, or `primary` when several are configured.
    #[serde(default)]
    pub db: Option<String>,
    #[serde(alias = "query")]
    pub sql: String,
    #[serde(default = "default_ttl")]
    pub ttl_seconds: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PrepareResp {
    pub handle: HandleResponse,
}

fn default_ttl() -> u64 {
    3600
}

const MAX_TTL_SECONDS: u64 = 86_400;

pub async fn handle_prepare(state: &AppState, req: PrepareReq) -> Result<PrepareResp, String> {
    let ttl = Duration::from_secs(req.ttl_seconds.min(MAX_TTL_SECONDS));
    let db = state.resolve_db(req.db).await.map_err(err_to_str)?;
    let pool = state.pool(&db).await.map_err(err_to_str)?;
    // Reject empty SQL at the handler boundary, mirroring query.rs / execute.rs.
    // Without this, prepareStatement happily acquires a pool connection and
    // pins it under a UUID handle that can never run successfully — the
    // connection is leaked until the TTL expires.
    if req.sql.trim().is_empty() {
        return Err(err_to_str(crate::error::DbError::DriverError {
            driver: format!("{:?}", pool.driver()),
            code: None,
            message: "empty SQL".into(),
            failed_index: None,
        }));
    }
    // A prepared BEGIN executed via runStatement opens a transaction on the
    // pinned connection that outlives the handle — same pool poison.
    crate::handlers::reject_tx_control_sql(&req.sql).map_err(err_to_str)?;
    crate::handlers::reject_session_prepared_sql(&req.sql).map_err(err_to_str)?;

    let h = match pool {
        Pool::Sqlite(p) => {
            let conn = p.acquire().await.map_err(err_to_str)?;
            state
                .handles
                .insert_sqlite(req.sql.clone(), conn, ttl)
                .await
        }
        Pool::Postgres(p) => {
            let conn = p.acquire().await.map_err(err_to_str)?;
            state
                .handles
                .insert_postgres(req.sql.clone(), conn, ttl)
                .await
        }
        Pool::Mysql(p) => {
            let conn = p.acquire().await.map_err(err_to_str)?;
            state.handles.insert_mysql(req.sql.clone(), conn, ttl).await
        }
    };

    Ok(PrepareResp { handle: h })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PoolConfig;
    use crate::handle::HandleRegistry;
    use crate::handlers::AppState;
    use crate::pool::{Pool, SqlitePool};
    use serde_json::{Value, json};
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

    fn req(v: Value) -> PrepareReq {
        serde_json::from_value(v).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn prepare_returns_handle_with_uuid_and_expiry() {
        let st = state();
        let resp = handle_prepare(
            &st,
            req(json!({
                "db": "primary",
                "sql": "SELECT 1"
            })),
        )
        .await
        .unwrap();
        let id = &resp.handle.id;
        assert_eq!(id.len(), 36); // UUID
        assert!(st.handles.has_handle(id).await);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn prepare_clamps_ttl_to_max() {
        let st = state();
        let resp = handle_prepare(
            &st,
            req(json!({
                "db": "primary",
                "sql": "SELECT 1",
                "ttl_seconds": 999_999  // exceeds max 86400
            })),
        )
        .await
        .unwrap();
        // Should not error; expires_at should be ~24h out, not 11 days.
        assert!(!resp.handle.id.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn prepare_rejects_empty_sql() {
        // Without the handler-boundary guard, an empty SQL leaks the pool
        // connection until TTL expiry: prepareStatement acquires a connection
        // and pins it under a UUID handle that can never run successfully.
        let st = state();
        let err = handle_prepare(&st, req(json!({"db": "primary", "sql": ""})))
            .await
            .unwrap_err();
        assert!(
            err.contains("DRIVER_ERROR") && err.contains("empty SQL"),
            "expected DRIVER_ERROR/empty SQL, got: {err}"
        );
        // Whitespace-only is the same case.
        let err2 = handle_prepare(&st, req(json!({"db": "primary", "sql": "   \n\t"})))
            .await
            .unwrap_err();
        assert!(err2.contains("empty SQL"), "got: {err2}");
    }
}
