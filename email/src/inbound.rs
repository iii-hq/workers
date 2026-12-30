//! Mail addressed to the person (company view, stage 4): the worker reports it
//! to the control plane and sends the person's answer back.
//!
//! * A new message in an account's inbox is reported with `why: to` when the
//!   account's own address is in `To` or `Cc`, it did not come from the account
//!   itself, it is not list or automatic mail, and it is not an answer to an
//!   item iii mailed (those stay with [`crate::attention`]).
//! * `thread_ref` is the first id in `References`, else the `In-Reply-To`, else
//!   the message's own id, so every message of a conversation shares it.
//! * `email::inbound::reply` answers from the same account: To the sender, Cc
//!   the others, `Re:` on the subject, `In-Reply-To` and `References` of the
//!   conversation. What it needs is kept per `thread_ref` in the worker's state.
//! * A mail in the account's `sent_folder` that belongs to a reported thread is
//!   the person answering from another program: it is reported as theirs
//!   (`from.me`, no `why`), which closes the item.
//!
//! Nothing here polls: the IDLE push of each watched folder drives it.

use async_trait::async_trait;
use iii_activity::channel::{
    self, ChannelManifest, INBOUND_CONTRACT, InboundFrom, InboundManifest, InboundMessage,
    InboundRefusalReason, InboundReplyRequest, InboundReplyResponse, InboundWhere,
    InboundWhereKind, InboundWhy, ReceivedResponse, SendsAs,
};
use iii_sdk::{CallRequest, IIIClient, errors::Error};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::{Arc, Mutex};

use crate::attention::{
    CHANNEL, ChannelAccount, EngineTransport, OutMail, Transport, delivery_item_ref, is_address,
    mail_account, printable,
};
use crate::config::ImapConfig;
use crate::configuration::ConfigCell;
use crate::events::Event;

/// The folder new mail is reported from.
pub(crate) const INBOX: &str = "INBOX";
/// The `state` scope the conversations are kept in.
const STATE_SCOPE: &str = "email";
const STATE_TIMEOUT_MS: u64 = 5_000;
/// How many ids of a conversation a reply carries in `References`: the first
/// and the most recent ones (RFC 5322 §3.6.4 advises against an unbounded list).
const MAX_REFERENCES: usize = 10;
/// How many of the worker's own message ids a conversation remembers.
const MAX_OWN_IDS: usize = 8;

/// The manifest's `inbound`: the answer goes out from the person's account.
pub fn inbound_manifest() -> InboundManifest {
    InboundManifest::new(CHANNEL, SendsAs::Person)
}

/// What the worker remembers of a reported conversation to answer it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub account: String,
    /// Who the answer goes to.
    pub sender: String,
    /// The others of `To` and `Cc`, without the account.
    pub cc: Vec<String>,
    pub subject: String,
    /// The newest message of the conversation, without brackets.
    pub last_message_id: String,
    /// The conversation's ids, without brackets, oldest first.
    pub references: Vec<String>,
    /// The ids of mail this worker sent, so the sent folder does not report them.
    pub own_ids: Vec<String>,
}

/// Where conversations are kept: the engine's state, a map in tests.
#[async_trait]
pub trait Threads: Send + Sync {
    async fn get(&self, thread_ref: &str) -> Option<Thread>;
    async fn put(&self, thread_ref: &str, thread: &Thread);
}

/// The control plane's `messages::received`.
#[async_trait]
pub trait Desk: Send + Sync {
    async fn received(&self, message: &InboundMessage) -> Result<ReceivedResponse, Error>;
}

/// The engine's `state::*` functions, scope `email`, key `inbound:thread:<ref>`.
pub struct EngineThreads {
    iii: Arc<IIIClient>,
}

#[async_trait]
impl Threads for EngineThreads {
    async fn get(&self, thread_ref: &str) -> Option<Thread> {
        let value = self
            .iii
            .call(CallRequest {
                function_id: "state::get".into(),
                payload: json!({ "scope": STATE_SCOPE, "key": state_key(thread_ref) }),
                action: None,
                timeout_ms: Some(STATE_TIMEOUT_MS),
            })
            .await
            .ok()?;
        serde_json::from_value(value).ok()
    }

    async fn put(&self, thread_ref: &str, thread: &Thread) {
        let result = self
            .iii
            .call(CallRequest {
                function_id: "state::set".into(),
                payload: json!({
                    "scope": STATE_SCOPE,
                    "key": state_key(thread_ref),
                    "value": thread,
                }),
                action: None,
                timeout_ms: Some(STATE_TIMEOUT_MS),
            })
            .await;
        if let Err(error) = result {
            tracing::warn!(error = %error, "email inbound: the conversation was not saved");
        }
    }
}

fn state_key(thread_ref: &str) -> String {
    format!("inbound:thread:{thread_ref}")
}

/// The real control plane.
pub struct EngineDesk {
    iii: Arc<IIIClient>,
}

#[async_trait]
impl Desk for EngineDesk {
    async fn received(&self, message: &InboundMessage) -> Result<ReceivedResponse, Error> {
        channel::received(&self.iii, message).await
    }
}

pub struct Inbound {
    cell: ConfigCell,
    mail: Arc<dyn Transport>,
    desk: Arc<dyn Desk>,
    threads: Arc<dyn Threads>,
    /// The accounts whose inbox was all handed over ([`Self::inbox_read`]).
    read: Mutex<HashSet<String>>,
}

/// Registers `email::inbound::reply` (only for the control plane) and returns
/// the handle the new-mail dispatch feeds.
pub fn register(iii: &Arc<IIIClient>, cell: &ConfigCell) -> Arc<Inbound> {
    let inbound = Arc::new(Inbound::new(
        cell.clone(),
        Arc::new(EngineTransport::new(iii.clone(), cell.clone())),
        Arc::new(EngineDesk { iii: iii.clone() }),
        Arc::new(EngineThreads { iii: iii.clone() }),
    ));
    let mut manifest = ChannelManifest::new(CHANNEL, "E-mail", "config");
    manifest.inbound = Some(inbound_manifest());
    let for_reply = inbound.clone();
    channel::register_inbound_reply(iii, &manifest, move |request| {
        let inbound = for_reply.clone();
        async move { Ok(inbound.reply(request).await) }
    });
    inbound
}

impl Inbound {
    pub fn new(
        cell: ConfigCell,
        mail: Arc<dyn Transport>,
        desk: Arc<dyn Desk>,
        threads: Arc<dyn Threads>,
    ) -> Self {
        Self {
            cell,
            mail,
            desk,
            threads,
            read: Mutex::default(),
        }
    }

    /// Whether every mail of the account's inbox up to now was handed over.
    pub fn inbox_read(&self, account: &str, read: bool) {
        let mut accounts = self.read.lock().unwrap_or_else(|e| e.into_inner());
        if read {
            accounts.insert(account.to_owned());
        } else {
            accounts.remove(account);
        }
    }

    /// Called for every message a watched folder receives. `Err` when nobody
    /// took the report: the mail is to be handed again.
    pub async fn on_mail(&self, event: &Event) -> Result<(), Error> {
        let cfg = self.cell.read().await.clone();
        let Some(config) = cfg.accounts.get(&event.account) else {
            return Ok(());
        };
        let (Some(account), Some(imap)) = (mail_account(&event.account, config), &config.imap)
        else {
            return Ok(());
        };
        if is_sent_folder(imap, &event.folder) {
            self.own_answer(&account, imap, event).await
        } else if event.folder.eq_ignore_ascii_case(INBOX) {
            self.mail_to_me(&account, event).await
        } else {
            Ok(())
        }
    }

    async fn mail_to_me(&self, account: &ChannelAccount, event: &Event) -> Result<(), Error> {
        let Some(from) = event.from.as_deref().map(|f| f.trim().to_ascii_lowercase()) else {
            return Ok(());
        };
        let envelope = &event.envelope;
        if !is_address(&from)
            || from == account.address.to_ascii_lowercase()
            || !addressed_to(&account.address, envelope.to.iter().chain(&envelope.cc))
            || is_list_or_automatic(event)
            || event
                .in_reply_to
                .iter()
                .any(|id| delivery_item_ref(id, &account.domain).is_some())
        {
            return Ok(());
        }
        let message_id = message_id_of(event);
        let thread_ref = thread_ref_of(event, &message_id);
        let name = envelope.from_name.clone().unwrap_or_else(|| from.clone());
        let message = self.message(
            account,
            event,
            &message_id,
            &thread_ref,
            InboundFrom {
                id: from.clone(),
                label: name,
                me: false,
            },
            Some(InboundWhy::To),
        );
        match self.desk.received(&message).await {
            Ok(answer) if answer.accepted => {}
            Ok(_) => return Ok(()),
            Err(error) if channel::report_again(&error) => return Err(error),
            Err(error) => {
                tracing::warn!(error = %error, "messages::received refused the mail; it is not reported");
                return Ok(());
            }
        }
        let mut references = if envelope.references.is_empty() {
            event.in_reply_to.clone()
        } else {
            envelope.references.clone()
        };
        references.push(message_id.clone());
        let others = envelope
            .to
            .iter()
            .chain(&envelope.cc)
            .filter(|a| **a != from && !a.eq_ignore_ascii_case(&account.address))
            .filter(|a| is_address(a))
            .fold(Vec::<String>::new(), |mut list, a| {
                if !list.contains(a) {
                    list.push(a.clone());
                }
                list
            });
        let previous = self.threads.get(&thread_ref).await;
        self.threads
            .put(
                &thread_ref,
                &Thread {
                    account: account.name.clone(),
                    sender: from,
                    cc: others,
                    subject: event.subject.clone().unwrap_or_default(),
                    last_message_id: message_id,
                    references: trim_references(references),
                    own_ids: previous.map(|t| t.own_ids).unwrap_or_default(),
                },
            )
            .await;
        Ok(())
    }

    async fn own_answer(
        &self,
        account: &ChannelAccount,
        imap: &ImapConfig,
        event: &Event,
    ) -> Result<(), Error> {
        let message_id = message_id_of(event);
        let thread_ref = thread_ref_of(event, &message_id);
        let Some(mut thread) = self.threads.get(&thread_ref).await else {
            // What it answers may be in the inbox, still to be handed over.
            let watched = |folder: &String| folder.eq_ignore_ascii_case(INBOX);
            let read = self.read.lock().unwrap_or_else(|e| e.into_inner());
            if imap.folders.iter().any(watched) && !read.contains(&account.name) {
                return Err(Error::Handler("the inbox is still being read".into()));
            }
            return Ok(());
        };
        if thread.account != account.name || thread.own_ids.contains(&message_id) {
            return Ok(());
        }
        let name = event
            .envelope
            .from_name
            .clone()
            .unwrap_or_else(|| account.address.clone());
        let message = self.message(
            account,
            event,
            &message_id,
            &thread_ref,
            InboundFrom {
                id: account.address.clone(),
                label: name,
                me: true,
            },
            None,
        );
        match self.desk.received(&message).await {
            Ok(_) => {}
            Err(error) if channel::report_again(&error) => return Err(error),
            Err(error) => {
                tracing::warn!(error = %error, "messages::received refused the answer; it is not reported");
                return Ok(());
            }
        }
        thread.references.push(message_id.clone());
        thread.references = trim_references(thread.references);
        thread.last_message_id = message_id;
        self.threads.put(&thread_ref, &thread).await;
        Ok(())
    }

    fn message(
        &self,
        account: &ChannelAccount,
        event: &Event,
        message_id: &str,
        thread_ref: &str,
        from: InboundFrom,
        why: Option<InboundWhy>,
    ) -> InboundMessage {
        let envelope = &event.envelope;
        InboundMessage {
            contract: INBOUND_CONTRACT,
            channel: CHANNEL.into(),
            account: Some(account.name.clone()),
            thread_ref: thread_ref.to_owned(),
            message_ref: message_id.to_owned(),
            from,
            why,
            place: Some(InboundWhere {
                kind: InboundWhereKind::Email,
                label: event.subject.clone().filter(|s| !s.trim().is_empty()),
            }),
            text: envelope.text.clone(),
            attachments: envelope.attachments.clone(),
            at: event.ts.map_or_else(
                || chrono::Utc::now().timestamp_millis(),
                |t| t.timestamp_millis(),
            ),
            earlier: Vec::new(),
        }
    }

    /// `email::inbound::reply`.
    pub async fn reply(&self, request: InboundReplyRequest) -> InboundReplyResponse {
        let failed = || InboundReplyResponse::refused(InboundRefusalReason::Failed);
        let Some(mut thread) = self.threads.get(&request.thread_ref).await else {
            tracing::warn!("email inbound reply: the conversation is not known");
            return failed();
        };
        let cfg = self.cell.read().await.clone();
        let Some(account) = cfg
            .accounts
            .get(&thread.account)
            .and_then(|config| mail_account(&thread.account, config))
        else {
            return failed();
        };
        let in_reply_to = request
            .in_reply_to
            .as_deref()
            .map(|id| id.trim().trim_matches(['<', '>']).to_owned())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| thread.last_message_id.clone());
        let mut references = thread.references.clone();
        if !references.contains(&in_reply_to) {
            references.push(in_reply_to.clone());
        }
        let message_id = format!("{}.iii-reply@{}", random_token(), account.domain);
        // Remembered before sending: the sent folder may show the mail at once.
        thread.own_ids.push(message_id.clone());
        if thread.own_ids.len() > MAX_OWN_IDS {
            thread.own_ids.remove(0);
        }
        self.threads.put(&request.thread_ref, &thread).await;
        let mail = OutMail {
            to: thread.sender.clone(),
            cc: thread.cc.clone(),
            subject: reply_subject(&thread.subject),
            text: request.text,
            message_id: Some(message_id.clone()),
            in_reply_to: Some(in_reply_to),
            references: trim_references(references.clone()),
        };
        if let Err(error) = self.mail.send(&account.name, mail).await {
            tracing::warn!(error = %error, "email inbound reply was not sent");
            return failed();
        }
        references.push(message_id.clone());
        thread.references = trim_references(references);
        thread.last_message_id = message_id.clone();
        self.threads.put(&request.thread_ref, &thread).await;
        InboundReplyResponse::Sent {
            message_ref: message_id,
            at: chrono::Utc::now().timestamp_millis(),
        }
    }
}

fn is_sent_folder(imap: &ImapConfig, folder: &str) -> bool {
    imap.sent_folder.as_deref() == Some(folder)
}

/// Whether `address` is one of `recipients` (lower-cased already).
fn addressed_to<'a>(address: &str, mut recipients: impl Iterator<Item = &'a String>) -> bool {
    recipients.any(|r| r.eq_ignore_ascii_case(address))
}

/// Mailing-list or automatic mail: a person is not waiting for an answer.
fn is_list_or_automatic(event: &Event) -> bool {
    let envelope = &event.envelope;
    let automatic = envelope
        .auto_submitted
        .as_deref()
        .is_some_and(|v| !v.trim().eq_ignore_ascii_case("no"));
    let bulk = envelope.precedence.as_deref().is_some_and(|v| {
        ["bulk", "list", "junk"]
            .iter()
            .any(|p| v.trim().eq_ignore_ascii_case(p))
    });
    envelope.list || automatic || bulk
}

/// The message's own id without brackets; mail without one gets a stable id
/// from where it sits.
fn message_id_of(event: &Event) -> String {
    event
        .message_id
        .as_deref()
        .map(|id| id.trim().trim_matches(['<', '>']).to_owned())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| format!("{}:{}:{}", event.account, event.folder, event.uid))
}

/// The first id of `References`, else the `In-Reply-To`, else the message's own.
fn thread_ref_of(event: &Event, message_id: &str) -> String {
    event
        .envelope
        .references
        .first()
        .or_else(|| event.in_reply_to.first())
        .cloned()
        .unwrap_or_else(|| message_id.to_owned())
}

/// The first id and the latest ones.
fn trim_references(mut references: Vec<String>) -> Vec<String> {
    references.dedup();
    if references.len() > MAX_REFERENCES {
        let tail = references.split_off(references.len() - (MAX_REFERENCES - 1));
        references.truncate(1);
        references.extend(tail);
    }
    references
}

/// "Re: <subject>", without a second `Re:`.
fn reply_subject(subject: &str) -> String {
    let subject = printable(subject, 200);
    if subject
        .get(..3)
        .is_some_and(|p| p.eq_ignore_ascii_case("re:"))
    {
        subject
    } else {
        format!("Re: {subject}").trim_end().to_owned()
    }
}

/// 128 random bits in hex, for the id of a message this worker sends.
fn random_token() -> String {
    let state = RandomState::new();
    let part = |salt: u64| {
        let mut hasher = state.build_hasher();
        hasher.write_u64(salt);
        hasher.finish()
    };
    format!("{:016x}{:016x}", part(1), part(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AccountConfig, Provider, SmtpConfig, WorkerConfig};
    use crate::events::Envelope;
    use chrono::{TimeZone, Utc};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use tokio::sync::RwLock;

    #[derive(Default)]
    struct Fake {
        sent: Mutex<Vec<(String, OutMail)>>,
        reported: Mutex<Vec<InboundMessage>>,
        threads: Mutex<HashMap<String, Thread>>,
        fail_send: bool,
    }

    #[async_trait]
    impl Transport for Fake {
        async fn send(&self, account: &str, mail: OutMail) -> Result<(), Error> {
            if self.fail_send {
                return Err(Error::Handler("smtp down".into()));
            }
            self.sent.lock().unwrap().push((account.into(), mail));
            Ok(())
        }
        async fn pair(&self, _: channel::PairRequest) -> Result<channel::PairResponse, Error> {
            unreachable!()
        }
        async fn reply(&self, _: channel::ChannelReply) -> Result<channel::ReplyResponse, Error> {
            unreachable!()
        }
    }

    #[async_trait]
    impl Desk for Fake {
        async fn received(&self, message: &InboundMessage) -> Result<ReceivedResponse, Error> {
            self.reported.lock().unwrap().push(message.clone());
            Ok(ReceivedResponse {
                accepted: true,
                thread_id: Some("t1".into()),
            })
        }
    }

    #[async_trait]
    impl Threads for Fake {
        async fn get(&self, thread_ref: &str) -> Option<Thread> {
            self.threads.lock().unwrap().get(thread_ref).cloned()
        }
        async fn put(&self, thread_ref: &str, thread: &Thread) {
            self.threads
                .lock()
                .unwrap()
                .insert(thread_ref.into(), thread.clone());
        }
    }

    fn setup(fake: Fake) -> (Inbound, Arc<Fake>) {
        let mut cfg = WorkerConfig::default();
        cfg.accounts.insert(
            "ada".into(),
            AccountConfig {
                provider: Provider::Imap,
                from: "Ada <ada@demo.test>".into(),
                smtp: Some(SmtpConfig {
                    host: "smtp.demo.test".into(),
                    port: 587,
                    starttls: true,
                    username: None,
                    password: None,
                }),
                imap: Some(ImapConfig {
                    host: "imap.demo.test".into(),
                    port: 993,
                    tls: true,
                    folders: vec!["INBOX".into()],
                    sent_folder: Some("Sent".into()),
                    username: None,
                    password: None,
                }),
            },
        );
        let fake = Arc::new(fake);
        let inbound = Inbound::new(
            Arc::new(RwLock::new(Arc::new(cfg))),
            fake.clone(),
            fake.clone(),
            fake.clone(),
        );
        inbound.inbox_read("ada", true);
        (inbound, fake)
    }

    fn event(folder: &str) -> Event {
        Event {
            account: "ada".into(),
            folder: folder.into(),
            uid: 1,
            message_id: Some("m1@bob.test".into()),
            from: Some("Bob@Bob.test".into()),
            subject: Some("Lunch plans".into()),
            snippet: None,
            ts: Some(Utc.with_ymd_and_hms(2026, 12, 21, 12, 0, 0).unwrap()),
            authentication: Default::default(),
            in_reply_to: Vec::new(),
            body_head: String::new(),
            envelope: Envelope {
                from_name: Some("Bob".into()),
                to: vec!["ada@demo.test".into()],
                text: "Are you free?".into(),
                ..Envelope::default()
            },
        }
    }

    async fn reported(event: Event) -> Vec<InboundMessage> {
        let (inbound, fake) = setup(Fake::default());
        inbound.on_mail(&event).await.unwrap();
        fake.reported.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn a_mail_to_the_account_is_reported_as_to() {
        let reported = reported(event("INBOX")).await;
        let [message] = reported.as_slice() else {
            panic!("one report, got {reported:?}");
        };
        assert_eq!(message.channel, "email");
        assert_eq!(message.account.as_deref(), Some("ada"));
        assert_eq!(message.why, Some(InboundWhy::To));
        assert_eq!(message.from.id, "bob@bob.test");
        assert_eq!(message.from.label, "Bob");
        assert!(!message.from.me);
        assert_eq!(message.message_ref, "m1@bob.test");
        assert_eq!(message.thread_ref, "m1@bob.test");
        assert_eq!(message.text, "Are you free?");
        let place = message.place.as_ref().unwrap();
        assert_eq!(place.kind, InboundWhereKind::Email);
        assert_eq!(place.label.as_deref(), Some("Lunch plans"));
        assert_eq!(message.at, 1_797_854_400_000);
    }

    #[tokio::test]
    async fn the_address_in_cc_counts_and_in_neither_does_not() {
        let mut cc = event("INBOX");
        cc.envelope.to = vec!["carol@carol.test".into()];
        cc.envelope.cc = vec!["ADA@demo.test".into()];
        assert_eq!(reported(cc).await.len(), 1);

        let mut neither = event("INBOX");
        neither.envelope.to = vec!["carol@carol.test".into()];
        neither.envelope.cc = vec!["dave@dave.test".into()];
        assert!(reported(neither).await.is_empty());
    }

    #[tokio::test]
    async fn lists_and_automatic_mail_are_not_reported() {
        let mut list = event("INBOX");
        list.envelope.list = true;
        assert!(
            reported(list).await.is_empty(),
            "List-Id or List-Unsubscribe"
        );

        let mut auto = event("INBOX");
        auto.envelope.auto_submitted = Some("auto-replied".into());
        assert!(reported(auto).await.is_empty());

        let mut bulk = event("INBOX");
        bulk.envelope.precedence = Some("bulk".into());
        assert!(reported(bulk).await.is_empty());

        let mut no = event("INBOX");
        no.envelope.auto_submitted = Some("no".into());
        no.envelope.precedence = Some("first-class".into());
        assert_eq!(
            reported(no).await.len(),
            1,
            "Auto-Submitted: no is a person"
        );
    }

    #[tokio::test]
    async fn the_accounts_own_mail_is_not_reported() {
        let mut own = event("INBOX");
        own.from = Some("ada@demo.test".into());
        assert!(reported(own).await.is_empty());
    }

    #[tokio::test]
    async fn only_the_inbox_is_reported() {
        assert!(reported(event("Spam")).await.is_empty());
        assert_eq!(reported(event("inbox")).await.len(), 1);
    }

    #[tokio::test]
    async fn the_thread_ref_is_the_first_reference_else_in_reply_to_else_the_message() {
        let mut referenced = event("INBOX");
        referenced.envelope.references = vec!["root@x.test".into(), "mid@x.test".into()];
        referenced.in_reply_to = vec!["mid@x.test".into()];
        assert_eq!(reported(referenced).await[0].thread_ref, "root@x.test");

        let mut answering = event("INBOX");
        answering.in_reply_to = vec!["parent@x.test".into()];
        assert_eq!(reported(answering).await[0].thread_ref, "parent@x.test");

        assert_eq!(reported(event("INBOX")).await[0].thread_ref, "m1@bob.test");
    }

    #[tokio::test]
    async fn an_answer_to_an_item_iii_mailed_stays_with_the_channel() {
        let mut answer = event("INBOX");
        answer.in_reply_to = vec!["r_abc123.iii@demo.test".into()];
        assert!(reported(answer).await.is_empty());
        // Another domain's `.iii@` id is only somebody else's mail.
        let mut other = event("INBOX");
        other.in_reply_to = vec!["r_abc123.iii@elsewhere.test".into()];
        assert_eq!(reported(other).await.len(), 1);
    }

    #[tokio::test]
    async fn attachments_are_reported_by_name() {
        let mut with = event("INBOX");
        with.envelope.attachments = vec![iii_activity::channel::InboundAttachment {
            name: "menu.pdf".into(),
            kind: "file".into(),
        }];
        let reported = reported(with).await;
        assert_eq!(reported[0].attachments[0].name, "menu.pdf");
    }

    #[tokio::test]
    async fn the_reply_goes_to_the_sender_and_cc_the_others_without_the_account() {
        let (inbound, fake) = setup(Fake::default());
        let mut mail = event("INBOX");
        mail.envelope.to = vec!["ada@demo.test".into(), "carol@carol.test".into()];
        mail.envelope.cc = vec!["dave@dave.test".into(), "ada@demo.test".into()];
        mail.envelope.references = vec!["root@x.test".into()];
        mail.in_reply_to = vec!["root@x.test".into()];
        inbound.on_mail(&mail).await.unwrap();

        let answer = inbound
            .reply(InboundReplyRequest {
                thread_ref: "root@x.test".into(),
                text: "Yes, noon works.".into(),
                in_reply_to: Some("m1@bob.test".into()),
            })
            .await;
        let InboundReplyResponse::Sent { message_ref, at } = answer else {
            panic!("sent, got {answer:?}");
        };
        assert!(
            message_ref.ends_with(".iii-reply@demo.test"),
            "{message_ref}"
        );
        assert!(at > 0);
        let sent = fake.sent.lock().unwrap().clone();
        let [(account, mail)] = sent.as_slice() else {
            panic!("one mail");
        };
        assert_eq!(account, "ada");
        assert_eq!(mail.to, "bob@bob.test");
        assert_eq!(mail.cc, vec!["carol@carol.test", "dave@dave.test"]);
        assert_eq!(mail.subject, "Re: Lunch plans");
        assert_eq!(mail.text, "Yes, noon works.");
        assert_eq!(mail.in_reply_to.as_deref(), Some("m1@bob.test"));
        assert_eq!(mail.references, vec!["root@x.test", "m1@bob.test"]);
        assert_eq!(mail.message_id.as_deref(), Some(message_ref.as_str()));
    }

    #[tokio::test]
    async fn a_reply_without_in_reply_to_answers_the_latest_message() {
        let (inbound, fake) = setup(Fake::default());
        inbound.on_mail(&event("INBOX")).await.unwrap();
        inbound
            .reply(InboundReplyRequest {
                thread_ref: "m1@bob.test".into(),
                text: "ok".into(),
                in_reply_to: None,
            })
            .await;
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[0].1.in_reply_to.as_deref(), Some("m1@bob.test"));
        assert_eq!(sent[0].1.references, vec!["m1@bob.test"]);
    }

    #[test]
    fn re_is_not_doubled() {
        assert_eq!(reply_subject("Lunch"), "Re: Lunch");
        assert_eq!(reply_subject("Re: Lunch"), "Re: Lunch");
        assert_eq!(reply_subject("RE: Lunch"), "RE: Lunch");
        assert_eq!(reply_subject(""), "Re:");
    }

    #[tokio::test]
    async fn a_reply_in_an_unknown_thread_or_with_the_smtp_down_is_refused() {
        let (inbound, _) = setup(Fake::default());
        let unknown = inbound
            .reply(InboundReplyRequest {
                thread_ref: "nope".into(),
                text: "hi".into(),
                in_reply_to: None,
            })
            .await;
        assert_eq!(
            unknown,
            InboundReplyResponse::refused(InboundRefusalReason::Failed)
        );

        let (inbound, _) = setup(Fake {
            fail_send: true,
            ..Fake::default()
        });
        inbound.on_mail(&event("INBOX")).await.unwrap();
        let down = inbound
            .reply(InboundReplyRequest {
                thread_ref: "m1@bob.test".into(),
                text: "hi".into(),
                in_reply_to: None,
            })
            .await;
        assert_eq!(
            down,
            InboundReplyResponse::refused(InboundRefusalReason::Failed)
        );
    }

    fn sent_mail(references: &[&str], message_id: &str) -> Event {
        let mut mail = event("Sent");
        mail.from = Some("ada@demo.test".into());
        mail.message_id = Some(format!("<{message_id}>"));
        mail.envelope.from_name = Some("Ada".into());
        mail.envelope.to = vec!["bob@bob.test".into()];
        mail.envelope.text = "Noon works.".into();
        mail.envelope.references = references.iter().map(|r| r.to_string()).collect();
        mail
    }

    #[tokio::test]
    async fn a_sent_mail_in_a_reported_thread_is_reported_as_the_persons_own() {
        let (inbound, fake) = setup(Fake::default());
        inbound.on_mail(&event("INBOX")).await.unwrap();
        inbound
            .on_mail(&sent_mail(&["m1@bob.test"], "ada-1@demo.test"))
            .await
            .unwrap();
        let reported = fake.reported.lock().unwrap().clone();
        assert_eq!(reported.len(), 2);
        let own = &reported[1];
        assert!(own.from.me);
        assert_eq!(own.from.id, "ada@demo.test");
        assert_eq!(own.from.label, "Ada");
        assert_eq!(own.why, None);
        assert_eq!(own.thread_ref, "m1@bob.test");
        assert_eq!(own.message_ref, "ada-1@demo.test");
        assert_eq!(own.text, "Noon works.");
    }

    #[tokio::test]
    async fn a_sent_mail_outside_a_reported_thread_is_not_reported() {
        let (inbound, fake) = setup(Fake::default());
        inbound
            .on_mail(&sent_mail(&["other@x.test"], "ada-2@demo.test"))
            .await
            .unwrap();
        assert!(fake.reported.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_workers_own_reply_in_the_sent_folder_is_not_reported_twice() {
        let (inbound, fake) = setup(Fake::default());
        inbound.on_mail(&event("INBOX")).await.unwrap();
        let InboundReplyResponse::Sent { message_ref, .. } = inbound
            .reply(InboundReplyRequest {
                thread_ref: "m1@bob.test".into(),
                text: "ok".into(),
                in_reply_to: None,
            })
            .await
        else {
            panic!("sent");
        };
        inbound
            .on_mail(&sent_mail(&["m1@bob.test"], &message_ref))
            .await
            .unwrap();
        assert_eq!(fake.reported.lock().unwrap().len(), 1, "only Bob's mail");
    }

    #[test]
    fn references_keep_the_first_and_the_latest() {
        let ids: Vec<String> = (0..15).map(|n| format!("m{n}")).collect();
        let kept = trim_references(ids);
        assert_eq!(kept.len(), MAX_REFERENCES);
        assert_eq!(kept[0], "m0");
        assert_eq!(kept[1], "m6");
        assert_eq!(kept[9], "m14");
    }
}
