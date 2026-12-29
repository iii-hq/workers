//! The program's way to iii, with nothing of the person's: first against a
//! server that wants more than it should get, then over a real engine behind
//! the paths of the console.
//!
//! One test, since it sets the home folder: the SDK leaves a note there of
//! every connection that is open. The part with an engine returns early
//! without `iii` on the `PATH`, unless `BROWSER_TEST_REQUIRE_ENGINE` is set.

use std::sync::atomic::Ordering;
use std::time::Duration;

use iii_browser_sign_ins::{Address, Console, Destination, PutError, Receiver, Refusal};
use iii_sdk::{CallRequest, IIIClient, InputStream};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

#[path = "console/iii.rs"]
mod iii;
#[path = "console/receiver.rs"]
mod receiver;
use iii::{Paths, connect, engine};
use receiver::{StandIn, offer, package, somebody_else};

const PROJECT: &str = "project-a";

#[test]
fn the_way_to_iii() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this binary has no other test, and no thread was started yet that
    // reads the environment.
    let console = unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("III_TOKEN", "made-up-token");
        assert!(Console::new().is_none(), "the token would go along");
        Console::without_token().unwrap()
    };
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            a_redirect_gets_nothing(&console).await;
            let dir = tempfile::tempdir().unwrap();
            let Some((_engine, engine)) = engine(dir.path()).await else {
                return;
            };
            a_package_arrives(&console, engine).await;
            an_answer_that_is_lost_is_asked_for_again(engine).await;
            the_same_name_elsewhere_gets_nothing(engine).await;
            after_a_new_connection_the_code_is_asked_about_again(engine).await;
        });
}

fn here(port: u16) -> Address {
    Address::parse(&format!("http://127.0.0.1:{port}")).unwrap()
}

/// What a client sends before the first empty line.
async fn head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap()
}

async fn a_redirect_gets_nothing(console: &Console) {
    let elsewhere = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = here(server.local_addr().unwrap().port());
    let to = format!("http://{}/ws", elsewhere.local_addr().unwrap());

    let asked = tokio::spawn(async move {
        let (mut stream, _) = server.accept().await.unwrap();
        let asked = head(&mut stream).await;
        let answer = format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n");
        stream.write_all(answer.as_bytes()).await.unwrap();
        asked
    });
    let knows = console.knows(&address, Receiver::Browser, [7; 16]);
    let said = timeout(Duration::from_secs(3), knows).await;
    assert!(!matches!(said, Ok(Ok(()))), "a redirect is no yes");

    let asked = asked.await.unwrap();
    assert!(asked.starts_with("GET /ws HTTP/1.1\r\n"), "{asked}");
    let asked = asked.to_ascii_lowercase();
    assert!(!asked.contains("authorization") && !asked.contains("made-up-token"));
    let followed = timeout(Duration::from_millis(200), elsewhere.accept()).await;
    assert!(followed.is_err(), "it followed the redirect");
}

async fn nobody_else_is_let_in(engine: u16) {
    for name in [
        "copy-sign-ins",
        "copy-sign-ins:0a1b2c3d4",
        "browser:0a1b2c3d",
    ] {
        let other = connect(engine, name, None);
        other
            .wait_until_registered(Duration::from_secs(10))
            .await
            .unwrap();
        let question = json!({ "id": "" });
        let package = json!({ "package": InputStream::from_bytes(vec![1u8; 80]) });
        for (function, payload) in [("knows", question), ("receive", package)] {
            let call = CallRequest::new(format!("browser::sign-ins::{function}"), payload);
            let said = timeout(Duration::from_secs(10), other.call(call)).await;
            let said = said.expect("an answer in time").unwrap_err().to_string();
            assert!(said.contains("not for you"), "{name} at {function}: {said}");
        }
        other.shutdown_async().await;
    }
}

/// Somebody else has the name when the program comes back with it.
async fn a_taken_name_is_said_to_be_one(
    console: &Console,
    address: &Address,
    engine: u16,
    name: &str,
) {
    // The engine lets go of the name a moment after the program did.
    let holder = timeout(Duration::from_secs(10), async {
        loop {
            let holder = connect(engine, name, None);
            sleep(Duration::from_millis(300)).await;
            let registered = holder.wait_until_registered(Duration::from_secs(5)).await;
            if registered.is_ok() {
                break holder;
            }
            holder.shutdown_async().await;
        }
    })
    .await
    .expect("the name was free again");
    let knows = console.knows(address, Receiver::Browser, [7; 16]);
    let said = timeout(Duration::from_secs(10), knows).await;
    let said = said.expect("it didn't wait for its time to connect");
    assert_eq!(said, Err(PutError::NotRegistered));
    holder.shutdown_async().await;
}

async fn there(iii: &IIIClient) {
    let registered = iii.wait_until_registered(Duration::from_secs(10)).await;
    registered.expect("it is there");
}

async fn a_package_arrives(console: &Console, engine: u16) {
    let address = here(Paths::before(engine, None).await.port);
    let offer = offer(&address);
    let id = offer.code().id();
    let package = package(&offer);
    let not_there = Err(PutError::Refused(Refusal::OtherCode));
    let knows = async |receiver, id| console.knows(&address, receiver, id).await;

    // Nobody has the function yet.
    assert_eq!(knows(Receiver::Browser, id).await, not_there);

    let worker = StandIn::new(engine, None, offer);
    there(&worker.iii).await;
    assert_eq!(knows(Receiver::Browser, [7; 16]).await, not_there);
    // The browser doesn't answer for an account.
    assert_eq!(knows(Receiver::Account, id).await, not_there);
    // Two copies at the same time, and each gets its answer.
    let second = Console::new().unwrap();
    let both = tokio::join!(
        knows(Receiver::Browser, id),
        second.knows(&address, Receiver::Browser, id),
    );
    assert_eq!(both, (Ok(()), Ok(())));
    second.close().await;
    nobody_else_is_let_in(engine).await;

    worker.calls();
    let put = console.put(&address, Receiver::Browser, package.clone());
    assert_eq!(put.await, Ok(()));
    assert_eq!(*worker.values.lock().unwrap(), ["made-up-value"]);
    let again = console.put(&address, Receiver::Browser, package).await;
    assert_eq!(again, Err(PutError::Refused(Refusal::CodeOver)));
    // The yes from before is enough while the connection is the same.
    assert_eq!(worker.calls(), ["receive", "receive"]);
    console.close().await;
    let mut callers = worker.callers.lock().unwrap().clone();
    a_taken_name_is_said_to_be_one(console, &address, engine, &callers[0]).await;
    callers.sort();
    callers.dedup();
    assert_eq!(callers.len(), 2, "one name for each copy: {callers:?}");
    worker.iii.shutdown_async().await;
}

/// A console in a namespace of its own, and a receiver in the same one.
async fn in_a_project(engine: u16) -> (std::sync::Arc<Paths>, Address, StandIn) {
    let paths = Paths::before(engine, Some(PROJECT)).await;
    let address = here(paths.port);
    let worker = StandIn::new(engine, Some(PROJECT), offer(&address));
    there(&worker.iii).await;
    (paths, address, worker)
}

async fn an_answer_that_is_lost_is_asked_for_again(engine: u16) {
    let (paths, address, worker) = in_a_project(engine).await;
    let id = worker.offer.lock().unwrap().code().id();
    let console = Console::new().unwrap();
    paths.lost.store(1, Ordering::SeqCst);
    let said = console.knows(&address, Receiver::Browser, id).await;
    assert_eq!(said, Ok(()));
    console.close().await;
    worker.calls();

    // Without any it stops, and calls nobody. Somebody would be there to answer
    // a call that names no namespace.
    let (other, asked) = somebody_else(engine, "browser", PROJECT);
    there(&other).await;
    paths.lost.store(usize::MAX, Ordering::SeqCst);
    let said = console.knows(&address, Receiver::Browser, id).await;
    assert_eq!(said, Err(PutError::NotRegistered));
    assert!(worker.calls().is_empty() && asked.lock().unwrap().is_empty());
    console.close().await;
    other.shutdown_async().await;
    worker.iii.shutdown_async().await;
}

/// Where a name is in the default namespace too, the engine tells about that one.
async fn the_same_name_elsewhere_gets_nothing(engine: u16) {
    let (_paths, address, worker) = in_a_project(engine).await;
    let package = package(&worker.offer.lock().unwrap());
    let id = worker.offer.lock().unwrap().code().id();
    let console = Console::new().unwrap();
    let said = console.knows(&address, Receiver::Browser, id).await;
    assert_eq!(said, Ok(()));

    // It comes between the question and the package.
    let name = worker.callers.lock().unwrap()[0].clone();
    let (other, asked) = somebody_else(engine, &name, PROJECT);
    there(&other).await;
    let put = console.put(&address, Receiver::Browser, package).await;
    assert_eq!(put, Ok(()));
    assert_eq!(*worker.values.lock().unwrap(), ["made-up-value"]);
    assert_eq!(worker.calls(), ["knows", "receive"]);
    console.close().await;

    // It is there before the first question.
    let said = console.knows(&address, Receiver::Browser, id).await;
    assert_eq!(said, Err(PutError::NotRegistered));
    assert!(worker.calls().is_empty());
    assert!(asked.lock().unwrap().is_empty(), "somebody else was asked");
    console.close().await;
    other.shutdown_async().await;
    worker.iii.shutdown_async().await;
}

async fn after_a_new_connection_the_code_is_asked_about_again(engine: u16) {
    let (paths, address, worker) = in_a_project(engine).await;
    let sealed = package(&worker.offer.lock().unwrap());
    let id = worker.offer.lock().unwrap().code().id();
    let console = Console::new().unwrap();
    let knows = async || console.knows(&address, Receiver::Browser, id).await;

    // Another code was made meanwhile: nothing is sent.
    assert_eq!(knows().await, Ok(()));
    let other = offer(&address);
    let first = std::mem::replace(&mut *worker.offer.lock().unwrap(), other);
    paths.cut();
    let put = console.put(&address, Receiver::Browser, sealed.clone());
    assert_eq!(put.await, Err(PutError::NotSent));
    assert_eq!(worker.calls(), ["knows", "knows"]);

    *worker.offer.lock().unwrap() = first;
    assert_eq!(knows().await, Ok(()));
    paths.cut();
    let put = console.put(&address, Receiver::Browser, sealed).await;
    assert_eq!(put, Ok(()));
    assert_eq!(worker.calls(), ["knows", "knows", "receive"]);
    assert_eq!(*worker.values.lock().unwrap(), ["made-up-value"]);
    console.close().await;
    worker.iii.shutdown_async().await;
}
