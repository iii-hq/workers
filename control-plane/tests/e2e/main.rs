//! The six experiments of the plan as automated tests on a real engine, with
//! the branch's workers (`build.sh` builds them; `E2E_BIN_DIR` names them).
//!
//! ```text
//! control-plane/tests/e2e/build.sh "$HOME/e2e-bin"
//! E2E_BIN_DIR="$HOME/e2e-bin" cargo test --release --test e2e -- --test-threads=1
//! ```
//!
//! One test at a time: E6 measures CPU and latency, and the others start a
//! whole stack. Without `E2E_BIN_DIR` the suite skips, unless `III_E2E_REQUIRE`
//! is set. The agent's model is a scripted router (`support/router.rs`), so no
//! provider key or network is used.

mod support;

mod e1_context;
mod e2_reconcile;
mod e3_isolation;
mod e4_shared;
mod e5_privacy;
mod e6_overhead;
mod e7_approval;
mod e8_chat_history;
