use std::collections::BTreeSet;

use crate::host::Os;
use crate::wire::Words;
use crate::{
    Address, KeyRequest, LeftOut, MAX_OTHER_HOSTS, Purpose, PutError, Receiver, Refusal, Site,
    SiteCookies, Sites,
};

pub(super) const WELCOME: &str = "\
This copies sign-ins from a browser on this computer to your iii, for the sites
you pick. Nothing is copied before you say so. The browser here stays signed in.
";

pub(super) const PICK: &str = "Numbers pick or unpick, letters search, Enter goes on, q stops: ";

pub(super) const NO_SITES: &str = "There is nothing to copy in this profile.";

pub(super) const ASK_ADDRESS: &str = "\
Where is your iii? Type its address as you know it. Don't take it from a
message or from somebody who wants to help you: whoever is at that address gets
your sign-ins.";

pub(super) const ASK_CODE: &str = "\
Now the code. Open the browser page of that iii yourself, choose \"Copy sign-ins
from another browser\" and copy the code it shows. It works for five minutes, once.";

/// Text from a file, without what could move the cursor, hide something or
/// turn the writing direction, and not longer than a line.
pub(super) fn shown(text: &str) -> String {
    text.chars()
        .take(80)
        .map(|c| match c {
            '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}' => '?',
            c if c.is_control() => '?',
            c => c,
        })
        .collect()
}

/// The same in quotes, for what somebody else calls themselves. A quote of
/// theirs doesn't end it.
fn quoted(text: &str) -> String {
    format!("\"{}\"", shown(text).replace('"', "'"))
}

fn cookies(count: usize) -> String {
    if count == 1 {
        "1 cookie".to_string()
    } else {
        format!("{count} cookies")
    }
}

pub(super) fn site(site: &Site, number: usize, picked: bool) -> String {
    let mark = if picked { 'x' } else { ' ' };
    let name = shown(&site.name);
    let count = cookies(site.cookies);
    if site.left_out == 0 {
        format!("  [{mark}] {number}. {name}: {count}")
    } else {
        format!(
            "  [{mark}] {number}. {name}: {count}, and {} that stay here",
            site.left_out
        )
    }
}

/// The computer's name with room around it, whose it is, and whether it is a
/// new one.
pub(super) fn large(address: &Address, used: bool) -> String {
    let line = "=".repeat(address.as_str().chars().count() + 12);
    let owner = match address.belongs_to() {
        Some(owner) => format!("This computer belongs to: {owner}"),
        None => "This name says nothing about whose computer it is.".to_string(),
    };
    let note = if used {
        "You have sent sign-ins there before."
    } else {
        "NEW: you have never sent sign-ins to this address."
    };
    format!(
        "\n{line}\n\n      {}\n\n{line}\n{owner}\n{note}\n",
        address.as_str()
    )
}

/// What the maker of the code says it is for, in quotes where the words are
/// theirs, and what is kept there.
pub(super) fn code_is_for(purpose: &Purpose) -> String {
    let what = match purpose.receiver {
        Receiver::Browser => "The code is for iii's browser.",
        Receiver::Account => "The code is for an account in iii.",
    };
    let into = quoted(&purpose.into);
    format!("\n{what} It calls itself {into}.\n{}\n", takes(purpose))
}

/// Whether the host is a whole site, so that a cookie of it can count for every
/// host below: `example.com`, but not `app.example.com`.
fn is_a_site(host: &str) -> bool {
    psl::domain_str(host) == Some(host)
}

fn takes(purpose: &Purpose) -> String {
    match &purpose.sites {
        Sites::Any => "It takes any site you pick.".to_string(),
        Sites::Of(service) => {
            let hosts: Vec<String> = service.hosts.iter().map(|host| shown(host)).collect();
            let mut text = format!(
                "It calls its service {}, and keeps nothing but the cookies of: {}",
                quoted(&service.name),
                hosts.join(", ")
            );
            for host in service.hosts.iter().filter(|host| is_a_site(host)) {
                let host = shown(host);
                text.push_str(&format!(
                    "\nA sign-in for {host} is also valid at every other address of {host}."
                ));
            }
            text
        }
    }
}

pub(super) fn about_to_happen(picked: &BTreeSet<String>, purpose: &Purpose) -> String {
    let sites: Vec<String> = picked.iter().map(|site| shown(site)).collect();
    let which = if sites.len() == 1 {
        "this site".to_string()
    } else {
        format!("these {} sites", sites.len())
    };
    let afterwards = match purpose.receiver {
        Receiver::Browser => "Agents that may use this profile are signed in there too.",
        Receiver::Account => "iii is signed in there as you, and so are agents that may use it.",
    };
    format!(
        "\nYour sign-ins for {which} are copied to {}, which calls itself {}:\n  {}\n\
         {}\n{afterwards}\nWhat is already there for {which} is replaced.\n",
        purpose.address.as_str(),
        quoted(&purpose.into),
        sites.join("\n  "),
        takes(purpose),
    )
}

/// What the person compares before the page there loads anything.
pub(super) fn compare(words: Words) -> String {
    format!(
        "\nLook at the page there. If your sign-ins got to it, it shows four words, and they\n\
         have to be these:\n\n      {words}\n"
    )
}

/// The code isn't known where the person said it was made. Nothing was read.
pub(super) fn not_known(error: PutError) -> String {
    let more = match error {
        PutError::Refused(Refusal::OtherCode) => {
            " Make a new one on the page there, and paste it from there yourself. If this\n\
             happens again, something in between changes the code: then don't go on."
        }
        PutError::Refused(Refusal::CodeOver) => " Make a new one there.",
        PutError::Refused(Refusal::OtherVersion) => " Update both sides.",
        _ => "",
    };
    format!("{error} No cookie was read, and nothing was copied.{more}")
}

/// The package was refused after it was sent.
pub(super) fn maybe_read(words: Words) -> String {
    format!(
        "\nWhat was sent may have been read all the same. If the page there shows four words\n\
         now, they have to be these:\n\n      {words}\n"
    )
}

/// Somebody else may have the cookies.
pub(super) fn sign_out(sites: &[String]) -> String {
    format!(
        "\nChoose \"Cancel\" there, and sign out of these sites on all devices: somebody may\n\
         have your sign-ins.\n  {}",
        sites.join("\n  ")
    )
}

/// The same, while it isn't known.
pub(super) fn if_not_the_same(sites: &[String]) -> String {
    format!(
        "Choose \"Load\" there only when they are the same. If they are not:\n{}",
        sign_out(sites)
    )
}

pub(super) fn before_the_key(request: &KeyRequest) -> String {
    let browser = request.browser;
    let how = match request.os {
        Os::MacOs => {
            let item = request.keychain.map_or("its key", |(service, _)| service);
            format!(
                "macOS now asks whether this program may use \"{item}\" from your keychain, and\n\
                 for your password. Choose Allow, not Always Allow: it is needed once."
            )
        }
        Os::Linux | Os::Windows => {
            "Your keyring may now ask for its password, to hand that key out.".to_string()
        }
    };
    format!(
        "\n{browser} locks its cookies with a key, so they can't be read without it. {how}\n\
         The key isn't kept or sent. If you say no, nothing is copied.\n"
    )
}

fn why(reason: LeftOut) -> &'static str {
    match reason {
        LeftOut::Partitioned => "valid only inside another site, which can't be carried over",
        LeftOut::Container => "of a container or a private window",
        LeftOut::Locked => "locked with a key that can't be had",
        LeftOut::Expired => "expired",
        LeftOut::Damaged => "not readable",
        LeftOut::OtherHost => "for hosts the code doesn't name",
    }
}

fn hosts(others: &BTreeSet<String>) -> String {
    let mut hosts: Vec<String> = others.iter().map(|host| shown(host)).collect();
    if hosts.len() == MAX_OTHER_HOSTS {
        hosts.push("maybe more".to_string());
    }
    hosts.join(", ")
}

/// What becomes of one site: how many go, and what was left out and why.
pub(super) fn outcome(site: &SiteCookies, any: bool) -> String {
    let mut line = format!("{}: {}", shown(&site.site), cookies(site.cookies.len()));
    if any {
        line.push_str(" sent");
    }
    let left_out: Vec<String> = site
        .left_out
        .iter()
        .map(|(&reason, count)| {
            let mut line = format!("{count} {}", why(reason));
            if reason == LeftOut::OtherHost {
                line.push_str(&format!(" ({})", hosts(&site.other_hosts)));
            }
            line
        })
        .collect();
    if !left_out.is_empty() {
        line.push_str("\n  Left out: ");
        line.push_str(&left_out.join(", "));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_a_file_cannot_steer_the_terminal() {
        assert_eq!(shown("Work\u{1b}[2J\r\n"), "Work?[2J??");
        assert_eq!(shown("a\u{202e}b\u{200b}"), "a?b?");
        assert_eq!(shown(&"x".repeat(500)).len(), 80);
        assert_eq!(shown("Zoë, 仕事"), "Zoë, 仕事");
    }

    #[test]
    fn an_address_never_used_is_marked() {
        let address = Address::parse("https://iii.example.com").unwrap();
        assert!(large(&address, false).contains("NEW"));
        assert!(!large(&address, true).contains("NEW"));
        assert!(large(&address, true).contains("https://iii.example.com"));
    }

    #[test]
    fn it_says_whose_computer_it_is() {
        let address = Address::parse("https://iii.example.com.evil.net").unwrap();
        assert!(large(&address, false).contains("\nThis computer belongs to: evil.net\n"));
    }

    #[test]
    fn a_service_that_names_a_whole_site_is_said_to_open_all_of_it() {
        let purpose = |host: &str| Purpose {
            receiver: Receiver::Account,
            address: Address::parse("https://iii.example.com").unwrap(),
            into: "mira".to_string(),
            sites: Sites::Of(crate::Service {
                name: "Example".to_string(),
                hosts: vec!["app.example.org".to_string(), host.to_string()],
            }),
        };
        let said = "A sign-in for example.com is also valid at every other address of example.com.";
        let picked = BTreeSet::from(["example.com".to_string()]);
        let whole = purpose("example.com");
        assert!(code_is_for(&whole).contains(said));
        assert!(about_to_happen(&picked, &whole).contains(said));
        for part in ["login.example.com", "192.0.2.7", "localhost"] {
            assert!(!code_is_for(&purpose(part)).contains("every other address"));
        }
    }

    #[test]
    fn what_the_code_calls_itself_stays_in_its_quotes() {
        assert_eq!(
            quoted("Work\". All is well. \""),
            "\"Work'. All is well. '\""
        );
    }

    #[test]
    fn the_keychain_question_is_explained() {
        let text = before_the_key(&KeyRequest {
            os: Os::MacOs,
            browser: "Chrome",
            keychain: Some(("Chrome Safe Storage", "Chrome")),
            application: None,
        });
        assert!(text.contains("Chrome Safe Storage"), "{text}");
        assert!(text.contains("nothing is copied"), "{text}");
    }
}
