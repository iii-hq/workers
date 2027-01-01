//! A confined route: its daemon cannot open a TCP connection past its exit node, whatever state its
//! node is in.
//!
//! A userspace `tailscaled` dials straight from this machine when no peer has a route for an
//! address: while its exit node is gone, expired or no longer approved, while its node is signed
//! out, and before it knows its peers. The [gate](super::gate) closes on the daemon's report of
//! that, which can come after the first such connection. The confinement needs no report:
//!
//! - The kernel ([`kernel`], Linux's Landlock) lets the daemon, and whatever it starts, open TCP
//!   connections to one port only, and keeps this machine's list of name servers from it.
//! - On that port the worker serves a proxy ([`proxy`]) that leads to Tailscale's control server
//!   and the relays it names, for the daemon alone.
//! - The gate asks the daemon for nothing on that port ([`Only`]), nor for anything but TCP: the
//!   kernel's rule names a port and no address, and leaves UDP, which the exit nodes are reached
//!   by, alone.
//!
//! The confinement is on before the daemon's first instruction and cannot be taken off. Where the
//! kernel cannot do it, the route's daemon is not started.
//!
//! What it does not do: choose the exit node, which the route's settings name, or guard the
//! daemon's own SOCKS5 port. That has no password, as the route's has none. A program on this
//! machine that finds it can go past [`Only`], out through the exit node, and by UDP straight from
//! this machine, as it can without the daemon. The worker's own requests are no caller's either:
//! `egress::verify` fetches the check page once without the route, to compare.

mod kernel;
mod proxy;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use tokio::process::Command;
use tokio::sync::Notify;

use self::kernel::{Look, Witness};
use super::config::RouteConfig;
use super::gate::Gate;

/// How a proxy is named to a program. Where one is set, the daemon needs it to reach Tailscale, and
/// the confinement's proxy goes through no other.
const PROXY_VARIABLES: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];
/// What would lead the daemon around the confinement's proxy.
const AROUND: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// What the callers of a route may ask its daemon for.
#[derive(Clone, Default)]
pub struct Only {
    /// TCP alone, to these ports. Empty: any. `None`: the route takes whatever comes.
    ports: Option<Arc<[u16]>>,
    /// What confinement adds.
    confinement: Option<Held>,
}

/// What has to stand for a confined daemon to be asked for anything.
#[derive(Clone)]
struct Held {
    /// The port of the confinement's proxy, which nobody may ask for.
    proxy: u16,
    witness: Arc<Witness>,
    /// Why the daemon could look names up from this machine, once that was seen. It may remember
    /// what it read, so only another daemon under new rules makes up for it.
    gone: Arc<OnceLock<String>>,
    gate: Arc<Gate>,
    /// Wakes the passes, so that another daemon does not wait for the next one.
    wake: Arc<Notify>,
}

/// What a pass finds wrong with a confinement.
pub enum Trouble {
    /// Its daemon has to go.
    Broken(String),
    /// It cannot be told now. Nothing passes meanwhile, and the daemon stays.
    Unsure(String),
}

/// Where the daemon itself answers for the tailnet's names, on an address of its own. It asks other
/// name servers for that, over UDP and straight from this machine.
const NAMES: u16 = 53;

impl Only {
    /// What `route`'s settings allow, and its `confinement` once it has one.
    pub fn of(route: &RouteConfig, confinement: Option<&Confinement>) -> Self {
        Self {
            ports: (route.confined || !route.ports.is_empty()).then(|| route.ports.clone().into()),
            confinement: confinement.map(|confinement| confinement.held.clone()),
        }
    }

    /// Whether every request has to be read and found allowed.
    pub fn strict(&self) -> bool {
        self.ports.is_some()
    }

    /// Whether a connection to `port` may be asked for.
    pub fn allows(&self, port: u16) -> bool {
        let shut_out = |held: &Held| port == held.proxy || port == NAMES;
        !self.confinement.as_ref().is_some_and(shut_out)
            && self
                .ports
                .as_ref()
                .is_none_or(|ports| ports.is_empty() || ports.contains(&port))
    }

    /// Whether a name handed to the daemon now could still not be looked up from this machine. Asked
    /// right before each request, since the machine can change at any time: it takes a fraction of a
    /// millisecond. Where it could, the route's gate closes, for everybody and as for any other
    /// reason, and a pass starts another daemon at once. Where that cannot be told, only this request
    /// is refused.
    pub fn stands(&self) -> bool {
        let Some(held) = &self.confinement else {
            return true;
        };
        match held.witness.look() {
            Look::Holds => held.gone.get().is_none(),
            Look::Gone(reason) => {
                if held.gone.set(reason).is_ok() {
                    held.wake.notify_one();
                }
                held.gate.close();
                false
            }
            Look::Unsure(reason) => {
                tracing::warn!(%reason, "a confined route refused a request");
                false
            }
        }
    }
}

/// What holds one daemon: its proxy, and the kernel's rules until the daemon takes them on.
pub struct Confinement {
    proxy: proxy::Proxy,
    rules: Option<kernel::Rules>,
    held: Held,
}

impl Confinement {
    /// Prepares a confinement for the daemon that keeps its state and its socket in `dir`. `taken`
    /// are ports the route's callers may ask for, which the proxy stays off. `gate` closes when the
    /// proxy ends.
    pub async fn prepare(
        dir: PathBuf,
        taken: Vec<u16>,
        gate: Arc<Gate>,
        wake: Arc<Notify>,
    ) -> Result<Self, String> {
        if let Some(name) = PROXY_VARIABLES
            .iter()
            .find(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
        {
            return Err(format!(
                "a confined route reaches Tailscale through no other proxy: {name} is set in the worker's environment"
            ));
        }
        let proxy = proxy::Proxy::start(dir.join("tailscaled.sock"), &taken, gate.clone())
            .await
            .map_err(|error| format!("the route's confinement has no proxy: {error}"))?;
        let port = proxy.port();
        let (rules, witness, look) = super::blocking(move || {
            let (rules, witness) = kernel::Rules::new(port, &dir)?;
            let look = witness.look_closely();
            Ok::<_, String>((rules, witness, look))
        })
        .await??;
        if let Look::Gone(reason) | Look::Unsure(reason) = look {
            return Err(must_not(&reason));
        }
        Ok(Self {
            proxy,
            rules: Some(rules),
            held: Held {
                proxy: port,
                witness: Arc::new(witness),
                gone: Arc::default(),
                gate,
                wake,
            },
        })
    }

    /// Has the daemon that `command` starts take the confinement on before it runs.
    pub fn apply(&mut self, command: &mut Command) -> Result<(), String> {
        let rules = self
            .rules
            .take()
            .ok_or("the route's confinement is used up")?;
        for name in PROXY_VARIABLES.into_iter().chain(AROUND) {
            command.env_remove(name);
        }
        // What Go reads its own switches from: names are looked up by its own resolver, which the
        // rules hold, and not by the system's, which may ask another program.
        command.env("GODEBUG", "netdns=go");
        command.env("HTTPS_PROXY", self.proxy.url());
        command.env("HTTP_PROXY", self.proxy.url());
        rules.apply(command);
        Ok(())
    }

    /// What is wrong with the confinement now; `None`: nothing.
    pub async fn trouble(&self) -> Option<Trouble> {
        if !self.proxy.alive() {
            let reason = "the proxy of the route's confinement stopped".to_string();
            return Some(Trouble::Broken(reason));
        }
        if let Some(reason) = self.held.gone.get() {
            return Some(Trouble::Broken(must_not(reason)));
        }
        let witness = self.held.witness.clone();
        match super::blocking(move || witness.look_closely()).await {
            Ok(Look::Holds) => None,
            Ok(Look::Gone(reason)) => Some(Trouble::Broken(must_not(&reason))),
            Ok(Look::Unsure(reason)) => Some(Trouble::Unsure(must_not(&reason))),
            Err(reason) => Some(Trouble::Unsure(reason)),
        }
    }
}

fn must_not(reason: &str) -> String {
    format!("a confined route's node must not look names up from this machine: {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(confined: bool, ports: &[u16]) -> RouteConfig {
        RouteConfig {
            confined,
            ports: ports.to_vec(),
            ..RouteConfig::default()
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_confined_route_never_asks_for_the_proxys_port_or_for_names() {
        let dir = std::env::temp_dir();
        let confinement =
            match Confinement::prepare(dir, vec![443], Gate::new(), Arc::default()).await {
                Ok(confinement) => confinement,
                Err(reason) => {
                    let machines = [
                        "needs Linux",
                        "through no other proxy",
                        "listens on this machine, on",
                        "leads to a name server",
                    ];
                    assert!(machines.iter().any(|why| reason.contains(why)), "{reason}");
                    return eprintln!("skipped: {reason}");
                }
            };
        let proxy = confinement.held.proxy;
        let any = Only::of(&route(true, &[]), Some(&confinement));
        assert!(any.strict() && any.stands());
        assert!(any.allows(443) && any.allows(8443));
        assert!(!any.allows(proxy) && !any.allows(53));
        let one = Only::of(&route(true, &[443, 53, proxy]), Some(&confinement));
        assert!(one.allows(443));
        assert!(!one.allows(80) && !one.allows(proxy) && !one.allows(53));
        // Seen gone once, it stays so for this daemon, and a pass replaces it.
        confinement.held.gone.set("a test says so".into()).unwrap();
        assert!(!one.stands());
        assert!(matches!(
            confinement.trouble().await,
            Some(Trouble::Broken(_))
        ));
    }

    #[test]
    fn a_route_with_neither_takes_whatever_comes() {
        assert!(!Only::of(&route(false, &[]), None).strict());
        let ports = Only::of(&route(false, &[443]), None);
        assert!(ports.strict() && ports.allows(443) && !ports.allows(80));
    }
}
