//! Who is on the team of this engine: `<data_path>/team.json`, readable by
//! this user alone.
//!
//! A member is a name and the machines they come from. A machine got in with an
//! invite, and has a token of its own of which only the hash is stored, or with
//! an account a provider vouches for, and counts until what the provider said
//! expires. The file gives nobody access.
//!
//! **A name is for good.** Workers store it in what they keep (the author of a
//! message, the assignee of a ticket), so it is unique here, never changes and
//! is never given to somebody else, also after its member is gone.

use std::path::{Path, PathBuf};
use unicode_security::GeneralSecurityProfile;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The provider of who joined with an invite.
pub const INVITE: &str = "invite";
/// What a machine's token and an invite's code start with.
pub const TOKEN_PREFIX: &str = "idt_";
const CODE_PREFIX: &str = "idi_";
/// The code of an invite for anybody: whoever uses it says who they are.
const LINK_PREFIX: &str = "idl_";
/// How many machines one of those lets in, so that a link that got around cannot fill the team.
const LINK_USES: u32 = 100;
const INVITE_DAYS: i64 = 7;
const NAME_MAX: usize = 40;
/// How long an account's machine is remembered after it was last here, so that
/// one that comes back is the same machine.
const MACHINE_DAYS: i64 = 90;
const NO_TEAM: &str =
    "this engine has no team yet; name yourself and its address first (identity::team::setup)";
/// What workers call the person of the machine they run on, and other words
/// that are nobody's name.
const RESERVED: [&str; 5] = ["user", "host", "system", "dispatch", "kanban-dispatch"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    pub id: String,
    /// SHA-256 of the token, for one that came with an invite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    pub joined_at: String,
    /// When what its provider said ends, for one that came with an account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// What the provider said last of the account. It is of the account only: a machine of the same person that came
    /// with an invite never asks the provider again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    admin: bool,
}

impl Machine {
    fn is_remembered(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.as_deref().is_none_or(|at| {
            DateTime::parse_from_rfc3339(at).is_ok_and(|at| at + Duration::days(MACHINE_DAYS) > now)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    /// What a provider calls them, for showing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    /// As their invite said.
    #[serde(default)]
    admin: bool,
    pub joined_at: String,
    /// `<provider>:<subject>` of the account they come with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Taken off the team here, whatever a provider says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    #[serde(default)]
    pub machines: Vec<Machine>,
}

impl Member {
    pub fn provider(&self) -> &str {
        self.account
            .as_deref()
            .and_then(|account| account.split_once(':'))
            .map_or(INVITE, |(provider, _)| provider)
    }

    fn is_admin(&self) -> bool {
        self.admin || self.machines.iter().any(|machine| machine.admin)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub id: String,
    /// Empty for one that lets in anybody who has it.
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub anyone: bool,
    /// How many machines came in with it, for one that stays open.
    #[serde(default)]
    pub used: u32,
    #[serde(default)]
    pub admin: bool,
    /// SHA-256 of the code.
    code: String,
    pub invited_by: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    /// What the others call the person of this machine. Unset: no team here.
    #[serde(default)]
    pub host: Option<String>,
    /// The address the others reach this engine at.
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(default)]
    pub invites: Vec<Invite>,
}

/// Somebody on the team, on one of their machines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Person {
    /// Unique on this team, never changed, never given to anyone else: what to store.
    pub name: String,
    /// For showing only; the name when there is no other.
    pub display_name: String,
    /// A picture of theirs, when their provider has one.
    pub avatar_url: Option<String>,
    /// May invite and remove others.
    pub admin: bool,
    /// When the person joined the team.
    pub joined_at: String,
    /// The machine of theirs the token belongs to; the same on every connection it makes.
    pub machine: String,
    /// When that machine joined.
    pub since: String,
    /// `invite`, or the provider that vouches for their account.
    pub provider: String,
    /// When this has to be verified again; null when it holds until the machine is removed.
    pub expires_at: Option<String>,
}

/// What a provider says about the account behind a token.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Account {
    /// The account's id at the provider. Never reused there.
    pub subject: String,
    /// A short name of theirs, to make the team's from. The person can change it at the provider; here the first stays.
    pub handle: String,
    #[serde(default)]
    pub display_name: Option<String>,
    /// `https://` only; anything else is left out.
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// The machine or sign-in the token is of, the same across its renewals.
    pub machine: String,
    /// May invite and remove others.
    #[serde(default)]
    pub admin: bool,
    /// RFC 3339.
    pub expires_at: String,
}

impl Account {
    /// What is wrong with it, or nothing. The machine is also part of the ids
    /// of the functions it registers here.
    pub fn check(&self, now: &str) -> Result<(), String> {
        let id = |id: &str| {
            (1..=64).contains(&id.len())
                && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        };
        if self.subject.trim().is_empty() {
            return Err("an account without an id".into());
        }
        if !id(&self.machine) {
            return Err("a machine whose id is not 1 to 64 letters, digits and hyphens".into());
        }
        if !after(&self.expires_at, now) {
            return Err("an account that expired, or without a time it does".into());
        }
        Ok(())
    }
}

/// Why an invite let nobody in.
#[derive(Debug, PartialEq, Eq)]
pub enum JoinRefused {
    /// It is no good, whoever comes with it.
    Invite(&'static str),
    /// It is good, and needs another name.
    Name(String),
}

/// What a machine that joined with an invite gets.
pub struct Joined {
    pub token: String,
    pub person: Person,
}

fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 244 random bits from the system's generator.
fn secret(prefix: &str) -> String {
    let half = || uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}{}{}", half(), half())
}

fn random_part(code: &str) -> Option<&str> {
    code.strip_prefix(CODE_PREFIX)
        .or_else(|| code.strip_prefix(LINK_PREFIX))
}

/// Whether this is meant as the code of an invite, whole or not.
pub fn is_like_a_code(text: &str) -> bool {
    random_part(text).is_some()
}

/// Whether this is a whole code of an invite, open or not.
pub fn is_code(text: &str) -> bool {
    random_part(text)
        .is_some_and(|random| random.len() == 64 && random.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Whether who comes with this code has to say their name.
pub fn is_for_anyone(code: &str) -> bool {
    code.starts_with(LINK_PREFIX)
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// How a name reads: the same for two that a person would take for one, such as with a Cyrillic `а` for an `a`.
fn looks(name: &str) -> String {
    let read: String =
        unicode_security::confusable_detection::skeleton(&name.to_lowercase()).collect();
    read.to_lowercase()
}

pub fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn now() -> String {
    stamp(Utc::now())
}

fn after(at: &str, now: &str) -> bool {
    match (
        DateTime::parse_from_rfc3339(at),
        DateTime::parse_from_rfc3339(now),
    ) {
        (Ok(at), Ok(now)) => at > now,
        _ => false,
    }
}

fn in_a_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-' | '_')
}

/// A name people can type after an `@`: one word of letters, digits, `.`,
/// `-` and `_`.
pub fn clean_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().trim_start_matches('@');
    let fits = name.chars().count() <= NAME_MAX
        && name.starts_with(char::is_alphanumeric)
        && name.ends_with(char::is_alphanumeric)
        && name.chars().all(in_a_name);
    if !fits {
        return Err(format!(
            "a name is one word of letters, digits, `.`, `-` and `_`, at most {NAME_MAX} long: {raw:?}"
        ));
    }
    if RESERVED.iter().any(|reserved| same(name, reserved)) {
        return Err(format!("{name} is taken; choose another name"));
    }
    Ok(name.to_string())
}

impl Team {
    pub fn is_set_up(&self) -> bool {
        self.host.is_some()
    }

    /// Name the person of this machine and the address the others reach it at.
    pub fn set_up(&mut self, name: &str, url: &str, now: &str) -> Result<(), String> {
        let name = clean_name(name)?;
        if self.member(&name).is_some() {
            return Err(format!("{name} is the name of a member already"));
        }
        let invited = |invite: &Invite| same(&invite.name, &name) && after(&invite.expires_at, now);
        if self.invites.iter().any(invited) {
            return Err(format!(
                "{name} is invited to the team already; take that invite back first (identity::member::remove)"
            ));
        }
        if let Some(host) = self.host.as_deref().filter(|host| *host != name)
            && !self.members.is_empty()
        {
            return Err(format!(
                "the members know the person of this machine as {host}, and a name is for good"
            ));
        }
        self.host = Some(name);
        self.url = Some(url.to_string());
        Ok(())
    }

    pub fn member(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|member| same(&member.name, name))
    }

    fn person(member: &Member, machine: &Machine) -> Person {
        Person {
            name: member.name.clone(),
            display_name: member
                .display_name
                .clone()
                .unwrap_or_else(|| member.name.clone()),
            avatar_url: member.avatar_url.clone(),
            admin: member.admin || machine.admin,
            joined_at: member.joined_at.clone(),
            machine: machine.id.clone(),
            since: machine.joined_at.clone(),
            provider: if machine.token.is_some() {
                INVITE.to_string()
            } else {
                member.provider().to_string()
            },
            expires_at: machine.expires_at.clone(),
        }
    }

    pub fn by_token(&self, token: &str) -> Option<Person> {
        let wanted = Some(hash(token));
        self.members.iter().find_map(|member| {
            let machine = member.machines.iter().find(|m| m.token == wanted)?;
            Some(Self::person(member, machine))
        })
    }

    /// The same person as they are now: `None` when they, or this machine of theirs, were taken off the team since.
    pub fn still(&self, person: &Person) -> Option<Person> {
        let member = self.member(&person.name).filter(|member| !member.removed)?;
        let machine = member.machines.iter().find(|m| m.id == person.machine)?;
        Some(Self::person(member, machine))
    }

    /// Whether an invite `by` made counts. The person of this machine is no member, nor is a worker's name for one.
    fn vouches(&self, by: &str, name: &str, admin: bool) -> bool {
        self.member(by).is_none_or(|member| {
            !member.removed && (member.is_admin() || (!admin && same(&member.name, name)))
        })
    }

    /// An invite goes with the right of who made it.
    fn take_back_invites(&mut self) {
        let invites = std::mem::take(&mut self.invites);
        self.invites = invites
            .into_iter()
            .filter(|invite| self.vouches(&invite.invited_by, &invite.name, invite.admin))
            .collect();
    }

    pub fn invite_for(&self, code: &str, now: &str) -> Option<&Invite> {
        let wanted = hash(code);
        self.invites
            .iter()
            .find(|invite| invite.code == wanted && after(&invite.expires_at, now))
    }

    /// Invite `name`, or another machine of a member who has that name.
    /// Returns the invite and its code, which is stored nowhere.
    pub fn invite(
        &mut self,
        name: &str,
        admin: bool,
        invited_by: &str,
        at: DateTime<Utc>,
    ) -> Result<(Invite, String), String> {
        let host = self.host.as_deref().ok_or(NO_TEAM)?;
        let name = clean_name(name)?;
        if same(&name, host) {
            return Err(format!(
                "{name} is the person of the machine the team is on"
            ));
        }
        if !self.vouches(invited_by, &name, admin) {
            return Err(format!(
                "{invited_by} is not an admin of the team, or not on it any more"
            ));
        }
        // An invite's token never asks the provider again, so it would outlast the account it came from.
        if let Some(member) = self.member(invited_by).filter(|by| same(&by.name, &name))
            && member.account.is_some()
            && !member.machines.iter().any(|m| m.token.is_some())
        {
            return Err(format!(
                "{name} is here with an account: on the other machine, sign in with it and join with the team's address"
            ));
        }
        // As it is written already.
        let name = self
            .member(&name)
            .map_or(name, |member| member.name.clone());
        Ok(self.open(name, admin, invited_by, at))
    }

    /// An invite for anybody who has it, for a week: each says their name, which has to be a new one. Only for who may
    /// invite anybody by name.
    pub fn invite_anyone(
        &mut self,
        invited_by: &str,
        at: DateTime<Utc>,
    ) -> Result<(Invite, String), String> {
        if !self.is_set_up() {
            return Err(NO_TEAM.into());
        }
        if !self.vouches(invited_by, "", false) {
            return Err(format!(
                "{invited_by} is not an admin of the team, or not on it any more"
            ));
        }
        Ok(self.open(String::new(), false, invited_by, at))
    }

    fn open(
        &mut self,
        name: String,
        admin: bool,
        invited_by: &str,
        at: DateTime<Utc>,
    ) -> (Invite, String) {
        let anyone = name.is_empty();
        let code = secret(if anyone { LINK_PREFIX } else { CODE_PREFIX });
        let invite = Invite {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            anyone,
            used: 0,
            admin,
            code: hash(&code),
            invited_by: invited_by.to_string(),
            expires_at: stamp(at + Duration::days(INVITE_DAYS)),
        };
        let now = stamp(at);
        self.invites
            .retain(|invite| after(&invite.expires_at, &now));
        self.invites.push(invite.clone());
        (invite, code)
    }

    /// The name of somebody new, who came with an invite for anybody. Never one that was given: whoever has that link
    /// would write as somebody else. Nor one of `in_use`, or one that reads like any of them.
    fn new_name(&self, name: Option<&str>, in_use: &[String], now: &str) -> Result<String, String> {
        let name = name
            .filter(|name| !name.trim().is_empty())
            .ok_or("this invite is for anybody: say what the team will call you")?;
        let name = clean_name(name)?;
        if !name
            .chars()
            .all(|c| matches!(c, '.' | '-' | '_') || c.identifier_allowed())
        {
            return Err(format!(
                "{name:?} has a letter that is not seen or passes for another; write it with common letters"
            ));
        }
        let people = (self.host.iter())
            .chain(self.members.iter().map(|member| &member.name))
            .chain(
                (self.invites.iter())
                    .filter(|invite| !invite.anyone && after(&invite.expires_at, now))
                    .map(|invite| &invite.name),
            );
        let others: Vec<String> = people.chain(in_use).map(|other| looks(other)).collect();
        let taken = |name: &str| clean_name(name).is_err() || others.contains(&looks(name));
        if !taken(&name) {
            return Ok(name);
        }
        let word: String = name.chars().take(NAME_MAX - 5).collect();
        let free = (2..)
            .map(|n| format!("{word}-{n}"))
            .find(|name| !taken(name))
            .expect("there is always a next number");
        Err(format!(
            "the name {name} is taken on this team, or reads like one that is; {free} is free. If you are {name}, ask an admin for an invite with your name to add this machine"
        ))
    }

    /// Exchange an invite for a token. One with a name works once; one for anybody stays, and takes the name of who
    /// comes. `in_use`: names that the workers of the team use for something else, such as an agent.
    pub fn join(
        &mut self,
        code: &str,
        name: Option<&str>,
        in_use: &[String],
        now: &str,
    ) -> Result<Joined, JoinRefused> {
        let mut invite = self
            .invite_for(code, now)
            .cloned()
            .ok_or(JoinRefused::Invite(
                "this invite was used, taken back or is older than a week; ask for a new one",
            ))?;
        if invite.anyone {
            if invite.used >= LINK_USES {
                return Err(JoinRefused::Invite(
                    "this link let in as many as it can; ask for a new one",
                ));
            }
            invite.name = self
                .new_name(name, in_use, now)
                .map_err(JoinRefused::Name)?;
            for open in &mut self.invites {
                open.used += u32::from(open.id == invite.id);
            }
        } else {
            self.invites.retain(|other| other.id != invite.id);
        }
        let token = secret(TOKEN_PREFIX);
        let machine = Machine {
            id: uuid::Uuid::new_v4().to_string(),
            token: Some(hash(&token)),
            joined_at: now.to_string(),
            expires_at: None,
            admin: false,
        };
        let member = self.member_called(&invite.name, now);
        // One who comes back is what the new invite says.
        if member.machines.is_empty() {
            member.joined_at = now.to_string();
            member.admin = invite.admin;
        }
        member.admin |= invite.admin;
        member.removed = false;
        member.machines.push(machine.clone());
        let person = Self::person(member, &machine);
        self.take_back_invites();
        Ok(Joined { token, person })
    }

    fn member_called(&mut self, name: &str, now: &str) -> &mut Member {
        let at = self
            .members
            .iter()
            .position(|member| same(&member.name, name))
            .unwrap_or_else(|| {
                self.members.push(Member {
                    name: name.to_string(),
                    display_name: None,
                    avatar_url: None,
                    admin: false,
                    joined_at: now.to_string(),
                    account: None,
                    removed: false,
                    machines: Vec::new(),
                });
                self.members.len() - 1
            });
        &mut self.members[at]
    }

    /// The first of `handle`, `handle-2`, … that is nobody's.
    fn free_name(&self, handle: &str) -> String {
        let word: String = handle
            .trim()
            .chars()
            .map(|c| if in_a_name(c) { c } else { '-' })
            .take(NAME_MAX - 5)
            .collect();
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        let word = if word.is_empty() { "member" } else { word };
        let taken = |name: &str| {
            clean_name(name).is_err()
                || self.host.as_deref().is_some_and(|host| same(host, name))
                || self.member(name).is_some()
                || self.invites.iter().any(|invite| same(&invite.name, name))
        };
        std::iter::once(word.to_string())
            .chain((2..).map(|n| format!("{word}-{n}")))
            .find(|name| !taken(name))
            .expect("there is always a next number")
    }

    /// The member who came with this account before, also when they were removed since.
    pub fn of_account(&self, provider: &str, subject: &str) -> Option<&Member> {
        let id = format!("{provider}:{subject}");
        self.members
            .iter()
            .find(|member| member.account.as_deref() == Some(id.as_str()))
    }

    /// Take in who comes with an account `provider` vouches for: the member
    /// they are already, or a new one. `None` for one who was removed here.
    pub fn admit(&mut self, provider: &str, account: &Account, now: &str) -> Option<Person> {
        let id = format!("{provider}:{}", account.subject);
        let known = self
            .members
            .iter()
            .position(|member| member.account.as_deref() == Some(id.as_str()));
        let member = match known {
            Some(at) => &mut self.members[at],
            None => {
                let name = self.free_name(&account.handle);
                self.member_called(&name, now)
            }
        };
        if member.removed {
            return None;
        }
        member.account = Some(id);
        member.display_name = account
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        member.avatar_url = account
            .avatar_url
            .clone()
            .filter(|url| url.starts_with("https://"));
        let at = now.parse().unwrap_or_else(|_| Utc::now());
        member
            .machines
            .retain(|machine| machine.id == account.machine || machine.is_remembered(at));
        let at = member
            .machines
            .iter()
            .position(|machine| machine.id == account.machine)
            .unwrap_or_else(|| {
                member.machines.push(Machine {
                    id: account.machine.clone(),
                    token: None,
                    joined_at: now.to_string(),
                    expires_at: None,
                    admin: false,
                });
                member.machines.len() - 1
            });
        member.machines[at].expires_at = Some(account.expires_at.clone());
        for machine in &mut member.machines {
            machine.admin = machine.token.is_none() && account.admin;
        }
        let person = Self::person(member, &member.machines[at]);
        self.take_back_invites();
        Some(person)
    }

    /// Take a member off the team, with the invites they made and every one
    /// for anybody, which they may have, or an invite back. What they wrote
    /// stays, and so does their name. Answers whose it was: nobody's (empty)
    /// for an invite for anybody.
    pub fn remove(&mut self, who: &str) -> Result<String, String> {
        let who = who.trim();
        if who.is_empty() {
            return Err("say who: a member's name, or the id of an invite".into());
        }
        let invited = self
            .invites
            .iter()
            .find(|invite| invite.id == who || same(&invite.name, who))
            .map(|invite| invite.name.clone());
        self.invites
            .retain(|invite| invite.id != who && !same(&invite.name, who));
        let member = self
            .members
            .iter_mut()
            .find(|member| same(&member.name, who) && !member.removed);
        let name = match (&member, invited) {
            (Some(member), _) => member.name.clone(),
            (None, Some(name)) => name,
            (None, None) => return Err(format!("nobody on the team is called {who}")),
        };
        if let Some(member) = member {
            member.machines.clear();
            member.admin = false;
            member.removed = true;
            self.invites.retain(|invite| !invite.anyone);
        }
        self.take_back_invites();
        Ok(name)
    }

    /// A machine leaves on its own.
    pub fn leave(&mut self, machine: &str) {
        for member in &mut self.members {
            member.machines.retain(|other| other.id != machine);
        }
    }

    pub fn roster(&self, now: &str) -> Roster {
        Roster {
            team: self.is_set_up(),
            host: self.host.clone(),
            url: self.url.clone(),
            accounts: None,
            members: self
                .members
                .iter()
                .map(|member| {
                    let machines: Vec<RosterMachine> = member
                        .machines
                        .iter()
                        .map(|machine| RosterMachine {
                            id: machine.id.clone(),
                            since: machine.joined_at.clone(),
                            expires_at: machine.expires_at.clone(),
                        })
                        .collect();
                    RosterMember {
                        name: member.name.clone(),
                        display_name: member
                            .display_name
                            .clone()
                            .unwrap_or_else(|| member.name.clone()),
                        avatar_url: member.avatar_url.clone(),
                        admin: member.is_admin(),
                        // An account's machine comes and goes; the person stays until removed.
                        active: !member.removed
                            && (member.account.is_some() || !machines.is_empty()),
                        provider: member.provider().to_string(),
                        joined_at: member.joined_at.clone(),
                        machines,
                    }
                })
                .collect(),
            invites: self
                .invites
                .iter()
                .filter(|invite| after(&invite.expires_at, now))
                .map(|invite| OpenInvite {
                    id: invite.id.clone(),
                    name: invite.name.clone(),
                    anyone: invite.anyone,
                    used: invite.used,
                    admin: invite.admin,
                    invited_by: invite.invited_by.clone(),
                    expires_at: invite.expires_at.clone(),
                })
                .collect(),
        }
    }
}

/* ── as others read it ────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RosterMachine {
    pub id: String,
    /// When it joined.
    pub since: String,
    /// The machine is not here any more after this, unless its token was verified again since; null: until it is
    /// removed. Every verify moves it, without an event.
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RosterMember {
    /// Unique on this team, never changed, never given to anyone else.
    pub name: String,
    /// For showing only.
    pub display_name: String,
    /// A picture of theirs, when their provider has one.
    pub avatar_url: Option<String>,
    /// May invite and remove others.
    pub admin: bool,
    /// False: not on the team any more. The name stays theirs.
    pub active: bool,
    /// `invite`, or the provider that vouches for their account.
    pub provider: String,
    pub joined_at: String,
    pub machines: Vec<RosterMachine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpenInvite {
    pub id: String,
    /// Empty for one that lets in anybody who has it.
    pub name: String,
    /// Whoever has it joins, each under a name of their own.
    #[serde(default)]
    pub anyone: bool,
    /// How many machines came in with it, for one for anybody.
    #[serde(default)]
    pub used: u32,
    pub admin: bool,
    pub invited_by: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Roster {
    /// False: no team was set up here, and nobody but the person of this machine is known.
    pub team: bool,
    /// What the others call the person of the machine the team is on.
    pub host: Option<String>,
    /// The address the others reach it at.
    pub url: Option<String>,
    /// Whose accounts come in with the address alone, without an invite: the `provider` of that engine. Null: only
    /// who has an invite does, or its worker is older than this field.
    #[serde(default)]
    pub accounts: Option<String>,
    /// Everybody who ever joined, the host left out.
    pub members: Vec<RosterMember>,
    pub invites: Vec<OpenInvite>,
}

/* ── files ────────────────────────────────────────────────────────────── */

/// A JSON file only this user can read, changed by one write at a time.
pub struct Store<T> {
    file: std::sync::RwLock<PathBuf>,
    write_lock: tokio::sync::Mutex<()>,
    of: std::marker::PhantomData<fn() -> T>,
}

impl<T: Default + Clone + PartialEq + Serialize + DeserializeOwned> Store<T> {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file: std::sync::RwLock::new(file),
            write_lock: tokio::sync::Mutex::new(()),
            of: std::marker::PhantomData,
        }
    }

    pub fn move_to(&self, file: PathBuf) {
        *self.file.write().unwrap_or_else(|p| p.into_inner()) = file;
    }

    fn file(&self) -> PathBuf {
        self.file.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub async fn read(&self) -> Result<T, String> {
        read_json(&self.file()).await
    }

    /// Change the file; one that ends as it was is not written.
    /// The outer error is the file's, the inner one what `mutate` refused; then nothing is written.
    pub async fn update<R, E>(
        &self,
        mutate: impl FnOnce(&mut T) -> Result<R, E>,
    ) -> Result<Result<R, E>, String> {
        let _serialized = self.write_lock.lock().await;
        let file = self.file();
        let before: T = read_json(&file).await?;
        let mut value = before.clone();
        let result = mutate(&mut value);
        if result.is_err() {
            return Ok(result);
        }
        if value != before {
            write_private(&file, &value).await?;
        }
        Ok(result)
    }
}

/// A missing file is the default; one that cannot be read is an error, never
/// overwritten.
async fn read_json<T: Default + DeserializeOwned>(file: &Path) -> Result<T, String> {
    match tokio::fs::read(file).await {
        Ok(raw) => serde_json::from_slice(&raw)
            .map_err(|error| format!("{} is not valid: {error}", file.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(format!("cannot read {}: {error}", file.display())),
    }
}

/// Write to a sibling temp file only this user can read, then rename.
async fn write_private<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("cannot write {}: {error}", file.display());
    if let Some(folder) = file.parent() {
        tokio::fs::create_dir_all(folder).await.map_err(failed)?;
    }
    let body = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    let temp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut out = options.open(&temp).await.map_err(failed)?;
    tokio::io::AsyncWriteExt::write_all(&mut out, &body)
        .await
        .map_err(failed)?;
    out.sync_all().await.map_err(failed)?;
    drop(out);
    tokio::fs::rename(&temp, file).await.map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-27T10:00:00.000Z";
    const LATER: &str = "2026-12-27T10:10:00.000Z";

    fn at() -> DateTime<Utc> {
        NOW.parse().unwrap()
    }

    fn team() -> Team {
        let mut team = Team::default();
        team.set_up("clara", "wss://team.example.com", NOW).unwrap();
        team
    }

    fn join(team: &mut Team, name: &str, admin: bool) -> Joined {
        let (_, code) = team.invite(name, admin, "clara", at()).unwrap();
        team.join(&code, None, &[], NOW).unwrap()
    }

    fn account(subject: &str, handle: &str) -> Account {
        Account {
            subject: subject.into(),
            handle: handle.into(),
            display_name: Some("Ana Souza".into()),
            avatar_url: Some("https://avatars.example.com/7.png".into()),
            machine: format!("session-{subject}"),
            admin: false,
            expires_at: LATER.into(),
        }
    }

    #[test]
    fn nobody_is_invited_before_there_is_a_team() {
        let mut none = Team::default();
        let why = none.invite("ana", false, "user", at()).unwrap_err();
        assert!(why.contains("identity::team::setup"), "{why}");
    }

    #[test]
    fn an_invite_works_once_and_for_a_week() {
        let mut team = team();
        let (invite, code) = team.invite("ana", false, "clara", at()).unwrap();
        assert!(is_code(&code), "{code}");
        assert!(!is_code(&code[..code.len() - 1]) && !is_code(&code[1..]));
        assert!(team.invite_for(&code, "2027-01-03T09:59:59.000Z").is_some());
        assert!(team.invite_for(&code, "2027-01-03T10:00:00.000Z").is_none());
        assert!(team.join("idi_other", None, &[], NOW).is_err());
        let joined = team.join(&code, None, &[], NOW).unwrap();
        assert_eq!(joined.person.name, "ana");
        assert_eq!(team.by_token(&joined.token), Some(joined.person));
        assert!(team.by_token(&code).is_none(), "the code is no token");
        assert!(team.join(&code, None, &[], NOW).is_err(), "used");
        assert!(!team.invites.iter().any(|other| other.id == invite.id));
    }

    #[test]
    fn the_file_holds_no_token_and_no_code() {
        let mut team = team();
        let token = join(&mut team, "ana", false).token;
        let (_, open) = team.invite("bruno", false, "clara", at()).unwrap();
        let file = serde_json::to_string(&team).unwrap();
        for secret in [open, token] {
            assert!(!file.contains(&secret));
        }
    }

    #[test]
    fn one_person_can_join_from_two_machines_and_leaves_them_all_at_once() {
        let mut team = team();
        let laptop = join(&mut team, "ana", false);
        let desktop = join(&mut team, "Ana", false);
        assert_eq!(desktop.person.name, "ana", "one person, as first written");
        assert_eq!(team.members.len(), 1);
        assert_ne!(laptop.person.machine, desktop.person.machine);
        team.leave(&laptop.person.machine);
        assert!(team.by_token(&laptop.token).is_none());
        assert!(team.by_token(&desktop.token).is_some());
        assert_eq!(team.remove("ANA").unwrap(), "ana");
        assert!(team.by_token(&desktop.token).is_none());
        let roster = team.roster(NOW);
        assert_eq!(roster.members[0].name, "ana", "the name stays theirs");
        assert!(!roster.members[0].active);
        assert!(team.remove("ana").is_err());
    }

    #[test]
    fn removing_a_name_takes_its_open_invite_back() {
        let mut team = team();
        let (invite, code) = team.invite("ana", true, "clara", at()).unwrap();
        assert_eq!(team.remove(&invite.id).unwrap(), "ana");
        assert!(team.join(&code, None, &[], NOW).is_err());
    }

    #[test]
    fn an_admin_who_was_removed_comes_back_as_what_the_new_invite_says() {
        let mut team = team();
        join(&mut team, "ana", true);
        team.remove("ana").unwrap();
        let back = join(&mut team, "ana", false);
        assert!(!back.person.admin);
        assert!(team.roster(NOW).members[0].active);
    }

    #[test]
    fn an_invite_goes_with_the_right_of_who_made_it() {
        let mut team = team();
        let ana = join(&mut team, "ana", true).person;
        let by_ana = |team: &mut Team, name: &str, admin| {
            team.invite(name, admin, "ana", at()).map(|(_, code)| code)
        };
        let eve = by_ana(&mut team, "eve", true).unwrap();
        let (_, of_clara) = team.invite("bia", false, "clara", at()).unwrap();
        assert_eq!(team.still(&ana), Some(ana.clone()));
        team.remove("ana").unwrap();
        assert!(
            team.join(&eve, None, &[], NOW).is_err(),
            "made by who was removed"
        );
        assert!(team.still(&ana).is_none());
        for name in ["ana", "eve"] {
            assert!(by_ana(&mut team, name, false).is_err(), "{name}");
        }
        assert!(team.join(&of_clara, None, &[], NOW).is_ok());
        // Back, and no admin: one more machine of their own, and nobody else.
        join(&mut team, "ana", false);
        assert!(team.still(&ana).is_none(), "the old machine stays out");
        assert!(by_ana(&mut team, "eve", false).is_err());
        assert!(by_ana(&mut team, "ana", true).is_err());
        assert!(by_ana(&mut team, "Ana", false).is_ok());
    }

    #[test]
    fn what_an_account_may_do_ends_with_the_account() {
        let mut team = team();
        let mut admin = account("7", "bia");
        admin.admin = true;
        assert!(team.admit("iii-cloud", &admin, NOW).unwrap().admin);
        let why = team.invite("bia", false, "bia", at()).unwrap_err();
        assert!(why.contains("sign in"), "no token that never ends: {why}");
        let (_, code) = team.invite("eve", true, "bia", at()).unwrap();
        // The person of the machine may vouch for them: for that machine, and not as an admin.
        let vouched = join(&mut team, "bia", false);
        assert!(!vouched.person.admin);
        assert!(team.roster(NOW).members[0].admin, "with the account");
        // No admin any more, says the provider.
        let person = team.admit("iii-cloud", &account("7", "bia"), NOW).unwrap();
        assert!(!person.admin && !team.roster(NOW).members[0].admin);
        assert!(team.join(&code, None, &[], NOW).is_err());
        // What the team gave them, the provider does not take.
        join(&mut team, "bia", true);
        let person = team.admit("iii-cloud", &account("7", "bia"), NOW).unwrap();
        assert!(person.admin);
    }

    #[test]
    fn a_name_is_one_word_that_nobody_has() {
        for good in ["ana", " @Ana ", "ana.souza", "joão-2"] {
            assert!(clean_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "ana souza",
            "-ana",
            "ana.",
            "User",
            "host",
            "Kanban-Dispatch",
            "a/b",
        ] {
            assert!(clean_name(bad).is_err(), "{bad}");
        }
        assert!(team().invite("Clara", false, "clara", at()).is_err());
    }

    #[test]
    fn the_person_of_the_machine_keeps_their_name_once_others_know_it() {
        let mut team = team();
        team.set_up("clara-s", "wss://team.example.com", NOW)
            .unwrap();
        join(&mut team, "ana", false);
        let (open, _) = team.invite("bruno", false, "clara-s", at()).unwrap();
        let mut fresh = Team::default();
        fresh.set_up("clara", "wss://h", NOW).unwrap();
        fresh.invite("bruno", false, "clara", at()).unwrap();
        assert!(fresh.set_up("Bruno", "wss://h", NOW).is_err(), "invited");
        team.remove(&open.id).unwrap();
        assert!(team.set_up("bea", "wss://team.example.com", NOW).is_err());
        assert!(team.set_up("ana", "wss://team.example.com", NOW).is_err());
        team.set_up("clara-s", "wss://new.example.com", NOW)
            .unwrap();
        assert_eq!(team.url.as_deref(), Some("wss://new.example.com"));
    }

    #[test]
    fn an_account_is_one_member_whatever_it_is_called_later() {
        let mut team = team();
        let first = team.admit("iii-cloud", &account("7", "ana"), NOW).unwrap();
        assert_eq!(
            (first.name.as_str(), first.provider.as_str()),
            ("ana", "iii-cloud")
        );
        assert_eq!(first.display_name, "Ana Souza");
        let mut renamed = account("7", "ana-souza");
        renamed.admin = true;
        renamed.display_name = Some("Ana S.".into());
        renamed.avatar_url = Some("javascript:alert(1)".into());
        renamed.expires_at = "2026-12-27T10:20:00.000Z".into();
        let again = team.admit("iii-cloud", &renamed, LATER).unwrap();
        assert_eq!(again.name, "ana", "the first name stays");
        assert_eq!(again.display_name, "Ana S.");
        assert!(first.avatar_url.is_some() && again.avatar_url.is_none());
        assert!(again.admin, "what the provider says now");
        assert_eq!(again.since, NOW, "the same machine, renewed");
        assert_eq!(team.members.len(), 1);
    }

    #[test]
    fn an_account_never_takes_a_name_that_is_somebodys() {
        let mut team = team();
        join(&mut team, "ana", false);
        team.invite("bia", false, "clara", at()).unwrap();
        for (subject, handle, name) in [
            ("1", "Ana", "Ana-2"),
            ("2", "ana", "ana-3"),
            ("3", "bia", "bia-2"),
            ("4", "clara", "clara-2"),
            ("5", "user", "user-2"),
            ("6", "José da Silva", "José-da-Silva"),
            ("7", " / ", "member"),
        ] {
            let person = team.admit("iii-cloud", &account(subject, handle), NOW);
            assert_eq!(person.unwrap().name, name, "{handle}");
        }
        let long = "x".repeat(200);
        let person = team.admit("iii-cloud", &account("8", &long), NOW).unwrap();
        assert!(clean_name(&person.name).is_ok(), "{}", person.name);
    }

    #[test]
    fn a_machine_that_was_away_comes_back_as_the_same_one() {
        let mut team = team();
        team.admit("iii-cloud", &account("7", "ana"), NOW).unwrap();
        let mut other = account("7", "ana");
        other.machine = "desktop".into();
        other.expires_at = "2026-12-30T10:00:00.000Z".into();
        let later = "2026-12-30T09:00:00.000Z";
        team.admit("iii-cloud", &other, later).unwrap();
        let machines = &team.roster(later).members[0].machines;
        assert_eq!(machines.len(), 2, "the first is away, not forgotten");
        assert_eq!(machines[0].expires_at.as_deref(), Some(LATER));
        let back = team.admit("iii-cloud", &account("7", "ana"), later);
        assert_eq!(back.unwrap().since, NOW);
        team.admit("iii-cloud", &other, "2027-03-28T10:00:00.000Z")
            .unwrap();
        assert_eq!(team.members[0].machines.len(), 1, "after three months");
        assert!(team.roster(later).members[0].active);
    }

    #[test]
    fn a_provider_that_answers_nonsense_lets_nobody_in() {
        assert_eq!(account("7", "ana").check(NOW), Ok(()));
        for wrong in [
            Account {
                subject: " ".into(),
                ..account("7", "ana")
            },
            Account {
                machine: "a::b".into(),
                ..account("7", "ana")
            },
            Account {
                machine: String::new(),
                ..account("7", "ana")
            },
            Account {
                expires_at: NOW.into(),
                ..account("7", "ana")
            },
            Account {
                expires_at: "soon".into(),
                ..account("7", "ana")
            },
        ] {
            assert!(wrong.check(NOW).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn who_was_removed_here_stays_out_until_invited_again() {
        let mut team = team();
        team.admit("iii-cloud", &account("7", "ana"), NOW).unwrap();
        team.remove("ana").unwrap();
        assert!(team.admit("iii-cloud", &account("7", "ana"), NOW).is_none());
        assert_eq!(team.members.len(), 1, "and does not come back as another");
        join(&mut team, "ana", false);
        let back = team.admit("iii-cloud", &account("7", "ana"), NOW).unwrap();
        assert_eq!(back.name, "ana");
        assert_eq!(team.members[0].machines.len(), 2);
    }

    #[tokio::test]
    async fn the_file_is_private_and_written_only_when_it_changed() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("deep/team.json");
        let store: Store<Team> = Store::new(file.clone());
        store
            .update(|_| Ok::<_, String>(()))
            .await
            .unwrap()
            .unwrap();
        assert!(!file.exists(), "nothing to say yet");
        store
            .update(|team| team.set_up("clara", "wss://h", NOW))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(store.read().await.unwrap().host.as_deref(), Some("clara"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        tokio::fs::write(&file, "{ not json").await.unwrap();
        assert!(store.update(|_| Ok::<_, String>(())).await.is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[test]
    fn an_invite_for_anybody_takes_new_names_only() {
        let mut team = team();
        join(&mut team, "ana", false);
        team.invite("bia", false, "clara", at()).unwrap();
        let (invite, code) = team.invite_anyone("clara", at()).unwrap();
        assert!(is_code(&code) && is_for_anyone(&code) && invite.anyone);
        for (taken, free) in [("ana", "ana-2"), ("Clara", "Clara-2"), ("bia", "bia-2")] {
            match team.join(&code, Some(taken), &[], NOW) {
                Err(JoinRefused::Name(why)) => assert!(why.contains(free), "{why}"),
                _ => panic!("{taken} is somebody already"),
            }
        }
        // Nor what reads like one, an agent of the board, or letters that nobody sees.
        let agents = ["tech-lead".to_string()];
        for poor in ["cl\u{430}ra", "Tech-Lead", "ana\u{3164}", "c1ara"] {
            let answer = team.join(&code, Some(poor), &agents, NOW);
            assert!(matches!(answer, Err(JoinRefused::Name(_))), "{poor}");
        }
        for none in [None, Some(" "), Some("two words"), Some("user")] {
            assert!(matches!(
                team.join(&code, none, &[], NOW),
                Err(JoinRefused::Name(_))
            ));
        }
        let long = "a".repeat(NAME_MAX);
        for name in ["rui", "José", &long] {
            let person = team.join(&code, Some(name), &[], NOW).unwrap().person;
            assert_eq!((person.name.as_str(), person.admin), (name, false));
        }
        let open = &team.roster(NOW).invites[1];
        assert_eq!((open.anyone, open.used, open.name.as_str()), (true, 3, ""));

        // Somebody who was removed may have the link.
        team.remove("rui").unwrap();
        assert!(matches!(
            team.join(&code, Some("rui-2"), &[], NOW),
            Err(JoinRefused::Invite(_))
        ));
        assert_eq!(team.roster(NOW).invites.len(), 1, "bia's stays");
        // Whose own invite ran out comes with the link of everybody.
        let later = at() + Duration::days(INVITE_DAYS + 1);
        let (_, code) = team.invite_anyone("clara", later).unwrap();
        assert!(team.join(&code, Some("bia"), &[], &stamp(later)).is_ok());
    }

    #[test]
    fn an_invite_for_anybody_ends() {
        let mut team = team();
        let (invite, code) = team.invite_anyone("clara", at()).unwrap();
        assert!(team.remove("").is_err(), "its name is nobody's");
        assert_eq!(team.remove(&invite.id).as_deref(), Ok(""));
        assert!(team.join(&code, Some("ana"), &[], NOW).is_err());

        let (_, code) = team.invite_anyone("clara", at()).unwrap();
        for n in 0..LINK_USES {
            assert!(team.join(&code, Some(&format!("m{n}")), &[], NOW).is_ok());
        }
        assert!(team.join(&code, Some("ana"), &[], NOW).is_err(), "full");

        join(&mut team, "bruno", false);
        assert!(team.invite_anyone("bruno", at()).is_err(), "no admin");
        assert!(Team::default().invite_anyone("user", at()).is_err());
    }
}
