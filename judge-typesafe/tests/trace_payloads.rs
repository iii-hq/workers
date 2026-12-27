//! What the provider is asked about stays out of the traces and of the log.
#![cfg(unix)]
#[path = "../../crates/judge-provider/tests/support/payloads.rs"]
mod payloads;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_it_is_asked_about_stays_out_of_the_traces() {
    payloads::stay_out(env!("CARGO_BIN_EXE_judge-typesafe"), "judge-typesafe", &[]).await;
}
