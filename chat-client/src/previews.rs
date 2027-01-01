//! What a page behind a link says of itself: its title, a line about it, a picture.
//!
//! Only the machine of who sends a message reads the page, once, and sends along what it found: opening a message tells
//! nobody that it was read. A link comes from anybody, so the page is fetched with care. Nothing but the web is
//! reached, whatever a name leads to and wherever a page sends on ([`addresses`]); nothing is told of who asks; and a
//! link that may be a secret, or does something when it is opened, is left alone ([`is_plain`]).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use iii_chat_protocol::Res;
use iii_chat_protocol::entry::{
    Content, MAX_PREVIEW_IMAGE, MAX_PREVIEW_TEXT, MAX_PREVIEWS, MAX_SITE, MAX_TITLE, MAX_URL,
    Preview, line,
};
use iii_chat_protocol::parts::said;
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::{StatusCode, Url, redirect};
use tokio::time::{Instant, timeout_at};

use crate::keywords::without_code;
use crate::personal::{PREFS, Prefs};
use crate::pictures;
use crate::session::{Session, new_id};
use crate::store::{Item, Message, Outgoing};

/// How long a message waits for them. What is there later comes to it later.
const WAIT: Duration = Duration::from_secs(2);
/// For a page with its picture.
const IN_ALL: Duration = Duration::from_secs(5);
/// The head of a page is in here, however long the rest is.
const MAX_PAGE: usize = 512 * 1024;
const MAX_REDIRECTS: usize = 3;
/// It says what asks, and not for whom.
const ASKS: &str = "Mozilla/5.0 (compatible; LinkPreview/1.0)";
/// A picture that is smaller shows nothing, one that is larger costs who looks at it.
const SIDES: std::ops::RangeInclusive<u32> = 32..=4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub text: String,
    /// The host of the link itself. A page can say that it is another, and send on to it.
    pub site: String,
    pub picture: Option<Picture>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// What may be reached.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Reach {
    /// Only what everybody reaches.
    #[default]
    Web,
    /// This machine, too: for tests, which bring their own pages.
    AndThisMachine,
}

/* a message and what it links to */

/// What is not sent yet, and why: nothing else of its conversation overtakes it meanwhile.
struct Held<'a>(&'a Session, String);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.held().remove(&self.1);
    }
}

/// A message that is queued already, and may wait for what its links say.
pub struct Saying<'a> {
    pub id: String,
    session: &'a Arc<Session>,
    links: Vec<String>,
    held: Option<(Held<'a>, String)>,
}

/// A message as it is with what waits here: its text, whom it names, and its previews.
struct Now {
    conversation: String,
    text: String,
    mentions: Vec<String>,
    previews: Vec<Preview>,
}

impl Session {
    /// The person did not say that their links are to be left alone.
    fn reads_links(&self) -> bool {
        let prefs = self.core().store.personal_as::<Prefs>(PREFS);
        prefs.is_ok_and(|prefs| prefs.unwrap_or_default().previews != Some(false))
    }

    /// What a page says of itself, for who puts its link somewhere.
    pub async fn look_at(&self, link: &str) -> Option<Page> {
        if !self.reads_links() {
            return None;
        }
        read(link, self.reach()).await
    }

    /// Queues a message, to be sent by whoever calls this. It is shown at once, and waits for what its links say of
    /// themselves for a moment; what comes after that is added to it. The same `id` twice is one message.
    pub async fn say(
        self: &Arc<Self>,
        id: Option<String>,
        conversation: &str,
        content: Content,
    ) -> Res<String> {
        self.begin(id, conversation, content)?.end().await
    }

    /// The first half of [`Self::say`], for who does something between a message that is taken and its waiting.
    pub fn begin(
        self: &Arc<Self>,
        id: Option<String>,
        conversation: &str,
        content: Content,
    ) -> Res<Saying<'_>> {
        let id = id.unwrap_or_else(new_id);
        let links = match &content {
            // Those of its words: the link of a card has the card.
            Content::Text(text) if text.previews.is_empty() && text.forward.is_none() => {
                links(text.said())
            }
            _ => Vec::new(),
        };
        let item = Item::Content { content };
        let held = if links.is_empty() || self.knows(&id)? || !self.reads_links() {
            None
        } else {
            self.held().insert(id.clone(), conversation.to_owned());
            Some((Held(self, id.clone()), conversation.to_owned()))
        };
        self.queue_as(id.clone(), conversation, item)?;
        Ok(Saying {
            id,
            session: self,
            links,
            held,
        })
    }

    /// Queues another text for a message of this person. The previews of links that are not in it any more go, those of
    /// new links come a moment later; what the person took away does not come back. With `stay` only the previews of
    /// these addresses are kept.
    pub fn say_again(
        self: &Arc<Self>,
        message: &Message,
        text: &str,
        stay: Option<&[String]>,
    ) -> Res<()> {
        let ending = message.more.ending();
        let before = self.as_it_is(&message.id)?;
        let before = before.map_or((Vec::new(), Vec::new()), |now| {
            (links(said(&now.text, &ending)), now.previews)
        });
        let (text, mentions) = self.words_again(message, text);
        let now = links(said(&text, &ending));
        let mut kept = before.1.clone();
        kept.retain(|preview| {
            now.contains(&preview.url) && stay.is_none_or(|stay| stay.contains(&preview.url))
        });
        let content = Content::Edit {
            target: message.id.clone(),
            mentions,
            text,
            previews: (kept.len() != before.1.len()).then_some(kept),
        };
        self.queue(&message.conversation, Item::Content { content })?;
        let new: Vec<String> = now.into_iter().filter(|l| !before.0.contains(l)).collect();
        if !new.is_empty() && self.reads_links() {
            let (session, id) = (self.clone(), message.id.clone());
            let to = message.conversation.clone();
            tokio::spawn(async move {
                let previews = session.read_links(&to, new).await;
                session.previews_came(&id, previews).await;
            });
        }
        Ok(())
    }

    /// What these links say of themselves, in their order, their pictures put into the conversation.
    async fn read_links(self: &Arc<Self>, conversation: &str, links: Vec<String>) -> Vec<Preview> {
        let reading: Vec<_> = links
            .into_iter()
            .map(|link| {
                let (session, to) = (self.clone(), conversation.to_owned());
                tokio::spawn(async move { session.preview(&to, link).await })
            })
            .collect();
        let mut previews = Vec::new();
        for one in reading {
            previews.extend(one.await.ok().flatten());
        }
        previews
    }

    async fn preview(&self, conversation: &str, url: String) -> Option<Preview> {
        let page = read(&url, self.reach()).await?;
        let image = match page.picture {
            Some(p) => {
                let size = Some((p.width, p.height));
                let put = self.put_file(
                    conversation,
                    "preview",
                    p.mime,
                    size,
                    &p.data,
                    MAX_PREVIEW_IMAGE,
                );
                put.await.ok()
            }
            None => None,
        };
        if let Some(image) = &image {
            self.core().store.drop_upload(&image.id).ok()?;
        }
        let preview = Preview {
            url,
            title: page.title,
            text: page.text,
            site: page.site,
            image,
        };
        preview.check().is_ok().then_some(preview)
    }

    /// The message with what waits here already done to it. None: it is not there any more.
    fn as_it_is(&self, id: &str) -> Res<Option<Now>> {
        let core = self.core();
        let Some(message) = core.store.message(id)?.filter(|m| !m.deleted) else {
            return Ok(None);
        };
        let mut now = Now {
            conversation: message.conversation,
            text: message.text,
            mentions: message.mentions,
            previews: message.previews,
        };
        for out in core.store.outbox()? {
            match out.item {
                Item::Delete { target, .. } if target == id => return Ok(None),
                Item::Content {
                    content:
                        Content::Edit {
                            target,
                            text,
                            mentions,
                            previews,
                        },
                } if target == id && out.error.is_none() => {
                    (now.text, now.mentions) = (text, mentions);
                    now.previews = previews.unwrap_or(now.previews);
                }
                _ => {}
            }
        }
        Ok(Some(now))
    }

    /// Adds what was found to a message that waits here, or, by an edit that is none to who reads it, to one that was
    /// sent. Only for links that are in it still.
    fn add_previews(&self, id: &str, found: Vec<Preview>) -> Res<()> {
        if found.is_empty() {
            return Ok(());
        }
        let waits = self.core().store.outbox()?.into_iter().find(|o| o.id == id);
        if let Some(mut out) = waits {
            if let Item::Content {
                content: Content::Text(text),
            } = &mut out.item
            {
                text.previews = found;
            }
            return self.queue_again(&out);
        }
        let Some(now) = self.as_it_is(id)? else {
            return Ok(());
        };
        let links = links(&now.text);
        let mut previews = now.previews.clone();
        for preview in found {
            let there = previews.iter().any(|p| p.url == preview.url);
            if links.contains(&preview.url) && !there {
                previews.push(preview);
            }
        }
        previews.sort_by_key(|p| links.iter().position(|link| *link == p.url));
        previews.truncate(MAX_PREVIEWS);
        if previews == now.previews {
            return Ok(());
        }
        let content = Content::Edit {
            target: id.to_owned(),
            text: now.text,
            mentions: now.mentions,
            previews: Some(previews),
        };
        self.queue(&now.conversation, Item::Content { content })
            .map(drop)
    }

    /// The same for what was found after the message went on its way.
    async fn previews_came(&self, id: &str, found: Vec<Preview>) {
        let added = {
            // What is being sent at this moment is not changed under way.
            let _line = self.line.lock().await;
            self.add_previews(id, found)
        };
        let sent = match added {
            Ok(()) => self.send_waiting().await,
            Err(error) => Err(error),
        };
        if let Err(error) = sent {
            tracing::debug!(%error, "previews that came late wait, or do not go");
        }
    }

    fn queue_again(&self, out: &Outgoing) -> Res<()> {
        self.core().store.queue_again(out)?;
        self.note_of(out);
        Ok(())
    }
}

impl Saying<'_> {
    pub async fn end(self) -> Res<String> {
        let Self {
            id,
            session,
            links,
            held,
        } = self;
        let Some((_held, to)) = held else {
            return Ok(id);
        };
        let reads = session.clone();
        let mut reading = tokio::spawn(async move { reads.read_links(&to, links).await });
        match tokio::time::timeout(WAIT, &mut reading).await {
            Ok(previews) => session.add_previews(&id, previews.unwrap_or_default())?,
            Err(_) => {
                let (session, id) = (session.clone(), id.clone());
                tokio::spawn(async move {
                    if let Ok(previews) = reading.await {
                        session.previews_came(&id, previews).await;
                    }
                });
            }
        }
        Ok(id)
    }
}

/* which links */

/// The first links of a text, as they are written in it, without those in code.
pub fn links(text: &str) -> Vec<String> {
    let text = without_code(text);
    let mut found: Vec<String> = Vec::new();
    let mut rest = text.as_str();
    let mut before = ' ';
    while found.len() < MAX_PREVIEWS {
        let Some(at) = rest.find("http") else { break };
        before = rest[..at].chars().next_back().unwrap_or(before);
        let labelled = rest[..at].ends_with("](");
        rest = &rest[at..];
        let begins = rest.starts_with("https://") || rest.starts_with("http://");
        if !begins || before.is_alphanumeric() {
            (rest, before) = (&rest[4..], 'p');
            continue;
        }
        let ends = |c: char| c.is_whitespace() || matches!(c, '<' | '>') || labelled && c == ')';
        let long = &rest[..rest.find(ends).unwrap_or(rest.len())];
        let link = if labelled { long } else { without_end(long) };
        if link.len() <= MAX_URL && !found.iter().any(|known| known == link) {
            found.push(link.to_owned());
        }
        rest = &rest[long.len()..];
        before = ' ';
    }
    found
}

/// Without the marks that end the sentence, not the address, as the page draws it (`trimUrl` in ui/src/parse.ts).
fn without_end(link: &str) -> &str {
    let marks: &[char] = &['.', ',', ';', ':', '!', '?', '\'', '"', '*', '_', '~'];
    let mut link = link.trim_end_matches(marks);
    while link.ends_with(')') && link.matches(')').count() > link.matches('(').count() {
        link = &link[..link.len() - 1];
    }
    link
}

/// Whether a stranger may open it: no name and password in it, nothing that looks like a key, and nothing that is
/// opened once or does something then.
fn is_plain(url: &Url) -> bool {
    /// In the name of what is after the `?`.
    const KEYS: &[&str] = &[
        "token",
        "secret",
        "signature",
        "password",
        "passwd",
        "apikey",
        "credential",
        "session",
        "ticket",
        "invit",
    ];
    /// As the whole name, or a part of it.
    const SHORT: &[&str] = &[
        "key", "sig", "auth", "code", "otp", "jwt", "sid", "pwd", "pass", "nonce", "hash", "magic",
    ];
    /// They only say where somebody came from.
    const FROM: &[&str] = &["fbclid", "gclid", "msclkid", "igsh"];
    /// In the path, whatever comes after.
    const DOES: &[&str] = &["unsubscribe", "logout", "log-out", "signout", "sign-out"];
    /// In the path, with something after it.
    const ONCE: &[&str] = &[
        "confirm",
        "confirmation",
        "verify",
        "verification",
        "activate",
        "activation",
        "reset",
        "reset-password",
        "password-reset",
        "invite",
        "invites",
        "invitation",
        "invitations",
        "join",
        "magic",
        "magic-link",
        "magiclink",
        "one-time",
        "onetime",
        "otp",
        "token",
        "tokens",
        "accept",
        "redeem",
    ];
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let mut asked = url.query_pairs();
    let secret = asked.any(|(name, value)| {
        let name = name.to_lowercase();
        if name.starts_with("utm_") || FROM.contains(&name.as_str()) {
            return false;
        }
        KEYS.iter().any(|key| name.contains(key))
            || name
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|part| SHORT.contains(&part))
            || is_opaque(&value)
    });
    let path = url.path().to_lowercase();
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let once = parts.iter().enumerate().any(|(at, part)| {
        DOES.contains(part)
            || ONCE.contains(part) && (at + 1 < parts.len() || url.query().is_some())
    });
    !secret && !once
}

/// Letters and numbers without a word in them, as keys are.
fn is_opaque(value: &str) -> bool {
    value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|run| {
            run.len() >= 20
                && run.bytes().any(|b| b.is_ascii_digit())
                && run.bytes().any(|b| b.is_ascii_alphabetic())
        })
}

/// Where a page sends who is not signed in. It says nothing of what the link is about.
fn is_sign_in(url: &Url) -> bool {
    const PATHS: &[&str] = &[
        "login",
        "log-in",
        "signin",
        "sign-in",
        "sign_in",
        "sso",
        "oauth",
        "oauth2",
        "saml",
        "authorize",
        "accounts",
    ];
    const HOSTS: &[&str] = &["login.", "accounts.", "auth.", "sso.", "signin."];
    let host = url.host_str().unwrap_or_default();
    let path = url.path().to_lowercase();
    HOSTS.iter().any(|h| host.starts_with(h))
        || path.split(['/', '.']).any(|part| PATHS.contains(&part))
}

/* where to */

/// Whether everybody reaches this address: not this machine, nor what is only around it, such as a router or the
/// service that gives a computer in a cloud its keys.
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_4(address),
        IpAddr::V6(address) => is_public_6(address),
    }
}

fn is_public_4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(a == 0
        || address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_documentation()
        // Between a provider and its customers.
        || a == 100 && (64..128).contains(&b)
        || a == 192 && b == 0 && c == 0
        || a == 192 && b == 88 && c == 99
        || a == 198 && (b == 18 || b == 19)
        // To many, and what is kept for later.
        || a >= 224)
}

fn is_public_6(address: Ipv6Addr) -> bool {
    let parts = address.segments();
    let inner = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        is_public_4(Ipv4Addr::new(a, b, c, d))
    };
    match parts {
        // An address of the old kind, as a network without them writes it.
        [0x64, 0xff9b, 0, 0, 0, 0, high, low] => inner(high, low),
        // One inside another, which leads out of a tunnel somewhere else.
        [0x2002, ..] | [0x2001, 0, ..] => false,
        // For documents, for tests.
        [0x2001, 0xdb8, ..] | [0x2001, 2, 0, ..] | [0x3fff, 0..=0xfff, ..] => false,
        // All that is given out begins with these three bits.
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// The address of this machine that a connection there would come from. Nothing is sent.
fn own_side(to: SocketAddr) -> Option<IpAddr> {
    let any: SocketAddr = match to {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let socket = std::net::UdpSocket::bind(any).ok()?;
    socket.connect(to).ok()?;
    socket.local_addr().ok().map(|own| own.ip())
}

/// Whether an address is this machine's own, or in its network: with IPv6, what stands beside it at home has an address
/// of the whole web, too, and begins with the same 48 bits.
fn is_near(to: SocketAddr, own: Option<IpAddr>) -> bool {
    match (to.ip(), own) {
        (IpAddr::V6(to), Some(IpAddr::V6(own))) => to.segments()[..3] == own.segments()[..3],
        (to, own) => Some(to) == own,
    }
}

/// Where the host of a link really is. None when any of its addresses is not of the web: the connection goes to one of
/// these, and the name is not asked a second time.
async fn addresses(url: &Url, reach: Reach) -> Option<Vec<SocketAddr>> {
    let port = url.port_or_known_default()?;
    let here = reach == Reach::AndThisMachine;
    if !matches!(url.scheme(), "http" | "https") || !(here || matches!(port, 80 | 443)) {
        return None;
    }
    let host = url.host_str()?.trim_matches(['[', ']']);
    let found: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(address) => vec![SocketAddr::new(address, port)],
        Err(_) => tokio::net::lookup_host((host, port)).await.ok()?.collect(),
    };
    let fits = |a: &SocketAddr| {
        is_public(a.ip()) && !is_near(*a, own_side(*a)) || here && a.ip().is_loopback()
    };
    (!found.is_empty() && found.iter().all(fits)).then_some(found)
}

/* reading */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Page,
    Picture,
}

struct Answer {
    url: Url,
    /// As the server says it, in small letters.
    kind: String,
    data: Vec<u8>,
}

async fn get(mut url: Url, what: What, reach: Reach) -> Option<Answer> {
    for _ in 0..=MAX_REDIRECTS {
        if !is_plain(&url) || what == What::Page && is_sign_in(&url) {
            return None;
        }
        let to = addresses(&url, reach).await?;
        let client = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            // It would connect somewhere by itself, and what was checked here would count for nothing.
            .no_proxy()
            .resolve_to_addrs(url.host_str()?, &to)
            .referer(false)
            .user_agent(ASKS)
            .build()
            .ok()?;
        let accept = match what {
            What::Page => "text/html,application/xhtml+xml",
            What::Picture => "image/png,image/jpeg,image/webp,image/gif",
        };
        let mut answer = client
            .get(url.clone())
            .header(ACCEPT, accept)
            .send()
            .await
            .ok()?;
        if answer.status().is_redirection() {
            let next = answer.headers().get(LOCATION)?.to_str().ok()?;
            url = url.join(next).ok()?;
            continue;
        }
        if answer.status() != StatusCode::OK {
            return None;
        }
        let kind = answer.headers().get(CONTENT_TYPE)?.to_str().ok()?;
        let kind = kind.to_lowercase();
        let fits = match what {
            What::Page => ["text/html", "application/xhtml+xml"],
            // Which one it is, its bytes say.
            What::Picture => ["image/", "application/octet-stream"],
        };
        if !fits.iter().any(|fit| kind.starts_with(fit)) {
            return None;
        }
        let most = match what {
            What::Page => MAX_PAGE,
            What::Picture => MAX_PREVIEW_IMAGE as usize,
        };
        let mut data = Vec::new();
        while let Some(part) = answer.chunk().await.ok()? {
            data.extend_from_slice(&part);
            if data.len() > most {
                if what == What::Picture {
                    return None;
                }
                data.truncate(most);
                break;
            }
        }
        return Some(Answer { url, kind, data });
    }
    None
}

/// What the page of a link says of itself, when it is there within five seconds and may be read.
pub async fn read(link: &str, reach: Reach) -> Option<Page> {
    let until = Instant::now() + IN_ALL;
    let url = Url::parse(link).ok()?;
    let site = url.host_str()?.trim_start_matches("www.").to_owned();
    let page = timeout_at(until, get(url, What::Page, reach))
        .await
        .ok()??;
    let head = Head::of(&words(&page.data, &page.kind));
    let title = line(&head.title?, MAX_TITLE);
    if title.is_empty() {
        return None;
    }
    let picture = match head.picture.and_then(|at| page.url.join(&at).ok()) {
        Some(at) => timeout_at(until, picture(at, reach)).await.ok().flatten(),
        None => None,
    };
    Some(Page {
        title,
        text: line(&head.text.unwrap_or_default(), MAX_PREVIEW_TEXT),
        site: line(&site, MAX_SITE),
        picture,
    })
}

async fn picture(url: Url, reach: Reach) -> Option<Picture> {
    let data = get(url, What::Picture, reach).await?.data;
    let (mime, width, height) = pictures::look(&data)?;
    (SIDES.contains(&width) && SIDES.contains(&height)).then_some(Picture {
        mime,
        width,
        height,
        data,
    })
}

/* what is in it */

/// The page as text. Older pages say that they are written in the letters of western Europe, one byte each.
fn words(data: &[u8], kind: &str) -> String {
    let begin = String::from_utf8_lossy(&data[..data.len().min(1024)]).to_lowercase();
    let says = |text: &str| {
        let after = text.split_once("charset=").map(|(_, after)| after)?;
        let name = after.trim_start_matches(['"', '\'']);
        let end = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
        Some(name[..end.unwrap_or(name.len())].to_owned())
    };
    let set = says(kind).or_else(|| says(&begin)).unwrap_or_default();
    if !matches!(set.as_str(), "iso-8859-1" | "windows-1252" | "latin1") {
        return String::from_utf8_lossy(data).into_owned();
    }
    /// 0x80 to 0x9f, which that set does not use, are these in the one that everybody means.
    const MARKS: [char; 32] = [
        '€', ' ', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', ' ', 'Ž', ' ', ' ', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', ' ', 'ž', 'Ÿ',
    ];
    data.iter()
        .map(|b| match b {
            0x80..=0x9f => MARKS[usize::from(b - 0x80)],
            b => char::from(*b),
        })
        .collect()
}

/// What the head of a page says for others to show.
#[derive(Debug, Default, PartialEq, Eq)]
struct Head {
    title: Option<String>,
    text: Option<String>,
    picture: Option<String>,
}

impl Head {
    fn of(page: &str) -> Self {
        let mut said: Vec<(String, String)> = Vec::new();
        let mut title = None;
        let mut rest = page;
        while let Some(at) = rest.find('<') {
            rest = &rest[at + 1..];
            if let Some(comment) = rest.strip_prefix("!--") {
                rest = after(comment, "-->");
                continue;
            }
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
            let name = rest[..end.unwrap_or(rest.len())].to_ascii_lowercase();
            rest = &rest[name.len()..];
            match name.as_str() {
                "meta" => {
                    let (of, left) = attributes(rest);
                    rest = left;
                    let get = |name: &str| of.iter().find(|(n, _)| n == name).map(|(_, v)| v);
                    if let (Some(name), Some(value)) =
                        (get("property").or_else(|| get("name")), get("content"))
                    {
                        said.push((name.to_ascii_lowercase(), value.clone()));
                    }
                }
                "title" if title.is_none() => {
                    rest = attributes(rest).1;
                    let end = find(rest, "</title").unwrap_or(rest.len());
                    title = Some(plain(&rest[..end]));
                    rest = &rest[end..];
                }
                // What looks like a tag in there is none.
                "script" | "style" | "svg" | "template" => {
                    let close = format!("</{name}");
                    rest = &rest[find(rest, &close).unwrap_or(rest.len())..];
                }
                // Nothing of it is in what follows.
                "body" if title.is_some() => break,
                _ => {}
            }
        }
        let first = |names: &[&str]| {
            names.iter().find_map(|name| {
                let found = said.iter().find(|(n, v)| n == name && !v.trim().is_empty());
                found.map(|(_, value)| value.clone())
            })
        };
        Self {
            title: first(&["og:title", "twitter:title"]).or(title),
            text: first(&["og:description", "description", "twitter:description"]),
            picture: first(&[
                "og:image:secure_url",
                "og:image",
                "og:image:url",
                "twitter:image",
                "twitter:image:src",
            ]),
        }
    }
}

/// Where `what`, in small letters, begins, however it is written.
fn find(text: &str, what: &str) -> Option<usize> {
    let (text, what) = (text.as_bytes(), what.as_bytes());
    text.windows(what.len())
        .position(|window| window.eq_ignore_ascii_case(what))
}

fn after<'a>(text: &'a str, mark: &str) -> &'a str {
    text.find(mark).map_or("", |at| &text[at + mark.len()..])
}

/// The names and values up to the end of a tag, and what comes after it.
fn attributes(mut rest: &str) -> (Vec<(String, String)>, &str) {
    let mut all = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/'));
        let name = &rest[..end.unwrap_or(rest.len())];
        if name.is_empty() && !rest.starts_with('=') {
            return (all, rest.strip_prefix('>').unwrap_or(rest));
        }
        rest = rest[name.len()..].trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let (found, left) = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let inner = &value[1..];
                match inner.split_once(quote) {
                    Some(found) => found,
                    None => (inner, ""),
                }
            }
            _ => value.split_at(
                value
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(value.len()),
            ),
        };
        all.push((name.to_ascii_lowercase(), plain(found)));
        rest = left;
    }
}

/// The letters from 0xa0 on by the names that pages give them, in order.
const LETTERS: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn \
sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml \
Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times \
Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute \
ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml \
yacute thorn yuml";

fn letter(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "bull" => '•',
        "euro" => '€',
        "trade" => '™',
        name => {
            let at = LETTERS.split_whitespace().position(|known| known == name)?;
            char::from_u32(0xa0 + u32::try_from(at).ok()?)?
        }
    })
}

/// `caf&eacute; &amp; co` as people read it.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // The longest name has eight.
        let end = rest.char_indices().take(10).find(|(_, c)| *c == ';');
        let known = end.and_then(|(end, _)| Some((letter(&rest[1..end])?, end)));
        match known {
            Some((letter, end)) => {
                out.push(letter);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_links_of_a_text() {
        for (text, expected) in [
            ("no link", &[][..]),
            ("see https://example.com/a.", &["https://example.com/a"]),
            (
                "(https://example.com/a_(b))",
                &["https://example.com/a_(b)"],
            ),
            (
                "[the page](https://example.com/x?y=1) and <http://b.example>",
                &["https://example.com/x?y=1", "http://b.example"],
            ),
            ("`https://example.com` and xhttps://a.example", &[]),
            ("```\nhttps://example.com\n```", &[]),
            (
                "https://a.example https://a.example https://b.example",
                &["https://a.example", "https://b.example"],
            ),
            ("httpx https://é.example/ação!", &["https://é.example/ação"]),
            (
                "ftp://a.example file:///etc/passwd javascript:alert(1)",
                &[],
            ),
        ] {
            assert_eq!(links(text), expected, "{text}");
        }
        let many: Vec<String> = (0..9).map(|n| format!("https://{n}.example")).collect();
        assert_eq!(links(&many.join(" ")).len(), MAX_PREVIEWS);
        assert!(links(&format!("https://example.com/{}", "a".repeat(MAX_URL))).is_empty());
    }

    #[test]
    fn what_may_be_a_secret_is_left_alone() {
        let plain = |link: &str| is_plain(&Url::parse(link).unwrap());
        for link in [
            "https://example.com",
            "https://www.example.com/watch?v=dQw4w9WgXcQ&t=42s",
            "https://example.com/a?utm_campaign=x&fbclid=IwAR0abcdefghij0123456789abcdef",
            "https://example.com/search?q=launch+plan&page=2",
            "https://github.com/iii-hq/workers/commit/2a8b6d2f0c1e4b5a9d7c3e1f2a8b6d2f0c1e4b5a",
            "https://example.com/docs/reset",
            "https://example.com/blog/how-to-verify-a-token",
            "https://example.com/?campaign=the_launch_of_january_2027",
        ] {
            assert!(plain(link), "{link}");
        }
        for link in [
            "https://example.com/?sid=1",
            "https://ana:secret@example.com/",
            "https://ana@example.com/",
            "https://example.com/?access_token=1",
            "https://bucket.example.com/a.pdf?X-Amz-Signature=abc",
            "https://example.com/cb?code=123",
            "https://example.com/a?key=1",
            "https://example.com/file?d=9f8e7d6c5b4a39281706f5e4",
            "https://example.com/unsubscribe",
            "https://example.com/users/logout",
            "https://example.com/reset-password/abc",
            "https://example.com/verify?email=ana",
            "https://chat.example.com/join/abc",
        ] {
            assert!(!plain(link), "{link}");
        }
    }

    #[test]
    fn only_the_web_is_reached() {
        for address in [
            "93.184.216.34",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "64:ff9b::5db8:d822",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "0.0.0.0",
            "10.0.0.1",
            "100.100.100.200",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.1",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:93.184.216.34",
            "64:ff9b::a9fe:a9fe",
            "2001:0:1::1",
            "2001:db8::1",
            "2002:7f00:1::",
            "fc00::1",
            "fd00:ec2::254",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn what_stands_beside_this_machine_is_not_of_the_web() {
        let near = |to: &str, own: &str| {
            let to = SocketAddr::new(to.parse().unwrap(), 80);
            is_near(to, own.parse().ok())
        };
        // A camera in the same home, in another part of its network, and the machine itself.
        assert!(near("2804:14c:5b:1::20", "2804:14c:5b:1::7"));
        assert!(near("2804:14c:5b:ff::20", "2804:14c:5b:1::7"));
        assert!(near("93.184.216.34", "93.184.216.34"));
        assert!(!near("2606:2800:21f:cb07::1", "2804:14c:5b:1::7"));
        assert!(!near("93.184.216.34", "192.168.0.7"));
        // Without a way there, no address of its own.
        assert!(!near("2606:2800:21f:cb07::1", ""));
    }

    #[tokio::test]
    async fn however_an_address_is_written() {
        for link in [
            "http://127.0.0.1/",
            "http://localhost/",
            "http://[::1]/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://0177.0.0.1/",
            "http://[::ffff:10.0.0.1]/",
            "http://169.254.169.254/latest/meta-data/",
            "https://93.184.216.34:8443/",
            "ftp://93.184.216.34/",
        ] {
            let url = Url::parse(link).unwrap();
            assert_eq!(addresses(&url, Reach::Web).await, None, "{link}");
        }
        let url = Url::parse("https://93.184.216.34/").unwrap();
        assert!(addresses(&url, Reach::Web).await.is_some());
        // Tests reach this machine, and nothing else around it.
        for (link, reached) in [("http://127.0.0.1:9/", true), ("http://10.0.0.1/", false)] {
            let url = Url::parse(link).unwrap();
            let found = addresses(&url, Reach::AndThisMachine).await;
            assert_eq!(found.is_some(), reached, "{link}");
        }
    }

    #[test]
    fn what_a_page_says_of_itself() {
        let head = Head::of(
            r#"<!doctype html><!-- <title>no</title> --><html><head>
            <script>document.write("<title>not this</title>")</script>
            <META content='A caf&eacute; &amp; more &#8212; &#x1F680;' name="Description"/>
            <title data-x="a>b">The
              title</title><meta property=og:image content=/a.png>
            <meta property="og:title" content="">
            </head><body><title>nor this</title><meta name="twitter:title" content="late">"#,
        );
        assert_eq!(line(&head.title.unwrap(), 300), "The title");
        assert_eq!(head.text.unwrap(), "A café & more — 🚀");
        assert_eq!(head.picture.unwrap(), "/a.png");

        let named = Head::of("<title>Site</title><meta property='og:title' content='Page'>");
        assert_eq!(named.title.unwrap(), "Page");
        for broken in [
            "",
            "<",
            "<meta",
            "<meta content=\"x",
            "<title>",
            "<script>",
            "&#",
            "<!--",
        ] {
            let head = Head::of(broken);
            assert!(head.title.unwrap_or_default().is_empty(), "{broken}");
        }
        assert_eq!(
            plain("a & b &unknown; &#xffffffff; &"),
            "a & b &unknown; &#xffffffff; &"
        );
    }

    #[test]
    fn older_pages_keep_their_accents() {
        let latin = b"<meta charset=\"iso-8859-1\"><title>Caf\xe9 \x96 S\xe3o Paulo</title>";
        let title = |data: &[u8], kind: &str| Head::of(&words(data, kind)).title.unwrap();
        assert_eq!(title(latin, "text/html"), "Café – São Paulo");
        let utf = "<title>Café – São Paulo</title>".as_bytes();
        assert_eq!(title(utf, "text/html; charset=utf-8"), "Café – São Paulo");
        assert_eq!(title(utf, "text/html"), "Café – São Paulo");
    }
}
