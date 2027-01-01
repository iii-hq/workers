//! What the links of a message say of themselves, from pages on this machine.

mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_chat_client::personal::PREFS;
use iii_chat_client::previews::{Reach, read};
use iii_chat_client::store::Message;
use iii_chat_protocol::entry::Content;
use serde_json::json;
use support::{Device, Hub, people};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A web server with some pages, and what it was asked.
struct Web {
    at: String,
    asked: Arc<Mutex<Vec<String>>>,
}

fn picture(side: u8, size: usize) -> Vec<u8> {
    let head = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    let mut data = [&head[..], &[0, 0, 0, side, 0, 0, 0, side]].concat();
    data.resize(size, 7);
    data
}

async fn answer(mut to: TcpStream, asked: Arc<Mutex<Vec<String>>>) -> std::io::Result<()> {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(to.read_u8().await?);
    }
    let request = String::from_utf8(request).unwrap();
    asked.lock().unwrap().push(request.to_lowercase());
    let path = request.split(' ').nth(1).unwrap().to_owned();
    let page = |title: &str, more: &str| {
        let head = format!("<title>{title}</title><meta property=og:image content=/a.png>");
        format!("<!doctype html><head>{head}{more}</head>").into_bytes()
    };
    let html = "content-type: text/html; charset=utf-8";
    let moved = |to: &str| {
        (
            format!("location: {to}\r\ncontent-type: text/html"),
            Vec::new(),
        )
    };
    let name = path.trim_start_matches('/').split('?').next().unwrap();
    let (status, (head, body)) = match name {
        "launch" => {
            let about = "<meta name=description content='What ships in Março &amp; why'>";
            (200, (html.into(), page("Lançamento", about)))
        }
        "a.png" => (200, ("content-type: image/png".into(), picture(64, 900))),
        "soon" => {
            tokio::time::sleep(Duration::from_millis(400)).await;
            (200, (html.into(), page("Soon", "")))
        }
        "slow" => {
            tokio::time::sleep(Duration::from_millis(2_300)).await;
            (200, (html.into(), page("Slow", "")))
        }
        "never" => {
            tokio::time::sleep(Duration::from_secs(60)).await;
            (200, (html.into(), page("Never", "")))
        }
        "huge" => {
            let rest = "x".repeat(8 * 1024 * 1024);
            (200, (html.into(), page("Huge", &rest)))
        }
        "large-picture" => {
            let body = "<title>Large</title><meta property=og:image content=/large.png>";
            (200, (html.into(), body.into()))
        }
        "large.png" => {
            let data = picture(64, 600 * 1024);
            (200, ("content-type: image/png".into(), data))
        }
        "page-as-picture" => {
            let body = "<title>Odd</title><meta property=og:image content=/launch>";
            (200, (html.into(), body.into()))
        }
        "near" => {
            let body = "<title>Near</title><meta property=og:image content=http://10.0.0.1/a.png>";
            (200, (html.into(), body.into()))
        }
        "text" => (200, ("content-type: text/plain".into(), page("Text", ""))),
        "nameless" => (200, (html.into(), b"<p>nothing".to_vec())),
        "to-router" => (302, moved("http://192.168.1.1/admin")),
        "to-keys" => (302, moved("http://169.254.169.254/latest/meta-data/")),
        "to-file" => (302, moved("file:///etc/passwd")),
        "to-login" => (302, moved("/login?next=/launch")),
        "login" => (200, (html.into(), page("Sign in", ""))),
        "three" => (301, moved("/two")),
        "two" => (302, moved("/one")),
        "one" => (307, moved("/launch")),
        "four" => (301, moved("/three")),
        "loop" => (301, moved("/loop")),
        _ => (404, (html.into(), page("Not found", ""))),
    };
    let head = format!(
        "HTTP/1.1 {status} X\r\n{head}\r\nset-cookie: who=ana\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    to.write_all(head.as_bytes()).await?;
    to.write_all(&body).await
}

impl Web {
    async fn open() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::default());
        let heard = Arc::clone(&asked);
        tokio::spawn(async move {
            while let Ok((to, _)) = listener.accept().await {
                tokio::spawn(answer(to, Arc::clone(&heard)));
            }
        });
        Self { at, asked }
    }

    fn page(&self, name: &str) -> String {
        format!("{}/{name}", self.at)
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

/// Sends as `chat-client::message::send` does.
async fn say(device: &Device, conversation: &str, text: &str) -> String {
    let content = Content::Text(device.session.content(text, None, vec![], false));
    let id = device
        .session
        .say(None, conversation, content)
        .await
        .unwrap();
    device.session.send_waiting().await.unwrap();
    id
}

fn message(device: &Device, id: &str) -> Message {
    device.session.core().store.message(id).unwrap().unwrap()
}

fn titles(device: &Device, id: &str) -> Vec<String> {
    let previews = message(device, id).previews;
    previews.into_iter().map(|p| p.title).collect()
}

/// Until what goes on in the background shows.
async fn until(what: impl Fn() -> bool) {
    let since = Instant::now();
    while !what() {
        assert!(since.elapsed() < Duration::from_secs(8), "it never came");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn two_people(hub: &Arc<Hub>) -> (Device, Device) {
    let (ana, _) = hub.person("ana").await;
    let (bia, _) = hub.person("bia").await;
    ana.hear().await;
    ana.session.set_reach(Reach::AndThisMachine);
    (ana, bia)
}

#[tokio::test]
async fn a_message_brings_what_its_link_says_and_nobody_else_asks() {
    let hub = Hub::new();
    let web = Web::open().await;
    let (ana, bia) = two_people(&hub).await;
    let direct = ana.session.open_direct(&people(&["bia"])).await.unwrap();
    let link = web.page("launch");
    let id = say(&ana, &direct, &format!("Look: {link}.")).await;
    bia.hear().await;
    let m = message(&bia, &id);
    let [preview] = m.previews.as_slice() else {
        panic!("one preview")
    };
    assert_eq!(
        (
            preview.url.as_str(),
            preview.title.as_str(),
            preview.text.as_str()
        ),
        (link.as_str(), "Lançamento", "What ships in Março & why")
    );
    assert_eq!(preview.site, "127.0.0.1");
    // It came with the message, and not after it.
    assert_eq!((m.edited, m.edits.len()), (None, 0));

    // The page and its picture, once each, by who sent it.
    let image = preview.image.clone().unwrap();
    let (_, data) = bia.session.get_file(&id, &image.id).await.unwrap();
    assert_eq!((data, image.width), (picture(64, 900), Some(64)));
    assert_eq!(web.asked(), 2);
    for asked in web.asked.lock().unwrap().iter() {
        assert!(asked.contains("user-agent: mozilla/5.0 (compatible; linkpreview/1.0)"));
        for word in ["cookie", "referer", "ana", "chat"] {
            assert!(!asked.contains(word), "{word} in {asked}");
        }
    }
    // The server of the team learns nothing of it in a private conversation.
    assert!(!hub.holds("Lançamento") && !hub.holds(&"\u{7}".repeat(64)));
}

#[tokio::test]
async fn what_is_written_meanwhile_waits_behind_it() {
    let hub = Hub::new();
    let web = Web::open().await;
    let (ana, bia) = two_people(&hub).await;
    let general = ana.general();
    let link = web.page("soon");
    let first = say(&ana, &general, &link);
    let second = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        say(&ana, &general, "and this").await;
        // Another conversation waits for nothing.
        let own = ana.session.open_direct(&[]).await.unwrap();
        say(&ana, &own, "a note").await;
        assert_eq!((ana.said(&own).len(), ana.said(&general).len()), (1, 0));
    };
    let (id, ()) = tokio::join!(first, second);
    bia.hear().await;
    let said = [format!("ana: {link}"), "ana: and this".into()];
    assert_eq!(bia.said(&general), said);
    // With the message, not after it.
    assert_eq!(
        (titles(&bia, &id), message(&bia, &id).edits.len()),
        (vec!["Soon".into()], 0)
    );
}

#[tokio::test]
async fn a_slow_page_holds_nothing_up_and_comes_later() {
    let hub = Hub::new();
    let web = Web::open().await;
    let (ana, bia) = two_people(&hub).await;
    let general = ana.general();
    let since = Instant::now();
    let first = async {
        let id = say(&ana, &general, &web.page("slow")).await;
        assert!(since.elapsed() < Duration::from_millis(2_250));
        id
    };
    let second = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        // It is seen at once here, and what is written after it does not overtake it.
        let waits = ana.session.core().store.outbox().unwrap();
        assert_eq!(waits.len(), 1);
        say(&ana, &general, "and this").await;
    };
    let (id, ()) = tokio::join!(first, second);
    bia.hear().await;
    assert_eq!(
        bia.said(&general),
        [format!("ana: {}", web.page("slow")), "ana: and this".into()]
    );
    assert!(titles(&bia, &id).is_empty());

    until(|| !titles(&ana, &id).is_empty()).await;
    bia.hear().await;
    assert_eq!(titles(&bia, &id), ["Slow"]);
    // Nobody edited it.
    assert_eq!(message(&bia, &id).edited, None);
}

#[tokio::test]
async fn an_edit_changes_only_the_links_that_changed() {
    let hub = Hub::new();
    let web = Web::open().await;
    let (ana, bia) = two_people(&hub).await;
    let general = ana.general();
    let (one, other) = (web.page("launch"), web.page("one"));
    let id = say(&ana, &general, &format!("{one} {other}")).await;
    assert_eq!(titles(&ana, &id).len(), 2);
    let edit = async |text: &str, stay: Option<&[String]>| {
        let now = message(&ana, &id);
        ana.session.say_again(&now, text, stay).unwrap();
        ana.session.send_waiting().await.unwrap();
        bia.hear().await;
    };
    edit(&format!("only {other}"), None).await;
    let urls = |device: &Device| {
        let previews = message(device, &id).previews.into_iter();
        previews.map(|p| p.url).collect::<Vec<_>>()
    };
    assert_eq!(urls(&bia), [other.as_str()]);
    assert!(message(&bia, &id).edited.is_some());

    let new = web.page("two");
    edit(&format!("{new} before {other}"), None).await;
    until(|| urls(&ana).len() == 2).await;
    bia.hear().await;
    assert_eq!(urls(&bia), [new.clone(), other]);

    // What the person took away stays away, whatever they write then.
    let text = message(&ana, &id).text;
    let stay = [new.clone()];
    edit(&text, Some(&stay)).await;
    assert_eq!(urls(&bia), stay);
    edit(&text, Some(&[])).await;
    assert!(urls(&bia).is_empty());
    let asked = web.asked();
    edit(&format!("{new} again"), None).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!((urls(&ana), web.asked()), (vec![], asked));
}

#[tokio::test]
async fn who_wants_none_asks_nobody() {
    let hub = Hub::new();
    let web = Web::open().await;
    let (ana, _bia) = two_people(&hub).await;
    let general = ana.general();
    let own = ana.session.personal();
    own.set(PREFS, Some(json!({ "previews": false }))).unwrap();
    let id = say(&ana, &general, &web.page("launch")).await;
    assert!(titles(&ana, &id).is_empty());
    assert!(ana.session.look_at(&web.page("launch")).await.is_none());
    // Neither is a page asked whose address may be a secret, nor one that is only written about.
    own.set(PREFS, None).unwrap();
    let text = format!("{} `{}`", web.page("launch?token=1"), web.page("launch"));
    say(&ana, &general, &text).await;
    assert_eq!(web.asked(), 0);
    let page = ana.session.look_at(&web.page("launch")).await;
    assert_eq!(page.unwrap().title, "Lançamento");
}

#[tokio::test]
async fn what_is_taken_back_meanwhile_stays_away() {
    let hub = Hub::new();
    let web = Web::open().await;
    let (ana, bia) = two_people(&hub).await;
    let general = ana.general();
    let text = web.page("slow");
    let sending = say(&ana, &general, &text);
    let discarding = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let waits = ana.session.core().store.outbox().unwrap();
        ana.session.discard(&waits[0].id).unwrap();
    };
    tokio::join!(sending, discarding);
    tokio::time::sleep(Duration::from_millis(600)).await;
    bia.hear().await;
    assert!(bia.said(&general).is_empty());
    assert!(ana.session.core().store.outbox().unwrap().is_empty());

    // One that is deleted while its page is read gets nothing any more.
    let id = say(&ana, &general, &text).await;
    ana.session.delete(&id).unwrap();
    ana.session.send_waiting().await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(ana.session.core().store.outbox().unwrap().is_empty());
}

#[tokio::test]
async fn a_page_that_is_odd_gives_what_it_can_or_nothing() {
    let web = Web::open().await;
    let look = async |name: &str| read(&web.page(name), Reach::AndThisMachine).await;
    let title = async |name: &str| {
        look(name)
            .await
            .map(|page| (page.title, page.picture.is_some()))
    };
    let is = |title: &str, picture| Some((title.to_owned(), picture));
    assert_eq!(title("huge").await, is("Huge", true));
    assert_eq!(title("three").await, is("Lançamento", true));
    for name in ["large-picture", "page-as-picture", "near"] {
        assert!(!title(name).await.unwrap().1, "{name}");
    }
    for name in [
        "text",
        "nameless",
        "missing",
        "four",
        "loop",
        "to-router",
        "to-keys",
        "to-file",
        "to-login",
    ] {
        assert_eq!(title(name).await, None, "{name}");
    }
    let asked = web.asked.lock().unwrap().join("");
    assert!(!asked.contains("get /login"));
    // The link itself is not of the web.
    let before = web.asked();
    assert_eq!(read(&web.page("launch"), Reach::Web).await, None);
    assert_eq!(web.asked(), before);

    let since = Instant::now();
    assert_eq!(title("never").await, None);
    assert!(since.elapsed() < Duration::from_millis(5_500));
}
