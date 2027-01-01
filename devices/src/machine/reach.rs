//! The connection to a machine: made when it is needed, looked after while it is
//! there, and made again when it broke under a device of ours.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use tokio::sync::watch;
use url::Url;

use super::helper::{Helper, There};
use super::{Link, Machine};
use crate::hub::{Hub, Paths, away};
use crate::source::{Failure, PlatformThere, other};
use crate::ssh::{Broke, Tunnel, Why};

/// Nobody is kept waiting longer. The work goes on, as a first install can take
/// minutes.
const PATIENCE: Duration = Duration::from_secs(25);
const READY_WITHIN: Duration = Duration::from_secs(15);
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
/// A busy machine can miss one or two, and a new connection would cut off what
/// goes over this one.
const MISSES: u32 = 3;
/// Somebody else can take the port between the choice of it and `ssh`.
const TRIES: u32 = 3;
const LONGEST_REST: u32 = 30;
/// How often a machine that was taken out of the settings is asked to end its
/// helper: for an hour.
const FAREWELLS: u32 = 120;

impl Machine {
    /// The hub there, once it can be reached.
    pub(super) async fn hub(&self) -> Result<Hub, Failure> {
        if let Some(now) = self.now() {
            return now;
        }
        let Some(me) = self.me.upgrade() else {
            return Err(away());
        };
        let going = tokio::spawn(async move { me.reach(false).await });
        match tokio::time::timeout(PATIENCE, going).await {
            Ok(Ok(hub)) => hub,
            Ok(Err(_)) => Err(away()),
            Err(_) => Err(Failure::Unreachable(format!(
                "the machine '{}' is still being set up, which takes some minutes the first time; \
                 look again in a moment",
                self.name()
            ))),
        }
    }

    /// The hub, if it is connected; why not, if that was just tried.
    fn now(&self) -> Option<Result<Hub, Failure>> {
        let state = self.state();
        if let Some(link) = &state.link
            && !link.tunnel.is_over()
        {
            return Some(Ok(link.hub.clone()));
        }
        let (until, why) = state.resting.as_ref()?;
        (Instant::now() < *until).then(|| Err(why.clone()))
    }

    /// One at a time: whoever comes second finds what the first one made.
    async fn reach(&self, again: bool) -> Result<Hub, Failure> {
        let _alone = self.step.lock().await;
        match self.now() {
            Some(Err(_)) if again => {}
            Some(now) => return now,
            None => {}
        }
        self.state().link = None;
        let made = self.connect().await;
        let mut state = self.state();
        state.resting = match &made {
            Err(why @ Failure::Unreachable(_)) => {
                Some((Instant::now() + self.pace.again, why.clone()))
            }
            _ => None,
        };
        made
    }

    fn other_side(&self) -> There<'_> {
        let state = self.state();
        There {
            ssh: &self.ssh,
            name: state.name.clone(),
            owner: state.notes.owner.clone(),
        }
    }

    async fn connect(&self) -> Result<Hub, Failure> {
        let there = self.other_side();
        self.is_another().await?;
        if !self.state().probed {
            there.probe().await?;
            self.state().probed = true;
        }
        self.noted(|notes| notes.helper = true).map_err(other)?;
        let helper = there.start().await?;
        let mut tried = 0;
        let (tunnel, hub) = loop {
            tried += 1;
            match self.lead_to(&helper).await {
                Ok(both) => break both,
                Err(why) if tried >= TRIES => return Err(why),
                Err(_) => {}
            }
        };
        let mut state = self.state();
        state.links += 1;
        let (number, over) = (state.links, tunnel.watch());
        state.link = Some(Link {
            hub: hub.clone(),
            tunnel,
            number,
            platforms: helper.platforms,
        });
        drop(state);
        let looked = look(self.me.clone(), hub.clone(), over, number, self.pace.health);
        tokio::spawn(looked);
        Ok(hub)
    }

    async fn lead_to(&self, helper: &Helper) -> Result<(Tunnel, Hub), Failure> {
        let name = self.name();
        let tunnel = Tunnel::open(&self.ssh, helper.port).await;
        let tunnel = tunnel.map_err(|why| why.failure(&name))?;
        let address = Url::parse(&format!("http://127.0.0.1:{}", tunnel.port));
        let address = address.map_err(|_| away())?;
        let hub = Hub::new(address, helper.token.clone(), Paths::Hub).map_err(other)?;
        let mut over = tunnel.watch();
        let ready = async {
            while !hub.ready(ANSWERS_WITHIN).await {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::select! {
            () = ended(&mut over) => return Err(away()),
            ready = tokio::time::timeout(READY_WITHIN, ready) => ready.map_err(|_| away())?,
        }
        // The port is ours only while `ssh` holds it. Whoever took it since would
        // get the token.
        if tunnel.is_over() {
            return Err(away());
        }
        Ok((tunnel, hub))
    }

    /// This same machine's devices are in the list already. And ports its
    /// settings forward would be opened along with ours, some of them from there
    /// to here.
    async fn is_another(&self) -> Result<(), Failure> {
        let resolved = match self.ssh.resolved().await {
            Ok(resolved) => resolved,
            Err(Broke::Ssh(Why::NoProgram)) => return Err(Why::NoProgram.failure(&self.name())),
            // What isn't known can't be told to be harmless.
            Err(_) => {
                return Err(Failure::Unreachable(format!(
                    "this server's SSH settings for the machine '{}' can't be read; try `ssh -G` \
                     with its address on this server",
                    self.name()
                )));
            }
        };
        if resolved.is_here().await {
            return Err(other(super::SAME));
        }
        if resolved.forwards {
            return Err(other(format!(
                "this server's SSH settings forward ports for the machine '{}'; give it an alias \
                 without LocalForward, RemoteForward and DynamicForward",
                self.name()
            )));
        }
        Ok(())
    }

    /// What is there, without putting anything on it.
    pub async fn check(&self) -> Result<Vec<PlatformThere>, Failure> {
        self.is_another().await?;
        self.other_side().probe().await
    }

    /// The connection with this number is gone. It is made again while a device
    /// of ours is there; otherwise whoever needs it next makes it.
    fn lost(&self, number: u64) {
        let mut state = self.state();
        if state.link.as_ref().is_none_or(|link| link.number != number) {
            return;
        }
        state.link = None;
        if !state.notes.leases.is_empty() {
            tokio::spawn(come_back(self.me.clone(), self.pace.again));
        }
    }

    /// It was taken out of the settings, or its address changed: once nothing of
    /// ours is there any more, its helper is ended.
    pub fn retire(self: Arc<Self>) {
        self.state().retired = true;
        tokio::spawn(async move {
            let mut tried = 0;
            while tried < FAREWELLS && self.state().retired {
                let empty = self.state().notes.leases.is_empty();
                if empty {
                    tried += 1;
                    if self.leave().await.is_ok() {
                        return;
                    }
                }
                tokio::time::sleep(self.pace.look).await;
            }
        });
    }

    /// It is in the settings again.
    pub fn stay(&self) {
        self.state().retired = false;
    }

    async fn leave(&self) -> Result<(), Failure> {
        let _alone = self.step.lock().await;
        if !self.state().retired {
            return Ok(());
        }
        self.state().link = None;
        let started = self.state().notes.helper;
        if started {
            self.other_side().stop().await?;
        }
        let _ = std::fs::remove_file(&self.file);
        Ok(())
    }
}

async fn ended(over: &mut watch::Receiver<bool>) {
    let _ = over.wait_for(|over| *over).await;
}

/// Look whether a connection still leads somewhere: `ssh` can hold on to a
/// helper that died.
async fn look(
    machine: Weak<Machine>,
    hub: Hub,
    mut over: watch::Receiver<bool>,
    number: u64,
    every: Duration,
) {
    let mut misses = 0;
    while misses < MISSES {
        tokio::select! {
            () = ended(&mut over) => break,
            () = tokio::time::sleep(every) => {
                let answers = hub.ready(ANSWERS_WITHIN).await;
                misses = if answers { 0 } else { misses + 1 };
            }
        }
    }
    if let Some(machine) = machine.upgrade() {
        machine.lost(number);
    }
}

/// After 1, 2, 4 and up to 30 seconds. Keeps nothing alive while it waits.
async fn come_back(machine: Weak<Machine>, first: Duration) {
    let mut rest = 1;
    loop {
        tokio::time::sleep(first * rest).await;
        let Some(machine) = machine.upgrade() else {
            return;
        };
        let needed = !machine.state().notes.leases.is_empty();
        if !needed || machine.reach(true).await.is_ok() {
            return;
        }
        rest = (rest * 2).min(LONGEST_REST);
        let mut state = machine.state();
        if let Some((until, _)) = &mut state.resting {
            *until = Instant::now() + first * rest;
        }
    }
}
