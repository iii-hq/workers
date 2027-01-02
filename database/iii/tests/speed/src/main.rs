//! One table of work, done through a worker and without one:
//! SQLite keeps its journal as both workers do, so that the writes wait for the same syncs.
//!   speed sqlite <file> | speed postgres <url> | speed iii <engine> <db> | speed trip <engine>
//! Every way uses the same SQL, up to 10 connections, and the durability that the database has by itself.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use iii_sdk::{CallRequest, IIIClient, InitOptions, InputStream, RegisterFunction, register_worker};
use rusqlite::types::Value as Lite;
use serde_json::{Value, json};
use tokio_postgres::{NoTls, SimpleQueryMessage};

const ROWS: usize = 100_000;
const LINKS: usize = 10;

#[derive(Clone)]
enum Way {
    Sqlite(Arc<Mutex<Vec<rusqlite::Connection>>>, Arc<tokio::sync::Semaphore>),
    Postgres(Arc<Vec<tokio_postgres::Client>>, Arc<std::sync::atomic::AtomicUsize>),
    Iii(IIIClient, String),
}

impl Way {
    /// Gives how many rows came.
    async fn run(&self, sql: &str) -> usize {
        self.all(&[sql], false).await
    }
    /// Several statements, one after the other, on one connection.
    async fn all(&self, statements: &[&str], transaction: bool) -> usize {
        match self {
            Way::Sqlite(links, free) => {
                let _one = free.acquire().await.unwrap();
                let (links, statements) = (links.clone(), statements.iter().map(|s| s.to_string()).collect::<Vec<_>>());
                tokio::task::spawn_blocking(move || {
                    let c = links.lock().unwrap().pop().unwrap();
                    if transaction { c.execute_batch("BEGIN IMMEDIATE").unwrap() }
                    let n = statements.iter().map(|s| {
                        let mut q = c.prepare_cached(s).unwrap();
                        let width = q.column_count();
                        let mut rows = q.raw_query();
                        let mut all: Vec<Vec<Lite>> = vec![];
                        while let Some(r) = rows.next().unwrap() { all.push((0..width).map(|i| r.get_unwrap(i)).collect()) }
                        std::hint::black_box(&all).len()
                    }).sum();
                    if transaction { c.execute_batch("COMMIT").unwrap() }
                    links.lock().unwrap().push(c);
                    n
                }).await.unwrap()
            }
            Way::Postgres(links, next) => {
                let c = &links[next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % links.len()];
                let mut n = 0;
                if transaction { c.batch_execute("BEGIN").await.unwrap() }
                for s in statements { n += c.simple_query(s).await.unwrap().iter().filter(|m| matches!(m, SimpleQueryMessage::Row(_))).count() }
                if transaction { c.batch_execute("COMMIT").await.unwrap() }
                n
            }
            Way::Iii(iii, db) => {
                let (f, payload) = match statements {
                    [one] if one.starts_with("SELECT") => ("database::query", json!({ "db": db, "sql": one })),
                    [one] => ("database::execute", json!({ "db": db, "sql": one })),
                    all => ("database::executeBatch", json!({ "db": db, "statements": all })),
                };
                let out = ask(iii, f, payload).await;
                out["rows"].as_array().map_or(0, Vec::len)
            }
        }
    }
}

async fn ask(iii: &IIIClient, f: &str, payload: Value) -> Value {
    iii.call(CallRequest { function_id: f.into(), payload, action: None, timeout_ms: Some(120_000) }).await.unwrap_or_else(|e| panic!("{f}: {e}"))
}

/// For at least a second, and at least five times: the middle one and the slow one of a hundred.
async fn each<F: Future<Output = usize>>(name: &str, want: usize, mut f: impl FnMut(usize) -> F) {
    f(0).await;
    let (began, mut all) = (Instant::now(), vec![]);
    while began.elapsed() < Duration::from_secs(1) || all.len() < 5 {
        let t = Instant::now();
        let n = f(all.len()).await;
        all.push(t.elapsed());
        assert!(want == 0 || n == want, "{name}: {n} rows");
    }
    all.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    println!("{name}\t{:.3}\t{:.3}\t{}", ms(all[all.len() / 2]), ms(all[all.len() * 99 / 100]), all.len());
}

async fn measure(way: Way) {
    way.run("DROP TABLE IF EXISTS speed").await;
    way.run("CREATE TABLE speed (id INTEGER PRIMARY KEY, name TEXT, price DOUBLE PRECISION, note TEXT)").await;
    let values = |from: usize, n: usize| (from..from + n).map(|i| format!("({i}, 'name {i}', {}.25, 'a text that is a little longer {i}')", i)).collect::<Vec<_>>().join(", ");
    for k in 0..ROWS / 5000 { way.run(&format!("INSERT INTO speed VALUES {}", values(k * 5000, 5000))).await; }

    let w = &way;
    each("one row", 1, |i| async move { w.run(&format!("SELECT * FROM speed WHERE id = {}", i * 7919 % ROWS)).await }).await;
    each("one write", 0, |i| async move { w.run(&format!("UPDATE speed SET price = {i} WHERE id = {}", i * 7919 % ROWS)).await }).await;
    each("1000 rows", 1000, |_| async move { w.run("SELECT * FROM speed WHERE id < 1000").await }).await;
    each("100000 rows", ROWS, |_| async move { w.run("SELECT * FROM speed WHERE id < 100000").await }).await;
    if let Way::Iii(iii, db) = w && db.starts_with("pg") {
        each("1000 rows, packed", 1000, |_| packed(iii, db, "SELECT * FROM speed WHERE id < 1000")).await;
        each("100000 rows, packed", ROWS, |_| packed(iii, db, "SELECT * FROM speed WHERE id < 100000")).await;
    }
    let mut free = 1_000_000;
    each("insert 1000 rows", 0, |_| { free += 1000; let sql = format!("INSERT INTO speed VALUES {}", values(free, 1000)); async move { w.run(&sql).await } }).await;
    w.run("DELETE FROM speed WHERE id >= 100000").await;
    each("100 reads in a row", 0, |_| async move { for i in 0..100 { w.run(&format!("SELECT * FROM speed WHERE id = {i}")).await; } 0 }).await;
    let many: Vec<String> = (0..100).map(|i| format!("SELECT * FROM speed WHERE id = {i}")).collect();
    let many: &Vec<&str> = &many.iter().map(String::as_str).collect();
    each("100 reads in one call", 0, |_| async move { w.all(many, false).await }).await;
    let ten: Vec<String> = (0..10).map(|i| format!("UPDATE speed SET price = price + 1 WHERE id = {i}")).collect();
    let ten: &Vec<&str> = &ten.iter().map(String::as_str).collect();
    each("transaction of 10", 0, |_| async move { w.all(ten, true).await }).await;
    let (one, two) = (way.clone(), way.clone());
    callers("32 callers, one row", move |i| { let w = one.clone(); async move { w.run(&format!("SELECT * FROM speed WHERE id = {}", i * 7919 % ROWS)).await; } }).await;
    callers("32 callers, one write", move |i| { let w = two.clone(); async move { w.run(&format!("UPDATE speed SET price = {i} WHERE id = {}", i * 7919 % ROWS)).await; } }).await;
    way.run("DROP TABLE speed").await;
}

/// The same rows as bytes, into a typed record for each. See `src/packed.iii` for what the bytes are.
async fn packed(iii: &IIIClient, db: &str, sql: &str) -> usize {
    let a = ask(iii, "database::readPacked", json!({ "db": db, "sql": sql })).await;
    let b = match a["packed"].as_str() {
        Some(t) => BASE64.decode(t).unwrap(),
        None => InputStream::from_ref(serde_json::from_value(a["stream"].clone()).unwrap(), iii).unwrap().read_all().await.unwrap(),
    };
    let (mut at, mut rows) = (0, Vec::<(i64, String, f64, String)>::new());
    while b[at] == b'D' {
        at += 7;
        let mut cell = || { let n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize; at += 4 + n; &b[at - n..at] };
        rows.push((i32::from_be_bytes(cell().try_into().unwrap()).into(), String::from_utf8(cell().into()).unwrap(), f64::from_be_bytes(cell().try_into().unwrap()), String::from_utf8(cell().into()).unwrap()));
    }
    assert_eq!(b[at], b'Z');
    std::hint::black_box(rows).len()
}

/// How many a second, when 32 ask without a pause.
async fn callers<F: Future<Output = ()> + Send + 'static>(name: &str, f: impl Fn(usize) -> F + Send + Sync + 'static) {
    let (f, n, began) = (Arc::new(f), Arc::new(std::sync::atomic::AtomicUsize::new(0)), Instant::now());
    let all: Vec<_> = (0..32).map(|_| { let (f, n) = (f.clone(), n.clone()); tokio::spawn(async move {
        while began.elapsed() < Duration::from_secs(2) { f(n.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).await }
    }) }).collect();
    for a in all { a.await.unwrap() }
    println!("{name}\t{:.0}/s", n.load(std::sync::atomic::Ordering::Relaxed) as f64 / began.elapsed().as_secs_f64());
}

fn engine(url: &str, name: &str) -> IIIClient {
    let mut about = iii_sdk::runtime::WorkerMetadata::default();
    about.name = name.into();
    register_worker(url, InitOptions { metadata: Some(about), ..Default::default() })
}

/// What the way through the engine costs when the function does nothing but answer, with as many rows as the reads have.
async fn trip(url: &str) {
    let there = engine(url, "speed-there");
    for n in [0, 1, 1000, ROWS] {
        let rows: Vec<Value> = (0..n).map(|i| json!({ "id": i, "name": format!("name {i}"), "price": i as f64 + 0.25, "note": format!("a text that is a little longer {i}") })).collect();
        let answer = Arc::new(json!({ "rows": rows }));
        there.register_function(format!("speed::answer-{n}"), RegisterFunction::new_async(move |_: Value| { let a = answer.clone(); async move { Ok::<_, iii_sdk::Error>((*a).clone()) } }));
    }
    let here = engine(url, "speed-here");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let here = &here;
    for n in [0, 1, 1000, ROWS] { each(&format!("trip with {n} rows"), 0, |_| async move { ask(here, &format!("speed::answer-{n}"), json!({})).await; 0 }).await }
    let c = here.clone();
    callers("32 callers, trip with 1 row", move |_| { let c = c.clone(); async move { ask(&c, "speed::answer-1", json!({})).await; } }).await;
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["sqlite", file] => {
            let links = (0..LINKS).map(|_| { let c = rusqlite::Connection::open(file).unwrap(); c.busy_timeout(Duration::from_secs(10)).unwrap(); c.query_row("PRAGMA journal_mode = PERSIST", [], |_| Ok(())).unwrap(); c }).collect();
            measure(Way::Sqlite(Arc::new(Mutex::new(links)), Arc::new(tokio::sync::Semaphore::new(LINKS)))).await
        }
        ["postgres", url] => {
            let mut links = vec![];
            for _ in 0..LINKS { let (c, work) = tokio_postgres::connect(url, NoTls).await.unwrap(); tokio::spawn(work); links.push(c) }
            measure(Way::Postgres(Arc::new(links), Arc::default())).await
        }
        ["iii", url, db] => {
            let iii = engine(url, "speed");
            tokio::time::sleep(Duration::from_millis(500)).await;
            measure(Way::Iii(iii, db.into())).await
        }
        ["trip", url] => trip(url).await,
        _ => eprintln!("speed sqlite <file> | postgres <url> | iii <engine> <db> | trip <engine>"),
    }
}
