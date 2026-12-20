//! E-mail as an attention channel (company view §1.7): "needs you" goes to the
//! person's address, and their reply comes back through the account's inbox.
//!
//! The control plane decides when to deliver, what goes (a closed
//! [`ChannelItem`]) and who may answer. This worker only transports, and says
//! who answered the way the mail system proved it:
//!
//! * A delivery is a mail to the paired address whose `Message-ID` is
//!   `<{item_ref}.iii@{domain of the account}>`: the random `item_ref` is the
//!   token.
//! * An answer is a reply whose first text line is `approve` or `deny` (an
//!   approval) or an option or free text (a question). `sender.verified` is
//!   true only when the account provider's own `Authentication-Results` says
//!   `dkim=pass` aligned with the `From` domain **and** `In-Reply-To` is the
//!   `Message-ID` of a delivery. That the `From` is the paired address is the
//!   control plane's check (`channels::reply`).
//! * Pairing is a mail to the account whose body carries `iii-XXXX-XXXX`, with
//!   the same DKIM proof (there is no delivery to reply to yet).
//!
//! Everything arrives through `email::on-new-mail`'s own dispatch ([`Attention::on_mail`]);
//! nothing polls. Mail that is neither a reply to a delivery nor a pairing mail
//! is ignored, and nothing is ever sent to an address that did not prove it
//! wrote the mail (no backscatter to a forged `From`).

use async_trait::async_trait;
use iii_activity::channel::{
    self, ChannelAction, ChannelItem, ChannelManifest, ChannelReply, DeliverRequest,
    DeliverResponse, PairRequest, PairResponse, PairSender, ReplyInput, ReplyResponse, ReplySender,
    WithdrawRequest, WithdrawResponse,
};
use iii_sdk::{IIIClient, errors::Error};
use lettre::message::Mailbox;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::config::{Provider, WorkerConfig};
use crate::configuration::ConfigCell;
use crate::events::Event;
use crate::events::auth::domain_of;
use crate::handlers::send::{SendReq, send_mail};

/// The channel id: equal to the worker's function prefix.
pub const CHANNEL: &str = "email";
/// How many deliveries and outcomes the worker remembers.
const REMEMBERED: usize = 256;
/// The longest question text sent, in characters.
const QUESTION_CHARS: usize = 2000;

/// One mail the worker sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutMail {
    pub to: String,
    pub subject: String,
    pub text: String,
    /// The `Message-ID`, without brackets.
    pub message_id: Option<String>,
    /// The `Message-ID` this one answers, without brackets.
    pub in_reply_to: Option<String>,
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
            "subject": mail.subject,
            "text": mail.text,
        }))
        .map_err(|e| Error::Serde(e.to_string()))?;
        req.message_id = mail.message_id.map(|id| format!("<{id}>"));
        req.in_reply_to = mail.in_reply_to.map(|id| format!("<{id}>"));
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
}

pub fn channel_account(cfg: &WorkerConfig) -> Option<ChannelAccount> {
    cfg.accounts.iter().find_map(|(name, account)| {
        if account.provider != Provider::Imap || account.imap.is_none() || account.smtp.is_none() {
            return None;
        }
        let mailbox: Mailbox = account.from.parse().ok()?;
        Some(ChannelAccount {
            name: name.clone(),
            domain: domain_of(mailbox.email.as_ref())?,
        })
    })
}

/// What the worker keeps of a delivery, to read the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Delivery {
    kind: String,
    options: Vec<String>,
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
}

/// Registers the channel with the engine (`email::attention::deliver` and
/// `withdraw`, both only for the control plane) and returns the handle the
/// new-mail dispatch feeds.
pub fn register(iii: &Arc<IIIClient>, cell: &ConfigCell) -> Arc<Attention> {
    let attention = Arc::new(Attention::new(
        cell.clone(),
        Arc::new(EngineTransport::new(iii.clone(), cell.clone())),
    ));
    let manifest = ChannelManifest::new(CHANNEL, "E-mail", "email");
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
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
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
                options: item
                    .question
                    .as_ref()
                    .map(|q| q.options.clone())
                    .unwrap_or_default(),
            },
        );
        let mail = OutMail {
            to,
            subject: subject_of(item),
            text: body_of(item),
            message_id: Some(message_id(&item.item_ref, &account.domain)),
            in_reply_to: None,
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

    /// `email::attention::withdraw`: an e-mail cannot be taken back, so nothing
    /// is sent; a later reply is told where the item was resolved.
    pub fn withdraw(&self, request: WithdrawRequest) -> Result<WithdrawResponse, Error> {
        self.state()
            .resolved
            .insert(request.item_ref, request.resolved_in);
        Ok(WithdrawResponse {})
    }

    /// Called for every message the account's inbox receives.
    pub async fn on_mail(&self, event: &Event) {
        let cfg = self.cell.read().await.clone();
        let Some(account) = channel_account(&cfg) else {
            return;
        };
        if event.account != account.name {
            return;
        }
        let Some(from) = event.from.as_deref().map(|f| f.trim().to_ascii_lowercase()) else {
            return;
        };
        if !is_address(&from) {
            return;
        }
        let proven = event.authentication.is_aligned_pass();
        if let Some(item_ref) = event
            .in_reply_to
            .iter()
            .find_map(|id| delivery_item_ref(id, &account.domain))
        {
            self.answer(&account, event, &from, &item_ref, proven).await;
        } else if proven && let Some(code) = channel::find_pairing_code(&event.body_head) {
            self.pairing(&account, event, &from, code).await;
        }
    }

    async fn answer(
        &self,
        account: &ChannelAccount,
        event: &Event,
        from: &str,
        item_ref: &str,
        proven: bool,
    ) {
        let (resolved, delivery) = {
            let state = self.state();
            (
                state.resolved.get(item_ref).cloned(),
                state.deliveries.get(item_ref).cloned(),
            )
        };
        if let Some(place) = resolved {
            if proven {
                let text = format!("This was already resolved in {}.", place_name(&place));
                self.tell(account, event, from, &text).await;
            }
            return;
        }
        let line = first_line(&event.body_head);
        let Some((action_id, input)) = parse_answer(&line, delivery.as_ref()) else {
            if proven {
                let text = "Write approve or deny, or your answer, on the first line of the reply.";
                self.tell(account, event, from, text).await;
            }
            return;
        };
        let reply = ChannelReply {
            channel: CHANNEL.into(),
            item_ref: item_ref.to_owned(),
            action_id,
            input,
            sender: ReplySender {
                id: from.to_owned(),
                verified: proven,
            },
        };
        let result = self.transport.reply(reply).await;
        if !proven {
            return;
        }
        let text = match result {
            Ok(answer) if answer.result == "applied" => "Your answer was applied.",
            Ok(_) => "That answer could not be applied.",
            Err(error) => {
                tracing::warn!(error = %error, "channels::reply failed");
                "That answer could not be applied."
            }
        };
        self.tell(account, event, from, text).await;
    }

    async fn pairing(&self, account: &ChannelAccount, event: &Event, from: &str, code: String) {
        let request = PairRequest {
            channel: CHANNEL.into(),
            code,
            sender: PairSender {
                id: from.to_owned(),
                label: Some(mask(from)),
            },
        };
        let text = match self.transport.pair(request).await {
            Ok(PairResponse {
                paired: true,
                machine_name,
            }) => match machine_name {
                Some(name) => format!(
                    "This address is now paired with {}. Replies to its messages will answer.",
                    printable(&name, 80)
                ),
                None => "This address is now paired. Replies to its messages will answer.".into(),
            },
            Ok(_) => "That code did not work. Ask for a new one.".into(),
            Err(error) => {
                tracing::warn!(error = %error, "channels::pair failed");
                "That code did not work. Ask for a new one.".into()
            }
        };
        self.tell(account, event, from, &text).await;
    }

    /// A short answer to an address that proved it wrote the mail.
    async fn tell(&self, account: &ChannelAccount, event: &Event, to: &str, text: &str) {
        let subject = match event.subject.as_deref() {
            Some(s) if !s.trim().is_empty() => format!("Re: {}", printable(s, 120)),
            _ => "iii".to_owned(),
        };
        let mail = OutMail {
            to: to.to_owned(),
            subject,
            text: text.to_owned(),
            message_id: None,
            in_reply_to: event
                .message_id
                .as_deref()
                .map(|id| id.trim_matches(['<', '>']).to_owned())
                .filter(|id| !id.is_empty()),
        };
        if let Err(error) = self.transport.send(&account.name, mail).await {
            tracing::warn!(error = %error, "email attention answer was not sent");
        }
    }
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

fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_address(text: &str) -> bool {
    text.len() <= 254
        && text.matches('@').count() == 1
        && !text.starts_with('@')
        && !text.ends_with('@')
        && text.chars().all(|c| !c.is_whitespace() && !c.is_control())
        && !text.contains(['<', '>', ',', ';'])
}

/// `a***@example.com`: enough to recognize the address, not to copy it.
pub fn mask(address: &str) -> String {
    match address.split_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}***@{domain}")
        }
        None => "***".into(),
    }
}

/// One line of printable text: control characters and line breaks become spaces.
fn printable(text: &str, limit: usize) -> String {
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
        _ => "needs you",
    }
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

fn body_of(item: &ChannelItem) -> String {
    let mut lines = vec![format!(
        "{} {}.",
        printable(&item.who, 80),
        phrase(&item.kind)
    )];
    lines.push(format!("Machine: {}", printable(&item.machine, 80)));
    if let Some(project) = &item.project {
        lines.push(format!("Project: {}", printable(project, 80)));
    }
    if let Some(function_id) = &item.function_id {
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
                for option in &question.options {
                    lines.push(format!("  - {}", printable(option, 200)));
                }
                lines.push(String::new());
                lines.push(if question.options.is_empty() {
                    "To answer, reply to this message and write your answer on the first line.".into()
                } else {
                    "To answer, reply to this message and write one of the options, or your own answer, on the first line.".into()
                });
            }
            None => lines.push("Open iii on that machine to answer.".into()),
        }
    } else {
        lines.push("There is nothing to answer here. Open iii on that machine to see it.".into());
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
/// stands for nothing the item accepts.
fn parse_answer(line: &str, delivery: Option<&Delivery>) -> Option<(String, Option<ReplyInput>)> {
    let word = line
        .trim()
        .trim_end_matches(['.', '!'])
        .to_ascii_lowercase();
    if word.is_empty() {
        return None;
    }
    let kind = delivery.map(|d| d.kind.as_str());
    if kind != Some("question") && (word == "approve" || word == "deny") {
        return Some((word, None));
    }
    if kind == Some("approval") {
        return None;
    }
    if word == "dismiss" {
        return Some(("dismiss".into(), None));
    }
    let option = delivery.and_then(|d| {
        d.options
            .iter()
            .find(|o| o.trim().eq_ignore_ascii_case(line.trim()))
            .cloned()
    });
    let input = match option {
        Some(option) => ReplyInput {
            option: Some(option),
            text: None,
        },
        None => ReplyInput {
            option: None,
            text: Some(line.trim().to_owned()),
        },
    };
    Some(("answer".into(), Some(input)))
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
    }

    #[async_trait]
    impl Transport for Fake {
        async fn send(&self, account: &str, mail: OutMail) -> Result<(), Error> {
            self.sent.lock().unwrap().push((account.into(), mail));
            Ok(())
        }
        async fn pair(&self, request: PairRequest) -> Result<PairResponse, Error> {
            self.pairs.lock().unwrap().push(request);
            Ok(PairResponse {
                paired: self.paired,
                machine_name: Some("Work laptop".into()),
            })
        }
        async fn reply(&self, request: ChannelReply) -> Result<ReplyResponse, Error> {
            self.replies.lock().unwrap().push(request);
            Ok(ReplyResponse {
                result: if self.applied { "applied" } else { "refused" }.into(),
                reason: None,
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
                })
                .await
                .unwrap();
            assert!(!answer.delivered, "{bad}");
        }
        let answer = attention
            .deliver(DeliverRequest {
                item: approval("r 1"),
                to: to("a@b.test"),
            })
            .await
            .unwrap();
        assert_eq!(answer.reason.as_deref(), Some("bad_item"));
        assert!(fake.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_right_from_without_dkim_is_sent_unverified() {
        let (attention, fake) = setup(false, true);
        let event = reply_mail(
            DELIVERY,
            "ana@example.org",
            "approve\n",
            Authentication::default(),
        );
        attention.on_mail(&event).await;
        let replies = fake.replies.lock().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].action_id, "approve");
        assert_eq!(replies[0].sender.id, "ana@example.org");
        assert!(!replies[0].sender.verified);
        assert!(
            fake.sent.lock().unwrap().is_empty(),
            "nothing goes to an address that did not prove it wrote the mail"
        );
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
            attention.on_mail(&event).await;
        }
        let mut event = reply_mail(DELIVERY, "ana@example.org", "approve", pass("example.org"));
        event.in_reply_to.clear();
        attention.on_mail(&event).await;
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
        attention.on_mail(&event).await;
        let replies = fake.replies.lock().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].channel, "email");
        assert_eq!(replies[0].item_ref, "r_abc123");
        assert_eq!(replies[0].action_id, "approve");
        assert_eq!(replies[0].sender.id, "ana@example.org");
        assert!(replies[0].sender.verified);
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[0].1.to, "ana@example.org");
        assert_eq!(sent[0].1.text, "Your answer was applied.");
        assert_eq!(
            sent[0].1.in_reply_to.as_deref(),
            Some("reply-1@client.example.org")
        );
    }

    #[tokio::test]
    async fn a_refusal_answers_without_naming_the_item() {
        let (attention, fake) = setup(false, true);
        let event = reply_mail(DELIVERY, "ana@example.org", "deny", pass("example.org"));
        attention.on_mail(&event).await;
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[0].1.text, "That answer could not be applied.");
        assert!(!sent[0].1.text.contains("r_abc123"));
        assert!(!sent[0].1.subject.contains("r_abc123"));
    }

    #[tokio::test]
    async fn a_question_is_answered_with_an_option_or_with_text() {
        let (attention, fake) = setup(true, true);
        let mut item = approval("r_q1");
        item.kind = "question".into();
        item.function_id = None;
        item.question = Some(ChannelQuestion {
            text: "Which branch?".into(),
            options: vec!["main".into(), "staging".into()],
            multiple: false,
        });
        item.actions = vec![ChannelAction {
            id: "answer".into(),
            label: "Answer".into(),
        }];
        attention
            .deliver(DeliverRequest {
                item,
                to: to("ana@example.org"),
            })
            .await
            .unwrap();
        assert!(fake.sent.lock().unwrap()[0].1.text.contains("  - staging"));
        let id = "r_q1.iii@mail.example.com";
        attention
            .on_mail(&reply_mail(
                id,
                "ana@example.org",
                "Staging",
                pass("example.org"),
            ))
            .await;
        attention
            .on_mail(&reply_mail(
                id,
                "ana@example.org",
                "release/2",
                pass("example.org"),
            ))
            .await;
        attention
            .on_mail(&reply_mail(
                id,
                "ana@example.org",
                "approve",
                pass("example.org"),
            ))
            .await;
        let replies = fake.replies.lock().unwrap();
        assert_eq!(replies[0].action_id, "answer");
        assert_eq!(
            replies[0].input.as_ref().unwrap().option.as_deref(),
            Some("staging")
        );
        assert_eq!(
            replies[1].input.as_ref().unwrap().text.as_deref(),
            Some("release/2")
        );
        assert_eq!(replies.len(), 3);
        assert_eq!(
            (
                replies[2].action_id.as_str(),
                replies[2].input.as_ref().unwrap().text.as_deref()
            ),
            ("answer", Some("approve")),
            "on a question every word is the person's own answer"
        );
    }

    #[tokio::test]
    async fn a_reply_to_an_item_resolved_elsewhere_is_told_where() {
        let (attention, fake) = setup(true, true);
        attention
            .withdraw(WithdrawRequest {
                item_ref: "r_abc123".into(),
                outcome: "approved".into(),
                resolved_in: "console".into(),
            })
            .unwrap();
        attention
            .on_mail(&reply_mail(
                DELIVERY,
                "ana@example.org",
                "approve",
                pass("example.org"),
            ))
            .await;
        attention
            .on_mail(&reply_mail(
                DELIVERY,
                "ana@example.org",
                "approve",
                Authentication::default(),
            ))
            .await;
        assert!(fake.replies.lock().unwrap().is_empty());
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "only the proven sender is told");
        assert_eq!(sent[0].1.text, "This was already resolved in the Console.");
    }

    fn pairing_mail(from: &str, dkim: Authentication) -> Event {
        Event {
            in_reply_to: Vec::new(),
            subject: Some("code".into()),
            ..reply_mail("", from, "Here it is: iii-ab12-cd34.\n", dkim)
        }
    }

    #[tokio::test]
    async fn pairing_needs_the_same_dkim_proof_and_sends_the_code_and_a_masked_label() {
        let (attention, fake) = setup(true, true);
        attention
            .on_mail(&pairing_mail("ana@example.org", Authentication::default()))
            .await;
        assert!(
            fake.pairs.lock().unwrap().is_empty(),
            "no proof, no pairing"
        );
        attention
            .on_mail(&pairing_mail("Ana@Example.org", pass("example.org")))
            .await;
        let pairs = fake.pairs.lock().unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].channel, "email");
        assert_eq!(pairs[0].code, "iii-AB12-CD34");
        assert_eq!(pairs[0].sender.id, "ana@example.org");
        assert_eq!(pairs[0].sender.label.as_deref(), Some("a***@example.org"));
        let sent = fake.sent.lock().unwrap();
        assert!(sent[0].1.text.contains("paired with Work laptop"));
        assert!(
            channel::find_pairing_code(&sent[0].1.text).is_none(),
            "the confirmation never looks like a code"
        );
    }

    #[tokio::test]
    async fn a_pairing_the_control_plane_refuses_says_so_without_a_reason() {
        let (attention, fake) = setup(true, false);
        attention
            .on_mail(&pairing_mail("ana@example.org", pass("example.org")))
            .await;
        assert_eq!(
            fake.sent.lock().unwrap()[0].1.text,
            "That code did not work. Ask for a new one."
        );
    }

    #[tokio::test]
    async fn mail_to_another_account_or_with_no_code_is_ignored() {
        let (attention, fake) = setup(true, true);
        let mut other = pairing_mail("ana@example.org", pass("example.org"));
        other.account = "support".into();
        attention.on_mail(&other).await;
        let mut plain = pairing_mail("ana@example.org", pass("example.org"));
        plain.body_head = "just saying hello".into();
        attention.on_mail(&plain).await;
        assert!(fake.pairs.lock().unwrap().is_empty());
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
                domain: "mail.example.com".into()
            })
        );
        assert_eq!(channel_account(&WorkerConfig::default()), None);
    }
}
