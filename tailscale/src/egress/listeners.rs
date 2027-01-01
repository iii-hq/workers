//! The loopback ports of each route's gates (`socks5_port`, and `http_port` when it is set),
//! held by the worker from the moment the route is defined, before its node has joined or its
//! auth key is there. A program pointed at a route's port then always reaches the worker's gate,
//! never another local process that took the port first. While the route is not up, the gate
//! refuses every connection.
//!
//! A port that cannot be bound keeps its route from opening; later passes try again. A route
//! that is removed, or whose ports change, lets go of its old ports.

use std::collections::HashMap;
use std::sync::Mutex;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::config::EgressConfig;
use super::gate::{self, Upstream};

/// Which of a route's proxies a port is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Socks5,
    Http,
}

/// Whether the worker holds a route's gate ports and accepts on them now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Listening {
    /// The worker holds the route's SOCKS5 port (`proxy`) and accepts on it now. Until the route
    /// is up, what it accepts it refuses.
    pub socks: bool,
    /// The same for the route's HTTP proxy port (`http_proxy`); null when the route has none.
    pub http: Option<bool>,
}

/// One bound gate port and the task that accepts on it.
struct Bound {
    port: u16,
    task: JoinHandle<()>,
}

impl Bound {
    fn alive(&self) -> bool {
        !self.task.is_finished()
    }
}

#[derive(Default)]
struct Held {
    socks: Option<Bound>,
    http: Option<Bound>,
}

impl Held {
    fn tasks(self) -> impl Iterator<Item = JoinHandle<()>> {
        self.socks.into_iter().chain(self.http).map(|b| b.task)
    }
}

#[derive(Default)]
pub struct Listeners {
    held: Mutex<HashMap<String, Held>>,
    /// Why a route's ports could not all be bound, logged when it changes.
    failed: Mutex<HashMap<String, String>>,
}

impl Listeners {
    /// Binds the gate ports of every route in `settings` that the worker does not hold yet, and
    /// lets go of those of routes that are gone or whose ports changed. Callers serialise it.
    pub async fn reconcile(
        &self,
        settings: &EgressConfig,
        upstream: impl Fn(&str, Kind) -> Upstream,
    ) {
        let wanted = |name: &str, kind: Kind| {
            settings.routes.get(name).map(|route| match kind {
                Kind::Socks5 => route.socks5_port,
                Kind::Http => route.http_port,
            })
        };
        // What goes: a route that is gone, a port that changed or was taken away, a task that
        // stopped. Taken out under the lock, awaited after it, so the ports are free again
        // before anything binds them.
        let mut released = Vec::new();
        {
            let mut held = self.held.lock().unwrap();
            held.retain(|name, entry| {
                if !settings.routes.contains_key(name) {
                    released.extend(std::mem::take(entry).tasks());
                    return false;
                }
                for (kind, slot) in [
                    (Kind::Socks5, &mut entry.socks),
                    (Kind::Http, &mut entry.http),
                ] {
                    if slot
                        .as_ref()
                        .is_some_and(|b| Some(b.port) != wanted(name, kind) || !b.alive())
                    {
                        released.extend(slot.take().map(|b| b.task));
                    }
                }
                true
            });
        }
        // All of them first: a pass cut short while it waits for one leaves none running.
        for task in &released {
            task.abort();
        }
        for task in released {
            let _ = task.await;
        }
        for (name, route) in &settings.routes {
            let missing: Vec<(Kind, u16)> = {
                let held = self.held.lock().unwrap();
                let entry = held.get(name);
                [
                    (Kind::Socks5, route.socks5_port),
                    (Kind::Http, route.http_port),
                ]
                .into_iter()
                .filter(|(kind, port)| {
                    *port != 0
                        && entry
                            .and_then(|e| match kind {
                                Kind::Socks5 => e.socks.as_ref(),
                                Kind::Http => e.http.as_ref(),
                            })
                            .is_none()
                })
                .collect()
            };
            let mut failure = None;
            for (kind, port) in missing {
                match bind(port).await {
                    Ok(listener) => {
                        let task = tokio::spawn(gate::serve(listener, kind, upstream(name, kind)));
                        let mut held = self.held.lock().unwrap();
                        let entry = held.entry(name.clone()).or_default();
                        let slot = match kind {
                            Kind::Socks5 => &mut entry.socks,
                            Kind::Http => &mut entry.http,
                        };
                        *slot = Some(Bound { port, task });
                    }
                    Err(reason) => {
                        failure.get_or_insert(reason);
                    }
                }
            }
            let mut failed = self.failed.lock().unwrap();
            match failure {
                Some(reason) => {
                    if failed.insert(name.clone(), reason.clone()).as_ref() != Some(&reason) {
                        tracing::warn!(route = name, %reason, "egress route's gate port is not ours");
                    }
                }
                None => {
                    failed.remove(name);
                }
            }
        }
        self.failed
            .lock()
            .unwrap()
            .retain(|name, _| settings.routes.contains_key(name));
    }

    /// Why the route's gate ports are not all held, when they are not.
    pub fn failure(&self, route: &str) -> Option<String> {
        self.failed.lock().unwrap().get(route).cloned()
    }

    /// Whether the worker holds each of the route's gate ports, at the ports `socks5_port` and
    /// `http_port` (0: none) name, with its accepting task alive.
    pub fn listening(&self, route: &str, socks5_port: u16, http_port: u16) -> Listening {
        let held = self.held.lock().unwrap();
        let entry = held.get(route);
        let holds =
            |bound: Option<&Bound>, port: u16| bound.is_some_and(|b| b.port == port && b.alive());
        Listening {
            socks: holds(entry.and_then(|e| e.socks.as_ref()), socks5_port),
            http: (http_port != 0).then(|| holds(entry.and_then(|e| e.http.as_ref()), http_port)),
        }
    }
}

impl Listeners {
    /// Lets go of every route's gate ports, cutting what their gates forward. It waits for the
    /// gates' tasks it aborted until `until` at most.
    pub async fn shutdown(&self, until: tokio::time::Instant) {
        let held = std::mem::take(&mut *self.held.lock().unwrap());
        let tasks: Vec<JoinHandle<()>> = held.into_values().flat_map(Held::tasks).collect();
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = tokio::time::timeout_at(until, task).await;
        }
        self.failed.lock().unwrap().clear();
    }
}

impl Drop for Listeners {
    fn drop(&mut self) {
        for (_, entry) in self.held.get_mut().unwrap().drain() {
            for task in entry.tasks() {
                task.abort();
            }
        }
    }
}

async fn bind(port: u16) -> Result<TcpListener, String> {
    TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::AddrInUse => format!("port {port} is held by another process"),
            _ => format!("port {port} could not be bound: {error}"),
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::*;
    use crate::egress::config::RouteConfig;

    fn settings(routes: &[(&str, u16, u16)]) -> EgressConfig {
        EgressConfig {
            routes: routes
                .iter()
                .map(|(name, socks5_port, http_port)| {
                    let route = RouteConfig {
                        exit_nodes: vec!["home".into()],
                        socks5_port: *socks5_port,
                        http_port: *http_port,
                        ..RouteConfig::default()
                    };
                    (name.to_string(), route)
                })
                .collect::<BTreeMap<_, _>>(),
            ..EgressConfig::default()
        }
    }

    fn no_daemon(_: &str, _: Kind) -> Upstream {
        Arc::new(|| None)
    }

    /// A free port below the ephemeral range, so nothing else in this process is given it before
    /// the test takes it.
    fn free_port() -> u16 {
        static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
        let base = 20_000 + (std::process::id() % 500) as u16 * 20;
        loop {
            let port = base + NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 2_000;
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return port;
            }
        }
    }

    /// Holds `port`, waiting for it for five seconds at most: a process another test starts at
    /// that moment can keep a listener just closed for a while.
    async fn take(port: u16) -> std::net::TcpListener {
        for _ in 0..100 {
            if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", port)) {
                return listener;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("port {port} is never free");
    }

    /// Reconciles until the route `home` holds its ports, for five seconds at most, as the
    /// worker's passes do: a process another test starts at that moment can keep a port just let
    /// go of for a while.
    async fn held(listeners: &Listeners, settings: &EgressConfig) {
        for _ in 0..100 {
            listeners.reconcile(settings, no_daemon).await;
            if listeners.failure("home").is_none() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("{:?}", listeners.failure("home"));
    }

    #[tokio::test]
    async fn a_pass_cut_short_as_it_lets_go_of_ports_frees_them_all() {
        let (socks, http) = (free_port(), free_port());
        let listeners = Listeners::default();
        held(&listeners, &settings(&[("home", socks, http)])).await;

        // The route is gone, and the pass ends at its first wait, as at the worker's shutdown.
        let none = settings(&[]);
        let pass = listeners.reconcile(&none, no_daemon);
        assert!(futures_util::FutureExt::now_or_never(pass).is_none());
        drop((take(socks).await, take(http).await));
    }

    #[tokio::test]
    async fn a_defined_route_holds_its_ports_and_lets_go_when_they_change() {
        let (socks, http) = (free_port(), free_port());
        let listeners = Listeners::default();
        held(&listeners, &settings(&[("home", socks, http)])).await;
        assert_eq!(
            listeners.listening("home", socks, http),
            Listening {
                socks: true,
                http: Some(true)
            }
        );
        assert!(listeners.failure("home").is_none());
        assert!(
            std::net::TcpListener::bind(("127.0.0.1", socks)).is_err(),
            "the port is the worker's"
        );

        // The HTTP gate is taken away: its port is free again, the SOCKS5 one is still held.
        listeners
            .reconcile(&settings(&[("home", socks, 0)]), no_daemon)
            .await;
        assert_eq!(
            listeners.listening("home", socks, 0),
            Listening {
                socks: true,
                http: None
            }
        );
        drop(take(http).await);

        // The route goes: its ports are free.
        listeners.reconcile(&settings(&[]), no_daemon).await;
        assert!(!listeners.listening("home", socks, 0).socks);
        drop(take(socks).await);
    }

    #[tokio::test]
    async fn a_port_another_process_holds_is_reported_and_taken_once_free() {
        let port = free_port();
        let taken = take(port).await;
        let listeners = Listeners::default();
        listeners
            .reconcile(&settings(&[("home", port, 0)]), no_daemon)
            .await;
        assert_eq!(
            listeners.failure("home").as_deref(),
            Some(format!("port {port} is held by another process").as_str())
        );
        assert!(!listeners.listening("home", port, 0).socks);

        drop(taken);
        held(&listeners, &settings(&[("home", port, 0)])).await;
        assert!(listeners.failure("home").is_none());
        assert!(listeners.listening("home", port, 0).socks);
    }
}
