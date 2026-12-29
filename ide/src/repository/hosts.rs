//! `repositories.hosts`: the hosts a clone may go to.

use url::Url;

use super::address::{Address, Place, usual};
use super::failure::Failure;
use super::redirect::refused;
use super::text::shown;
use crate::config::ShellConfig;

/// Whether it may go there. An entry nobody understands is the name of no host.
fn is_open(place: &Place, cfg: &ShellConfig) -> bool {
    let hosts = &cfg.repositories.hosts;
    hosts.is_empty()
        || hosts
            .iter()
            .any(|entry| read(entry).as_ref() == Some(place))
}

fn read(entry: &str) -> Option<Place> {
    let entry = entry.trim();
    let whole = match entry.contains("://") {
        true => entry.to_string(),
        false => format!("https://{entry}"),
    };
    let url = Url::parse(&whole).ok()?;
    let https = url.scheme() == "https";
    let only_a_host = matches!(url.path(), "" | "/") && url.query().is_none();
    if !(https || url.scheme() == "ssh") || !only_a_host || !url.username().is_empty() {
        return None;
    }
    let host = usual(&url.host_str()?.to_ascii_lowercase()).to_string();
    // It goes through as a name, and somebody meant a pattern.
    if host.contains('*') {
        return None;
    }
    let port = url.port().unwrap_or(if https { 443 } else { 22 });
    Some(Place { https, host, port })
}

/// For an address somebody typed, before anything starts.
pub fn typed(address: &Address, cfg: &ShellConfig) -> Result<(), String> {
    let place = address.place();
    if is_open(&place, cfg) {
        return Ok(());
    }
    let not = format!("Repositories cannot be cloned from {} here", named(&place));
    let mut said = match open(cfg) {
        Some(open) => format!("{not}, only from {open} (setting repositories.hosts)."),
        None => format!("{not}: it is not in the setting repositories.hosts."),
    };
    // Not which: one can hold a login.
    let odd = |entry: &&String| read(entry).is_none();
    let odd = cfg.repositories.hosts.iter().filter(odd).count();
    if odd > 0 {
        said.push_str(&format!(
            " {odd} of its entries can't be read: write host, host:port or ssh://host."
        ));
    }
    Err(said)
}

fn named(place: &Place) -> String {
    shown(&place.to_string(), 200)
}

/// Those that are open, for a sentence: an entry that names no host stays out, as
/// it helps nobody and can hold a login.
fn open(cfg: &ShellConfig) -> Option<String> {
    const MOST: usize = 5;
    let hosts = &cfg.repositories.hosts;
    let mut hosts: Vec<_> = hosts.iter().filter_map(|entry| read(entry)).collect();
    let more = hosts.len().saturating_sub(MOST);
    hosts.truncate(MOST);
    let mut names: Vec<_> = hosts.iter().map(named).collect();
    if more > 0 {
        names.push(format!("{more} more"));
    }
    let last = names.pop()?;
    Some(match names.is_empty() {
        true => last,
        false => format!("{} and {last}", names.join(", ")),
    })
}

/// For where git goes in the end. `None` when nobody can tell.
pub fn led(to: Option<&str>, cfg: &ShellConfig) -> Result<(), Failure> {
    if cfg.repositories.hosts.is_empty() {
        return Ok(());
    }
    let to = to.and_then(|to| Address::parse(to).ok());
    if to.is_some_and(|to| is_open(&to.place(), cfg)) {
        return Ok(());
    }
    // Not where: what a rule of the person's holds stays theirs.
    Err(refused(
        "Git's own settings on this computer lead this address to a host that is not in the \
         setting repositories.hosts.",
    ))
}

#[cfg(test)]
mod tests {
    use super::super::testing::cfg;
    use super::*;

    #[test]
    fn a_clone_goes_only_to_the_hosts_that_are_named() {
        let mut cfg = cfg();
        let open = |cfg: &ShellConfig, text: &str| {
            let address = Address::parse(text).unwrap();
            let typed = typed(&address, cfg).is_ok();
            assert_eq!(led(Some(text), cfg).is_ok(), typed, "{text}");
            typed
        };
        let everywhere = [
            "https://127.0.0.1:9/a/b",
            "git@inside:a/b",
            "ssh://x.test/a",
        ];
        assert!(everywhere.iter().all(|text| open(&cfg, text)));
        assert!(led(None, &cfg).is_ok());

        let hosts = [
            "GitHub.com",
            " https://git.test:8443/ ",
            "ssh://own.test",
            "ssh://own.test:2222",
        ];
        cfg.repositories.hosts = hosts.map(String::from).to_vec();
        for text in [
            "acme/web",
            "https://www.github.com/acme/web",
            "https://github.com:443/acme/web",
            "https://git.test:8443/a/b",
            "git@own.test:a/b",
            "ssh://git@own.test:2222/a/b",
        ] {
            assert!(open(&cfg, text), "{text}");
        }
        for text in [
            "git@github.com:acme/web",
            "https://github.com:8443/acme/web",
            "https://github.com./acme/web",
            "https://github.com.evil.test/acme/web",
            "https://git.test/a/b",
            "https://own.test/a/b",
            "ssh://own.test:22222/a/b",
            "https://127.0.0.1/a/b",
        ] {
            assert!(!open(&cfg, text), "{text}");
        }
        // Where git goes, but nobody can read it as an address.
        for to in [
            None,
            Some("/srv/web"),
            Some("https://github.com\\@evil.test/x"),
            Some("http://github.com/x/y"),
        ] {
            assert!(led(to, &cfg).is_err(), "{to:?}");
        }
        let ssh = Address::parse("git@github.com:acme/web").unwrap();
        assert!(
            typed(&ssh, &cfg)
                .unwrap_err()
                .contains("from ssh://github.com here")
        );

        // The refusal says what to type instead.
        let elsewhere = Address::parse("https://elsewhere.test/a/b").unwrap();
        let said = |hosts: &[&str]| {
            let mut cfg = cfg.clone();
            cfg.repositories.hosts = hosts.iter().map(|host| host.to_string()).collect();
            typed(&elsewhere, &cfg).unwrap_err()
        };
        assert_eq!(
            said(&["GitHub.com", "ssh://own.test"]),
            "Repositories cannot be cloned from elsewhere.test here, only from github.com and \
             ssh://own.test (setting repositories.hosts)."
        );
        assert!(said(&["a.b"; 7]).contains("a.b, a.b, a.b, a.b, a.b and 2 more (setting"));
        let odd = said(&["*", "me:secret@git.test", "git.test"]);
        assert!(odd.contains("only from git.test (setting repositories.hosts). 2 of its entries"));
        assert!(!odd.contains("secret"));
        assert!(said(&["*"]).contains("it is not in the setting repositories.hosts. 1 of its"));

        cfg.repositories.hosts = vec!["www.github.com".into(), "www.git.test".into()];
        assert!(open(&cfg, "acme/web") && open(&cfg, "https://www.git.test/a/b"));
        assert!(!open(&cfg, "https://git.test/a/b"));

        // An entry that names no host opens nothing, and closes the rest.
        for entry in ["", "*", "http://git.test", "git.test/team", "me@git.test"] {
            cfg.repositories.hosts = vec![entry.into()];
            assert!(!open(&cfg, "https://git.test/team/web"), "{entry}");
        }
    }
}
