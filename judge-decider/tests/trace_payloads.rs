//! What the provider is asked about stays out of the traces and of the log.
#![cfg(unix)]
#[path = "../../crates/judge-provider/tests/support/payloads.rs"]
mod payloads;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_it_is_asked_about_stays_out_of_the_traces() {
    let model =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tiny-qwen3.gguf");
    let env = [("III_DECIDER_GGUF", model.as_path())];
    payloads::stay_out(env!("CARGO_BIN_EXE_judge-decider"), "judge-decider", &env).await;
}
