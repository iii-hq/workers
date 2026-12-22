// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The host's lookup of every declared name, the same for the VM and the jail.
//!
//! ```text
//! the name has a supported IPv4 address ──> pinned
//! the name has no address ────────────────> closed, one line in the run's log
//! any other result, or no result in time ─> the start is refused, typed
//! ```

use std::io::{self, Write};
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use iii_network::seal::{self, CompileError, DestinationFault, SealPolicy};
use tokio::{sync::oneshot, time::timeout};

use crate::sealed::control::StartupFailure;
use crate::wire::SealDestination;

/// For all the names of one run.
const LIMIT: Duration = Duration::from_secs(10);

/// The run's network policy, before any grant goes to a child.
pub(in crate::cli) async fn pin(network: Vec<SealDestination>) -> io::Result<SealPolicy> {
    let policy = pin_with(network, LIMIT, seal::lookup).await?;
    for name in policy.without_address() {
        // Not `eprintln!`, which panics on a closed pipe.
        let _ = writeln!(io::stderr(), "{}", closed(name));
    }
    Ok(policy)
}

fn closed(name: &str) -> String {
    format!(
        "iii seal: warning: the declared host {name} has no address; it stays closed for this run"
    )
}

/// The resolver blocks and cannot be cancelled, so it has a thread of its own
/// that neither the runtime's shutdown nor a refused start waits for.
async fn pin_with(
    network: Vec<SealDestination>,
    limit: Duration,
    mut lookup: impl FnMut(&str) -> Result<Vec<IpAddr>, DestinationFault> + Send + 'static,
) -> io::Result<SealPolicy> {
    let looked_up = Arc::new(AtomicUsize::new(0));
    let current = looked_up.clone();
    let (reply, policy) = oneshot::channel();
    std::thread::Builder::new()
        .name("sealed-resolver".into())
        .spawn(move || {
            let destinations: Vec<seal::SealDestination> =
                network.into_iter().map(Into::into).collect();
            let policy = SealPolicy::compile(&destinations, |name| {
                if reply.is_closed() {
                    return Err(DestinationFault::Timeout);
                }
                let index = destinations.iter().position(|d| d.host == name);
                current.store(index.unwrap_or_default(), Ordering::Relaxed);
                lookup(name)
            });
            let _ = reply.send(policy);
        })?;
    match timeout(limit, policy).await {
        Ok(policy) => policy.map_err(io::Error::other)?.map_err(|e| match e {
            CompileError::Destination { index, fault } => refused(index, fault),
            e => io::Error::other(e),
        }),
        Err(_) => Err(refused(
            looked_up.load(Ordering::Relaxed),
            DestinationFault::Timeout,
        )),
    }
}

/// Only the place of the destination: the manager has the request, and adds
/// the host to the text.
fn refused(index: usize, fault: DestinationFault) -> io::Error {
    io::Error::other(StartupFailure::Destination {
        index: index.try_into().unwrap_or(u16::MAX),
        fault,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sealed_boot::backend_failure;

    fn network(hosts: &[&str]) -> Vec<SealDestination> {
        let network = hosts
            .iter()
            .map(|host| serde_json::json!({ "host": host, "port": 80 }))
            .collect();
        serde_json::from_value(serde_json::Value::Array(network)).unwrap()
    }

    /// What reaches the manager.
    async fn refusal(
        hosts: &[&str],
        lookup: impl FnMut(&str) -> Result<Vec<IpAddr>, DestinationFault> + Send + 'static,
    ) -> StartupFailure {
        let limit = Duration::from_secs(5);
        backend_failure(pin_with(network(hosts), limit, lookup).await.unwrap_err())
    }

    #[tokio::test]
    async fn a_name_without_address_does_not_stop_the_start() {
        let hosts = ["metadata.google.internal", "storage.googleapis.com"];
        let policy = pin_with(network(&hosts), LIMIT, |name| {
            Ok(match name {
                "metadata.google.internal" => vec![],
                _ => vec!["203.0.113.9".parse().unwrap()],
            })
        })
        .await
        .unwrap();
        let missing: Vec<_> = policy.without_address().collect();
        assert_eq!(missing, ["metadata.google.internal"]);
        assert!(policy.dns_a("storage.googleapis.com").is_some());
        assert!(closed(missing[0]).contains(" metadata.google.internal has no address;"));
    }

    #[tokio::test]
    async fn a_refused_name_says_which_and_why() {
        use DestinationFault::*;
        for fault in [Temporary, Resolver] {
            let refused = refusal(&["b.test", "a.test"], move |name| match name {
                "a.test" => Err(fault),
                _ => Ok(vec!["203.0.113.9".parse().unwrap()]),
            });
            assert_eq!(
                refused.await,
                StartupFailure::Destination { index: 1, fault }
            );
        }
        for (address, fault) in [
            ("127.0.0.1", Loopback),
            ("224.0.0.1", NotUnicast),
            ("2001:db8::9", OnlyIpv6),
        ] {
            let refused = refusal(&["a.test"], move |_| Ok(vec![address.parse().unwrap()]));
            assert_eq!(
                refused.await,
                StartupFailure::Destination { index: 0, fault }
            );
        }
    }

    #[tokio::test]
    async fn a_lookup_with_no_end_is_a_timeout_of_its_name() {
        let (asked, mut asking) = tokio::sync::mpsc::unbounded_channel();
        let (end, wait) = std::sync::mpsc::channel::<()>();
        let result = pin_with(
            network(&["a.test", "c.test", "b.test"]),
            Duration::from_millis(200),
            move |name| {
                asked.send(name.to_owned()).unwrap();
                if name == "b.test" {
                    let _ = wait.recv();
                }
                Ok(vec!["203.0.113.9".parse().unwrap()])
            },
        )
        .await;
        assert_eq!(
            backend_failure(result.unwrap_err()),
            StartupFailure::Destination {
                index: 2,
                fault: DestinationFault::Timeout
            }
        );
        // The lookup of `b.test` ends late: no other name is asked for.
        drop(end);
        assert_eq!(asking.recv().await.as_deref(), Some("a.test"));
        assert_eq!(asking.recv().await.as_deref(), Some("b.test"));
        assert_eq!(asking.recv().await, None);
    }
}
