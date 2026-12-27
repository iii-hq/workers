//! How an http session starts. A server that answers `server/discover` is
//! spoken to in MCP 2026-07-28, where every request says that this client
//! shows forms; every other server gets the `initialize` it always got.
use rmcp::model::{
    ElicitationCapability, ErrorCode, FormElicitationCapability, ServerNotification,
    SubscriptionFilter,
};
use rmcp::service::{ClientLifecycleMode, ClientServiceExt};
use tokio::time::error::Elapsed;

use super::{
    Backoff, ClientInitializeError, Duration, Error, HttpError, IntoTransport, ListChanged, Peer,
    ProtocolVersion, RoleClient, Server, ServiceError, Session, init_chain, mpsc, oneshot, sleep,
    timeout, unauthorized, uncached,
};

/// What the last probe of a server learned, for the next connect.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum Discovers {
    #[default]
    Unknown,
    /// It answers `server/discover`.
    Yes,
    /// It answered with something this client cannot read, which was logged.
    Unread,
    /// It kept the probe waiting, and took an `initialize`: it is not made
    /// to wait again.
    Silent,
    /// It kept the probe waiting and then refused the `initialize`, as a
    /// 2026-07-28 server does, or it answered a probe before it was connected
    /// afresh: the next probe gets the whole handshake time.
    Slow,
}

/// Whether the server itself refused a handshake, as against a request that
/// failed on the way.
fn refused(e: &ClientInitializeError) -> bool {
    matches!(
        e,
        ClientInitializeError::JsonRpcError(_)
            | ClientInitializeError::NoCompatibleProtocolVersion { .. }
            | ClientInitializeError::ExpectedInitResult(_)
    )
}

/// Whether the server says that it does not speak this version. An internal
/// error says nothing of the kind.
fn not_spoken(e: &ClientInitializeError) -> bool {
    let internal = matches!(e, ClientInitializeError::JsonRpcError(e)
        if e.code == ErrorCode::INTERNAL_ERROR);
    refused(e) && !internal
}

/// Whether an `initialize` met a plain HTTP refusal that no credential, rate
/// limit or outage explains.
fn turned_down(e: &ClientInitializeError) -> bool {
    let status = match init_chain(e)
        .first()
        .and_then(|x| x.downcast_ref::<HttpError>())
    {
        Some(HttpError::HttpStatus(s)) => Some(s.status),
        Some(HttpError::UnexpectedServerResponse(t)) => t
            .strip_prefix("HTTP ")
            .and_then(|t| t.get(..3))
            .and_then(|code| code.parse().ok()),
        _ => None,
    };
    status.is_some_and(|s: u16| (400..500).contains(&s) && ![401, 403, 408, 429].contains(&s))
}

impl Server {
    /// One session within `limit`, on the transports `open` makes. The probe
    /// is one request on a transport of its own, so `initialize` finds the
    /// server as it would without it, and what `initialize` answers decides
    /// the state. Only for a server that answered the probe before is its
    /// failure the session's: an outage must not cost the entry its forms.
    /// And a server that wants a sign-in for the probe and then refuses the
    /// `initialize` is one of 2026-07-28 that nobody signed in to yet.
    pub(super) async fn start_http<T, E, A>(
        &self,
        open: impl Fn() -> T,
        limit: Duration,
    ) -> Result<Result<Session, ClientInitializeError>, Elapsed>
    where
        T: IntoTransport<RoleClient, E, A>,
        E: Error + Send + Sync + 'static,
    {
        *self.listed.lock().unwrap() = None;
        let known = *self.discovers.lock().unwrap();
        let mut challenge = None;
        if known != Discovers::Silent {
            let patience = match known {
                Discovers::Unknown => self.timings.discover.min(limit),
                _ => limit,
            };
            let probed = self.discover(open(), patience).await;
            let modern = *self.discovers.lock().unwrap() == Discovers::Yes;
            let learned = match probed {
                Ok(Ok(session)) => return Ok(Ok(session)),
                Ok(Err(e)) if modern && !not_spoken(&e) => return Ok(Err(e)),
                Err(late) if modern => return Err(late),
                Ok(Err(ClientInitializeError::ExpectedInitResult(_))) => {
                    if known != Discovers::Unread {
                        tracing::warn!(
                            "`{}` answered server/discover with something this client cannot read; it gets an initialize instead",
                            self.name
                        );
                    }
                    Discovers::Unread
                }
                Ok(Err(e)) => {
                    challenge = unauthorized(&e).then_some(e);
                    Discovers::Unknown
                }
                Err(_) => Discovers::Silent,
            };
            *self.discovers.lock().unwrap() = learned;
        }
        let served = timeout(limit, self.handshake(open())).await;
        let mut discovers = self.discovers.lock().unwrap();
        if *discovers == Discovers::Silent {
            *discovers = match &served {
                Ok(Ok(_)) => Discovers::Silent,
                Ok(Err(e)) if refused(e) || turned_down(e) => Discovers::Slow,
                _ => Discovers::Unknown,
            };
        }
        drop(discovers);
        match (served, challenge) {
            (Ok(Err(e)), Some(challenge)) if not_spoken(&e) || turned_down(&e) => {
                Ok(Err(challenge))
            }
            (served, _) => served,
        }
    }

    /// `server/discover` within `patience`, then the tools: a server may
    /// answer the first to anyone, and its 401 is then the handshake's.
    async fn discover<T, E, A>(
        &self,
        transport: T,
        patience: Duration,
    ) -> Result<Result<Session, ClientInitializeError>, Elapsed>
    where
        T: IntoTransport<RoleClient, E, A>,
        E: Error + Send + Sync + 'static,
    {
        let mut notifier = self.notifier();
        let forms = ElicitationCapability::new().with_form(FormElicitationCapability::new());
        notifier.info.capabilities.elicitation = Some(forms);
        let lifecycle = ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        };
        let served = timeout(
            patience,
            notifier.serve_with_lifecycle(transport, lifecycle),
        );
        let session = match served.await? {
            Ok(session) => uncached(session).await,
            Err(e) => return Ok(Err(e)),
        };
        *self.discovers.lock().unwrap() = Discovers::Yes;
        // Before the tools are listed, so that no change falls in between. A
        // server slow to take the subscription holds the connect up no longer
        // than one slow to answer the probe.
        let _ = timeout(self.timings.discover, self.follow_lists(session.peer())).await;
        match timeout(self.timings.list, session.peer().list_all_tools()).await {
            Ok(Ok(tools)) => *self.listed.lock().unwrap() = Some(tools),
            Ok(Err(ServiceError::TransportSend(error))) => {
                let error = ClientInitializeError::TransportError {
                    error,
                    context: "list tools".into(),
                };
                if unauthorized(&error) {
                    return Ok(Err(error));
                }
            }
            // The connect lists again, and reports what comes of it.
            _ => {}
        }
        Ok(Ok(session))
    }

    /// Asks for the list changes the server advertises: without a session it
    /// has no stream to send them on. Returns once it took the subscription
    /// or refused it.
    async fn follow_lists(&self, peer: &Peer<RoleClient>) {
        let Some(info) = peer.peer_info() else {
            return;
        };
        let caps = &info.capabilities;
        let mut filter = SubscriptionFilter::new();
        filter.tools_list_changed = caps.tools.as_ref().and_then(|c| c.list_changed);
        filter.prompts_list_changed = caps.prompts.as_ref().and_then(|c| c.list_changed);
        filter.resources_list_changed = caps.resources.as_ref().and_then(|c| c.list_changed);
        let asked = [
            filter.tools_list_changed,
            filter.prompts_list_changed,
            filter.resources_list_changed,
        ];
        if asked.contains(&Some(true)) {
            let backoff = Backoff::new(self.timings.backoff_min, self.timings.backoff_max);
            let (asking, answered) = oneshot::channel();
            let (peer, notes) = (peer.clone(), self.notes.clone());
            tokio::spawn(follow(peer, filter, notes, backoff, asking));
            let _ = answered.await;
        }
    }
}

/// Hands on list changes until the session closes or the server refuses.
/// `asking` is dropped at the first answer.
async fn follow(
    peer: Peer<RoleClient>,
    filter: SubscriptionFilter,
    notes: mpsc::UnboundedSender<ListChanged>,
    mut backoff: Backoff,
    asking: oneshot::Sender<()>,
) {
    let mut asking = Some(asking);
    while !peer.is_transport_closed() {
        let taken = peer.listen(filter.clone()).await;
        drop(asking.take());
        match taken {
            Ok(mut changes) => {
                while let Ok(Some(change)) = changes.next().await {
                    backoff.reset();
                    let changed = match change {
                        ServerNotification::ToolListChangedNotification(_) => ListChanged::Tools,
                        ServerNotification::PromptListChangedNotification(_) => {
                            ListChanged::Prompts
                        }
                        ServerNotification::ResourceListChangedNotification(_) => {
                            ListChanged::Resources
                        }
                        _ => continue,
                    };
                    let _ = notes.send(changed);
                }
            }
            Err(ServiceError::McpError(_) | ServiceError::UnexpectedResponse) => return,
            Err(_) => {}
        }
        sleep(backoff.next()).await;
    }
}
