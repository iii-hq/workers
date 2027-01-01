//! What a request names: a channel, a thread or a person, by link or by ids.

use super::types::{Thing, WatchRequest};

/// What a link of Slack's points to, and the host it belongs to.
#[derive(Debug, PartialEq, Eq)]
pub struct Link {
    pub host: String,
    pub channel: Option<String>,
    pub thread_ts: Option<String>,
    pub user: Option<String>,
}

const LINKS: &str = "a link must look like https://<workspace>.slack.com/archives/<channel>, .../archives/<channel>/p<message> or .../team/<user>";

impl Link {
    pub fn parse(link: &str) -> Result<Self, String> {
        let url = reqwest::Url::parse(link.trim()).map_err(|_| LINKS.to_string())?;
        let host = url.host_str().filter(|_| url.scheme() == "https");
        let host = host.ok_or(LINKS)?.to_string();
        let path: Vec<&str> = url.path().trim_matches('/').split('/').collect();
        let nothing = Self {
            host,
            channel: None,
            thread_ts: None,
            user: None,
        };
        match path[..] {
            ["archives", channel] => Ok(Self {
                channel: Some(channel.to_string()),
                ..nothing
            }),
            ["archives", channel, message] => {
                let of_reply = url.query_pairs().find(|(key, _)| key == "thread_ts");
                let ts = match of_reply {
                    Some((_, ts)) => ts.to_string(),
                    None => message_ts(message).ok_or(LINKS)?,
                };
                Ok(Self {
                    channel: Some(channel.to_string()),
                    thread_ts: Some(ts),
                    ..nothing
                })
            }
            ["team", user] => Ok(Self {
                user: Some(user.to_string()),
                ..nothing
            }),
            _ => Err(LINKS.into()),
        }
    }
}

/// `p1700000001000200` is the message `1700000001.000200`.
fn message_ts(part: &str) -> Option<String> {
    let digits = part.strip_prefix('p')?;
    let whole = digits.len().checked_sub(6).filter(|n| *n > 0)?;
    let all = digits.bytes().all(|b| b.is_ascii_digit());
    all.then(|| format!("{}.{}", &digits[..whole], &digits[whole..]))
}

/// The thing `request` names in `workspace`.
pub fn thing(
    request: &WatchRequest,
    link: Option<Link>,
    workspace: String,
) -> Result<Thing, String> {
    let ids = [&request.channel, &request.thread_ts, &request.user];
    let by_ids = ids.iter().any(|id| id.is_some());
    let thing = match link {
        Some(_) if by_ids => {
            return Err("use link, or channel, thread_ts and user, not both".into());
        }
        Some(link) => Thing {
            workspace,
            channel: link.channel,
            thread_ts: link.thread_ts,
            user: link.user,
        },
        None => Thing {
            workspace,
            channel: request.channel.clone(),
            thread_ts: request.thread_ts.clone(),
            user: request.user.clone(),
        },
    };
    let id = |value: &Option<String>, first: &str| {
        value.as_ref().is_none_or(|id| {
            id.starts_with(|c: char| first.contains(c))
                && id
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
    };
    if !id(&thing.channel, "CDG") {
        return Err("channel must be an id such as C0123456789, not a name; slack::conversations::list has them".into());
    }
    if !id(&thing.user, "UW") {
        return Err(
            "user must be an id such as U0123456789, not a name; slack::users::list has them"
                .into(),
        );
    }
    let is_ts = |ts: &String| {
        let parts = ts.split_once('.');
        parts.is_some_and(|(s, m)| {
            m.len() == 6 && s.parse::<u64>().is_ok() && m.parse::<u32>().is_ok()
        })
    };
    if thing.thread_ts.as_ref().is_some_and(|ts| !is_ts(ts)) {
        return Err("thread_ts must be a message's ts such as 1700000001.000200".into());
    }
    match (&thing.channel, &thing.thread_ts, &thing.user) {
        (None, Some(_), _) => Err("thread_ts needs its channel".into()),
        (None, None, None) => Err("name a link, a channel or a user".into()),
        _ => Ok(thing),
    }
}

pub fn valid_watch_id(id: &str) -> bool {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"-_.:".contains(&b);
    (1..=128).contains(&id.len()) && id.bytes().all(allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_link(link: &str) -> Result<Thing, String> {
        let request = WatchRequest::default();
        thing(&request, Some(Link::parse(link)?), "default".into())
    }

    #[test]
    fn links_name_a_channel_a_thread_or_a_person() {
        let channel = from_link("https://acme.slack.com/archives/C1").unwrap();
        assert_eq!(
            (channel.channel.as_deref(), channel.thread_ts),
            (Some("C1"), None)
        );
        let message = "https://acme.slack.com/archives/C1/p1700000001000200";
        assert_eq!(
            from_link(message).unwrap().thread_ts.unwrap(),
            "1700000001.000200"
        );
        let reply = format!("{message}?thread_ts=1700000000.000100&cid=C1");
        assert_eq!(
            from_link(&reply).unwrap().thread_ts.unwrap(),
            "1700000000.000100"
        );
        let person = from_link("https://acme.slack.com/team/U1").unwrap();
        assert_eq!((person.user.as_deref(), person.channel), (Some("U1"), None));
        assert_eq!(Link::parse(message).unwrap().host, "acme.slack.com");
        for wrong in [
            "http://acme.slack.com/archives/C1",
            "https://acme.slack.com/archives/C1/x1",
            "https://acme.slack.com/archives/general",
            "https://acme.slack.com/",
            "C1",
        ] {
            assert!(from_link(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn ids_are_checked_and_not_mixed_with_a_link() {
        let of = |channel: Option<&str>, thread: Option<&str>, user: Option<&str>| {
            let request = WatchRequest {
                channel: channel.map(str::to_string),
                thread_ts: thread.map(str::to_string),
                user: user.map(str::to_string),
                ..WatchRequest::default()
            };
            thing(&request, None, "default".into())
        };
        assert!(of(Some("C1"), Some("1700000001.000200"), None).is_ok());
        assert!(of(Some("C1"), None, Some("U1")).is_ok());
        assert!(of(None, None, Some("U1")).is_ok());
        assert!(of(Some("#general"), None, None).is_err());
        assert!(of(Some("C1"), Some("1700000001"), None).is_err());
        assert!(of(None, Some("1700000001.000200"), None).is_err());
        assert!(of(None, None, None).is_err());
        let both = WatchRequest {
            channel: Some("C1".into()),
            ..WatchRequest::default()
        };
        let link = Link::parse("https://acme.slack.com/archives/C1").unwrap();
        assert!(thing(&both, Some(link), "default".into()).is_err());
    }
}
