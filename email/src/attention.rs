//! E-mail as an attention channel (company view §1.7): "needs you" goes to the
//! person's address, and their reply comes back through the account's inbox.
//!
//! The control plane decides when to deliver and what goes (a closed
//! [`ChannelItem`]). This worker only transports:
//!
//! * The channel sends to the address of the account it is configured with: the
//!   worker says so with `control-plane::channels::pair` at start and whenever
//!   the configuration changes ([`Attention::announce`]). Once it sends somewhere
//!   only the person changes it, in the Console (D-81): a changed configuration
//!   asks them ([`Attention::connect`]).
//! * A delivery is a mail to that address whose `Message-ID` is
//!   `<{item_ref}.iii@{domain of the account}>`: the random `item_ref` is the
//!   token.
//! * Only the address it sends to answers, an old mail too. An answer is a reply to a delivery (`In-Reply-To` names
//!   the item) whose first text line is `approve` or `deny` (an approval) or an
//!   option letter or free text (a question). `sender.verified` is true when the
//!   account provider's own `Authentication-Results` says `dkim=pass` aligned
//!   with the `From` domain; it is information only.
//!
//! Everything arrives through `email::on-new-mail`'s own dispatch ([`Attention::on_mail`]);
//! nothing polls. Mail that is not a reply to a delivery is ignored.

use async_trait::async_trait;
use iii_activity::channel::{
    self, ChannelAction, ChannelItem, ChannelManifest, ChannelReply, ConnectRequest,
    ConnectResponse, DeliverRequest, DeliverResponse, PairRequest, PairResponse, PairSender,
    PairedBy, ReplyInput, ReplyResponse, ReplySender, StatusRequest, StatusResponse,
    WithdrawRequest, WithdrawResponse, unknown_destination,
};
use iii_sdk::{IIIClient, errors::Error};
use lettre::message::Mailbox;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::config::{AccountConfig, Provider, WorkerConfig};
use crate::configuration::ConfigCell;
use crate::events::Event;
use crate::events::auth::domain_of;
use crate::handlers::send::{SendReq, send_mail};

/// The channel id: equal to the worker's function prefix.
pub const CHANNEL: &str = "email";
/// How many deliveries and outcomes the worker remembers.
const REMEMBERED: usize = 256;
/// Where an item that went to another address was resolved: nowhere yet.
const MOVED: &str = "moved";
/// The longest question text sent, in characters.
const QUESTION_CHARS: usize = 2000;

/// One mail the worker sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutMail {
    pub to: String,
    pub cc: Vec<String>,
    pub subject: String,
    pub text: String,
    /// The `Message-ID`, without brackets.
    pub message_id: Option<String>,
    /// The `Message-ID` this one answers, without brackets.
    pub in_reply_to: Option<String>,
    /// The `Message-ID`s of the conversation, without brackets, oldest first.
    pub references: Vec<String>,
}

/// What the channel needs from outside: a mail out, and the control plane.
#[async_trait]
pub trait Transport: Send + Sync {
    async fn send(&self, account: &str, mail: OutMail) -> Result<(), Error>;
    async fn pair(&self, request: PairRequest) -> Result<PairResponse, Error>;
    async fn reply(&self, request: ChannelReply) -> Result<ReplyResponse, Error>;
}

/// The real transport: `email::send`'s own path, and the control plane's functions.
pub struct EngineTransport {
    iii: Arc<IIIClient>,
    cell: ConfigCell,
}

impl EngineTransport {
    pub fn new(iii: Arc<IIIClient>, cell: ConfigCell) -> Self {
        Self { iii, cell }
    }
}

#[async_trait]
impl Transport for EngineTransport {
    async fn send(&self, account: &str, mail: OutMail) -> Result<(), Error> {
        let cfg = self.cell.read().await.clone();
        let mut req: SendReq = serde_json::from_value(serde_json::json!({
            "account": account,
            "to": [mail.to],
            "cc": mail.cc,
            "subject": mail.subject,
            "text": mail.text,
        }))
        .map_err(|e| Error::Serde(e.to_string()))?;
        req.message_id = mail.message_id.map(|id| format!("<{id}>"));
        req.in_reply_to = mail.in_reply_to.map(|id| format!("<{id}>"));
        req.references = mail.references.iter().map(|id| format!("<{id}>")).collect();
        send_mail(&self.iii, &cfg, &req).await.map(|_| ())
    }

    async fn pair(&self, request: PairRequest) -> Result<PairResponse, Error> {
        channel::pair(&self.iii, &request).await
    }

    async fn reply(&self, request: ChannelReply) -> Result<ReplyResponse, Error> {
        channel::reply(&self.iii, &request).await
    }
}

/// The account the channel uses: the first (by name) that reads over IMAP and
/// sends over SMTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelAccount {
    pub name: String,
    /// The domain of the account's `from` address, lower-cased.
    pub domain: String,
    /// The address mail is sent from.
    pub address: String,
    /// The display name of `from` ("Ada" in `Ada <ada@acme.dev>`).
    pub display_name: Option<String>,
}

pub fn channel_account(cfg: &WorkerConfig) -> Option<ChannelAccount> {
    cfg.accounts
        .iter()
        .find_map(|(name, account)| mail_account(name, account))
}

/// `account` as the channel sees it, when it reads over IMAP and sends over SMTP.
pub fn mail_account(name: &str, account: &AccountConfig) -> Option<ChannelAccount> {
    if account.provider != Provider::Imap || account.imap.is_none() || account.smtp.is_none() {
        return None;
    }
    let mailbox: Mailbox = account.from.parse().ok()?;
    Some(ChannelAccount {
        name: name.to_owned(),
        domain: domain_of(mailbox.email.as_ref())?,
        address: mailbox.email.to_string(),
        display_name: mailbox.name.filter(|name| !name.trim().is_empty()),
    })
}

/// What the worker keeps of a delivery, to read the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Delivery {
    kind: String,
    /// How many lettered options the mail lists.
    options: usize,
}

/// A bounded map that forgets the oldest entry first.
struct Ledger<T> {
    order: VecDeque<String>,
    map: HashMap<String, T>,
}

impl<T> Ledger<T> {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            map: HashMap::new(),
        }
    }

    fn insert(&mut self, key: String, value: T) {
        if self.map.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > REMEMBERED {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
    }

    fn get(&self, key: &str) -> Option<&T> {
        self.map.get(key)
    }
}

struct State {
    deliveries: Ledger<Delivery>,
    resolved: Ledger<String>,
}

pub struct Attention {
    cell: ConfigCell,
    transport: Arc<dyn Transport>,
    state: Mutex<State>,
    /// Whether the control plane took where the channel sends.
    linked: tokio::sync::watch::Sender<bool>,
    /// The address the channel sends to, as the control plane knows it.
    sends_to: Mutex<Option<String>>,
    /// Account -> since when none of its mail is missing.
    read: Mutex<HashMap<String, i64>>,
}

/// Registers the channel with the engine (`email::attention::deliver` and
/// `withdraw`, both only for the control plane) and returns the handle the
/// new-mail dispatch feeds.
pub fn register(iii: &Arc<IIIClient>, cell: &ConfigCell) -> Arc<Attention> {
    let attention = Arc::new(Attention::new(
        cell.clone(),
        Arc::new(EngineTransport::new(iii.clone(), cell.clone())),
    ));
    let mut manifest = ChannelManifest::new(CHANNEL, "E-mail", "config");
    manifest.inbound = Some(crate::inbound::inbound_manifest());
    manifest.status = Some("email::attention::status".into());
    manifest.connect = Some("email::attention::connect".into());
    let (for_deliver, for_withdraw) = (attention.clone(), attention.clone());
    channel::register(
        iii,
        &manifest,
        move |request| {
            let attention = for_deliver.clone();
            async move { attention.deliver(request).await }
        },
        move |request| {
            let attention = for_withdraw.clone();
            async move { attention.withdraw(request) }
        },
    );
    let for_status = attention.clone();
    channel::register_status(iii, &manifest, move |request| {
        let attention = for_status.clone();
        async move { attention.status(request).await }
    });
    let for_connect = attention.clone();
    channel::register_connect(iii, &manifest, move |request| {
        let attention = for_connect.clone();
        async move { attention.connect(request).await }
    });
    attention
}

impl Attention {
    pub fn new(cell: ConfigCell, transport: Arc<dyn Transport>) -> Self {
        Self {
            cell,
            transport,
            state: Mutex::new(State {
                deliveries: Ledger::new(),
                resolved: Ledger::new(),
            }),
            linked: tokio::sync::watch::Sender::new(false),
            sends_to: Mutex::default(),
            read: Mutex::default(),
        }
    }

    pub fn inbox_read(&self, account: &str, since: Option<i64>) {
        let mut read = self.read.lock().unwrap_or_else(|e| e.into_inner());
        match since {
            Some(since) => read.insert(account.to_owned(), since),
            None => read.remove(account),
        };
    }

    /// Since when no mail of any account is missing; `None` while one is behind.
    fn read_since(&self, cfg: &WorkerConfig) -> Option<i64> {
        let read = self.read.lock().unwrap_or_else(|e| e.into_inner());
        let mut accounts = cfg
            .accounts
            .iter()
            .filter(|(name, account)| mail_account(name, account).is_some());
        accounts.try_fold(0, |latest, (name, _)| Some(latest.max(*read.get(name)?)))
    }

    /// Ends when the control plane took where the channel sends.
    pub async fn linked(&self) {
        let _ = self.linked.subscribe().wait_for(|linked| *linked).await;
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `email::attention::status`: ready when an account can both send and read.
    pub async fn status(&self, _request: StatusRequest) -> Result<StatusResponse, Error> {
        let cfg = self.cell.read().await.clone();
        let account = channel_account(&cfg);
        Ok(StatusResponse {
            ready: account.is_some(),
            person: account.as_ref().and_then(|a| a.display_name.clone()),
            account: account.map(|a| a.address),
            window: None,
            read_since: self.read_since(&cfg),
        })
    }

    /// `email::attention::deliver`.
    pub async fn deliver(&self, request: DeliverRequest) -> Result<DeliverResponse, Error> {
        let cfg = self.cell.read().await.clone();
        let Some(account) = channel_account(&cfg) else {
            return Ok(not_delivered("no_account"));
        };
        let item = &request.item;
        if !is_token(&item.item_ref) {
            return Ok(not_delivered("bad_item"));
        }
        let to = request.to.sender_id.trim().to_ascii_lowercase();
        if !is_address(&to) {
            return Ok(not_delivered("bad_address"));
        }
        self.state().deliveries.insert(
            item.item_ref.clone(),
            Delivery {
                kind: item.kind.clone(),
                options: item.question.as_ref().map_or(0, |q| q.options.len()),
            },
        );
        let mail = OutMail {
            to,
            cc: Vec::new(),
            subject: subject_of(item),
            text: body_of(item),
            message_id: Some(message_id(&item.item_ref, &account.domain)),
            in_reply_to: None,
            references: Vec::new(),
        };
        match self.transport.send(&account.name, mail).await {
            Ok(()) => Ok(DeliverResponse {
                delivered: true,
                reason: None,
            }),
            Err(error) => {
                tracing::warn!(error = %error, "email attention delivery failed");
                Ok(not_delivered("send_failed"))
            }
        }
    }

    /// `email::attention::withdraw`: an e-mail cannot be taken back and a closing
    /// mail would be noise, so nothing is sent (a person who answered by mail
    /// already got "Your answer was applied."). A later reply is told where the
    /// item was resolved.
    pub fn withdraw(&self, request: WithdrawRequest) -> Result<WithdrawResponse, Error> {
        let place = match request.outcome.as_str() {
            "moved" => MOVED.into(),
            _ => request.resolved_in,
        };
        self.state().resolved.insert(request.item_ref, place);
        Ok(WithdrawResponse {})
    }

    /// Called for every message the account's inbox receives.
    /// `Err` when the control plane is not there: the answer is still to be given.
    pub async fn on_mail(&self, event: &Event) -> Result<(), Error> {
        let cfg = self.cell.read().await.clone();
        let Some(account) = channel_account(&cfg) else {
            return Ok(());
        };
        if event.account != account.name {
            return Ok(());
        }
        // What lands in the sent folder is the person's own mail: the inbound
        // report reads it, not the answers to deliveries.
        let sent = cfg.accounts[&account.name]
            .imap
            .as_ref()
            .and_then(|imap| imap.sent_folder.as_deref());
        if sent == Some(event.folder.as_str()) {
            return Ok(());
        }
        let Some(from) = event.from.as_deref().map(|f| f.trim().to_ascii_lowercase()) else {
            return Ok(());
        };
        if !is_address(&from) {
            return Ok(());
        }
        let proven = event.authentication.is_aligned_pass();
        if let Some(item_ref) = event
            .in_reply_to
            .iter()
            .find_map(|id| delivery_item_ref(id, &account.domain))
        {
            self.answer(&account, event, &from, &item_ref, proven)
                .await?;
        }
        Ok(())
    }

    fn sends_to(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.sends_to.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `email::attention::connect`: the person's Connect says the configured
    /// address, or they say another one (`sends_to`).
    pub async fn connect(&self, request: ConnectRequest) -> Result<ConnectResponse, Error> {
        if !request.connected {
            *self.sends_to() = None;
            return Ok(ConnectResponse::default());
        }
        let Some(to) = request.sends_to else {
            self.announce(PairedBy::Request).await;
            return Ok(ConnectResponse::default());
        };
        let to = match request.check {
            true => to.trim().to_ascii_lowercase(),
            false => to,
        };
        if request.check && !is_address(&to) {
            return Err(unknown_destination(
                "That is not one e-mail address. Write it like ana@example.com.",
            ));
        }
        let known = self.sends_to().clone();
        let place = match known.filter(|known| known.eq_ignore_ascii_case(&to)) {
            Some(known) => known,
            None => {
                if let Some(machine) = &request.machine_name {
                    let said = self.say_linked(&to, machine).await;
                    // It says whether mail goes there at all.
                    if request.check {
                        said?;
                    }
                }
                to
            }
        };
        *self.sends_to() = Some(place.clone());
        Ok(ConnectResponse {
            sends_to: Some(PairSender {
                id: place,
                label: None,
            }),
        })
    }

    async fn say_linked(&self, to: &str, machine: &str) -> Result<(), Error> {
        let cfg = self.cell.read().await.clone();
        let account = channel_account(&cfg).ok_or_else(|| {
            unknown_destination("No account sends and reads mail. Set one up in the e-mail worker.")
        })?;
        let machine = printable(machine, 80);
        let mail = OutMail {
            to: to.to_owned(),
            cc: Vec::new(),
            subject: format!("Linked to {machine}"),
            text: format!("Linked to {machine}. What needs you there will arrive at this address."),
            message_id: None,
            in_reply_to: None,
            references: Vec::new(),
        };
        self.transport
            .send(&account.name, mail)
            .await
            .map_err(|error| {
                tracing::warn!(error = %error, "the new address got no mail");
                unknown_destination(
                    "No mail could be sent there. Check the address, then try again.",
                )
            })
    }

    /// Says where the channel could send: the configured account's address. Called
    /// at start and whenever the configuration changes. Where it already sends
    /// stays, until the person accepts the new one.
    /// Returns false when the control plane did not take it, so the caller may try again.
    pub async fn announce(&self, by: PairedBy) -> bool {
        let cfg = self.cell.read().await.clone();
        let Some(account) = channel_account(&cfg) else {
            return true;
        };
        let address = account.address.clone();
        let request = PairRequest {
            channel: CHANNEL.into(),
            sender: PairSender {
                id: address.clone(),
                label: Some(match account.display_name {
                    Some(name) => format!("{name} ({})", account.address),
                    None => account.address,
                }),
            },
            by: Some(by),
            text: None,
        };
        match self.transport.pair(request).await {
            Ok(answer) => {
                let sends_to = answer.sends_to.or(answer.paired.then_some(address));
                self.linked.send_replace(sends_to.is_some());
                *self.sends_to() = sends_to;
                true
            }
            Err(error) => {
                tracing::warn!(error = %error, "channels::pair failed");
                false
            }
        }
    }

    async fn answer(
        &self,
        account: &ChannelAccount,
        event: &Event,
        from: &str,
        item_ref: &str,
        proven: bool,
    ) -> Result<(), Error> {
        let (resolved, delivery) = {
            let state = self.state();
            (
                state.resolved.get(item_ref).cloned(),
                state.deliveries.get(item_ref).cloned(),
            )
        };
        // The case of an address says nothing; the control plane compares letter by letter.
        let known = self.sends_to().clone();
        let elsewhere = known
            .as_ref()
            .is_some_and(|known| !known.eq_ignore_ascii_case(from));
        let given_in = known.filter(|_| !elsewhere);
        if let Some(place) = resolved {
            // No place: nobody answered it, it closed on its own.
            let text = if place == MOVED || elsewhere {
                channel::CANNOT_ANSWER.to_owned()
            } else if place.trim().is_empty() {
                "This was already closed.".to_owned()
            } else {
                format!("This was already resolved in {}.", place_name(&place))
            };
            self.tell(account, event, from, &text).await;
            return Ok(());
        }
        let line = first_line(&event.body_head);
        let Some((action_id, input)) = parse_answer(&line, delivery.as_ref()) else {
            let text = "Write approve or deny, or your answer, on the first line of the reply.";
            self.tell(account, event, from, text).await;
            return Ok(());
        };
        let reply = ChannelReply {
            channel: CHANNEL.into(),
            item_ref: item_ref.to_owned(),
            action_id,
            input,
            sender: ReplySender {
                id: from.to_owned(),
                verified: proven,
                label: Some(from.to_owned()),
            },
            given_in: Some(given_in.unwrap_or_else(|| from.to_owned())),
        };
        let text = match self.transport.reply(reply).await {
            Ok(answer) if answer.result == "applied" => "Your answer was applied.",
            Ok(answer) => match channel::decided_before(answer.standing.as_deref())
                .or_else(|| refusal_text(answer.reason.as_deref()))
            {
                Some(text) => text,
                // Another machine's item: no mail back.
                None => {
                    tracing::debug!(
                        "channels::reply: the item is another machine's; staying silent"
                    );
                    return Ok(());
                }
            },
            Err(error) if channel::unreachable(&error) => return Err(error),
            Err(error) => {
                tracing::warn!(error = %error, "channels::reply failed");
                "That could not be applied. Try again."
            }
        };
        self.tell(account, event, from, text).await;
        Ok(())
    }

    /// A short answer to whoever replied.
    async fn tell(&self, account: &ChannelAccount, event: &Event, to: &str, text: &str) {
        let subject = match event.subject.as_deref() {
            Some(s) if !s.trim().is_empty() => format!("Re: {}", printable(s, 120)),
            _ => "iii".to_owned(),
        };
        let mail = OutMail {
            to: to.to_owned(),
            cc: Vec::new(),
            subject,
            text: text.to_owned(),
            message_id: None,
            in_reply_to: event
                .message_id
                .as_deref()
                .map(|id| id.trim_matches(['<', '>']).to_owned())
                .filter(|id| !id.is_empty()),
            references: Vec::new(),
        };
        if let Err(error) = self.transport.send(&account.name, mail).await {
            tracing::warn!(error = %error, "email attention answer was not sent");
        }
    }
}

/// Neither that the answer counted nor that it did not. Mail does not change
/// once it is sent, so another answer is what tells.
const MAYBE_APPLIED: &str = "The machine did not respond in time: your answer may or may not have counted. Answer again to be sure.";

/// What a refusal says, without naming the item.
/// `None` for an `unknown_item`: it is another machine's, nobody here answers it.
fn refusal_text(reason: Option<&str>) -> Option<&'static str> {
    Some(match reason {
        Some("unknown_item") => return None,
        Some("not_destination") => channel::CANNOT_ANSWER,
        Some("item_closed") => "This was already resolved.",
        Some("invalid_input") | Some("action_not_allowed") => {
            "That answer does not fit this item. Nothing was changed."
        }
        Some(channel::NO_ANSWER) => MAYBE_APPLIED,
        _ => "That could not be applied. Try again.",
    })
}

fn not_delivered(reason: &str) -> DeliverResponse {
    DeliverResponse {
        delivered: false,
        reason: Some(reason.into()),
    }
}

/// The `Message-ID` of a delivery, without brackets.
pub fn message_id(item_ref: &str, domain: &str) -> String {
    format!("{item_ref}.iii@{domain}")
}

/// The `item_ref` of a `Message-ID` this worker made for `domain`.
pub fn delivery_item_ref(id: &str, domain: &str) -> Option<String> {
    let (local, id_domain) = id.trim().rsplit_once('@')?;
    if !id_domain.eq_ignore_ascii_case(domain) {
        return None;
    }
    let item_ref = local.strip_suffix(".iii")?;
    is_token(item_ref).then(|| item_ref.to_owned())
}

pub(crate) fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub(crate) fn is_address(text: &str) -> bool {
    text.len() <= 254
        && text.matches('@').count() == 1
        && !text.starts_with('@')
        && !text.ends_with('@')
        && text.chars().all(|c| !c.is_whitespace() && !c.is_control())
        && !text.contains(['<', '>', ',', ';'])
}

/// One line of printable text: control characters and line breaks become spaces.
pub(crate) fn printable(text: &str, limit: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    flat.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

fn place_name(place: &str) -> String {
    match place {
        "console" => "the Console".into(),
        "iii_cloud" => "iii cloud".into(),
        other => {
            let name = printable(other, 32);
            if name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_')
            {
                name.replace('_', " ")
            } else {
                "another place".into()
            }
        }
    }
}

fn phrase(kind: &str) -> &'static str {
    match kind {
        "approval" => "asks for your approval",
        "question" => "has a question",
        "action_required" => "needs your action",
        "failure" => "failed",
        "orphan" => "stopped reporting",
        "terminal_wait" => "is waiting for you",
        "test" => "sent a test",
        _ => "needs you",
    }
}

fn letter(n: usize) -> char {
    (b'A' + (n % 26) as u8) as char
}

fn subject_of(item: &ChannelItem) -> String {
    let place = match item.project.as_deref() {
        Some(project) => format!("{} / {}", item.machine, project),
        None => item.machine.clone(),
    };
    printable(
        &format!("{place}: {} {}", item.who, phrase(&item.kind)),
        150,
    )
}

const NOTHING: &str = "There is nothing to answer here. Open iii on that machine to see it.";

fn body_of(item: &ChannelItem) -> String {
    let mut lines = vec![match &item.asks {
        Some(asks) => format!("Approval needed: {}.", printable(&asks.title, 200)),
        None => format!("{} {}.", printable(&item.who, 80), phrase(&item.kind)),
    }];
    lines.push(format!("Machine: {}", printable(&item.machine, 80)));
    if let Some(project) = &item.project {
        lines.push(format!("Project: {}", printable(project, 80)));
    }
    if let Some(asks) = &item.asks {
        lines.extend(asks.changes.iter().map(|change| printable(change, 500)));
    } else if let Some(function_id) = &item.function_id {
        lines.push(format!("Function: {}", printable(function_id, 120)));
    }
    let can = |id: &str| item.actions.iter().any(|a: &ChannelAction| a.id == id);
    lines.push(String::new());
    if item.kind == "approval" && can("approve") {
        lines.push(
            "To answer, reply to this message and write approve or deny on the first line.".into(),
        );
    } else if item.kind == "question" && can("answer") {
        match &item.question {
            Some(question) => {
                let text: String = question.text.chars().take(QUESTION_CHARS).collect();
                lines.push(format!("Question: {text}"));
                for (n, option) in question.options.iter().enumerate().take(26) {
                    lines.push(format!("  {}. {}", letter(n), printable(option, 200)));
                }
                lines.push(String::new());
                lines.push(if question.options.is_empty() {
                    "To answer, reply to this message and write your answer on the first line.".into()
                } else {
                    "To answer, reply to this message and write the letter of an option, or your own answer, on the first line.".into()
                });
            }
            None => lines.push(NOTHING.into()),
        }
    } else if let Some(question) = item.question.as_ref().filter(|_| item.kind == "question") {
        // Several at once: the text says where they are answered.
        lines.extend(
            question
                .text
                .chars()
                .take(QUESTION_CHARS)
                .collect::<String>()
                .lines()
                .map(str::to_owned),
        );
    } else if item.kind == "terminal_wait" && (can("approve") || can("deny") || can("answer")) {
        lines.push(format!(
            "{} waits for you in the terminal.",
            printable(&item.who, 80)
        ));
        lines.push(
            "To answer, reply to this message and write approve or deny on the first line, or write your answer there."
                .into(),
        );
    } else if item.kind == "test" {
        lines.push("This is a test from iii. There is nothing to answer.".into());
    } else {
        lines.push(NOTHING.into());
    }
    lines.join("\n")
}

/// The first line of a reply that is not blank and not a quoted line.
pub fn first_line(body: &str) -> String {
    body.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('>'))
        .map(|line| line.chars().take(500).collect())
        .unwrap_or_default()
}

/// The action and input a reply's first line stands for, or `None` when it
/// stands for nothing the item accepts. A letter ("A", "B", ...) is the place of
/// an option (`option_index`); the control plane maps it to the option.
fn parse_answer(line: &str, delivery: Option<&Delivery>) -> Option<(String, Option<ReplyInput>)> {
    let word = line
        .trim()
        .trim_end_matches(['.', '!'])
        .to_ascii_lowercase();
    if word.is_empty() {
        return None;
    }
    let kind = delivery.map(|d| d.kind.as_str());
    if kind == Some("terminal_wait") {
        if word == "approve" || word == "deny" {
            return Some((word, None));
        }
        return Some((
            "answer".into(),
            Some(ReplyInput {
                option: None,
                text: Some(line.trim().to_owned()),
                option_index: None,
            }),
        ));
    }
    if kind != Some("question") && (word == "approve" || word == "deny") {
        return Some((word, None));
    }
    if kind == Some("approval") {
        return None;
    }
    if word == "dismiss" {
        return Some(("dismiss".into(), None));
    }
    let bare = word.trim_end_matches([')', ':']);
    if let [letter] = bare.as_bytes()
        && letter.is_ascii_lowercase()
    {
        let index = (letter - b'a') as usize;
        if delivery.is_none_or(|d| index < d.options) {
            return Some((
                "answer".into(),
                Some(ReplyInput {
                    option: None,
                    text: None,
                    option_index: Some(index as u32),
                }),
            ));
        }
    }
    Some((
        "answer".into(),
        Some(ReplyInput {
            option: None,
            text: Some(line.trim().to_owned()),
            option_index: None,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AccountConfig, ImapConfig, SmtpConfig};
    use crate::events::auth::Authentication;
    use iii_activity::channel::{ChannelQuestion, DeliverTo};
    use tokio::sync::RwLock;

    #[derive(Default)]
    struct Fake {
        sent: Mutex<Vec<(String, OutMail)>>,
        pairs: Mutex<Vec<PairRequest>>,
        replies: Mutex<Vec<ChannelReply>>,
        applied: bool,
        paired: bool,
        /// Where the control plane says the channel sends already.
        sends_to: Mutex<Option<String>>,
        reason: Mutex<Option<String>>,
        standing: Mutex<Option<String>>,
    }

    #[async_trait]
    impl Transport for Fake {
        async fn send(&self, account: &str, mail: OutMail) -> Result<(), Error> {
            if mail.to == "nobody@example.org" {
                return Err(Error::Handler("550 no such user".into()));
            }
            self.sent.lock().unwrap().push((account.into(), mail));
            Ok(())
        }
        async fn pair(&self, request: PairRequest) -> Result<PairResponse, Error> {
            self.pairs.lock().unwrap().push(request);
            Ok(PairResponse {
                paired: self.paired,
                machine_name: Some("Work laptop".into()),
                sends_to: self.sends_to.lock().unwrap().clone(),
                pending: false,
            })
        }
        async fn reply(&self, request: ChannelReply) -> Result<ReplyResponse, Error> {
            self.replies.lock().unwrap().push(request);
            Ok(ReplyResponse {
                result: if self.applied { "applied" } else { "refused" }.into(),
                reason: self.reason.lock().unwrap().clone(),
                standing: self.standing.lock().unwrap().clone(),
            })
        }
    }

    fn config() -> ConfigCell {
        let mut cfg = WorkerConfig::default();
        cfg.accounts.insert(
            "notify".into(),
            AccountConfig {
                provider: Provider::Imap,
                from: "iii <iii@mail.example.com>".into(),
                smtp: Some(SmtpConfig {
                    host: "smtp.example.com".into(),
                    port: 587,
                    starttls: true,
                    username: None,
                    password: None,
                }),
                imap: Some(ImapConfig {
                    host: "imap.example.com".into(),
                    port: 993,
                    tls: true,
                    folders: vec!["INBOX".into()],
                    sent_folder: None,
                    username: None,
                    password: None,
                }),
            },
        );
        Arc::new(RwLock::new(Arc::new(cfg)))
    }

    fn setup(applied: bool, paired: bool) -> (Attention, Arc<Fake>) {
        let fake = Arc::new(Fake {
            applied,
            paired,
            ..Fake::default()
        });
        (Attention::new(config(), fake.clone()), fake)
    }

    fn approval(item_ref: &str) -> ChannelItem {
        ChannelItem {
            contract: 1,
            item_ref: item_ref.into(),
            machine: "Work laptop".into(),
            project: Some("my-app".into()),
            kind: "approval".into(),
            severity: "warning".into(),
            who: "Agent session".into(),
            asks: None,
            function_id: Some("github::pr::create".into()),
            question: None,
            actions: vec![
                ChannelAction {
                    id: "approve".into(),
                    label: "Approve".into(),
                },
                ChannelAction {
                    id: "deny".into(),
                    label: "Deny".into(),
                },
            ],
            created_at: 1,
        }
    }

    fn to(address: &str) -> DeliverTo {
        DeliverTo {
            sender_id: address.into(),
        }
    }

    fn reply_mail(in_reply_to: &str, from: &str, body: &str, dkim: Authentication) -> Event {
        Event {
            account: "notify".into(),
            folder: "INBOX".into(),
            uid: 7,
            message_id: Some("<reply-1@client.example.org>".into()),
            from: Some(from.into()),
            subject: Some("Re: Work laptop".into()),
            snippet: None,
            ts: None,
            authentication: dkim,
            in_reply_to: vec![in_reply_to.into()],
            body_head: body.into(),
            envelope: Default::default(),
        }
    }

    fn pass(domain: &str) -> Authentication {
        Authentication {
            dkim: "pass".into(),
            domain: Some(domain.into()),
            aligned: true,
        }
    }

    const DELIVERY: &str = "r_abc123.iii@mail.example.com";

    #[tokio::test]
    async fn a_delivery_carries_the_item_ref_in_its_message_id_and_only_the_safe_parts() {
        let (attention, fake) = setup(true, true);
        let answer = attention
            .deliver(DeliverRequest {
                item: approval("r_abc123"),
                to: to("Ana@Example.org"),
                origin_ref: None,
            })
            .await
            .unwrap();
        assert!(answer.delivered);
        let sent = fake.sent.lock().unwrap();
        let (account, mail) = &sent[0];
        assert_eq!(account, "notify");
        assert_eq!(mail.to, "ana@example.org");
        assert_eq!(mail.message_id.as_deref(), Some(DELIVERY));
        assert_eq!(
            mail.subject,
            "Work laptop / my-app: Agent session asks for your approval"
        );
        assert!(mail.text.contains("Function: github::pr::create"));
        // A fix that asks to be sent says what it changes (D-201).
        let mut asks = approval("r_2");
        asks.asks = Some(channel::ChannelAsks {
            title: "Send Fix #10 to GitHub".into(),
            changes: vec!["Adds the comma · brindes.py · Not tested".into()],
        });
        let text = body_of(&asks);
        assert!(
            text.starts_with("Approval needed: Send Fix #10 to GitHub.\n"),
            "{text}"
        );
        assert!(
            text.contains("\nAdds the comma · brindes.py · Not tested\n"),
            "{text}"
        );
        assert!(!text.contains("::"), "{text}");
        assert!(mail.text.contains("approve or deny"));
    }

    #[tokio::test]
    async fn a_delivery_to_something_that_is_not_one_address_is_not_sent() {
        let (attention, fake) = setup(true, true);
        for bad in [
            "a@b.test, c@d.test",
            "no-at-sign",
            "x@y.test\nBcc: z@w.test",
        ] {
            let answer = attention
                .deliver(DeliverRequest {
                    item: approval("r_1"),
                    to: to(bad),
                    origin_ref: None,
                })
                .await
                .unwrap();
            assert!(!answer.delivered, "{bad}");
        }
        let answer = attention
            .deliver(DeliverRequest {
                item: approval("r 1"),
                to: to("a@b.test"),
                origin_ref: None,
            })
            .await
            .unwrap();
        assert_eq!(answer.reason.as_deref(), Some("bad_item"));
        assert!(fake.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_answer_carries_the_address_it_came_from_and_is_unverified_without_dkim() {
        let (attention, fake) = setup(true, true);
        let event = reply_mail(
            DELIVERY,
            "Stranger@Elsewhere.org",
            "approve\n",
            Authentication::default(),
        );
        attention.on_mail(&event).await.unwrap();
        let replies = fake.replies.lock().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].action_id, "approve");
        assert_eq!(replies[0].sender.id, "stranger@elsewhere.org");
        assert_eq!(
            replies[0].sender.label.as_deref(),
            Some("stranger@elsewhere.org")
        );
        assert!(!replies[0].sender.verified);
        assert_eq!(
            replies[0].given_in.as_deref(),
            Some("stranger@elsewhere.org"),
            "the control plane sees it is not where the channel sends"
        );
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[0].1.to, "stranger@elsewhere.org");
        assert_eq!(sent[0].1.text, "Your answer was applied.");
    }

    #[tokio::test]
    async fn dkim_without_a_delivery_in_reply_to_answers_nothing() {
        let (attention, fake) = setup(true, true);
        for in_reply_to in [
            "random@client.example.org",
            "r_abc123.iii@other.example.com",
        ] {
            let event = reply_mail(
                in_reply_to,
                "ana@example.org",
                "approve",
                pass("example.org"),
            );
            attention.on_mail(&event).await.unwrap();
        }
        let mut event = reply_mail(DELIVERY, "ana@example.org", "approve", pass("example.org"));
        event.in_reply_to.clear();
        attention.on_mail(&event).await.unwrap();
        assert!(fake.replies.lock().unwrap().is_empty());
        assert!(fake.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_address_dkim_and_in_reply_to_together_are_accepted() {
        let (attention, fake) = setup(true, true);
        let event = reply_mail(
            DELIVERY,
            "Ana@Example.org",
            "> quoted\n\nApprove.\nthanks",
            pass("example.org"),
        );
        attention.on_mail(&event).await.unwrap();
        let replies = fake.replies.lock().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].channel, "email");
        assert_eq!(replies[0].item_ref, "r_abc123");
        assert_eq!(replies[0].action_id, "approve");
        assert_eq!(replies[0].sender.id, "ana@example.org");
        assert!(replies[0].sender.verified);
        assert_eq!(replies[0].sender.label.as_deref(), Some("ana@example.org"));
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[0].1.to, "ana@example.org");
        assert_eq!(sent[0].1.text, "Your answer was applied.");
        assert_eq!(
            sent[0].1.in_reply_to.as_deref(),
            Some("reply-1@client.example.org")
        );
    }

    #[tokio::test]
    async fn a_refusal_says_why_without_naming_the_item() {
        for (reason, text) in [
            ("item_closed", "This was already resolved."),
            (
                "invalid_input",
                "That answer does not fit this item. Nothing was changed.",
            ),
            ("not_destination", channel::CANNOT_ANSWER),
            ("failed", "That could not be applied. Try again."),
            // It may have counted: said to be neither.
            (
                "no_answer",
                "The machine did not respond in time: your answer may or may not have counted. Answer again to be sure.",
            ),
        ] {
            let (attention, fake) = setup(false, true);
            *fake.reason.lock().unwrap() = Some(reason.into());
            let event = reply_mail(DELIVERY, "ana@example.org", "deny", pass("example.org"));
            attention.on_mail(&event).await.unwrap();
            let sent = fake.sent.lock().unwrap();
            assert_eq!(sent[0].1.text, text);
            assert!(!sent[0].1.text.contains("r_abc123"));
            assert!(!sent[0].1.subject.contains("r_abc123"));
        }
    }

    fn question_item(item_ref: &str, options: &[&str]) -> ChannelItem {
        let mut item = approval(item_ref);
        item.kind = "question".into();
        item.function_id = None;
        item.question = Some(ChannelQuestion {
            text: "Which branch?".into(),
            options: options.iter().map(|o| o.to_string()).collect(),
            multiple: false,
        });
        item.actions = vec![ChannelAction {
            id: "answer".into(),
            label: "Answer".into(),
        }];
        item
    }

    #[tokio::test]
    async fn a_question_is_answered_with_a_letter_or_with_text() {
        let (attention, fake) = setup(true, true);
        attention
            .deliver(DeliverRequest {
                item: question_item("r_q1", &["main", "staging"]),
                to: to("ana@example.org"),
                origin_ref: None,
            })
            .await
            .unwrap();
        assert!(fake.sent.lock().unwrap()[0].1.text.contains("  B. staging"));
        let id = "r_q1.iii@mail.example.com";
        for body in ["b", "release/2", "approve", "C"] {
            attention
                .on_mail(&reply_mail(
                    id,
                    "ana@example.org",
                    body,
                    pass("example.org"),
                ))
                .await
                .unwrap();
        }
        let replies = fake.replies.lock().unwrap();
        assert_eq!(replies.len(), 4);
        let input = |n: usize| replies[n].input.clone().unwrap();
        assert_eq!(replies[0].action_id, "answer");
        assert_eq!(input(0).option_index, Some(1));
        assert!(
            input(0).option.is_none() && input(0).text.is_none(),
            "the option text is not sent when a letter was given"
        );
        assert_eq!(input(1).text.as_deref(), Some("release/2"));
        assert_eq!(input(2).text.as_deref(), Some("approve"));
        assert_eq!(
            input(3).text.as_deref(),
            Some("C"),
            "a letter past the options is the person's own text"
        );
    }

    #[tokio::test]
    async fn a_question_always_carries_its_text_and_lettered_options() {
        let (attention, fake) = setup(true, true);
        attention
            .deliver(DeliverRequest {
                item: question_item("r_q2", &["main", "staging"]),
                to: to("ana@example.org"),
                origin_ref: None,
            })
            .await
            .unwrap();
        let sent = fake.sent.lock().unwrap();
        assert!(sent[0].1.text.contains("Question: Which branch?"));
        assert!(sent[0].1.text.contains("  A. main"));
        assert!(!sent[0].1.text.contains("Turn on answers"));
    }

    #[test]
    fn several_questions_at_once_say_where_they_are_answered_and_ask_for_no_reply() {
        let mut item = question_item("r_q3", &[]);
        item.question.as_mut().unwrap().text =
            "2 questions: Runner, Name\n\nAnswer them in the Console or in iii cloud.".into();
        item.actions[0].id = "dismiss".into();
        let text = body_of(&item);
        assert!(
            text.ends_with(
                "2 questions: Runner, Name\n\nAnswer them in the Console or in iii cloud."
            )
        );
        assert!(
            !text.contains("To answer") && !text.contains(NOTHING),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_terminal_wait_is_drawn_with_how_to_answer_and_its_replies_are_mapped() {
        let (attention, fake) = setup(true, true);
        let mut item = approval("r_tw1");
        item.kind = "terminal_wait".into();
        item.who = "Claude Code".into();
        item.function_id = None;
        item.actions = ["approve", "deny", "answer"]
            .iter()
            .map(|id| ChannelAction {
                id: (*id).into(),
                label: (*id).into(),
            })
            .collect();
        attention
            .deliver(DeliverRequest {
                item,
                to: to("ana@example.org"),
                origin_ref: None,
            })
            .await
            .unwrap();
        let text = fake.sent.lock().unwrap()[0].1.text.clone();
        assert!(text.contains("Claude Code waits for you in the terminal."));
        assert!(
            text.contains("write approve or deny on the first line, or write your answer there")
        );
        let id = "r_tw1.iii@mail.example.com";
        for body in ["approve", "Deny.", "use the staging branch"] {
            attention
                .on_mail(&reply_mail(
                    id,
                    "ana@example.org",
                    body,
                    Authentication::default(),
                ))
                .await
                .unwrap();
        }
        let replies = fake.replies.lock().unwrap();
        assert_eq!(replies.len(), 3);
        assert_eq!(replies[0].action_id, "approve");
        assert!(replies[0].input.is_none());
        assert_eq!(replies[1].action_id, "deny");
        assert_eq!(replies[2].action_id, "answer");
        assert_eq!(
            replies[2].input.clone().unwrap().text.as_deref(),
            Some("use the staging branch")
        );
    }

    #[tokio::test]
    async fn terminal_wait_and_test_items_are_drawn_without_an_answer() {
        let (attention, fake) = setup(true, true);
        for (kind, who, phrase) in [
            ("terminal_wait", "Claude Code", "is waiting for you"),
            ("test", "iii", "sent a test"),
        ] {
            let mut item = approval("r_t1");
            item.kind = kind.into();
            item.who = who.into();
            item.function_id = None;
            item.actions.clear();
            attention
                .deliver(DeliverRequest {
                    item,
                    to: to("ana@example.org"),
                    origin_ref: None,
                })
                .await
                .unwrap();
            let sent = fake.sent.lock().unwrap();
            let mail = &sent.last().unwrap().1;
            assert!(mail.subject.contains(phrase), "{}", mail.subject);
            assert!(!mail.text.contains("reply to this message"));
        }
    }

    #[tokio::test]
    async fn the_status_names_the_sending_address_and_withdrawing_sends_no_mail() {
        let (attention, fake) = setup(true, true);
        let status = attention.status(StatusRequest {}).await.unwrap();
        assert!(status.ready && status.window.is_none());
        assert_eq!(status.account.as_deref(), Some("iii@mail.example.com"));
        assert_eq!(status.person.as_deref(), Some("iii"));
        attention
            .withdraw(WithdrawRequest {
                item_ref: "r_abc123".into(),
                outcome: "answered".into(),
                resolved_in: "slack".into(),
                by: None,
                answer: Some("Ship it".into()),
            })
            .unwrap();
        assert!(fake.sent.lock().unwrap().is_empty());
        let empty = Attention::new(
            Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
            fake,
        );
        let status = empty.status(StatusRequest {}).await.unwrap();
        assert!(!status.ready && status.account.is_none());
    }

    #[tokio::test]
    async fn an_answer_that_came_second_is_told_the_one_that_stands() {
        for (standing, text) in [
            ("ran", "It was already approved, and it ran."),
            ("denied", "It was already denied."),
        ] {
            let (attention, fake) = setup(false, true);
            *fake.reason.lock().unwrap() = Some("item_closed".into());
            *fake.standing.lock().unwrap() = Some(standing.into());
            let event = reply_mail(DELIVERY, "ana@example.org", "deny", pass("example.org"));
            attention.on_mail(&event).await.unwrap();
            assert_eq!(fake.sent.lock().unwrap()[0].1.text, text);
        }
    }

    #[tokio::test]
    async fn another_machines_item_gets_no_mail_back() {
        let (attention, fake) = setup(false, true);
        *fake.reason.lock().unwrap() = Some("unknown_item".into());
        let event = reply_mail(DELIVERY, "ana@example.org", "deny", pass("example.org"));
        attention.on_mail(&event).await.unwrap();
        assert!(fake.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_reply_to_an_item_that_closed_on_its_own_says_only_closed() {
        let (attention, fake) = setup(true, true);
        attention
            .withdraw(WithdrawRequest {
                item_ref: "r_abc123".into(),
                outcome: "dismissed".into(),
                resolved_in: "".into(),
                by: None,
                answer: None,
            })
            .unwrap();
        attention
            .on_mail(&reply_mail(
                DELIVERY,
                "ana@example.org",
                "approve",
                pass("example.org"),
            ))
            .await
            .unwrap();
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[0].1.text, "This was already closed.");
    }

    #[tokio::test]
    async fn a_reply_to_an_item_resolved_elsewhere_is_told_where() {
        let (attention, fake) = setup(true, true);
        attention
            .withdraw(WithdrawRequest {
                item_ref: "r_abc123".into(),
                outcome: "approved".into(),
                resolved_in: "console".into(),
                by: None,
                answer: None,
            })
            .unwrap();
        attention
            .on_mail(&reply_mail(
                DELIVERY,
                "ana@example.org",
                "approve",
                pass("example.org"),
            ))
            .await
            .unwrap();
        assert!(fake.replies.lock().unwrap().is_empty());
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1.text, "This was already resolved in the Console.");
    }

    #[tokio::test]
    async fn the_channel_says_the_configured_address_is_where_it_sends() {
        let (attention, fake) = setup(true, true);
        assert!(attention.announce(PairedBy::Config).await);
        let pairs = fake.pairs.lock().unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].channel, "email");
        assert_eq!(pairs[0].sender.id, "iii@mail.example.com");
        assert_eq!(
            pairs[0].sender.label.as_deref(),
            Some("iii (iii@mail.example.com)")
        );
        let json = serde_json::to_value(&pairs[0]).unwrap();
        assert!(json.get("code").is_none());
    }

    /// D-81: the configuration names another address, and the control plane asks
    /// the person: answers from where it still sends are read as before.
    #[tokio::test]
    async fn a_changed_address_waits_for_the_person_and_the_channel_stays_linked() {
        let (attention, fake) = setup(true, false);
        *fake.sends_to.lock().unwrap() = Some("Ana@Example.org".into());
        assert!(attention.announce(PairedBy::Config).await);
        tokio::time::timeout(std::time::Duration::from_secs(1), attention.linked())
            .await
            .expect("mail is still read");
        assert!(fake.sent.lock().unwrap().is_empty());
        let mail = reply_mail(DELIVERY, "ANA@example.org", "approve", pass("example.org"));
        attention.on_mail(&mail).await.unwrap();
        let given_in = fake.replies.lock().unwrap()[0].given_in.clone();
        assert_eq!(given_in.as_deref(), Some("Ana@Example.org"));
    }

    /// D-81: the person says where it sends; that address hears it once.
    #[tokio::test]
    async fn the_person_makes_it_send_to_another_address() {
        let (attention, fake) = setup(true, true);
        attention.announce(PairedBy::Config).await;
        let to = |to: &str| ConnectRequest {
            connected: true,
            sends_to: Some(to.into()),
            check: true,
            machine_name: Some("Work laptop".into()),
        };
        for wrong in ["ana", "a@b.test, c@d.test", "", "nobody@example.org"] {
            let error = attention.connect(to(wrong)).await.unwrap_err();
            assert!(error.to_string().contains("unknown_destination"), "{error}");
        }
        for written in [" Ana@Example.org ", "ana@example.org"] {
            let place = attention.connect(to(written)).await.unwrap().sends_to;
            assert_eq!(place.unwrap().id, "ana@example.org");
        }
        {
            let sent = fake.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].1.to, "ana@example.org");
            assert_eq!(
                sent[0].1.text,
                "Linked to Work laptop. What needs you there will arrive at this address."
            );
        }
        // Whom the person accepted is taken as it is, even if that mail fails.
        let accepted = ConnectRequest {
            check: false,
            ..to("nobody@example.org")
        };
        attention.connect(accepted).await.unwrap();
        assert_eq!(attention.sends_to().as_deref(), Some("nobody@example.org"));
        attention.connect(ConnectRequest::default()).await.unwrap();
        assert_eq!(attention.sends_to().as_deref(), None);
    }

    /// D-81: an old mail, sent before the channel moved, answers nothing.
    #[tokio::test]
    async fn an_old_mail_answers_nothing_once_the_channel_moved() {
        let (attention, fake) = setup(true, true);
        let moved = WithdrawRequest {
            item_ref: "r_abc123".into(),
            outcome: "moved".into(),
            resolved_in: "".into(),
            by: None,
            answer: None,
        };
        attention.withdraw(moved).unwrap();
        assert!(fake.sent.lock().unwrap().is_empty(), "no mail about it");
        let mail = reply_mail(DELIVERY, "ana@example.org", "approve", pass("example.org"));
        attention.on_mail(&mail).await.unwrap();
        assert!(fake.replies.lock().unwrap().is_empty());
        assert_eq!(fake.sent.lock().unwrap()[0].1.text, channel::CANNOT_ANSWER);
    }

    #[tokio::test]
    async fn without_an_account_nothing_is_announced_and_other_accounts_are_ignored() {
        let (attention, fake) = setup(true, true);
        let mut other = reply_mail(DELIVERY, "ana@example.org", "approve", pass("example.org"));
        other.account = "support".into();
        attention.on_mail(&other).await.unwrap();
        let mut plain = reply_mail(DELIVERY, "ana@example.org", "approve", pass("example.org"));
        plain.in_reply_to.clear();
        attention.on_mail(&plain).await.unwrap();
        let empty = Attention::new(
            Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
            fake.clone(),
        );
        assert!(empty.announce(PairedBy::Config).await);
        assert!(fake.pairs.lock().unwrap().is_empty());
        assert!(fake.replies.lock().unwrap().is_empty());
        assert!(fake.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn the_ledger_forgets_the_oldest_first() {
        let mut ledger = Ledger::new();
        for n in 0..(REMEMBERED + 5) {
            ledger.insert(format!("r_{n}"), n);
        }
        assert!(ledger.get("r_0").is_none());
        assert!(ledger.get("r_5").is_some());
        assert_eq!(ledger.map.len(), REMEMBERED);
    }

    #[test]
    fn a_message_id_round_trips_only_for_our_domain() {
        assert_eq!(
            delivery_item_ref("r_abc123.iii@MAIL.example.com", "mail.example.com").as_deref(),
            Some("r_abc123")
        );
        assert_eq!(
            delivery_item_ref("r_abc123@mail.example.com", "mail.example.com"),
            None
        );
        assert_eq!(
            delivery_item_ref("a.b.iii@mail.example.com", "mail.example.com"),
            None
        );
    }

    #[test]
    fn the_channel_account_needs_imap_and_smtp() {
        let cell = config();
        let cfg = cell.try_read().unwrap().clone();
        assert_eq!(
            channel_account(&cfg),
            Some(ChannelAccount {
                name: "notify".into(),
                domain: "mail.example.com".into(),
                address: "iii@mail.example.com".into(),
                display_name: Some("iii".into())
            })
        );
        assert_eq!(channel_account(&WorkerConfig::default()), None);
    }
}
