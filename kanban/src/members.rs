//! Who works on the team board this machine holds: `<data_path>/members.json`,
//! next to the board and readable by this user alone.
//!
//! A member is a name and the machines that joined under it. Each machine has
//! a token of its own, of which only the hash is stored, so the file gives
//! nobody access. An invite is a one-time code for a name; the machine that
//! presents it gets its token. A member with no machine left keeps the name:
//! tickets still carry it, and nobody else can take it.
//!
//! The person of this machine is `user` on its board, like on any local
//! board. The others see them as [`Members::host`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::{ConfigCell, Refused, config_snapshot};

/// The person of the machine a board is on, in what it stores and answers.
pub const ME: &str = "user";
const INVITE_DAYS: i64 = 7;
const NAME_MAX: usize = 40;

/* ── who is calling ───────────────────────────────────────────────────── */

/// The member a call came from, for as long as it is handled.
#[derive(Debug, Clone)]
pub struct Acting {
    pub name: String,
    /// [`Machine::id`].
    pub machine: String,
    /// When that machine joined.
    pub since: String,
    /// When the member did.
    pub joined: String,
    pub admin: bool,
    /// Every name that is a person's, `user` included.
    pub people: Vec<String>,
}

tokio::task_local! {
    static ACTING: Acting;
}

pub async fn acting_as<F: Future>(member: Acting, handle: F) -> F::Output {
    ACTING.scope(member, handle).await
}

/// The member whose machine made the call being handled; `None` for a call
/// made on this machine.
pub fn acting() -> Option<Acting> {
    ACTING.try_with(Clone::clone).ok()
}

/// Whose agent `name` is when this call writes it: the calling member, or
/// nobody for a person and for an agent of this machine.
pub fn owner_of(name: &str) -> Option<String> {
    ACTING
        .try_with(|member| {
            let person = member.people.iter().any(|person| person == name);
            (!person).then(|| member.name.clone())
        })
        .ok()
        .flatten()
}

/* ── the file ─────────────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    pub id: String,
    /// SHA-256 of the token.
    token: String,
    pub joined_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    /// May invite and remove others from their own machine.
    #[serde(default)]
    pub admin: bool,
    pub joined_at: String,
    /// Empty: not on the team any more.
    #[serde(default)]
    pub machines: Vec<Machine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub admin: bool,
    /// SHA-256 of the code.
    code: String,
    pub invited_by: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Members {
    /// What the others call the person of this machine. Unset: this board is
    /// not a team's.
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

fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 244 random bits from the system's generator.
fn secret(prefix: &str) -> String {
    let half = || uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}_{}{}", half(), half())
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn after(at: &str, now: &str) -> bool {
    match (
        chrono::DateTime::parse_from_rfc3339(at),
        chrono::DateTime::parse_from_rfc3339(now),
    ) {
        (Ok(at), Ok(now)) => at > now,
        _ => false,
    }
}

/// A name people can type after an `@`: one word of letters, digits, `.`,
/// `-` and `_`.
pub fn clean_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().trim_start_matches('@');
    let fits = name.chars().count() <= NAME_MAX
        && name.starts_with(char::is_alphanumeric)
        && name.ends_with(char::is_alphanumeric)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if !fits {
        return Err(format!(
            "a name is one word of letters, digits, `.`, `-` and `_`, at most {NAME_MAX} long: {raw:?}"
        ));
    }
    if [ME, "host", crate::dispatch::ACTOR]
        .iter()
        .any(|reserved| same(name, reserved))
    {
        return Err(format!("{name} is taken; choose another name"));
    }
    Ok(name.to_string())
}

/// What a machine that joined gets.
pub struct Joined {
    pub token: String,
    pub name: String,
}

impl Members {
    pub fn is_team(&self) -> bool {
        self.host.is_some()
    }

    /// What the others call the person of this machine.
    pub fn host(&self) -> &str {
        self.host.as_deref().unwrap_or("host")
    }

    pub fn member(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|member| same(&member.name, name))
    }

    /// Every name that is a person's on the board, as the board stores it.
    pub fn people(&self) -> Vec<String> {
        std::iter::once(ME.to_string())
            .chain(self.members.iter().map(|member| member.name.clone()))
            .collect()
    }

    fn acting(&self, member: &Member, machine: &Machine) -> Acting {
        Acting {
            name: member.name.clone(),
            machine: machine.id.clone(),
            since: machine.joined_at.clone(),
            joined: member.joined_at.clone(),
            admin: member.admin,
            people: self.people(),
        }
    }

    fn find(&self, is: impl Fn(&Machine) -> bool) -> Option<Acting> {
        self.members.iter().find_map(|member| {
            let machine = member.machines.iter().find(|machine| is(machine))?;
            Some(self.acting(member, machine))
        })
    }

    pub fn by_token(&self, token: &str) -> Option<Acting> {
        let wanted = hash(token);
        self.find(|machine| machine.token == wanted)
    }

    pub fn by_machine(&self, id: &str) -> Option<Acting> {
        self.find(|machine| machine.id == id)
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
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<(Invite, String), String> {
        let name = clean_name(name)?;
        if same(&name, self.host()) {
            return Err(format!(
                "{name} is the person of the machine that holds this board"
            ));
        }
        let known = self.member(&name);
        let stamp =
            |at: chrono::DateTime<_>| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let code = secret("kbi");
        let invite = Invite {
            id: uuid::Uuid::new_v4().to_string(),
            // As the board already writes it.
            name: known.map_or(name, |member| member.name.clone()),
            admin,
            code: hash(&code),
            invited_by: invited_by.to_string(),
            expires_at: stamp(now + chrono::Duration::days(INVITE_DAYS)),
        };
        let now = stamp(now);
        self.invites
            .retain(|invite| after(&invite.expires_at, &now));
        self.invites.push(invite.clone());
        Ok((invite, code))
    }

    /// Exchange an invite for a token. It works once.
    pub fn join(&mut self, code: &str, now: &str) -> Result<Joined, String> {
        let invite = self
            .invite_for(code, now)
            .cloned()
            .ok_or("this invite was used, taken back or is older than a week; ask for a new one")?;
        let token = secret("kbt");
        let machine = Machine {
            id: uuid::Uuid::new_v4().to_string(),
            token: hash(&token),
            joined_at: now.to_string(),
        };
        self.invites.retain(|other| other.id != invite.id);
        match self
            .members
            .iter_mut()
            .find(|member| same(&member.name, &invite.name))
        {
            Some(member) => {
                if member.machines.is_empty() {
                    member.joined_at = now.to_string();
                    member.admin = invite.admin;
                }
                member.admin |= invite.admin;
                member.machines.push(machine);
            }
            None => self.members.push(Member {
                name: invite.name.clone(),
                admin: invite.admin,
                joined_at: now.to_string(),
                machines: vec![machine],
            }),
        }
        Ok(Joined {
            token,
            name: invite.name,
        })
    }

    /// Take a member off the team, or an invite back. What they wrote stays.
    pub fn revoke(&mut self, who: &str) -> Result<(), String> {
        let invites = self.invites.len();
        self.invites
            .retain(|invite| invite.id != who && !same(&invite.name, who));
        let member = self
            .members
            .iter_mut()
            .find(|member| same(&member.name, who) && !member.machines.is_empty());
        if member.is_none() && self.invites.len() == invites {
            return Err(format!("nobody on the team is called {who}"));
        }
        if let Some(member) = member {
            member.machines.clear();
            member.admin = false;
        }
        Ok(())
    }

    /// A machine leaves on its own.
    pub fn leave(&mut self, machine: &str) {
        for member in &mut self.members {
            member.machines.retain(|other| other.id != machine);
        }
    }
}

pub struct MemberStore {
    config: ConfigCell,
    write_lock: tokio::sync::Mutex<()>,
}

impl MemberStore {
    pub fn new(config: ConfigCell) -> Self {
        Self {
            config,
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn file(&self) -> PathBuf {
        config_snapshot(&self.config)
            .data_path_resolved()
            .join("members.json")
    }

    pub async fn read(&self) -> Result<Members, String> {
        read_json(&self.file()).await
    }

    pub async fn update<T>(
        &self,
        mutate: impl FnOnce(&mut Members) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        let _serialized = self.write_lock.lock().await;
        let file = self.file();
        let mut members: Members = read_json(&file).await?;
        let result = mutate(&mut members)?;
        write_private(&file, &members).await?;
        Ok(result)
    }
}

/// A missing file is the default; one that cannot be read is an error, never
/// overwritten.
pub(crate) async fn read_json<T: Default + serde::de::DeserializeOwned>(
    file: &Path,
) -> Result<T, String> {
    match tokio::fs::read(file).await {
        Ok(raw) => serde_json::from_slice(&raw)
            .map_err(|error| format!("{} is not valid: {error}", file.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(format!("cannot read {}: {error}", file.display())),
    }
}

/// Write to a sibling temp file only this user can read, then rename.
pub(crate) async fn write_private<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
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

    fn now() -> chrono::DateTime<chrono::Utc> {
        NOW.parse().unwrap()
    }

    fn team() -> Members {
        Members {
            host: Some("clara".into()),
            ..Members::default()
        }
    }

    #[test]
    fn an_invite_works_once_and_for_a_week() {
        let mut team = team();
        let (invite, code) = team.invite("ana", false, ME, now()).unwrap();
        assert!(team.invite_for(&code, "2027-01-03T09:59:59.000Z").is_some());
        assert!(team.invite_for(&code, "2027-01-03T10:00:00.000Z").is_none());
        assert!(team.join("kbi_other", NOW).is_err());
        let joined = team.join(&code, NOW).unwrap();
        assert_eq!(joined.name, "ana");
        assert_eq!(team.by_token(&joined.token).unwrap().name, "ana");
        assert!(team.by_token(&code).is_none(), "the code is no token");
        assert!(team.join(&code, NOW).is_err(), "used");
        assert!(!team.invites.iter().any(|other| other.id == invite.id));
    }

    #[test]
    fn the_file_holds_no_token_and_no_code() {
        let mut team = team();
        let (_, code) = team.invite("ana", false, ME, now()).unwrap();
        let (_, open) = team.invite("bruno", false, ME, now()).unwrap();
        let token = team.join(&code, NOW).unwrap().token;
        let file = serde_json::to_string(&team).unwrap();
        for secret in [code, open, token] {
            assert!(!file.contains(&secret));
        }
    }

    #[test]
    fn one_person_can_join_from_two_machines_and_leaves_them_all_at_once() {
        let mut team = team();
        let mut join = |name: &str| {
            let (_, code) = team.invite(name, false, ME, now()).unwrap();
            team.join(&code, NOW).unwrap()
        };
        let (laptop, desktop) = (join("ana"), join("Ana"));
        assert_eq!(desktop.name, "ana", "one person, as first written");
        assert_eq!(team.members.len(), 1);
        let first = team.by_token(&laptop.token).unwrap();
        assert_ne!(
            first.machine,
            team.by_token(&desktop.token).unwrap().machine
        );
        team.leave(&first.machine);
        assert!(team.by_token(&laptop.token).is_none());
        assert!(team.by_token(&desktop.token).is_some());
        team.revoke("ANA").unwrap();
        assert!(team.by_token(&desktop.token).is_none());
        assert_eq!(team.people(), ["user", "ana"], "the name stays theirs");
        assert!(team.revoke("ana").is_err());
    }

    #[test]
    fn revoking_a_name_takes_its_open_invite_back() {
        let mut team = team();
        let (_, code) = team.invite("ana", true, ME, now()).unwrap();
        team.revoke("ana").unwrap();
        assert!(team.join(&code, NOW).is_err());
    }

    #[test]
    fn an_admin_who_was_removed_comes_back_as_what_the_new_invite_says() {
        let mut team = team();
        let (_, code) = team.invite("ana", true, ME, now()).unwrap();
        team.join(&code, NOW).unwrap();
        team.revoke("ana").unwrap();
        let (_, code) = team.invite("ana", false, ME, now()).unwrap();
        let token = team.join(&code, NOW).unwrap().token;
        assert!(!team.by_token(&token).unwrap().admin);
    }

    #[test]
    fn a_name_is_one_word_that_nobody_has() {
        for good in ["ana", " @Ana ", "ana.souza", "joão-2"] {
            assert!(clean_name(good).is_ok(), "{good}");
        }
        for bad in ["", "ana souza", "-ana", "ana.", "User", "host", "a/b"] {
            assert!(clean_name(bad).is_err(), "{bad}");
        }
        assert!(
            team().invite("Clara", false, ME, now()).is_err(),
            "the host"
        );
    }

    #[tokio::test]
    async fn an_owner_is_the_calling_member_and_only_of_agents() {
        assert_eq!(owner_of("tech-lead"), None, "this machine's own agent");
        let ana = Acting {
            name: "ana".into(),
            machine: "m".into(),
            since: NOW.into(),
            joined: NOW.into(),
            admin: false,
            people: vec![ME.into(), "ana".into(), "bruno".into()],
        };
        acting_as(ana, async {
            assert_eq!(owner_of("tech-lead").as_deref(), Some("ana"));
            for person in ["ana", "bruno", ME] {
                assert_eq!(owner_of(person), None, "{person}");
            }
        })
        .await;
    }
}
