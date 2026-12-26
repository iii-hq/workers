//! What reading a function's mark (`metadata.needs_human`) costs a call the
//! gate allows: one `engine::functions::info` more, on a real engine.
//!
//! ```sh
//! cargo test --test mark_lookup_bench -- --ignored --nocapture
//! ```
//!
//! The baseline is the same gate on a function `needs_no_human` lists, whose
//! mark it does not read. The two take turns, so a busy machine slows both,
//! and what the lookup adds is the difference within each pair.

use std::sync::Arc;
use std::time::{Duration, Instant};

use approval_gate::testkit::{
    BootOpts, TestStack, call, hook_input, settle, stack_unavailable, with_stack,
};
use iii_sdk::RegisterFunction;
use serde_json::{Value, json};

const CALLS: usize = 1_000;
const WARM_UP: usize = 50;
/// What the lookup may add to a call, at the median and at the 95th percentile.
const BUDGET: Duration = Duration::from_millis(10);

const READ: &str = "bench::read";
const LISTED: &str = "bench::listed";
const MARKED: &str = "bench::marked";

async fn gate_once(stack: &TestStack, function_id: &str, n: usize) -> Duration {
    let input = hook_input("s_bench", &format!("c_{n}"), function_id);
    let started = Instant::now();
    let answer = call(&stack.iii, "approval::gate", input)
        .await
        .expect("gate");
    let took = started.elapsed();
    assert_eq!(answer["decision"], json!("continue"), "{function_id}");
    took
}

/// The median and the 95th percentile.
fn median_and_p95(mut times: Vec<Duration>) -> [Duration; 2] {
    times.sort_unstable();
    [times[times.len() / 2], times[times.len() * 95 / 100]]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, run by hand"]
async fn reading_the_mark_stays_within_its_budget() {
    if let Some(why) = stack_unavailable() {
        panic!("nothing measured: {why}");
    }
    with_stack(BootOpts::allow(), |stack| async move {
        for (id, marked) in [(READ, false), (LISTED, true), (MARKED, true)] {
            stack.iii.register_function(
                id,
                RegisterFunction::new_async(|_req: Value| async {
                    Ok::<_, iii_sdk::errors::Error>(json!({}))
                })
                .metadata(json!({ "needs_human": marked })),
            );
        }
        {
            let mut config = stack.config.write().await;
            let mut listed = (**config).clone();
            listed.needs_no_human = vec![LISTED.into()];
            *config = Arc::new(listed);
        }
        settle().await;

        // The gate reads marks: this one holds. `LISTED` has the same mark and
        // must go on below, so the list keeps the gate from reading it.
        let marked = hook_input("s_bench", "c_marked", MARKED);
        let answer = call(&stack.iii, "approval::gate", marked)
            .await
            .expect("gate");
        assert_eq!(answer["decision"], json!("hold"));

        let (mut read, mut listed, mut added) = (Vec::new(), Vec::new(), Vec::new());
        for n in 0..WARM_UP + CALLS {
            let with = gate_once(&stack, READ, n).await;
            let without = gate_once(&stack, LISTED, n).await;
            if n >= WARM_UP {
                read.push(with);
                listed.push(without);
                added.push(with.saturating_sub(without));
            }
        }
        println!(
            "with the lookup, median and p95: {:?}",
            median_and_p95(read)
        );
        println!("without, median and p95: {:?}", median_and_p95(listed));
        let added = median_and_p95(added);
        println!("added per call, median and p95: {added:?}, budget {BUDGET:?}");
        assert!(added.iter().all(|time| *time <= BUDGET));
    })
    .await;
}
