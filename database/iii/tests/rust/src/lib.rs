//! What the tests of the Rust worker use of it, over the worker in iii. Each `AppState` has a `database` and a `sqlite`
//! of its own, in a namespace of its own, with the settings that the state has at the time of a call.

pub use real::*;

pub mod handlers {
    pub use real::handlers::*;

    macro_rules! asked {
        ($($module:ident { $($name:ident($req:ident) -> $answer:ident = $id:literal;)+ })+) => { $(
            pub mod $module {
                pub use real::handlers::$module::*;
                $(pub async fn $name(state: &super::AppState, req: $req) -> Result<$answer, String> {
                    crate::program::ask(state, $id, &req).await
                })+
            }
        )+ };
    }
    use real::handlers::query::QueryResp;
    asked! {
        begin_transaction { handle_begin_transaction(BeginTxReq) -> BeginTxResp = "database::beginTransaction"; }
        browse { handle_browse(BrowseTableReq) -> BrowseTableResp = "database::browseTable"; }
        column_stats { handle_column_stats(ColumnStatsReq) -> ColumnStatsResp = "database::columnStats"; }
        commit_transaction { handle_commit_transaction(CommitTxReq) -> CommitTxResp = "database::commitTransaction"; }
        distinct_values { handle_distinct_values(DistinctValuesReq) -> DistinctValuesResp = "database::distinctValues"; }
        execute { handle_execute(ExecuteReq) -> ExecuteResp = "database::execute"; }
        explain { handle_explain(ExplainReq) -> ExplainResp = "database::explain"; }
        health {
            handle_health(HealthReq) -> HealthResp = "database::health";
            terminate(TerminateReq) -> TerminateResp = "database::terminateQuery";
        }
        list_databases { handle_list_databases(ListDatabasesReq) -> ListDatabasesResp = "database::listDatabases"; }
        prepare { handle_prepare(PrepareReq) -> PrepareResp = "database::prepareStatement"; }
        query { handle_query(QueryReq) -> QueryResp = "database::query"; }
        rollback_transaction { handle_rollback_transaction(RollbackTxReq) -> RollbackTxResp = "database::rollbackTransaction"; }
        schema {
            list_tables(ListTablesReq) -> ListTablesResp = "database::listTables";
            describe_table(DescribeTableReq) -> TableDescription = "database::describeTable";
            describe_schema(DescribeSchemaReq) -> DescribeSchemaResp = "database::describeSchema";
        }
        transaction { handle_transaction(TxReq) -> TxResp = "database::transaction"; }
        transaction_execute { handle_transaction_execute(TxExecuteReq) -> TxExecuteResp = "database::transactionExecute"; }
    }
    pub mod run_statement {
        pub use real::handlers::run_statement::*;
        pub async fn handle_run_statement(state: &super::AppState, req: RunReq) -> Result<super::QueryResp, String> {
            crate::program::ask(state, "database::runStatement", &req).await
        }
    }
}

mod program {
    use std::collections::HashMap;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, LazyLock, Weak};
    use std::time::Duration;

    use iii_sdk::{CallRequest, Error, IIIClient, InitOptions, register_worker};
    use real::config::WorkerConfig;
    use real::handlers::AppState;
    use serde::{Serialize, de::DeserializeOwned};
    use serde_json::{Value, json};
    use tokio::sync::{Mutex, RwLock};

    struct Running {
        iii: IIIClient,
        entry: String,
        settings: Value,
        programs: Vec<Child>,
    }
    impl Drop for Running {
        fn drop(&mut self) {
            for p in &mut self.programs {
                drop(p.stdin.take());
                let _ = p.wait();
            }
        }
    }
    type One = Arc<Mutex<Option<Running>>>;
    /// By the place of a state's settings. While somebody knows that place, no other state gets it.
    static ALL: LazyLock<Mutex<HashMap<usize, (Weak<RwLock<WorkerConfig>>, One)>>> = LazyLock::new(Default::default);

    async fn call(iii: &IIIClient, id: &str, payload: Value, namespace: Option<&str>) -> Result<Value, Error> {
        let request = CallRequest { function_id: id.into(), payload, action: None, timeout_ms: Some(90_000) };
        match namespace {
            Some(n) => iii.call(request.namespace(n)).await,
            None => iii.call(request).await,
        }
    }
    fn from_env(name: &str, default: &str) -> String {
        std::env::var(name).unwrap_or_else(|_| format!("{}/{default}", env!("CARGO_MANIFEST_DIR")))
    }

    async fn start(settings: Value) -> Running {
        let url = std::env::var("III_TEST_ENGINE_URL").expect("III_TEST_ENGINE_URL: a live engine");
        let name = format!("dbt-{}", uuid::Uuid::new_v4().simple());
        let iii = register_worker(&url, InitOptions { namespace: Some(name.clone()), ..Default::default() });
        let entry = json!({"id": name, "name": "Database", "description": "Of a test.", "schema": {"type": "object"}, "initial_value": settings});
        call(&iii, "configuration::ensure", entry, Some("default")).await.expect("the settings");
        let run = |program: String| {
            // It ends with its input, and that ends with the test, however the test ends.
            let mut c = Command::new("sh");
            c.args(["-c", "\"$0\" < /dev/null & cat > /dev/null; kill $!; wait", &program]);
            c.env("III_URL", &url).env("III_NAMESPACE", &name).env("III_CONFIG_NAME", &name).env_remove("III_COMPOSE_DIR").stdin(Stdio::piped());
            if std::env::var_os("SHOW").is_none() {
                c.stdout(Stdio::null()).stderr(Stdio::null());
            }
            c.spawn().unwrap_or_else(|e| panic!("{program}: {e}"))
        };
        let sqlite = run(from_env("SQLITE_BIN", "../../../../sqlite/target/release/sqlite"));
        let database = run(from_env("DATABASE_BIN", "../../build/database"));
        let out = Running { iii, entry: name, settings, programs: vec![sqlite, database] };
        for _ in 0..1000 {
            if call(&out.iii, "database::listDatabases", json!({}), None).await.is_ok() {
                return out;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the worker in iii does not answer")
    }

    pub async fn ask<Q: Serialize, A: DeserializeOwned>(state: &AppState, id: &str, req: &Q) -> Result<A, String> {
        let settings = state.config.read().await.to_json();
        let place = Arc::as_ptr(&state.config) as usize;
        let mut all = ALL.lock().await;
        all.retain(|_, (state, _)| state.strong_count() > 0);
        let one = all.entry(place).or_insert_with(|| (Arc::downgrade(&state.config), One::default())).1.clone();
        drop(all);
        let mut one = one.lock().await;
        match one.as_mut() {
            None => *one = Some(start(settings).await),
            Some(r) if r.settings != settings => {
                call(&r.iii, "configuration::set", json!({"id": r.entry, "value": settings}), Some("default")).await.map_err(|e| e.to_string())?;
                tokio::time::sleep(Duration::from_millis(500)).await;
                r.settings = settings;
            }
            Some(_) => {}
        }
        let iii = one.as_ref().unwrap().iii.clone();
        drop(one);
        let answer = call(&iii, id, serde_json::to_value(req).unwrap(), None).await.map_err(|e| match e {
            Error::Remote { message, .. } => message.strip_prefix("handler error: ").unwrap_or(&message).to_owned(),
            e => e.to_string(),
        })?;
        if std::env::var_os("SHOW").is_some() {
            eprintln!("{id} {}\n  {answer}", serde_json::to_value(req).unwrap());
        }
        serde_json::from_value(answer.clone()).map_err(|e| format!("{id} answers what the Rust worker does not: {e}: {answer}"))
    }
}
