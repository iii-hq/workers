//! A fake activity provider as its own process, for end-to-end tests.
//!
//! ```text
//! cargo run --example fake_provider --features testing -- \
//!     --url ws://127.0.0.1:49134 --provider fake --count 100
//! ```
//!
//! Commands on stdin, one per line (replies on stdout):
//!   add <n>        add n activities           -> `added <id> ...`
//!   update <i|id>  touch an activity          -> `emitted <id> <ms>`
//!   finish <i|id>  mark it completed          -> `emitted <id> <ms>`
//!   remove <i|id>  publish stopped, then drop -> `emitted <id> <ms>`
//!   list           the external ids held      -> `ids <id> ...`
//!   quit           exit
//! `<i>` is the position in `list`; anything else is taken as an external id.
//! A line `ready <provider> <instance_id>` is printed once registered.

use iii_activity::testing::FakeProvider;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::main]
async fn main() {
    let mut url = "ws://127.0.0.1:49134".to_owned();
    let mut provider = "fake".to_owned();
    let mut count = 100usize;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().unwrap_or_default();
        match flag.as_str() {
            "--url" => url = value,
            "--provider" => provider = value,
            "--count" => count = value.parse().unwrap_or(count),
            other => {
                eprintln!("unknown flag {other}");
                std::process::exit(2);
            }
        }
    }

    let iii = register_worker(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: format!("{provider}-provider"),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    let fake = FakeProvider::start(&iii, &provider, count);
    println!("ready {provider} {}", fake.runtime().instance_id());

    let resolve = |fake: &FakeProvider, arg: &str| match arg.parse::<usize>() {
        Ok(i) => fake.external_ids().get(i).cloned(),
        Err(_) => Some(arg.to_owned()),
    };
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let mut words = line.split_whitespace();
        let arg = words.next().map(str::to_owned);
        let rest = words.next().unwrap_or("").to_owned();
        match arg.as_deref() {
            Some("add") => {
                let ids = fake.add(rest.parse().unwrap_or(1)).await;
                println!("added {}", ids.join(" "));
            }
            Some(op @ ("update" | "finish" | "remove")) => {
                let Some(id) = resolve(&fake, &rest) else {
                    println!("error no such activity");
                    continue;
                };
                let at = match op {
                    "update" => fake.update(&id).await,
                    "finish" => fake.finish(&id).await,
                    _ => fake.remove(&id).await,
                };
                match at {
                    Some(at) => println!("emitted {id} {at}"),
                    None => println!("error no such activity"),
                }
            }
            Some("list") => println!("ids {}", fake.external_ids().join(" ")),
            Some("quit") => break,
            Some(other) => println!("error unknown command {other}"),
            None => {}
        }
    }
    iii.shutdown_async().await;
}
