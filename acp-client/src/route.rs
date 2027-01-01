//! A built-in can have a bridge to its own program. If it cannot start
//! or complete the handshake, try its ACP adapter.

use tokio::sync::mpsc::UnboundedReceiver;

use crate::config::Settings;
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::rpc::Inbound;
use crate::wire::Wire;

/// Which bridge to use and the program it starts. Tests can give the
/// same bridge a different executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direct {
    Codex(&'static str),
    Pi(&'static str),
    OpenCode(&'static str),
}

impl Direct {
    pub(crate) fn program(self) -> &'static str {
        match self {
            Self::Codex(program) | Self::Pi(program) | Self::OpenCode(program) => program,
        }
    }

    pub(crate) fn enabled(self, settings: &Settings) -> bool {
        match self {
            Self::Codex(_) => settings.codex_app_server,
            Self::Pi(_) => settings.pi_rpc,
            Self::OpenCode(_) => settings.opencode_server,
        }
    }

    /// Whether this bridge needs a steer function even on a v1 entry.
    pub(crate) fn steers(self) -> bool {
        !matches!(self, Self::Codex(_))
    }

    pub(crate) fn command_line(self) -> String {
        match self {
            Self::Codex(program) => format!("{program} app-server"),
            Self::Pi(program) => format!("{program} --mode rpc"),
            Self::OpenCode(program) => format!("{program} serve"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Route {
    /// The bridge to try first, until a fallback.
    pub(crate) direct: Option<Direct>,
    /// What to install, when the adapter isn't there.
    pub(crate) missing: Option<&'static str>,
    /// OpenCode was given rules, and what it asks goes to the person. Not told
    /// from its settings: they can hold a gateway's models alone.
    pub(crate) asks: bool,
}

impl Route {
    pub(crate) fn is_pi(&self) -> bool {
        matches!(self.direct, Some(Direct::Pi(_)))
    }

    /// Why nothing can be started: what to install.
    pub(crate) fn blocked(&self) -> Option<&'static str> {
        self.missing.filter(|_| self.direct.is_none())
    }

    /// Starts the bridge, or the agent of `spec`.
    pub(crate) fn spawn(
        &self,
        spec: &SpawnSpec,
    ) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
        self.spawn_at(spec, None)
    }

    /// A bridge may need the session at process start, before ACP resume.
    pub(crate) fn spawn_at(
        &self,
        spec: &SpawnSpec,
        resume: Option<&str>,
    ) -> Result<(AgentProcess, UnboundedReceiver<Inbound>), SpawnError> {
        let started = process::spawn_direct(spec, self.direct, resume, self.asks);
        if let (Some(program), Err(error)) = (self.direct, &started) {
            tracing::info!(
                program = program.program(),
                ?error,
                "the direct agent did not start"
            );
        }
        started
    }

    /// The version to offer: the bridges speak v2.
    pub(crate) fn offer(&self, adapter: Wire) -> Wire {
        self.direct.map_or(adapter, |_| Wire::V2)
    }

    /// True when the direct agent never got through the handshake.
    pub(crate) fn is_no_app_server(&self, agent: &AgentProcess) -> bool {
        let Some(direct) = self.direct else {
            return false;
        };
        if agent.rpc.wire() == Wire::V2 {
            return false;
        }
        let said = agent.stderr_tail(1);
        tracing::info!(program = direct.program(), %said, "the direct agent did not complete the handshake");
        true
    }

    /// The bridge can't do it: the adapter from here on. `Err` says what
    /// to install when that isn't there either.
    pub(crate) fn fall_back(&mut self) -> Result<(), &'static str> {
        self.direct = None;
        self.missing.map_or(Ok(()), Err)
    }
}
