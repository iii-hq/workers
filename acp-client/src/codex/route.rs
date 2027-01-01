//! Which program an agent's process runs: Codex's own app server while the
//! setting `codex_app_server` is on, else or when that can't do it the ACP
//! adapter, where there is one.

use tokio::sync::mpsc::UnboundedReceiver;

use super::bridge;
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::rpc::Inbound;
use crate::wire::Wire;

#[derive(Debug, Clone, Copy, Default)]
pub struct Route {
    /// The program of the app server, until it turned out not to do.
    pub(crate) direct: Option<&'static str>,
    /// What to install, when the adapter isn't there.
    pub(crate) missing: Option<&'static str>,
}

impl Route {
    /// Why nothing can be started: what to install.
    pub(crate) fn blocked(&self) -> Option<&'static str> {
        self.missing.filter(|_| self.direct.is_none())
    }

    /// Starts the app server, or the agent of `spec`.
    pub(crate) fn spawn(
        &self,
        spec: &SpawnSpec,
    ) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
        let options = bridge::Options {
            iii_url: spec.engine_url.map(str::to_string),
            ..Default::default()
        };
        self.spawn_with(spec, options)
    }

    pub(crate) fn spawn_with(
        &self,
        spec: &SpawnSpec,
        options: bridge::Options,
    ) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
        let started = process::spawn_direct(spec, self.direct, options);
        if let (Some(program), Err(error)) = (self.direct, &started) {
            tracing::info!(%program, ?error, "Codex's app server did not start");
        }
        started
    }

    /// The version to offer: the bridge to the app server speaks only v2.
    pub(crate) fn offer(&self, adapter: Wire) -> Wire {
        self.direct.map_or(adapter, |_| Wire::V2)
    }

    /// True when `agent` never got through the handshake: a Codex too old for
    /// its app server, or no Codex at all.
    pub(crate) fn is_no_app_server(&self, agent: &AgentProcess) -> bool {
        let not = self.direct.is_some() && agent.rpc.wire() != Wire::V2;
        if not {
            let said = agent.stderr_tail(1);
            tracing::info!(%said, "this Codex can't be used through its app server");
        }
        not
    }

    /// The app server can't do it: the adapter from here on. `Err` says what
    /// to install when that isn't there either.
    pub(crate) fn fall_back(&mut self) -> Result<(), &'static str> {
        self.direct = None;
        self.missing.map_or(Ok(()), Err)
    }
}
