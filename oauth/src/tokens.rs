//! Handing out a token that counts, and keeping it so.
//!
//! One task at a time works on a token ([`Tokens::get`]): everybody who asks meanwhile gets its result, and it goes on
//! when they have given up. What a provider answered is saved before anybody gets anything of it. The vault is asked
//! each time, so it alone says what is signed in; only a token without a person lives in memory.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::Mutex as Turn;

use crate::config::{Grant, Live, Provider, Token};
use crate::error::{Res, Trouble, codes};
use crate::flight::{Board, Flight};
use crate::provider::{Answer, ProviderClient};
use crate::secret::Secret;
use crate::store::{Access, Held, IdTokens, Record, Vault, secret_name};

/// The waits between tries to save, while somebody waits for the result.
const SAVE_WAITS: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(400),
    Duration::from_secs(1),
];
/// And afterwards, when nobody does.
const FIRST_LATER: Duration = Duration::from_secs(2);
const LAST_LATER: Duration = Duration::from_secs(60);
/// How long the worker waits for what it is doing when it is told to stop. A request and saving its answer fit in, and
/// iii's Compose stops a worker for good after ten seconds.
const FAREWELL: Duration = Duration::from_secs(9);
/// How long somebody waits for a renewal while the token still counts. `email` gives up after five seconds.
const PATIENCE: Duration = Duration::from_secs(2);

/// A token with less left than this is no use to anybody.
const LAST_SECONDS: i64 = 10;

/// Told the name of a token somebody should read again.
pub type Changed = Arc<dyn Fn(&str) + Send + Sync>;

/// What this process knows of one token.
#[derive(Default)]
struct Cell {
    /// Whoever asks for the token comes through here.
    board: Arc<Board<Access>>,
    /// And whoever asks for its ID token here.
    id_board: Arc<Board<IdTokens>>,
    /// Held by whoever works on the token.
    memory: Turn<Memory>,
    /// What went wrong last; `None` once something worked.
    trouble: Mutex<Option<Trouble>>,
    /// What is being renewed, and the [`Token::key`] it is for. Its tokens may still count.
    meanwhile: Mutex<Option<(String, Held)>>,
}

impl Cell {
    /// The result of `flight`. When that takes long, what `of` finds in the tokens that are being renewed.
    async fn patiently<T: Clone>(
        &self,
        key: &str,
        mut flight: Flight<T>,
        of: impl Fn(&Held, i64) -> Option<T>,
    ) -> Res<T> {
        loop {
            tokio::select! {
                result = &mut flight => return result,
                () = tokio::time::sleep(PATIENCE) => {
                    // They have got older since they were put there, and those of other settings are somebody else's.
                    let soon = unix_now().saturating_add(LAST_SECONDS);
                    let meanwhile = lock(&self.meanwhile).clone();
                    let found = meanwhile
                        .filter(|(own, _)| own == key)
                        .and_then(|(_, held)| of(&held, soon));
                    if let Some(found) = found {
                        return Ok(found);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Memory {
    /// A renewal the vault doesn't have yet. The renewal token in the vault may be used up by it.
    unsaved: Option<Unsaved>,
    /// A token without a person, and the [`Token::key`] it is for.
    minted: Option<(String, Held)>,
}

struct Unsaved {
    name: String,
    expected: Secret,
    text: Secret,
}

/// Which of a sign-in's tokens somebody wants.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    Access,
    Id,
}

impl Want {
    fn is_due(self, held: &Held, now: i64) -> bool {
        match self {
            Self::Access => held.is_due(now),
            Self::Id => held.id_token.as_ref().is_none_or(|own| own.is_due(now)),
        }
    }

    fn is_alive(self, held: &Held, now: i64) -> bool {
        match self {
            Self::Access => held.is_alive(now),
            Self::Id => held.id_token.as_ref().is_some_and(|own| own.is_alive(now)),
        }
    }
}

enum Saved {
    Yes,
    /// The vault holds something newer.
    Lost,
    No,
}

/// What a token is like now, for the list.
pub struct Look {
    pub trouble: Option<Trouble>,
    pub held: Option<Held>,
}

pub struct Tokens {
    live: Arc<Live>,
    vault: Arc<dyn Vault>,
    provider: Arc<ProviderClient>,
    changed: Changed,
    cells: Mutex<BTreeMap<String, Arc<Cell>>>,
    /// No more renewals: their answers could not be saved any more.
    stopping: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

impl Tokens {
    pub fn new(
        live: Arc<Live>,
        vault: Arc<dyn Vault>,
        provider: Arc<ProviderClient>,
        changed: Changed,
    ) -> Arc<Self> {
        Arc::new(Self {
            live,
            vault,
            provider,
            changed,
            cells: Mutex::default(),
            stopping: AtomicBool::new(false),
        })
    }

    fn cell(&self, name: &str) -> Arc<Cell> {
        lock(&self.cells)
            .entry(name.to_owned())
            .or_default()
            .clone()
    }

    /// An access token that counts for two minutes at least, where the provider gives such.
    pub async fn get(self: &Arc<Self>, token: &Arc<Token>) -> Res<Access> {
        let cell = self.cell(&token.name);
        let (tokens, wanted, own) = (self.clone(), token.clone(), cell.clone());
        let work = async move { tokens.obtain(&wanted, &own).await };
        let flight = cell.board.join(&token.key, work);
        let alive = |held: &Held, soon| held.is_alive(soon).then(|| held.access());
        cell.patiently(&token.key, flight, alive).await
    }

    /// The ID tokens of a sign-in that asks for one: the newest with some life left.
    pub async fn get_id(self: &Arc<Self>, token: &Arc<Token>) -> Res<IdTokens> {
        let cell = self.cell(&token.name);
        let (tokens, wanted, own) = (self.clone(), token.clone(), cell.clone());
        let work = async move {
            let mut memory = own.memory.lock().await;
            let result = tokens.signed_in(&wanted, &own, &mut memory, Want::Id).await;
            *lock(&own.meanwhile) = None;
            // Trouble with the sign-in is the access token's too. A missing ID token is not.
            *lock(&own.trouble) = match &result {
                Ok((_, trouble)) => *trouble,
                Err(Trouble::NoIdToken) => None,
                Err(trouble) => Some(*trouble),
            };
            let (held, _) = result?;
            Ok(held.id_tokens().ok_or(Trouble::NoIdToken)?)
        };
        let flight = cell.id_board.join(&token.key, work);
        let alive = |held: &Held, soon| {
            held.id_tokens()
                .filter(|tokens| tokens.newest.is_alive(soon))
        };
        cell.patiently(&token.key, flight, alive).await
    }

    async fn obtain(self: &Arc<Self>, token: &Token, cell: &Arc<Cell>) -> Res<Access> {
        let mut memory = cell.memory.lock().await;
        let result = match token.provider.grant {
            Grant::AuthorizationCode => self
                .signed_in(token, cell, &mut memory, Want::Access)
                .await
                .map(|(held, trouble)| (held.access(), trouble)),
            Grant::ClientCredentials => self.mint(token, cell, &mut memory).await,
        };
        let (trouble, result) = match result {
            Ok((access, trouble)) => (trouble, Ok(access)),
            Err(trouble) => (Some(trouble), Err(trouble.into())),
        };
        *lock(&cell.trouble) = trouble;
        *lock(&cell.meanwhile) = None;
        result
    }

    /// The tokens of a sign-in, renewed if the one that is wanted is due. With trouble beside them when they could not be
    /// and it still counts.
    async fn signed_in(
        self: &Arc<Self>,
        token: &Token,
        cell: &Arc<Cell>,
        memory: &mut Memory,
        want: Want,
    ) -> Result<(Held, Option<Trouble>), Trouble> {
        self.save_later(memory).await?;
        let name = secret_name(&token.name);
        // Again when the vault turns out to hold a newer one, which is then the one that counts.
        for _ in 0..3 {
            let Some(text) = self.vault.read(&reference(&name)).await? else {
                return Err(Trouble::NeedsSignIn);
            };
            let Some(record) = Record::read(&text, &token.name) else {
                return Err(Trouble::NeedsSignIn);
            };
            let Some(held) = record.held_for(token) else {
                return Err(Trouble::NeedsSignIn);
            };
            let now = unix_now();
            if !want.is_due(held, now) {
                return Ok((held.clone(), None));
            }
            if want == Want::Id && held.gives_no_id_token {
                return match want.is_alive(held, now) {
                    true => Ok((held.clone(), None)),
                    false => Err(Trouble::NoIdToken),
                };
            }
            // Both are renewed at once, so whoever wants the other one waits for the same turn.
            *lock(&cell.meanwhile) = Some((token.key.clone(), held.clone()));
            let trouble = match &held.refresh_token {
                Some(_) if self.stopping.load(Ordering::SeqCst) => Trouble::Unreachable,
                Some(refresh_token) => match self.renew(token, refresh_token).await {
                    Ok(answer) => {
                        let next = Held::new(
                            answer,
                            &held.rights,
                            Some(refresh_token.clone()),
                            unix_now(),
                        )
                        .for_token(token, Some(held));
                        let got = next.clone();
                        let next = record.with(Some(next)).text();
                        match self.save(&name, &text, &next).await {
                            Saved::Yes if want.is_alive(&got, unix_now()) => {
                                return Ok((got, None));
                            }
                            Saved::Yes if want == Want::Id => return Err(Trouble::NoIdToken),
                            // It ended while it was saved. The sign-in is kept, and the next one who asks renews it.
                            Saved::Yes => return Err(Trouble::Unreachable),
                            Saved::Lost => continue,
                            Saved::No => {
                                memory.unsaved = Some(Unsaved {
                                    name,
                                    expected: text,
                                    text: next,
                                });
                                self.keep_saving(cell.clone());
                                return Err(Trouble::SecretsUnavailable);
                            }
                        }
                    }
                    Err(trouble) => trouble,
                },
                // Nothing to renew it with.
                None if want.is_alive(held, now) => return Ok((held.clone(), None)),
                // The access token may well count for longer.
                None if want == Want::Id => return Err(Trouble::NoIdToken),
                None => Trouble::NeedsSignIn,
            };
            if trouble == Trouble::NeedsSignIn {
                if self.end(&name, &text, &record).await {
                    return Err(trouble);
                }
                continue;
            }
            if want.is_alive(held, unix_now()) {
                return Ok((held.clone(), Some(trouble)));
            }
            return Err(trouble);
        }
        Err(Trouble::SecretsUnavailable)
    }

    async fn renew(&self, token: &Token, refresh_token: &Secret) -> Result<Answer, Trouble> {
        let app_secret = self.app_secret(&token.provider).await?;
        self.provider
            .refresh(&token.provider, app_secret.as_ref(), refresh_token)
            .await
    }

    /// The value behind the provider's `client_secret`; `None` for an app without one.
    pub async fn app_secret(&self, provider: &Provider) -> Result<Option<Secret>, Trouble> {
        let Some(reference) = &provider.client_secret else {
            return Ok(None);
        };
        match self.vault.read(reference).await {
            Ok(Some(secret)) => Ok(Some(secret)),
            Ok(None) | Err(Trouble::SecretTaken) => Err(Trouble::AppSecretMissing),
            Err(trouble) => Err(trouble),
        }
    }

    async fn save(&self, name: &str, expected: &Secret, text: &Secret) -> Saved {
        for wait in SAVE_WAITS.into_iter().map(Some).chain([None]) {
            match self.vault.swap(name, Some(expected), text).await {
                Ok(true) => return Saved::Yes,
                Ok(false) => return Saved::Lost,
                Err(_) => {}
            }
            if let Some(wait) = wait {
                tokio::time::sleep(wait).await;
            }
        }
        Saved::No
    }

    /// Saves what could not be saved before. Nothing else happens to the token until that is done.
    async fn save_later(&self, memory: &mut Memory) -> Result<(), Trouble> {
        if let Some(unsaved) = &memory.unsaved {
            // Not swapped: the vault has something newer, or this already.
            self.vault
                .swap(&unsaved.name, Some(&unsaved.expected), &unsaved.text)
                .await?;
            memory.unsaved = None;
        }
        Ok(())
    }

    /// Goes on trying when nobody asks.
    fn keep_saving(self: &Arc<Self>, cell: Arc<Cell>) {
        let tokens = self.clone();
        tokio::spawn(async move {
            let mut wait = FIRST_LATER;
            loop {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(LAST_LATER);
                let mut memory = cell.memory.lock().await;
                if tokens.save_later(&mut memory).await.is_ok() {
                    return;
                }
            }
        });
    }

    /// Marks the sign-in as ended, and says so once. `false`: the vault holds another one by now.
    async fn end(&self, name: &str, text: &Secret, record: &Record) -> bool {
        match self
            .vault
            .swap(name, Some(text), &record.with(None).text())
            .await
        {
            Ok(true) => {
                (self.changed)(&record.token);
                true
            }
            Ok(false) => false,
            // Not marked, so the next one who asks gets here again.
            Err(_) => true,
        }
    }

    /// A token without a person.
    async fn mint(
        &self,
        token: &Token,
        cell: &Cell,
        memory: &mut Memory,
    ) -> Result<(Access, Option<Trouble>), Trouble> {
        let held = memory
            .minted
            .as_ref()
            .filter(|(key, _)| *key == token.key)
            .map(|(_, held)| held);
        if let Some(held) = held
            && !held.is_due(unix_now())
        {
            return Ok((held.access(), None));
        }
        *lock(&cell.meanwhile) = held.map(|held| (token.key.clone(), held.clone()));
        let answer = match self.app_secret(&token.provider).await {
            Ok(app_secret) => {
                self.provider
                    .client_credentials(token, app_secret.as_ref())
                    .await
            }
            Err(trouble) => Err(trouble),
        };
        match answer {
            Ok(answer) => {
                let next = Held::new(answer, &token.scopes, None, unix_now());
                let access = next.access();
                memory.minted = Some((token.key.clone(), next));
                Ok((access, None))
            }
            Err(trouble) => {
                // There is nobody to sign in.
                let trouble = match trouble {
                    Trouble::NeedsSignIn => Trouble::Refused,
                    trouble => trouble,
                };
                match held {
                    Some(held) if held.is_alive(unix_now()) => Ok((held.access(), Some(trouble))),
                    _ => Err(trouble),
                }
            }
        }
    }

    /// Puts a new sign-in in the place of the old one, and answers the rights it lacks. On trouble the old one stays.
    /// `is_bound`: its ID token carries a key, and is kept as the first one.
    /// `answered_at`: when the provider gave it. Its end is counted from there, however long the turn takes to come.
    /// `None`: `may_go_on` said no. It is asked once it is this sign-in's turn, so that a removal finds it either still
    /// open, or written already, and so that settings that changed meanwhile are seen.
    pub async fn replace(
        &self,
        token: &Token,
        answer: Answer,
        answered_at: i64,
        is_bound: bool,
        may_go_on: impl FnOnce() -> Result<bool, Trouble>,
    ) -> Result<Option<Vec<String>>, Trouble> {
        let cell = self.cell(&token.name);
        let mut memory = cell.memory.lock().await;
        if !may_go_on()? {
            return Ok(None);
        }
        let mut held = Held::new(answer, &token.scopes, None, answered_at).for_token(token, None);
        // Only a renewal tells whether renewals bring one.
        held.gives_no_id_token = false;
        if is_bound {
            held.first_id_token = held.id_token.as_ref().map(|own| own.token.clone());
        }
        let missing = held.missing(&token.scopes);
        let text = Record::new(token, held).text();
        let name = secret_name(&token.name);
        let mut trouble = Trouble::SecretsUnavailable;
        for wait in SAVE_WAITS.into_iter().map(Some).chain([None]) {
            match self.put(&name, &text).await {
                Ok(true) => {
                    memory.unsaved = None;
                    *lock(&cell.trouble) = None;
                    (self.changed)(&token.name);
                    return Ok(Some(missing));
                }
                Ok(false) => {}
                Err(why) => trouble = why,
            }
            if let Some(wait) = wait {
                tokio::time::sleep(wait).await;
            }
        }
        Err(trouble)
    }

    async fn put(&self, name: &str, text: &Secret) -> Result<bool, Trouble> {
        let current = self.vault.read(&reference(name)).await?;
        self.vault.swap(name, current.as_ref(), text).await
    }

    /// Ends the token at the provider where that is possible, and forgets it. `None`: there was nothing.
    pub async fn remove(&self, name: &str) -> Result<Option<bool>, Trouble> {
        let cell = self.cell(name);
        let mut memory = cell.memory.lock().await;
        let vault_name = secret_name(name);
        let stored = self.vault.read(&reference(&vault_name)).await?;
        // The newest there is: an older renewal token may count for nothing.
        let newest = memory.unsaved.as_ref().map(|unsaved| &unsaved.text);
        let record = newest
            .or(stored.as_ref())
            .and_then(|text| Record::read(text, name));
        let settings = self.live.get();
        let mut revoked = false;
        if let Some(record) = &record
            && let Some(held) = &record.held
            && let Some(provider) = settings.provider(&record.provider)
            && provider.binding == record.binding
        {
            revoked = self.revoke(provider, held).await;
        }
        let minted = memory.minted.take();
        if let Some((key, held)) = &minted
            && let Some(token) = settings.token(name)
            && token.key == *key
        {
            revoked = self.revoke(&token.provider, held).await;
        }
        if stored.is_some() {
            self.vault.delete(&vault_name).await?;
        }
        memory.unsaved = None;
        *lock(&cell.trouble) = None;
        if stored.is_none() && minted.is_none() {
            return Ok(None);
        }
        (self.changed)(name);
        Ok(Some(revoked))
    }

    async fn revoke(&self, provider: &Provider, held: &Held) -> bool {
        let Ok(app_secret) = self.app_secret(provider).await else {
            return false;
        };
        let token = held.refresh_token.as_ref().unwrap_or(&held.access_token);
        self.provider
            .revoke(provider, app_secret.as_ref(), token)
            .await
    }

    /// How a token stands, without asking its provider.
    pub async fn look(&self, token: &Token) -> Look {
        let cell = self.cell(&token.name);
        // Not waited for: whoever holds it may be waiting for the provider, and then this is what people want to see.
        let memory = cell.memory.try_lock().ok();
        let trouble = *lock(&cell.trouble);
        if token.provider.grant == Grant::ClientCredentials {
            let held = memory
                .as_ref()
                .and_then(|memory| memory.minted.as_ref())
                .filter(|(key, _)| *key == token.key)
                .map(|(_, held)| held.clone());
            return Look { trouble, held };
        }
        match self.vault.read(&reference(&secret_name(&token.name))).await {
            Ok(text) => {
                let record = text.and_then(|text| Record::read(&text, &token.name));
                let held = record.and_then(|record| record.held_for(token).cloned());
                // What the vault has just disproved is over.
                let over = |trouble: &Trouble| match trouble {
                    Trouble::NeedsSignIn => true,
                    Trouble::SecretsUnavailable => memory
                        .as_ref()
                        .is_some_and(|memory| memory.unsaved.is_none()),
                    _ => false,
                };
                Look {
                    trouble: match held {
                        Some(_) => trouble.filter(|trouble| !over(trouble)),
                        None => Some(Trouble::NeedsSignIn),
                    },
                    held,
                }
            }
            Err(trouble) => Look {
                trouble: Some(trouble),
                held: None,
            },
        }
    }

    /// Before the worker stops: lets what runs come to its end, and saves what is not saved.
    pub async fn farewell(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let cells: Vec<Arc<Cell>> = lock(&self.cells).values().cloned().collect();
        let all = futures_util::future::join_all(cells.iter().map(|cell| async move {
            let mut memory = cell.memory.lock().await;
            self.save_later(&mut memory).await.is_ok()
        }));
        if !tokio::time::timeout(FAREWELL, all)
            .await
            .is_ok_and(|saved| saved.into_iter().all(|saved| saved))
        {
            tracing::error!(
                code = codes::SECRETS_UNAVAILABLE,
                "a renewed token could not be saved: its sign-in may be lost"
            );
        }
    }
}

fn reference(name: &str) -> String {
    format!("secret://{name}")
}
