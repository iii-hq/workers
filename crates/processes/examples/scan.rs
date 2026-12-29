//! What reading this machine costs, against a budget:
//! `cargo run --release --example scan`. It fails when a median is over.
//!
//! In CPU time, so that waiting for a busy machine doesn't count, with that of
//! `lsof`, which does most of it on macOS.
use std::collections::HashSet;
use std::time::Duration;

use iii_processes::{ProcTable, Scanner, SocketListener, environ_vars, process_group};

const ROUNDS: usize = 30;
/// For each 1,000 processes, and for a machine with fewer: the system's list of
/// sockets costs the same there. `ide` makes a round every 3 seconds while
/// somebody observes, so 100 ms are 3.3% of one core.
const BUDGET: Duration = Duration::from_millis(100);

fn main() {
    let mut scanner = Scanner::new();
    let (table, listeners) = round(&mut scanner);
    let count = table.len();
    println!(
        "{count} processes, {} listening sockets of them, medians of {ROUNDS}",
        listeners.len()
    );

    // Nothing is known yet, so every process is searched for its sockets, as
    // for a list nobody observes and when a port is new.
    let first = median(|| {
        round(&mut Scanner::new());
    });
    println!("first round: {first:.1?}, no budget");

    let table = median(|| {
        scanner.processes();
    });
    let next = median(|| {
        round(&mut scanner);
    });
    let budget = BUDGET.mul_f64(count.max(1_000) as f64 / 1_000.0);
    for (what, took) in [("process table", table), ("next round", next)] {
        println!("{what}: {took:.1?}, budget {budget:.1?}");
    }
    if table.max(next) > budget {
        eprintln!("over the budget");
        std::process::exit(1);
    }
}

/// What `ide` reads for its list of servers.
fn round(scanner: &mut Scanner) -> (ProcTable, Vec<SocketListener>) {
    let table = scanner.processes();
    let listeners = scanner.listeners(&table).expect("ports can be read");
    for process in table.iter() {
        process_group(process.pid);
    }
    let asked: HashSet<u32> = listeners
        .iter()
        .flat_map(|listener| table.lineage(listener.pid))
        .collect();
    for pid in asked {
        environ_vars(pid, &["III_STARTED_FROM_SESSION"]);
    }
    (table, listeners)
}

fn median(mut work: impl FnMut()) -> Duration {
    let mut took: Vec<Duration> = (0..ROUNDS)
        .map(|_| {
            let before = cpu_time();
            work();
            cpu_time() - before
        })
        .collect();
    took.sort_unstable();
    took[ROUNDS / 2]
}

/// The CPU time so far of this process and the programs it ran.
fn cpu_time() -> Duration {
    [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN]
        .into_iter()
        .map(|who| {
            // SAFETY: `usage` is a valid place for one `rusage`.
            let usage = unsafe {
                let mut usage: libc::rusage = std::mem::zeroed();
                assert_eq!(libc::getrusage(who, &mut usage), 0);
                usage
            };
            duration(usage.ru_utime) + duration(usage.ru_stime)
        })
        .sum()
}

fn duration(time: libc::timeval) -> Duration {
    Duration::from_secs(time.tv_sec as u64) + Duration::from_micros(time.tv_usec as u64)
}
