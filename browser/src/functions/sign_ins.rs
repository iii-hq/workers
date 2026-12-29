//! `browser::sign-ins::*` — copying sign-ins from a browser on a person's own
//! computer. Four functions are the console page's; two are what the program on
//! the other computer calls. The format and what a receiver has to do:
//! `crates/browser-sign-ins/wire/FORMAT.md`. The state: `crate::sign_ins`.
//!
//! None can be observed. The SDK records what a function is called with and
//! answers in the traces, and leaves out what is named a secret: the code is
//! under `secret_code` for that. The package comes in a stream, whose bytes are
//! recorded nowhere.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iii_browser_sign_ins::{Address, LeftOut, Offer, Purpose, Receiver, Refusal, Sites, VALID_FOR};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::json;

use super::{FunctionSpec, handler_err, spec};
use crate::session::{Sessions, now_ms};
use crate::sign_ins::{Already, Call, Desk, HOLD, NotRead, SiteView, View, Who, Why, read_package};

mod shapes;
pub use shapes::*;

pub const OFFER_ID: &str = "browser::sign-ins::offer";
pub const OFFER_DESC: &str = "Make a code for copying sign-ins from another browser into a browser profile that agents \
     can't use. It works for five minutes, once, and ends the code before it. For the \
     console's page.";
pub const STATUS_ID: &str = "browser::sign-ins::status";
pub const STATUS_DESC: &str = "Say how far the copying of sign-ins is: the four words, the sites and counts that \
     arrived, never a name or a value. For the console's page.";
pub const LOAD_ID: &str = "browser::sign-ins::load";
pub const LOAD_DESC: &str = "Load the sign-ins that arrived into the profile the code was made for. For each site they \
     replace what the profile had. For the console's page.";
pub const CANCEL_ID: &str = "browser::sign-ins::cancel";
pub const CANCEL_DESC: &str =
    "End the copying of sign-ins and wipe what arrived. For the console's page.";
pub const KNOWS_ID: &str = "browser::sign-ins::knows";
pub const KNOWS_DESC: &str = "Say whether a code with this id can be used. The program copy-sign-ins asks before it \
     reads anything.";
pub const RECEIVE_ID: &str = "browser::sign-ins::receive";
pub const RECEIVE_DESC: &str = "Take the encrypted sign-ins the program copy-sign-ins made for a code. They wait in \
     memory until a person loads them.";

/// How long a package may take to arrive.
const ARRIVE: Duration = Duration::from_secs(60);

fn answer(said: Result<(), Refusal>) -> AnswerOutput {
    AnswerOutput {
        answer: said.map_or_else(Refusal::name, |()| "yes").to_string(),
    }
}

/// Only a page of the console, by the name it connects with.
async fn page_only(sessions: &Sessions, by: &Call) -> Result<(), Error> {
    only(
        Who::Page,
        by.who(&sessions.iii).await,
        "copying sign-ins is for a person, on the browser page of the console",
    )
}

/// Only the program, by the name the format gives it.
async fn program_only(sessions: &Sessions, by: &Call) -> Result<(), Error> {
    only(
        Who::Program,
        by.who(&sessions.iii).await,
        "only the program copy-sign-ins may call this",
    )
}

fn only(wanted: Who, who: Who, whose: &str) -> Result<(), Error> {
    if who == wanted {
        Ok(())
    } else if who == Who::Nameless {
        Err(handler_err(format!(
            "{whose}, and the engine didn't say yet who is calling: try again"
        )))
    } else {
        Err(handler_err(whose))
    }
}

/// Lets go of what ran out, even when nobody asks any more.
fn sweep_after<T: Send + Sync + 'static>(owner: &Arc<T>, desk: fn(&T) -> &Desk, time: Duration) {
    let owner = Arc::downgrade(owner);
    tokio::spawn(async move {
        tokio::time::sleep(time + Duration::from_secs(1)).await;
        if let Some(owner) = owner.upgrade() {
            desk(&owner).sweep(now());
        }
    });
}

/// By the clock the timers go by.
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

async fn offer(sessions: &Arc<Sessions>, by: Call, req: OfferInput) -> Result<OfferOutput, Error> {
    page_only(sessions, &by).await?;
    // Whatever can be wrong is looked at before a profile is made.
    sessions.may_take_sign_ins().map_err(handler_err)?;
    let address = Address::parse(&req.address).map_err(|e| handler_err(e.to_string()))?;
    let profile = if req.new_profile {
        sessions
            .profiles
            .create(&req.profile, false, now_ms())
            .map_err(handler_err)?
    } else {
        let named = super::profiles::named(sessions, &req.profile)?;
        sessions.takes_sign_ins(&named.id).map_err(handler_err)?
    };
    let purpose = Purpose {
        receiver: Receiver::Browser,
        address,
        into: profile.name,
        sites: Sites::Any,
    };
    let now = now();
    let Some(offer) = Offer::new(purpose, now) else {
        if req.new_profile {
            sessions.remove_unused_profile(&profile.id).await;
        }
        return Err(handler_err(
            "no code could be made for that profile and address",
        ));
    };
    let secret_code = offer.code().text().to_string();
    let ticket = sessions
        .sign_ins
        .offer(profile.id.clone(), req.new_profile, offer, now);
    sweep_after(sessions, |sessions| &sessions.sign_ins, VALID_FOR);
    Ok(OfferOutput {
        ticket,
        secret_code,
        seconds: VALID_FOR.as_secs(),
        profile: profile.id,
    })
}

fn reason(why: LeftOut) -> &'static str {
    match why {
        LeftOut::Partitioned => "partitioned",
        LeftOut::Container => "container",
        LeftOut::Locked => "locked",
        LeftOut::Expired => "expired",
        LeftOut::Damaged => "unreadable",
        LeftOut::OtherHost => "other_host",
    }
}

fn site_output(view: SiteView, already: &Already) -> SiteOutput {
    let replaces = match already {
        // Nothing is replaced by nothing.
        _ if view.cookies == 0 => 0,
        Already::Known(known) => known.get(&view.site).copied().unwrap_or(0),
        Already::Looking | Already::Unknown => 0,
    };
    SiteOutput {
        site: view.site,
        cookies: view.cookies as u64,
        replaces: replaces as u64,
        left_out: view
            .left_out
            .into_iter()
            .map(|(why, count)| (reason(why).to_string(), count as u64))
            .collect(),
        other_hosts: view.other_hosts,
    }
}

fn status_of(view: Option<View>) -> StatusOutput {
    let over = |ended| StatusOutput {
        step: Step::Over,
        ended: Some(ended),
        seconds: 0,
        words: None,
        sites: Vec::new(),
        replaces_known: None,
    };
    match view {
        None => over(Ended::Gone),
        Some(View::Over(why)) => over(match why {
            Why::Loaded => Ended::Loaded,
            Why::Failed => Ended::Failed,
            Why::Cancelled => Ended::Cancelled,
            Why::TimeOver => Ended::TimeOver,
            Why::WrongPackages => Ended::WrongPackages,
        }),
        Some(View::Waiting { left }) => StatusOutput {
            step: Step::Waiting,
            ended: None,
            seconds: left.as_secs(),
            ..over(Ended::Gone)
        },
        Some(View::Arrived {
            left,
            words,
            sites,
            already,
        }) => StatusOutput {
            step: Step::Arrived,
            ended: None,
            seconds: left.as_secs(),
            words: Some(words),
            replaces_known: match already {
                Already::Looking => None,
                Already::Unknown => Some(false),
                Already::Known(_) => Some(true),
            },
            sites: sites
                .into_iter()
                .map(|site| site_output(site, &already))
                .collect(),
        },
    }
}

async fn status(
    sessions: &Arc<Sessions>,
    by: Call,
    req: TicketInput,
) -> Result<StatusOutput, Error> {
    page_only(sessions, &by).await?;
    Ok(status_of(sessions.sign_ins.view(&req.ticket, now())))
}

async fn load(sessions: &Arc<Sessions>, by: Call, req: TicketInput) -> Result<LoadOutput, Error> {
    page_only(sessions, &by).await?;
    // From here on they are this call's, and are wiped however it ends.
    let (id, sites) = sessions
        .sign_ins
        .take(&req.ticket, now())
        .ok_or_else(|| handler_err("there is nothing to load any more; start again"))?;
    let profile = sessions.takes_sign_ins(&id).map_err(handler_err)?;
    let names: Vec<String> = sites.iter().map(|site| site.site.clone()).collect();
    let loading = sessions
        .put_sign_ins(&id, sites)
        .await
        .map_err(handler_err)?;
    let begun = loading.placed.len() + usize::from(loading.broke_off_at.is_some());
    if loading.broke_off_at.is_none() {
        sessions.sign_ins.loaded(&req.ticket);
    }
    Ok(LoadOutput {
        profile: profile.name,
        broke_off_at: loading.broke_off_at,
        browser_ended: loading.browser_ended,
        not_begun: names.into_iter().skip(begun).collect(),
        sites: loading
            .placed
            .into_iter()
            .map(|site| LoadedSite {
                site: site.site,
                loaded: site.loaded as u64,
                refused: site.refused as u64,
            })
            .collect(),
    })
}

async fn cancel(
    sessions: &Arc<Sessions>,
    by: Call,
    req: TicketInput,
) -> Result<CancelOutput, Error> {
    page_only(sessions, &by).await?;
    let cancelled = sessions.sign_ins.cancel(&req.ticket, now());
    if let Some(profile) = cancelled.unused_profile {
        sessions.remove_unused_profile(&profile).await;
    }
    Ok(CancelOutput {
        cancelled: cancelled.ended,
    })
}

/// Switched off since the code was made: then it is over.
fn is_switched_off(sessions: &Sessions) -> bool {
    !sessions.config.load().allow_cookie_import
}

async fn knows(sessions: &Arc<Sessions>, by: Call, req: KnowsInput) -> Result<AnswerOutput, Error> {
    program_only(sessions, &by).await?;
    if is_switched_off(sessions) {
        return Ok(answer(Err(Refusal::CodeOver)));
    }
    let id = URL_SAFE_NO_PAD.decode(req.id).unwrap_or_default();
    Ok(answer(sessions.sign_ins.knows(&id, now())))
}

async fn receive(
    sessions: &Arc<Sessions>,
    by: Call,
    req: ReceiveInput,
) -> Result<AnswerOutput, Error> {
    program_only(sessions, &by).await?;
    if is_switched_off(sessions) {
        return Ok(answer(Err(Refusal::CodeOver)));
    }
    let desk = &sessions.sign_ins;
    let read = read_package(req.package, ARRIVE, |id| desk.admit(&id, now())).await;
    let (package, _reading) = match read {
        Ok(read) => read,
        Err(NotRead::Refused(refusal)) => return Ok(answer(Err(refusal))),
        Err(NotRead::Broken) => return Err(handler_err("the package didn't arrive whole")),
    };
    let arrived = desk.receive(&package, now());
    Ok(match arrived {
        Err(refusal) => answer(Err(refusal)),
        Ok((ticket, profile)) => {
            sweep_after(sessions, |sessions| &sessions.sign_ins, HOLD);
            look_up(sessions, ticket, profile);
            answer(Ok(()))
        }
    })
}

/// Finds out what the profile already has, for the page to say it before the
/// person loads. The program doesn't wait for it: a Chromium may have to start.
fn look_up(sessions: &Arc<Sessions>, ticket: String, profile: String) {
    let sessions = sessions.clone();
    tokio::spawn(async move {
        let desk = &sessions.sign_ins;
        let sites = desk.sites(&ticket, now()).into_iter().collect();
        let found = match sessions.cookies_of_sites(&profile, &sites).await {
            Ok(known) => Already::Known(known),
            Err(error) => {
                tracing::warn!(error, "a profile could not be looked at before sign-ins");
                Already::Unknown
            }
        };
        desk.note_already(&ticket, found, now());
    });
}

pub(super) fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<OfferInput, OfferOutput>(OFFER_ID, OFFER_DESC),
        spec::<TicketInput, StatusOutput>(STATUS_ID, STATUS_DESC),
        spec::<TicketInput, LoadOutput>(LOAD_ID, LOAD_DESC),
        spec::<TicketInput, CancelOutput>(CANCEL_ID, CANCEL_DESC),
        spec::<KnowsInput, AnswerOutput>(KNOWS_ID, KNOWS_DESC),
        spec::<ReceiveInput, AnswerOutput>(RECEIVE_ID, RECEIVE_DESC),
    ]
}

pub(super) fn register(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    macro_rules! function {
        ($id:expr, $description:expr, $title:literal, $input:ty, $handler:path) => {{
            let sx = sessions.clone();
            iii.register_function(
                $id,
                RegisterFunction::new_async(move |req: $input| {
                    let sx = sx.clone();
                    async move { $handler(&sx, Call::now(), req).await }
                })
                .description($description)
                .metadata(json!({ "title": $title }))
                .observable(false),
            );
        }};
    }
    function!(
        OFFER_ID,
        OFFER_DESC,
        "Make a code for sign-ins",
        OfferInput,
        offer
    );
    function!(
        STATUS_ID,
        STATUS_DESC,
        "Follow copied sign-ins",
        TicketInput,
        status
    );
    function!(
        LOAD_ID,
        LOAD_DESC,
        "Load copied sign-ins",
        TicketInput,
        load
    );
    function!(
        CANCEL_ID,
        CANCEL_DESC,
        "Cancel copied sign-ins",
        TicketInput,
        cancel
    );
    function!(
        KNOWS_ID,
        KNOWS_DESC,
        "Know a code for sign-ins",
        KnowsInput,
        knows
    );
    function!(
        RECEIVE_ID,
        RECEIVE_DESC,
        "Receive copied sign-ins",
        ReceiveInput,
        receive
    );
}

#[cfg(test)]
mod tests;
