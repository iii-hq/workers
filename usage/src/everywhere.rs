//! `usage::everywhere`: tokens and cost of all that a person used, also outside
//! iii, from another worker that knows it.
//!
//! Such a worker is a source: it has a function `<worker>::usage::source`. The
//! chats of iii may be among its numbers, and it can't say which ones. So the
//! two are never added: for each provider and day, one of them counts.

use std::collections::{BTreeMap, BTreeSet};

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::days::{DAY_MS, day_of, label};
use crate::engine::Engine;
use crate::models::{DayModels, ModelUsed, Models, Used, models};
use crate::names;
use crate::records::read;
use crate::report::{Other, ReportRequest, bad_request, only, window};

pub const SOURCE: &str = "::usage::source";
const FUNCTIONS_FN: &str = "engine::functions::list";
const MAX_SOURCES: usize = 10;
/// Rows of an answer, over all of its days.
const MAX_ROWS: usize = 20_000;
const MAX_COVERS: usize = 50;
const MAX_NAME: usize = 200;
/// Between two clocks, and between an answer and now.
const NEAR_MS: i64 = 5 * 60_000;
/// Of one number: the sum of all rows still fits a `u64`.
const MAX_COUNT: u64 = 100_000_000_000_000;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct EverywhereRequest {
    /// The first day, `yyyy-mm-dd`, in UTC. Left out: 29 days before `to`.
    pub from: Option<String>,
    /// The last day. Left out: today.
    pub to: Option<String>,
    /// The worker to take the numbers from. Needed when there are several.
    pub source: Option<String>,
    /// Only answer which `sources` there are.
    #[serde(default)]
    pub only_sources: bool,
    #[serde(flatten)]
    #[schemars(skip)]
    pub other: Other,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Everywhere {
    /// The workers that know what was used outside iii.
    pub sources: Vec<String>,
    /// The one the numbers are from. Null without one, and when there are
    /// several and none was named.
    pub source: Option<Source>,
    /// As `models` of `usage::report`, with `<provider>::<model>` of the source.
    /// `turns` is 0 throughout: a source doesn't know them.
    pub models: Option<Models>,
    /// Why `models` is null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models_missing: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Source {
    pub worker: String,
    pub title: String,
    /// Up to when it knows everything, ms since epoch.
    pub until_ms: i64,
    /// Whose numbers are the source's. Any other provider is only in iii.
    pub providers: Vec<String>,
    /// How much of it was in iii, on the days that both know all of. Null when
    /// that can't be said.
    pub in_iii: Option<InIii>,
    /// False: on some day iii counted more than the source, which can't be when its chats
    /// are among the source's numbers.
    pub fits: bool,
    /// The first day on which iii's own chats were counted. What isn't the
    /// source's is missing before it.
    pub iii_from: Option<String>,
    /// Why nothing of iii's own chats is in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iii_missing: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct InIii {
    /// Those it is about: the source saw all of iii's turns with them.
    pub providers: Vec<String>,
    pub tokens: u64,
    /// The source's own count, of the same providers and days.
    pub of: u64,
}

/// What a source answers to `{ from, to }`. A field that isn't here is refused,
/// so that nothing else of somebody gets this far.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Known {
    title: String,
    covers: Vec<Cover>,
    until_ms: i64,
    days: Vec<KnownDay>,
}

/// The agents of iii that a provider's numbers contain: each one with even one
/// turn that the source saw.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cover {
    provider: String,
    agents: Vec<String>,
    /// False: one of them also has turns that the source didn't see.
    whole: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownDay {
    day: String,
    complete: bool,
    models: Vec<KnownModel>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownModel {
    provider: String,
    model: String,
    #[serde(rename = "requests")]
    _requests: u64,
    #[serde(default, rename = "failed")]
    _failed: u64,
    /// Requests of which nobody knows the price.
    #[serde(default)]
    unpriced: u64,
    /// Without what was read from or written to a cache.
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    /// Left out: nobody knows it.
    cost_usd: Option<f64>,
}

impl KnownModel {
    fn used(&self) -> Used {
        Used {
            turns: 0,
            input_tokens: self.input,
            output_tokens: self.output,
            cache_read_tokens: self.cache_read,
            cache_write_tokens: self.cache_write,
            cost_usd: self.cost_usd.unwrap_or(0.0),
        }
    }
}

pub async fn everywhere(
    engine: &dyn Engine,
    asked: &EverywhereRequest,
    now: i64,
) -> Result<Everywhere, Error> {
    only("`from`, `to`, `source` and `only_sources`", &asked.other)?;
    let days = ReportRequest {
        from: asked.from.clone(),
        to: asked.to.clone(),
        ..ReportRequest::default()
    };
    let (from, to) = window(&days, day_of(now))?;
    let sources = sources(engine).await?;
    let worker = match (&asked.source, &sources[..]) {
        (Some(named), _) if !sources.contains(named) => {
            return Err(bad_request("no such `source`: `sources` has their names"));
        }
        (Some(named), _) => Some(named.clone()),
        (None, [one]) => Some(one.clone()),
        (None, _) => None,
    };
    let nothing = Everywhere {
        sources,
        ..Everywhere::default()
    };
    let (Some(worker), false) = (worker, asked.only_sources) else {
        return Ok(nothing);
    };
    let window = json!({ "from": label(from), "to": label(to) });
    let source = format!("{worker}{SOURCE}");
    let (known, iii) = tokio::join!(
        engine.call(&source, window),
        models(engine, from, to, now, true)
    );
    let known = known.map_err(|error| {
        tracing::debug!(%error, "no usage from a source");
        "didn't answer".to_string()
    });
    let known = known.and_then(|answer| {
        checked(answer, from, to, now).map_err(|why| {
            tracing::warn!(why, "a source's usage cannot be read");
            "gave an answer that can't be read".to_string()
        })
    });
    Ok(match known {
        Err(why) => Everywhere {
            models_missing: Some(format!("The worker `{worker}` {why}.")),
            ..nothing
        },
        Ok(known) => {
            let old = || "The harness worker is too old to count by day.".to_string();
            let iii = iii.and_then(|iii| iii.days.ok_or_else(old));
            let (source, models) = join(worker, known, iii, (from, to), now);
            Everywhere {
                source: Some(source),
                models: Some(models),
                ..nothing
            }
        }
    })
}

/// The workers on this engine that have a function to ask.
async fn sources(engine: &dyn Engine) -> Result<Vec<String>, Error> {
    #[derive(Deserialize)]
    struct Listed {
        functions: Vec<Function>,
    }
    #[derive(Deserialize)]
    struct Function {
        function_id: String,
    }
    let search = json!({ "search": SOURCE, "include_internal": true });
    let listed: Listed = read(engine.call(FUNCTIONS_FN, search).await?)?;
    let ids = listed.functions.iter();
    let workers = ids.filter_map(|function| function.function_id.strip_suffix(SOURCE));
    let workers = workers.filter(|worker| is_word(worker));
    let workers: BTreeSet<_> = workers.map(str::to_string).collect();
    Ok(workers.into_iter().take(MAX_SOURCES).collect())
}

fn is_name(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_NAME && !text.contains(char::is_control)
}

/// Of a worker, a provider or an agent: it leads a model's name, and the page
/// shows it.
fn is_word(text: &str) -> bool {
    is_name(text)
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn checked(answer: Value, from: i64, to: i64, now: i64) -> Result<Known, &'static str> {
    let known: Known = serde_json::from_value(answer).map_err(|why| {
        // Without its words: they may quote what was refused.
        tracing::debug!(line = why.line(), "not the form of a source's answer");
        "not of the form it should have"
    })?;
    let time = (0..=now + NEAR_MS).contains(&known.until_ms);
    if !is_name(&known.title) || !time || known.covers.len() > MAX_COVERS {
        return Err("no title, no time, or too many `covers`");
    }
    let mut agents = BTreeSet::new();
    let mut covers = BTreeSet::new();
    for cover in &known.covers {
        let once = cover.agents.iter().all(|agent| agents.insert(agent));
        if !is_word(&cover.provider) || !covers.insert(&cover.provider) || !once {
            return Err("a provider or an agent is in `covers` twice");
        }
    }
    let window: BTreeSet<_> = (from..=to).map(label).collect();
    let mut days = BTreeSet::new();
    let mut rows = 0;
    for day in &known.days {
        if !window.contains(&day.day) || !days.insert(&day.day) {
            return Err("a day that wasn't asked for, or one twice");
        }
        rows += day.models.len();
        let mut seen = BTreeSet::new();
        for row in &day.models {
            let counts = [row.input, row.cache_read, row.cache_write, row.output];
            let cost = row.cost_usd.unwrap_or(0.0);
            if !is_word(&row.provider)
                || !is_name(&row.model)
                || !seen.insert((&row.provider, &row.model))
                || counts.iter().any(|count| *count > MAX_COUNT)
                || !(0.0..=MAX_COUNT as f64).contains(&cost)
            {
                return Err("a model twice, or a number or a name that can't be");
            }
        }
    }
    match rows > MAX_ROWS {
        true => Err("more rows than are taken"),
        false => Ok(known),
    }
}

/// The rows of one day by their name.
type Rows = BTreeMap<String, Used>;

fn add(rows: &mut Rows, name: String, used: &Used) {
    let sum = rows.entry(name).or_default();
    sum.input_tokens += used.input_tokens;
    sum.output_tokens += used.output_tokens;
    sum.cache_read_tokens += used.cache_read_tokens;
    sum.cache_write_tokens += used.cache_write_tokens;
    sum.cost_usd += used.cost_usd;
}

fn tokens(used: &Used) -> u64 {
    used.input_tokens + used.output_tokens + used.cache_read_tokens + used.cache_write_tokens
}

/// Whether iii counted more than the source, by more than two counts of the
/// same work differ.
fn beyond(ours: u64, theirs: u64) -> bool {
    ours > theirs + theirs / 100
}

/// What the source says its numbers contain. A provider that iii has an agent
/// by the name of, and that nobody said a word about, may be the same work: so
/// they aren't added, and it isn't sure that the source saw all of it.
fn covers(known: &Known, iii: &[DayModels]) -> Vec<Cover> {
    let mut covers = known.covers.clone();
    let agents: BTreeSet<_> = covers
        .iter()
        .flat_map(|cover| cover.agents.clone())
        .collect();
    let rows = iii.iter().flat_map(|day| &day.by_model);
    let open: BTreeSet<_> = rows.map(|row| parts(&row.model).0).collect();
    let open = open.into_iter().filter(|agent| !agents.contains(*agent));
    let rows = known.days.iter().flat_map(|day| &day.models);
    let named: BTreeSet<_> = rows.map(|row| &*row.provider).collect();
    for agent in open {
        match covers.iter_mut().find(|cover| cover.provider == agent) {
            Some(cover) => {
                cover.agents.push(agent.to_string());
                cover.whole = false;
            }
            None if named.contains(agent) => covers.push(Cover {
                provider: agent.to_string(),
                agents: vec![agent.to_string()],
                whole: false,
            }),
            None => {}
        }
    }
    covers
}

/// The provider that each name of iii's which is among the source's numbers
/// belongs to. The source says of each model whose it is, and that counts,
/// whoever ran it: one agent can run the models of several providers. A model
/// that it doesn't name, or also names under the agent's own provider, goes by
/// `covers`, which gets the providers that are missing in it.
fn places(known: &Known, covers: &mut Vec<Cover>, iii: &[DayModels]) -> BTreeMap<String, String> {
    let mut named: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for row in known.days.iter().flat_map(|day| &day.models) {
        let by = named.entry(row.model.to_lowercase()).or_default();
        by.insert(&row.provider);
    }
    let mut places = BTreeMap::new();
    for row in iii.iter().flat_map(|day| &day.by_model) {
        let (agent, model) = parts(&row.model);
        let mut of = covers.iter();
        let Some(own) = of.find(|cover| cover.agents.iter().any(|one| one == agent)) else {
            continue;
        };
        let whole = own.whole;
        let by = named.get(&model.to_lowercase());
        let other = by.filter(|by| !by.contains(&*own.provider));
        let provider = match other.and_then(|by| by.first()) {
            Some(other) => other.to_string(),
            None => own.provider.clone(),
        };
        match covers.iter_mut().find(|cover| cover.provider == provider) {
            Some(cover) => cover.whole &= whole,
            None => covers.push(Cover {
                provider: provider.clone(),
                agents: Vec::new(),
                whole,
            }),
        }
        places.insert(row.model.clone(), provider);
    }
    places
}

/// The agent and the model of the harness's `<agent>::<model>`.
fn parts(name: &str) -> (&str, &str) {
    name.split_once("::").unwrap_or((name, ""))
}

fn join(
    worker: String,
    known: Known,
    iii: Result<Vec<DayModels>, String>,
    (from, to): (i64, i64),
    now: i64,
) -> (Source, Models) {
    let (iii, iii_missing) = match iii {
        Ok(days) => (days, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    let mut covers = covers(&known, &iii);
    let places = places(&known, &mut covers, &iii);
    let theirs: BTreeMap<_, _> = known.days.iter().map(|day| (&*day.day, day)).collect();
    let ours: BTreeMap<_, _> = iii.iter().map(|day| (&*day.day, day)).collect();
    let mut all = Rows::new();
    let mut days = Vec::new();
    let mut fits = true;
    // By provider, on the days both know all of: iii's tokens and the source's.
    let mut both: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for date in from..=to {
        // What came after the source looked is iii's alone, also of today.
        let over = ((date + 1) * DAY_MS).min(now - NEAR_MS);
        let day = label(date);
        let (their, our) = (theirs.get(&*day), ours.get(&*day));
        let known_day = their.is_some_and(|day| day.complete) && known.until_ms >= over;
        let our_day = our.is_some_and(|day| day.complete);
        let mut complete = known_day && iii_missing.is_none();
        let mut rows = Rows::new();
        // Whether something of the harness is shown, and whether something of
        // it is among the source's.
        let (mut of_iii, mut among) = (false, false);
        // More in iii than the source has: it didn't see everything.
        let mut short = false;
        let mut take = |rows: &mut Rows, row: &KnownModel| {
            complete &= row.unpriced == 0 && row.cost_usd.is_some();
            let name = format!("{}::{}", row.provider, row.model);
            add(rows, names::model(&name), &row.used());
        };
        for cover in &covers {
            let is_theirs = |row: &&KnownModel| row.provider == cover.provider;
            let their: Vec<_> = their
                .iter()
                .flat_map(|day| &day.models)
                .filter(is_theirs)
                .collect();
            let is_ours = |row: &&ModelUsed| places.get(&row.model) == Some(&cover.provider);
            let our: Vec<_> = our
                .iter()
                .flat_map(|day| &day.by_model)
                .filter(is_ours)
                .collect();
            let their_sum: u64 = their.iter().map(|row| tokens(&row.used())).sum();
            let our_sum: u64 = our.iter().map(|row| tokens(&row.used)).sum();
            among |= !our.is_empty();
            short |= known_day && cover.whole && beyond(our_sum, their_sum);
            if known_day && our_day && cover.whole {
                let sums = both.entry(&cover.provider).or_default();
                *sums = (sums.0 + our_sum, sums.1 + their_sum);
            }
            // Where the source didn't see everything, both say at least so much:
            // the higher one is nearer.
            if (known_day && cover.whole && !beyond(our_sum, their_sum)) || their_sum >= our_sum {
                their.into_iter().for_each(|row| take(&mut rows, row));
            } else {
                for row in our {
                    of_iii = true;
                    let name = format!("{}::{}", cover.provider, parts(&row.model).1);
                    add(&mut rows, name, &row.used);
                }
            }
        }
        let in_covers = |provider: &str| covers.iter().any(|cover| cover.provider == provider);
        for row in their.iter().flat_map(|day| &day.models) {
            if !in_covers(&row.provider) {
                take(&mut rows, row);
            }
        }
        for row in our.iter().flat_map(|day| &day.by_model) {
            if !places.contains_key(&row.model) {
                of_iii = true;
                add(&mut rows, row.model.clone(), &row.used);
            }
        }
        fits &= !short;
        complete &= !short && covers.iter().all(|cover| cover.whole);
        // Of a day iii knows in part nobody says what is missing. If it had
        // something that the source counts, that explains it: Codex has no cost.
        complete &= our_day || our.is_none() || (among && !of_iii);
        for (name, used) in &rows {
            add(&mut all, name.clone(), used);
        }
        // Without a word from either it is a day that nobody counted.
        if their.is_some() || our.is_some() {
            days.push(DayModels {
                day,
                complete,
                by_model: sorted(rows),
            });
        }
    }
    let mut total = Rows::new();
    all.values()
        .for_each(|used| add(&mut total, String::new(), used));
    let (inside, of) = both
        .values()
        .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
    let rows = known.days.iter().flat_map(|day| &day.models);
    let providers = covers.iter().map(|cover| &cover.provider);
    let providers: BTreeSet<_> = providers.chain(rows.map(|row| &row.provider)).collect();
    let source = Source {
        worker,
        title: known.title.clone(),
        until_ms: known.until_ms,
        providers: providers.into_iter().cloned().collect(),
        in_iii: (fits && of > 0).then(|| InIii {
            providers: (both.iter().filter(|(_, sums)| sums.1 > 0))
                .map(|(name, _)| name.to_string())
                .collect(),
            tokens: inside.min(of),
            of,
        }),
        fits,
        iii_from: iii.first().map(|day| day.day.clone()),
        iii_missing,
    };
    let models = Models {
        complete: days.len() as i64 == to - from + 1 && days.iter().all(|day| day.complete),
        total: total.remove("").unwrap_or_default(),
        by_model: sorted(all),
        days: Some(days),
    };
    (source, models)
}

fn sorted(rows: Rows) -> Vec<ModelUsed> {
    let rows = rows.into_iter();
    let mut rows: Vec<_> = rows
        .map(|(model, used)| ModelUsed { model, used })
        .collect();
    rows.sort_by(|a, b| b.used.cost_usd.total_cmp(&a.used.cost_usd));
    rows
}
