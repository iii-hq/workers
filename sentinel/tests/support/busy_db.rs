//! A database shared with others: a [`Db`] two stores can have at once, and
//! that may move a group right before a transaction, as somebody else's write
//! does.

#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sentinel::{Db, NamedRow, SentinelError, Statement, StepResult};
use serde_json::Value;

use crate::db::TestDb;

#[derive(Clone)]
pub struct BusyDb {
    inner: Arc<TestDb>,
    next: Arc<Mutex<Option<Statement>>>,
}

impl BusyDb {
    pub fn new(inner: TestDb) -> Self {
        Self {
            inner: Arc::new(inner),
            next: Arc::default(),
        }
    }

    /// Runs once, right before the next transaction.
    pub fn slip_in(&self, sql: &str, params: Vec<Value>) {
        *self.next.lock().unwrap() = Some(Statement::new(sql, params));
    }
}

#[async_trait]
impl Db for BusyDb {
    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError> {
        self.inner.query(sql, params).await
    }

    async fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, SentinelError> {
        self.inner.execute(sql, params).await
    }

    async fn transaction(
        &self,
        statements: &[Statement],
    ) -> Result<Vec<StepResult>, SentinelError> {
        let slipped = self.next.lock().unwrap().take();
        if let Some(write) = slipped {
            self.inner.execute(&write.sql, write.params).await?;
        }
        self.inner.transaction(statements).await
    }
}
