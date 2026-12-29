mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::time::Instant;

use common::{ChromiumCookie, Computer, Keys, bound, chromium_database, lock};
use iii_browser_sign_ins::front::{Ended, Terminal, run};
use iii_browser_sign_ins::{
    Address, Destination, KeyError, Offer, Opened, Os, Purpose, PutError, Receiver as Kind,
    Refusal, Service, Sites, was_used,
};

const III: &str = "https://workshop.example.net";

/// A person who types these lines, then closes the terminal.
struct Person {
    answers: VecDeque<String>,
    screen: String,
    /// Done before the answer with this many left is given.
    before: Option<(usize, Box<dyn FnMut()>)>,
}

impl Person {
    fn typing(answers: &[&str]) -> Self {
        Self {
            answers: answers.iter().map(ToString::to_string).collect(),
            screen: String::new(),
            before: None,
        }
    }

    /// The address, the one browser, its one profile and the code; then `rest`.
    fn sending(to: &Receiver, rest: &[&str]) -> Self {
        let code = to.code.clone();
        Self::typing(&[&[III, "1", "1", code.as_str()][..], rest].concat())
    }
}

impl Terminal for Person {
    fn say(&mut self, text: &str) -> io::Result<()> {
        self.screen.push_str(text);
        self.screen.push('\n');
        Ok(())
    }

    fn ask(&mut self, question: &str) -> io::Result<Option<String>> {
        if let Some((left, action)) = &mut self.before
            && *left == self.answers.len()
        {
            action();
        }
        let answer = self.answers.pop_front();
        self.screen.push_str(question);
        self.screen
            .push_str(answer.as_deref().unwrap_or("(closed)"));
        self.screen.push('\n');
        Ok(answer.map(|answer| format!("{answer}\n")))
    }
}

/// The other side: makes a code, opens what arrives, or answers as told.
struct Receiver {
    code: String,
    offer: RefCell<Offer>,
    got: RefCell<Vec<(String, Opened)>>,
    /// What it says to the package instead of opening it.
    says: Option<Result<(), PutError>>,
}

impl Receiver {
    fn new(service: Option<Service>) -> Self {
        Self::at(III, service)
    }

    fn at(address: &str, service: Option<Service>) -> Self {
        let purpose = Purpose {
            receiver: if service.is_some() {
                Kind::Account
            } else {
                Kind::Browser
            },
            address: Address::parse(address).unwrap(),
            into: "Work".to_string(),
            sites: service.map_or(Sites::Any, Sites::Of),
        };
        let offer = Offer::new(purpose, Instant::now()).unwrap();
        Self {
            code: offer.code().text().to_string(),
            offer: RefCell::new(offer),
            got: RefCell::default(),
            says: None,
        }
    }

    fn failing(error: PutError) -> Self {
        Self {
            says: Some(Err(error)),
            ..Self::new(None)
        }
    }
}

impl Destination for Receiver {
    async fn knows(&self, address: &Address, kind: Kind, id: [u8; 16]) -> Result<(), PutError> {
        assert_eq!(address.as_str(), III);
        assert_eq!(kind, self.offer.borrow().code().purpose().receiver);
        let mut offer = self.offer.borrow_mut();
        offer.knows(&id, Instant::now()).map_err(PutError::Refused)
    }

    async fn put(&self, address: &Address, _: Kind, package: Vec<u8>) -> Result<(), PutError> {
        if let Some(said) = self.says {
            return said;
        }
        let mut offer = self.offer.borrow_mut();
        let opened = offer
            .open(&package, Instant::now())
            .map_err(PutError::Refused)?;
        self.got
            .borrow_mut()
            .push((address.as_str().to_string(), opened));
        Ok(())
    }
}

/// A Mac with one Chrome profile and three sites: a.example (two cookies, one
/// more in a partition), b.example and c.example.
fn mac() -> Computer {
    let computer = Computer::new(Os::MacOs);
    let locked = |host: &str| lock("v10", "made-up-key", 1003, &bound(host, "made-up-value"));
    let mut partitioned = ChromiumCookie::new("a.example", "made-up-name", locked("a.example"));
    partitioned.partition = "https://b.example";
    let file = "Library/Application Support/Google/Chrome/Default/Network/Cookies";
    chromium_database(
        &computer.path(file),
        24,
        &[
            ChromiumCookie::new("a.example", "made-up-name", locked("a.example")),
            ChromiumCookie::new(".a.example", "made-up-name", locked(".a.example")),
            partitioned,
            ChromiumCookie::new("b.example", "made-up-name", locked("b.example")),
            ChromiumCookie::new("c.example", "made-up-name", locked("c.example")),
        ],
    );
    computer
}

fn copy(person: &mut Person, computer: &Computer, keys: &Keys, to: &Receiver) -> Ended {
    let ended = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(run(person, &computer.host, keys, to))
        .unwrap();
    for secret in ["made-up-name", "made-up-value", "made-up-key"] {
        assert!(!person.screen.contains(secret), "{}", person.screen);
    }
    ended
}

#[test]
fn only_the_picked_sites_are_sent_after_a_yes() {
    let computer = mac();
    let keys = Keys::with(Ok("made-up-key"));
    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["1 3", "", "example", "yes"]);
    assert_eq!(copy(&mut person, &computer, &keys, &to), Ended::Sent);

    let got = to.got.borrow();
    assert_eq!(got.len(), 1);
    let (address, opened) = &got[0];
    assert_eq!(address, III);
    let mut hosts: Vec<_> = opened
        .sites
        .iter()
        .flat_map(|site| &site.cookies)
        .map(|cookie| (cookie.host.as_str(), cookie.host_only))
        .collect();
    hosts.sort_unstable();
    assert_eq!(
        hosts,
        [
            ("a.example", false),
            ("a.example", true),
            ("c.example", true)
        ]
    );

    let screen = &person.screen;
    for part in [
        "[ ] 1. a.example: 2 cookies, and 1 that stay here",
        "these 2 sites are copied to https://workshop.example.net, which calls itself \"Work\"",
        "Agents that may use this profile are signed in there too",
        "It takes any site you pick",
        "a.example: 2 cookies sent",
        "1 valid only inside another site",
        "c.example: 1 cookie sent",
        "This computer belongs to: example.net",
        "The code is for iii's browser. It calls itself \"Work\".",
        &opened.words.to_string(),
    ] {
        assert!(screen.contains(part), "{part:?} is missing in {screen}");
    }
}

#[test]
fn the_address_is_shown_before_a_browser_and_is_new_only_once() {
    let computer = mac();
    let keys = Keys::with(Ok("made-up-key"));
    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["2", "", "example", "yes"]);
    copy(&mut person, &computer, &keys, &to);
    let shown = person.screen.find("NEW: ").unwrap();
    assert!(shown < person.screen.find("1. Chrome").unwrap());
    assert!(was_used(&computer.host, &Address::parse(III).unwrap()));

    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["q"]);
    copy(&mut person, &computer, &keys, &to);
    assert!(!person.screen.contains("NEW: "));
}

#[test]
fn an_address_that_is_not_encrypted_goes_no_further() {
    let computer = mac();
    let to = Receiver::new(None);
    let mut person = Person::typing(&["http://workshop.example.net", "example", "q"]);
    let ended = copy(&mut person, &computer, &Keys::none(), &to);
    assert_eq!(ended, Ended::Stopped);
    assert!(person.screen.contains("isn't encrypted"));
    assert!(!person.screen.contains("Chrome"));
}

#[test]
fn a_code_for_one_service_sends_only_the_cookies_of_its_hosts() {
    let computer = Computer::new(Os::MacOs);
    let locked = |host: &str| lock("v10", "made-up-key", 1003, &bound(host, "made-up-value"));
    let cookies = [
        "app.b.example",
        ".b.example",
        "login.b.example",
        "c.example",
    ]
    .map(|host| ChromiumCookie::new(host, "made-up-name", locked(host)));
    let file = "Library/Application Support/Google/Chrome/Default/Network/Cookies";
    chromium_database(&computer.path(file), 24, &cookies);

    let keys = Keys::with(Ok("made-up-key"));
    let to = Receiver::new(Some(Service {
        name: "Made up".to_string(),
        hosts: vec!["app.b.example".to_string()],
    }));
    let mut person = Person::sending(&to, &["1", "", "example", "yes"]);
    assert_eq!(copy(&mut person, &computer, &keys, &to), Ended::Sent);

    let screen = &person.screen;
    for part in [
        "calls its service \"Made up\", and keeps nothing but the cookies of: app.b.example",
        "1. b.example: 1 cookie, and 2 that stay here",
        "iii is signed in there as you",
        "b.example: 1 cookie sent",
        "2 for hosts the code doesn't name (b.example, login.b.example)",
    ] {
        assert!(screen.contains(part), "{part:?} is missing in {screen}");
    }
    assert!(!screen.contains("c.example"));
    let got = to.got.borrow();
    let site = &got[0].1.sites[0];
    assert_eq!(site.cookies.len(), 1, "none that the receiver had to drop");
    assert_eq!(site.cookies[0].host, "app.b.example");
}

#[test]
fn a_code_of_another_address_is_refused_before_anything_is_read() {
    let computer = mac();
    let keys = Keys::with(Ok("made-up-key"));
    let stranger = Receiver::at("https://workshop.example.org", None);
    let mut person = Person::sending(&stranger, &["1", "example", "q"]);
    let ended = copy(&mut person, &computer, &keys, &stranger);
    assert_eq!(ended, Ended::Stopped);
    let screen = &person.screen;
    assert!(screen.contains("made at another address than the one you typed"));
    // Only the person's own paste has the stranger's address in it.
    assert!(!screen.contains("workshop.example.org"));
    assert!(!screen.contains("a.example"));
    assert_eq!(keys.asked.get(), 0);
}

#[test]
fn the_question_of_the_keychain_comes_after_its_reason_and_the_yes() {
    let computer = mac();
    let keys = Keys::with(Ok("made-up-key"));
    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["2", "", "example", "yes"]);
    copy(&mut person, &computer, &keys, &to);
    assert_eq!(keys.asked.get(), 1);
    let yes = person.screen.find("(q stops): example").unwrap();
    let reason = person.screen.find("Chrome Safe Storage").unwrap();
    assert!(yes < reason);
}

#[test]
fn only_the_name_of_the_computer_is_a_yes() {
    let computer = mac();
    let keys = Keys::with(Ok("made-up-key"));
    let to = Receiver::new(None);
    let mut person = Person::sending(
        &to,
        &[
            "1", "", "", "y", "yes", "copy", "exa", ".net", "workshop", "q",
        ],
    );
    let ended = copy(&mut person, &computer, &keys, &to);
    assert_eq!(ended, Ended::Stopped);
    assert_eq!(person.screen.matches("That isn't it.").count(), 7);
    assert_eq!(keys.asked.get(), 0);
    assert!(to.got.borrow().is_empty());
    assert!(person.screen.contains("Nothing was copied"));
}

#[test]
fn a_refused_key_copies_nothing_and_says_so() {
    let computer = mac();
    let keys = Keys::with(Err(KeyError::Refused));
    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["1", "", "example", "yes"]);
    assert_eq!(copy(&mut person, &computer, &keys, &to), Ended::Failed);
    assert!(to.got.borrow().is_empty());
    let said = "The key of its cookies wasn't released. Nothing was copied.";
    assert!(person.screen.contains(said));
}

#[test]
fn enter_without_a_site_does_not_go_on() {
    let computer = mac();
    let to = Receiver::new(None);
    // Picked and unpicked again, then Enter: still none.
    let mut person = Person::sending(&to, &["", "2", "2", "", "q"]);
    let ended = copy(&mut person, &computer, &Keys::none(), &to);
    assert_eq!(ended, Ended::Stopped);
    assert_eq!(person.screen.matches("No site is picked yet.").count(), 2);
    assert!(!person.screen.contains("are copied to"));
}

#[test]
fn a_search_keeps_the_numbers() {
    let computer = mac();
    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["c.ex", "3", "", "q"]);
    copy(&mut person, &computer, &Keys::none(), &to);
    assert!(person.screen.contains("[x] 3. c.example: 1 cookie\n"));
    let said = "Your sign-ins for this site are copied";
    assert!(person.screen.contains(said));
}

#[cfg(unix)]
#[test]
fn a_running_browser_is_asked_to_quit_and_tried_again() {
    let computer = mac();
    let lock = computer.path("Library/Application Support/Google/Chrome/SingletonLock");
    std::os::unix::fs::symlink("made-up-computer-1", &lock).unwrap();
    let keys = Keys::with(Ok("made-up-key"));
    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["", "", "1", "", "example", "yes"]);
    // Still running at the first try, closed before the second.
    person.before = Some((5, Box::new(move || std::fs::remove_file(&lock).unwrap())));
    assert_eq!(copy(&mut person, &computer, &keys, &to), Ended::Sent);
    assert_eq!(person.screen.matches("Quit Chrome first").count(), 2);
}

/// Not as root, who may write anywhere.
#[cfg(unix)]
#[test]
fn what_the_browser_left_unfinished_is_left_to_it() {
    use std::os::unix::fs::PermissionsExt;
    let computer = mac();
    let folder = computer.path("Library/Application Support/Google/Chrome/Default/Network");
    // SQLite opens this kind of database only where it can write beside it.
    rusqlite::Connection::open(folder.join("Cookies"))
        .unwrap()
        .execute_batch("pragma journal_mode = wal")
        .unwrap();
    let access = |mode| std::fs::set_permissions(&folder, PermissionsExt::from_mode(mode)).unwrap();
    access(0o500);
    let files = computer.files();
    let to = Receiver::new(None);
    let mut person = Person::sending(&to, &["", "q"]);
    let ended = copy(&mut person, &computer, &Keys::none(), &to);
    let left = computer.files();
    access(0o700);

    assert_eq!(ended, Ended::Stopped);
    let said = "Start Chrome once, quit it, and try again.";
    assert_eq!(person.screen.matches(said).count(), 2);
    assert!(!person.screen.contains("a.example"));
    assert_eq!(left, files);
}

/// A code that somebody put in the place of the one that was made there.
#[test]
fn a_code_the_address_does_not_know_stops_it_before_anything_is_read() {
    let computer = mac();
    let keys = Keys::with(Ok("made-up-key"));
    let swapped = Receiver {
        code: Receiver::new(None).code,
        ..Receiver::new(None)
    };
    let mut person = Person::sending(&swapped, &["1", "", "example", "yes"]);
    let ended = copy(&mut person, &computer, &keys, &swapped);
    assert_eq!(ended, Ended::Failed);
    assert!(swapped.got.borrow().is_empty());
    assert_eq!(keys.asked.get(), 0);
    let screen = &person.screen;
    assert!(screen.contains("doesn't know this code. No cookie was read"));
    assert!(!screen.contains("a.example"), "not even the sites");
}

const SIGN_OUT: &str =
    "sign out of these sites on all devices: somebody may\nhave your sign-ins.\n  a.example";

#[test]
fn a_no_to_the_words_says_what_to_do_and_the_address_stays_new() {
    let cases: [(&[&str], bool); 3] = [(&["maybe", "no"], false), (&["q"], true), (&[], true)];
    for (answers, open) in cases {
        let computer = mac();
        let keys = Keys::with(Ok("made-up-key"));
        let to = Receiver::new(None);
        let mut person = Person::sending(&to, &[&["1", "", "example"][..], answers].concat());
        let ended = copy(&mut person, &computer, &keys, &to);
        assert_eq!(ended, Ended::Doubtful);
        let screen = &person.screen;
        assert!(screen.contains(SIGN_OUT), "{screen}");
        let only_if = "Choose \"Load\" there only when they are the same.";
        assert_eq!(screen.contains(only_if), open, "{screen}");
        assert!(!was_used(&computer.host, &Address::parse(III).unwrap()));
    }
}

/// It can't open the package, so the right page shows no words.
#[test]
fn a_yes_of_somebody_who_could_not_open_it_is_no_success() {
    let cases: [(&[&str], &str); 2] = [
        (&["no"], "Choose \"Cancel\" there"),
        (&[], "only when they are the same"),
    ];
    for (answers, told) in cases {
        let computer = mac();
        let keys = Keys::with(Ok("made-up-key"));
        let to = Receiver {
            says: Some(Ok(())),
            ..Receiver::new(None)
        };
        let mut person = Person::sending(&to, &[&["1", "", "example"][..], answers].concat());
        assert_eq!(copy(&mut person, &computer, &keys, &to), Ended::Doubtful);
        assert!(to.got.borrow().is_empty());
        let screen = &person.screen;
        for part in [told, SIGN_OUT, "If your sign-ins got to it", "say no"] {
            assert!(screen.contains(part), "{part:?} is missing in {screen}");
        }
        assert!(!screen.contains("Then choose \"Load\" there"), "{screen}");
        assert!(!was_used(&computer.host, &Address::parse(III).unwrap()));
    }
}

#[test]
fn what_went_wrong_on_the_way_is_said_and_the_address_stays_new() {
    let nothing = "Nothing was copied.";
    for (error, ended, said) in [
        (PutError::Unreachable, Ended::Failed, nothing),
        (PutError::NoSafeConnection, Ended::Failed, nothing),
        (PutError::NotRegistered, Ended::Failed, nothing),
        (PutError::NotSent, Ended::Failed, nothing),
        // From here on it was sent, and may have been read.
        (PutError::BrokenOff, Ended::Doubtful, SIGN_OUT),
        (PutError::NotAllowed, Ended::Doubtful, SIGN_OUT),
        (
            PutError::Refused(Refusal::TooLarge),
            Ended::Doubtful,
            SIGN_OUT,
        ),
        (
            PutError::Refused(Refusal::NotOpened),
            Ended::Doubtful,
            SIGN_OUT,
        ),
        (
            PutError::Refused(Refusal::CodeOver),
            Ended::Doubtful,
            SIGN_OUT,
        ),
        (
            PutError::Refused(Refusal::OtherCode),
            Ended::Doubtful,
            SIGN_OUT,
        ),
    ] {
        let computer = mac();
        let keys = Keys::with(Ok("made-up-key"));
        let to = Receiver::failing(error);
        let mut person = Person::sending(&to, &["1", "", "example"]);
        assert_eq!(copy(&mut person, &computer, &keys, &to), ended);
        let screen = &person.screen;
        assert!(screen.contains(said), "{said:?}: {screen}");
        let doubtful = ended == Ended::Doubtful;
        assert_eq!(screen.contains(nothing), !doubtful, "{error:?}: {screen}");
        let words = "have to be these:";
        assert_eq!(
            screen.to_lowercase().contains(words),
            doubtful,
            "{error:?}: {screen}"
        );
        assert!(!was_used(&computer.host, &Address::parse(III).unwrap()));
    }
}

#[test]
fn a_browser_that_cannot_be_read_is_shown_with_the_reason() {
    let computer = Computer::new(Os::Windows);
    computer.write("AppData/Local/Google/Chrome/User Data/Local State", "{}");
    let to = Receiver::new(None);
    let mut person = Person::typing(&[III]);
    let ended = copy(&mut person, &computer, &Keys::none(), &to);
    assert_eq!(ended, Ended::Stopped);
    let said = "Chrome can't be read. On Windows it locks its cookies";
    assert!(person.screen.contains(said));
}
