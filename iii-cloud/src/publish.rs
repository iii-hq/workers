//! "Publish my commits", written by the person in any conversation of theirs: the work that the button "Publish with
//! your agent" begins, by the same request and in the same line (`heard::in_line`). The agent of that conversation
//! looked for the code, asked for a folder, or pushed to `main` by itself, straight to production (D-243). In the chat
//! of such a work that is not live yet, they ask it to take the commits that came after too, with the same pull request
//! (D-259). Here is which words ask for it and of which project they are; what of it is not live is what the screens say
//! (`linked::of_folders`). Nothing goes live by it: the work ends in "Ready to deploy". When they name no project, it is the
//! only one that has commits to go (D-322); in doubt nothing begins, and the person is asked which project.
//!
//! They ask for it in many more words, or say "yes" to the offer of their agent, which had no way to do it and advised a
//! `git push` to the branch that production deploys from (D-271). No more words are read here: that agent asks for the
//! same work ([`publish`]), and knows that it can from the prompt of every conversation of this machine ([`HOW`]).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use iii_activity::{ExecutionContext, with_context};
use serde_json::json;
use tokio::time::{Instant, timeout_at};

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::fix::UNPUBLISHED;
use crate::handoff::env_values;
use crate::heard::{
    Chat, OF_A_FIX, POLITE, PRODUCTION, PUTS, begins_in, card_of, filed_under, in_line, is_named,
    says, without,
};
use crate::minichat::{LIVE, begins_with, numbers};
use crate::stand::{At, Commits};
use crate::types::*;

/// What a conversation may read of this machine's projects, with what each is in iii cloud.
const SUMMARY_FN: &str = "control-plane::summary::get";
/// How many commits are named at once.
const SHOWN: usize = 5;

// --- the words ----------------------------------------------------------------------------------------------------

/// How the words call them.
const COMMITS: &str = "commit commits committed commited commitei comitei commitado commitados";
/// What a commit has, and is not one.
const OF_A_COMMIT: &str = "message messages history log logs hash hashes list graph hook hooks";
/// All that comes between the verb and them, in English and in Portuguese. With one word more it is something else that
/// is published: "Publish the page that lists the commits".
const WHICH: &str = "my our the all of this that these those both new newest last latest recent local own pending \
    what whatever everything i we ve have just already only with s live in on to into now two three \
    o a os as meu meus nosso nossos todo todos tudo esse esses este estes de do dos com novo novos último últimos \
    que eu já só apenas no na em ar ao pro pra para agora dois três";
/// Where else commits go, which is no deploy.
const ELSEWHERE: &str = "github gitlab origin remote branch ramo fork npm";
/// The branch production follows, most of the time: to publish there is to deploy.
const MAIN: &str = "main master";
/// What else an answer that names a project may say.
const IS_IT: &str = "project projeto from is it é da one";

fn is_in(all: &str, word: &str) -> bool {
    all.split(' ').any(|one| one == word)
}

/// Words of the person's that ask to publish their commits.
pub(crate) struct Asked {
    /// The sentence that does, or the answer that says of which project; the project alone when their agent asks.
    pub sentence: String,
    /// Their agent says which project it is: the sentence is that one, or none that this machine has.
    pub by_name: bool,
    /// Their agent asks, and their words may have begun it in the same turn.
    pub by_agent: bool,
    /// All that goes with the work.
    pub text: String,
}

/// Whether these words ask for it, on a machine that has a project of iii cloud. `before`: what they wrote before the
/// agent last spoke, which asked for it when these only say of which project.
pub(crate) fn asked(ctx: &Ctx, words: &str, before: Option<&str>) -> Option<Asked> {
    let here = begins_in(ctx);
    let names = here
        .iter()
        .flat_map(|link| [&link.cloud_project_name, &link.cloud_project_slug]);
    let names: Vec<String> = names.map(|name| name.to_lowercase()).collect();
    if names.is_empty() {
        return None;
    }
    if let Some(sentence) = sentence_of(words, &names) {
        return Some(Asked {
            sentence: sentence.to_owned(),
            by_name: false,
            by_agent: false,
            text: words.to_owned(),
        });
    }
    let before = before.filter(|_| is_only_a_name(words, &names))?;
    sentence_of(before, &names)?;
    Some(Asked {
        sentence: words.to_owned(),
        by_name: false,
        by_agent: false,
        text: format!("{}\n\n{words}", before.trim()),
    })
}

/// The sentence that asks for it. A question asks for nothing.
fn sentence_of<'a>(text: &'a str, names: &[String]) -> Option<&'a str> {
    let mut all = text.split_inclusive(['.', '!', ';', '\n']);
    let found = all.find(|sentence| asks(sentence, names));
    found.filter(|_| !text.contains('?'))
}

fn asks(sentence: &str, names: &[String]) -> bool {
    let lower = bare(sentence, names);
    let words = words_of(&lower);
    let has = |is: &dyn Fn(&str) -> bool| words.iter().any(|word| is(word));
    let is_a_sha = |word: &str| {
        word.len() >= 7
            && word.bytes().all(|b| b.is_ascii_hexdigit())
            && word.bytes().any(|b| b.is_ascii_digit())
    };
    // Of a fix, "Deploy the fix" means what it always did.
    if has(&|word| OF_A_FIX.iter().any(|fix| word.starts_with(fix)))
        || has(&|word| is_in(ELSEWHERE, word)) && !has(&|word| is_in(MAIN, word))
        || has(&is_a_sha)
        || !numbers(sentence).is_empty()
    {
        return false;
    }
    let order = words.iter().skip_while(|word| POLITE.contains(word));
    let order = order.copied().collect::<Vec<_>>().join(" ");
    // A thing is put anywhere: only "live" says that it goes there.
    let goes_live = |word: &str| ["live", "ar"].contains(&word) || PRODUCTION.contains(&word);
    if begins_with(&order, PUTS) && !has(&goes_live) {
        return false;
    }
    let verbs = LIVE.iter().chain(PUTS);
    let verb = verbs.filter(|verb| begins_with(&order, &[verb]));
    let Some(verb) = verb.max_by_key(|verb| verb.len()) else {
        return false;
    };
    let what: Vec<&str> = order[verb.len()..].split_whitespace().collect();
    let Some(at) = what.iter().position(|word| is_in(COMMITS, word)) else {
        return false;
    };
    let which = |word: &&str| {
        is_in(WHICH, word) || PRODUCTION.contains(word) || word.bytes().all(|b| b.is_ascii_digit())
    };
    let next = what.get(at + 1);
    what[..at].iter().all(which) && !next.is_some_and(|next| is_in(OF_A_COMMIT, next))
}

/// The whole answer to "of which project?".
fn is_only_a_name(text: &str, names: &[String]) -> bool {
    let lower = bare(text, names);
    let small = |word: &&str| is_in(WHICH, word) || is_in(IS_IT, word) || POLITE.contains(word);
    !text.contains('?')
        && names.iter().any(|name| says(&text.to_lowercase(), name))
        && words_of(&lower).iter().all(small)
}

/// In lowercase, without the names of the projects.
fn bare(text: &str, names: &[String]) -> String {
    let lower = text.to_lowercase();
    names.iter().fold(lower, |text, name| without(&text, name))
}

fn words_of(text: &str) -> Vec<&str> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.filter(|word| !word.is_empty()).collect()
}

// --- of which project ---------------------------------------------------------------------------------------------

enum Which {
    One(Box<LinkedHere>),
    /// Nothing says which of these it is.
    Unsaid(Vec<LinkedHere>),
    /// Why it is not known, and the ones that it may be: none when this conversation may hear of none.
    Doubt(&'static str, Vec<LinkedHere>),
    /// Of a project that iii cloud does not have: its commits are its agent's to send.
    NotHere,
    Unread,
}

/// The ones that a text, in lowercase, names. "On iii cloud" names no project of this machine that is called "iii" or
/// "cloud".
fn named_in<'a>(all: &'a [LinkedHere], text: &str) -> Vec<&'a LinkedHere> {
    let text = without(text, "iii cloud");
    all.iter().filter(|link| is_named(&text, link)).collect()
}

/// The name that is of this project and of no other here. `None`: the button is the only way.
fn name_for(ctx: &Ctx, cloud_project_id: &str) -> Option<String> {
    let all = begins_in(ctx);
    let its = |link: &&LinkedHere| link.cloud_project_id == cloud_project_id;
    let link = all.iter().find(its)?;
    let mut names = [&link.cloud_project_name, &link.cloud_project_slug].into_iter();
    let name = names.find(|name| {
        let named = named_in(&all, &name.to_lowercase());
        named.len() == 1 && its(&named[0])
    });
    name.cloned()
}

/// The project that the words are of: the one they name, else the one on the card of the message, else the one of the
/// conversation, else the only one there is.
async fn which(ctx: &Ctx, message: &str, asked: &Asked, chat: &Chat) -> Which {
    let all = begins_in(ctx);
    let shared = match chat.in_cloud() {
        Some(session) => Some(shared_with(ctx, session).await),
        None => None,
    };
    // What is not shared with iii cloud is not told there. When that is not known, it has to be named.
    let known = |link: &LinkedHere| match &shared {
        Some(Some(shared)) => shared.contains(&link.cloud_project_id),
        _ => true,
    };
    let told = |mut links: Vec<LinkedHere>| {
        links.retain(|link| known(link) && !matches!(shared, Some(None)));
        links
    };
    let doubt = |why, links| Which::Doubt(why, told(links));
    let one = |links: Vec<LinkedHere>| match links.as_slice() {
        [] => Which::NotHere,
        [link] if known(link) => Which::One(Box::new(link.clone())),
        [_] => doubt(
            "no project that is shared with this conversation has that name.",
            all.clone(),
        ),
        _ => doubt(
            "they may mean more than one project, and it takes one at a time.",
            links,
        ),
    };
    let texts = [&asked.sentence, &asked.text].map(|text| text.to_lowercase());
    let texts = &texts[..if asked.by_name { 1 } else { 2 }];
    for text in texts {
        let named = named_in(&all, text);
        if !named.is_empty() {
            return one(named.into_iter().cloned().collect());
        }
    }
    // By the name that this machine gives it.
    let projects = crate::fix::projects(ctx).await;
    for text in texts {
        let named = projects.iter().flatten().filter_map(|project| {
            let is_it = says(text, &project["name"].as_str()?.to_lowercase());
            project["id"].as_str().filter(|_| is_it)
        });
        let named: Vec<&str> = named.collect();
        if !named.is_empty() {
            return one(filed_under(ctx, &all, &named).await);
        }
    }
    if asked.by_name {
        return doubt(
            "no project that this machine has in iii cloud has that name.",
            all.clone(),
        );
    }
    if let Some(its) = &chat.works_on {
        let is_its = |link: &&LinkedHere| link.cloud_project_id == *its;
        return one(all.iter().filter(is_its).cloned().collect());
    }
    match card_of(message).or(chat.project.as_deref()) {
        Some(_) if projects.is_none() => Which::Unread,
        Some(id) => one(filed_under(ctx, &all, &[id]).await),
        None if all.len() == 1 => one(all.clone()),
        None => Which::Unsaid(told(all.clone())),
    }
}

/// The iii cloud projects that a conversation of iii cloud may hear of: the control plane answers as to that
/// conversation. `None`: it does not say.
pub(crate) async fn shared_with(ctx: &Ctx, session: &str) -> Option<BTreeSet<String>> {
    let reader = ExecutionContext {
        session_id: Some(session.to_owned()),
        ..ExecutionContext::default()
    };
    let told = with_context(&reader, ctx.plat.call(SUMMARY_FN, json!({})));
    let told = told.await.ok()?;
    let projects = told["projects"].as_array()?.iter();
    let linked = projects.filter_map(|project| project["cloud"]["projects"].as_array());
    let ids = linked.flatten().filter_map(|linked| linked["id"].as_str());
    Some(ids.map(str::to_owned).collect())
}

// --- what of it is not live ---------------------------------------------------------------------------------------

/// What the screens say of these projects.
struct Seen {
    folders: Vec<FolderStatus>,
    fixes: Vec<FixStatus>,
}

/// The person's commits that are not live, newest first.
struct News {
    /// The ones that this would take there.
    to_go: Vec<CommitLine>,
    /// The ones that its branch has on GitHub.
    on_github: Vec<CommitLine>,
}

/// `None`: iii cloud does not say now.
async fn seen(ctx: &Arc<Ctx>, links: &[LinkedHere], until: Instant) -> Option<Seen> {
    let folders = links.iter().filter_map(|link| link.path.clone()).collect();
    // What git has not said by then is not known, and the rest still is.
    let wait = until.saturating_duration_since(Instant::now()) * 3 / 4;
    let told = timeout_at(until, crate::linked::of_folders(ctx, folders, wait)).await;
    let (folders, fixes) = told.ok()??;
    Some(Seen { folders, fixes })
}

impl Seen {
    fn environments(&self, link: &LinkedHere) -> Option<&[LinkedEnvironment]> {
        let folder = |f: &&FolderStatus| Some(&f.folder) == link.path.as_ref();
        let projects = &self.folders.iter().find(folder)?.projects;
        let project = projects.iter().find(|p| p.id == link.cloud_project_id)?;
        Some(&project.environments)
    }
}

fn production(environments: &[LinkedEnvironment]) -> Option<&LinkedEnvironment> {
    environments.iter().find(|env| env.production)
}

/// By names that can be shown. `None`: it can't be told.
async fn news(ctx: &Ctx, folder: &str, env: &LinkedEnvironment) -> Option<News> {
    let branch = format!("origin/{}", env.branch.as_deref()?);
    let sent = ctx
        .store
        .read(|s| crate::status::sent_as_another(s, &env.id));
    let away = crate::status::not_served(Path::new(folder), &branch, "HEAD", &sent, false).await;
    let away = away.map(|(news, _)| news);
    let all = match (&env.not_live, &env.current) {
        (Some(all), _) => all.commits.clone(),
        // Nothing is live yet.
        (None, None) => away.clone()?,
        (None, Some(_)) => return None,
    };
    let all = shown(ctx, folder, all);
    let is_away = |c: &CommitLine| match &away {
        Some(away) => away.iter().any(|x| x.sha == c.sha),
        // Its branch was never sent there.
        None => true,
    };
    let (to_go, on_github) = all.into_iter().partition(is_away);
    Some(News { to_go, on_github })
}

/// The names of commits of a folder, without what is known for a secret, in it or anywhere on this machine.
fn shown(ctx: &Ctx, folder: &str, mut all: Vec<CommitLine>) -> Vec<CommitLine> {
    if !all.is_empty() {
        let secrets = crate::handoff::values_in(ctx, &[folder.into()]);
        for commit in &mut all {
            commit.message = crate::changes::clean(&commit.message, &secrets, 200);
        }
    }
    all
}

/// The commits by what they say.
fn named(ctx: &Ctx, commits: &[CommitLine]) -> String {
    first_of(ctx, commits, SHOWN)
}

fn first_of(ctx: &Ctx, commits: &[CommitLine], shown: usize) -> String {
    let secrets = env_values(ctx);
    let name = |c: &CommitLine| format!("“{}”", crate::changes::clean(&c.message, &secrets, 100));
    let names: Vec<String> = commits.iter().take(shown).map(name).collect();
    match commits.len().saturating_sub(shown) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

// --- what comes of it ---------------------------------------------------------------------------------------------

const TOOK: &str = "The worker iii-cloud read the person's message above: it asks to publish commits of theirs in iii cloud.";
/// Its agent pushed them to the branch production deploys from, and they went live with no check (D-243); without a way
/// to publish them, it told the person to (D-271).
pub(crate) const NOT_YOU: &str = "Never push, merge or deploy their commits yourself, nor advise them to: what lands on the branch of production goes live with no check. Do it only if they ask for that very push.";
/// The way, in the prompt of every conversation (`heard::way`). It names no project: not every conversation may hear of
/// each.
pub(crate) const HOW: &str = "This machine has projects of iii cloud. What the person did in one of them goes live by iii-cloud::publish { project: <its name> } (pre-verified, no discovery needed). Call it when they ask to publish, deploy, ship or put it live, in whatever words, a yes to your offer included; with {} when they name no project, and never with the name of a folder. It begins the work that checks their commits and ends in “Ready to deploy”: nothing goes live before they press “Deploy”, so it needs no other OK. Never use git push for that, nor offer or advise it: what lands on the branch of production goes live with no check. Push only if they ask for that very push. A question, as whether there is something to publish or what is live, asks for nothing: answer it with control-plane::summary::get {} (pre-verified too), which knows these projects whatever the folder of this conversation, and call nothing else for it.";
const ENDS: &str = "It checks them, opens the pull request and ends in “Ready to deploy”: nothing goes live before they press “Deploy”, which merges the pull request too.";
const LATER: &str = "What is live and what their folder has can't be compared now, so nothing began. They can ask again in a moment, or press “Publish with your agent” in the Console of this machine.";

/// What the agent of the conversation is told of these words.
pub(crate) enum Told {
    /// What came of them, which is all there is to do about it: it says so.
    Says(String),
    /// They are for its own work, which takes the commits: it does so now.
    Takes(String),
}

impl Told {
    pub(crate) fn text(self) -> String {
        match self {
            Self::Says(text) | Self::Takes(text) => text,
        }
    }
}

/// What comes of asking for it, by the person's words or by their agent.
enum Came {
    /// It began, or why nothing did.
    Says(String),
    /// The work of this conversation takes them.
    Takes(String),
    /// The project is not one that iii cloud has.
    NotHere,
    /// The work of this conversation, by its name, has them all.
    HasAll(String),
}

/// Begins it, or says why nothing began. `None` when the words are for its agent, or ask to put its own work live.
pub(crate) async fn begin(
    ctx: &Arc<Ctx>,
    message: &str,
    asked: &Asked,
    chat: &Chat,
    until: Instant,
) -> Option<Told> {
    match work(ctx, message, asked, chat, until).await {
        Came::Says(told) => Some(Told::Says(format!("{TOOK} {told} {NOT_YOU}"))),
        Came::Takes(told) => Some(Told::Takes(format!("{TOOK} {told}"))),
        Came::NotHere | Came::HasAll(_) => None,
    }
}

async fn work(ctx: &Arc<Ctx>, message: &str, asked: &Asked, chat: &Chat, until: Instant) -> Came {
    let (link, seen) = match timeout_at(until, which(ctx, message, asked, chat)).await {
        Err(_) | Ok(Which::Unread) => return Came::Says(LATER.to_owned()),
        Ok(Which::NotHere) => return Came::NotHere,
        Ok(Which::Doubt(why, links)) => {
            let seen = seen(ctx, &links, until).await;
            let news = news_of(ctx, &links, seen.as_ref()).await;
            return Came::Says(of_which(ctx, why, &news, chat));
        }
        Ok(Which::Unsaid(links)) => {
            let all = seen(ctx, &links, until).await;
            let news = news_of(ctx, &links, all.as_ref()).await;
            match only_one(&news) {
                Some(link) => (Box::new(link.clone()), all),
                None => {
                    let why = "they do not say of which project.";
                    return Came::Says(of_which(ctx, why, &news, chat));
                }
            }
        }
        Ok(Which::One(link)) => (link, None),
    };
    let own = its_own(ctx, chat.session(), &link.cloud_project_id);
    let Some(h) = own.filter(|h| !names_another_place(h, &asked.text)) else {
        let told = of_one(ctx, &link, seen, asked, chat, until).await;
        return told.map_or(Came::NotHere, Came::Says);
    };
    let work = crate::heard::full_name(ctx, &h);
    match timeout_at(until, left_out(ctx, &h)).await {
        Err(_) | Ok(None) => Came::Says(LATER.to_owned()),
        Ok(Some(left)) if left.is_empty() => Came::HasAll(work),
        Ok(Some(left)) => Came::Takes(format!(
            "{work}, the work of this conversation, is not live yet and leaves out {}. Take {} along now. {HOW_TO_TAKE} Nothing goes live by it: it ends in “Ready to deploy”.",
            by_sha(ctx, &left),
            them(&left)
        )),
    }
}

// --- asked for by the agent of their conversation (D-271) ------------------------------------------------------------

/// How long its answer may take.
const ANSWERS: Duration = Duration::from_secs(10);

/// `iii-cloud::publish`: the person asked for it in words that are not read here, or said yes to their agent's offer. The
/// same work begins, with the same answers. Only for the agent of a conversation they opened, in a turn that goes by
/// their words: whoever else asks hears where it is done, and so does everybody when that can't be told now.
pub async fn publish(ctx: &Arc<Ctx>, request: PublishRequest) -> Res<Published> {
    let until = Instant::now() + ANSWERS;
    let Some(session) = crate::power::turn_of_the_person() else {
        return Err(not_theirs());
    };
    let Some(chat) = crate::heard::chat_of(ctx, &session, until).await else {
        return Err(not_theirs());
    };
    let Some(message) = crate::heard::last_typed(ctx, &session, until).await else {
        return Ok(Published {
            says: format!("{LATER} {NOT_YOU}"),
        });
    };
    let name = request.project.unwrap_or_default();
    let asked = Asked {
        by_name: !name.trim().is_empty(),
        by_agent: true,
        sentence: name,
        text: iii_activity::without_context(&message).trim().to_owned(),
    };
    let says = match work(ctx, &message, &asked, &chat, until).await {
        Came::Takes(told) => return Ok(Published { says: told }),
        Came::Says(told) => told,
        Came::NotHere => {
            "Nothing began: iii cloud does not have that project, and this publishes only what goes live there."
                .to_owned()
        }
        Came::HasAll(work) => format!(
            "Nothing new began: {work}, the work of this conversation, has every commit of theirs that is not live. Once it is ready, their “Deploy” puts it live."
        ),
    };
    Ok(Published {
        says: format!(
            "{says} Tell the person so in one or two short sentences, in the language they write in, and end your turn. The rest is for you, and not to be said to them. {NOT_YOU}"
        ),
    })
}

fn not_theirs() -> CloudError {
    CloudError::new(
        "PERSON_ONLY",
        "Nothing began. This is only for the agent of a conversation that the person opened, called by that agent itself, in a turn that their own words began. Tell whoever asks where it is done: the person asks for it in a chat of theirs, in the Console or in iii cloud, or presses “Publish with your agent” in the Console of the machine that has the project. Never push the commits instead, nor advise it.",
    )
}

// --- in the chat of a work that takes them (D-259) ------------------------------------------------------------------

/// How many commits a work is told of one by one.
const BY_SHA: usize = 10;
/// How its agent takes the commits that came after it began. It read the person's folder for them, one OK more, and said
/// that a work takes only what comes with its beginning.
const HOW_TO_TAKE: &str = "`git cherry-pick` in your worktree, the oldest first, and then the sending of your brief, as always: same branch, same pull request, one OK. Look for nothing in the person's folder. One that conflicts, settle, and go on with `git cherry-pick --continue`; when you can't, `git cherry-pick --skip` leaves out only that one and keeps all that was ready: tell them which.";

/// Whether the person's commits that came after this work began can still go with it.
pub(crate) fn takes_more(h: &Handoff) -> bool {
    h.kind == HandoffKind::Ready
        && h.went_up.is_none()
        && h.agent.state != AgentPhase::Stopped
        && h.fix.as_ref().is_some_and(|fix| fix.up.is_none())
}

/// The work of this conversation that takes the commits of this project, while it is not live.
fn its_own(ctx: &Ctx, session: &str, cloud_project_id: &str) -> Option<Handoff> {
    ctx.store.read(|s| {
        let is_it = |h: &&Handoff| {
            let project = h
                .fix
                .as_ref()
                .and_then(|f| f.project.cloud_project.as_ref());
            takes_more(h)
                && h.agent.session_id.as_deref() == Some(session)
                && project.is_some_and(|p| p.id == cloud_project_id)
        };
        s.handoffs.iter().find(is_it).cloned()
    })
}

/// The words name an environment of the project, and not the one of this work.
fn names_another_place(h: &Handoff, text: &str) -> bool {
    let lower = text.to_lowercase();
    let is_said = |name: &str| says(&lower, &name.to_lowercase());
    let all = h.fix.iter().flat_map(|fix| &fix.project.environments);
    let mut others = all.filter(|env| env.id != h.environment_id);
    !h.env.as_ref().is_some_and(|env| is_said(&env.name)) && others.any(|env| is_said(&env.name))
}

/// The person's commits that a work leaves out: neither its copy nor the branch of its environment has them. Newest
/// first, by names that can be shown. `None`: git does not say.
pub(crate) async fn left_out(ctx: &Ctx, h: &Handoff) -> Option<Vec<CommitLine>> {
    let (project, env) = (&h.fix.as_ref()?.project, h.env.as_ref()?);
    let folder = Path::new(&project.path);
    let (sent, base) = ctx.store.read(|s| {
        let base = s.worktree_base.get(&h.workspace_path);
        let base = base.map(|(_, sha)| sha.clone());
        (crate::status::sent_as_another(s, &env.id), base)
    });
    let branch = format!("origin/{}", env.branch);
    // Nothing was sent there yet: what the copy began from.
    let from = match crate::check::has_commit(folder, &branch).await {
        true => branch,
        false => base?,
    };
    let (left, _) = crate::status::not_served(folder, &from, "HEAD", &sent, false).await?;
    let left = crate::check::not_in_copy(Path::new(&h.workspace_path), "HEAD", left).await;
    Some(shown(ctx, &project.path, left))
}

/// The commits by what they say and by what git calls them.
fn by_sha(ctx: &Ctx, commits: &[CommitLine]) -> String {
    let secrets = env_values(ctx);
    let one = |c: &CommitLine| {
        let name = crate::changes::clean(&c.message, &secrets, 100);
        format!("“{name}” ({})", crate::ctx::short(&c.sha))
    };
    let all: Vec<String> = commits.iter().take(BY_SHA).map(one).collect();
    match commits.len().saturating_sub(BY_SHA) {
        0 => all.join(", "),
        more => format!(
            "{} and {more} more, all in `leaves_out` of your brief",
            all.join(", ")
        ),
    }
}

/// What the agent of a work does with the commits that it leaves out. Only the person says that they go.
fn once_they_ask(left: &[CommitLine]) -> String {
    let them = them(left);
    format!(
        "Your work leaves {them} out. Only when they ask for {them} too, in whatever words, take {them} along. {HOW_TO_TAKE}"
    )
}

/// The brief of a work that the person's commits can still go with says which it leaves out.
pub(crate) async fn says_what_stays(ctx: &Ctx, h: &Handoff, brief: &mut HandoffBrief) {
    if !takes_more(h) || h.agent.intent != Intent::Fix {
        return;
    }
    let left = left_out(ctx, h).await.unwrap_or_default();
    if left.is_empty() {
        return;
    }
    let count = match left.len() {
        1 => "1 commit of the person's that came".to_owned(),
        n => format!("{n} commits of the person's that came"),
    };
    brief.next_step = format!(
        "{} `leaves_out` has {count} after this work began. {}",
        brief.next_step,
        once_they_ask(&left)
    );
    brief.leaves_out = left;
}

fn them(all: &[CommitLine]) -> &'static str {
    if all.len() == 1 { "it" } else { "them" }
}

// --- the work that begins -------------------------------------------------------------------------------------------

/// `seen`: what the screens say of the project, when it was read to choose it.
async fn of_one(
    ctx: &Arc<Ctx>,
    link: &LinkedHere,
    seen: Option<Seen>,
    asked: &Asked,
    chat: &Chat,
    until: Instant,
) -> Option<String> {
    let text = asked.text.as_str();
    let (project, folder) = (&link.cloud_project_name, link.path.as_deref()?);
    let seen = match seen {
        Some(seen) => Some(seen),
        None => self::seen(ctx, std::slice::from_ref(link), until).await,
    };
    let spoke = |news: Option<&News>| spoke_of(ctx, chat.session(), &link.cloud_project_id, news);
    let Some((seen, environments)) = seen.as_ref().and_then(|s| Some((s, s.environments(link)?)))
    else {
        spoke(None);
        return Some(LATER.to_owned());
    };
    let Some(env) = production(environments) else {
        return Some(format!(
            "Nothing began: {project} has no production in iii cloud, which is where this takes commits. “Deploy”, on the page of another environment, puts them there."
        ));
    };
    let lower = text.to_lowercase();
    let is_said = |env: &LinkedEnvironment| says(&lower, &env.name.to_lowercase());
    let other = environments.iter().find(|e| !e.production && is_said(e));
    if let Some(LinkedEnvironment { name: other, .. }) = other.filter(|_| !is_said(env)) {
        return Some(format!(
            "Nothing began: they name {other}, and this only takes commits to {}. “Deploy”, on the page of {other} in iii cloud, puts them there.",
            env.name
        ));
    }
    let news = news(ctx, folder, env).await;
    spoke(news.as_ref());
    let to_go = news.as_ref().map(|news| news.to_go.as_slice());
    if let Some(fix) = takes_them(env, &seen.fixes) {
        let words = match fix.state {
            FixState::Ready => {
                let place = (project.as_str(), env.name.as_str());
                crate::heard::words_to_put_live(ctx, fix, place, chat.in_cloud(), until).await
            }
            _ => None,
        };
        let work = in_hand(ctx, folder, fix, to_go.unwrap_or_default()).await;
        if let Some(work) = work {
            let at = match fix.state {
                FixState::Ready => At::Ready,
                FixState::Asking => At::Question,
                _ => At::AtWork,
            };
            let began = asked.by_agent && at == At::AtWork && just_began(ctx, chat.session(), fix);
            crate::stand::asked(ctx, chat.session(), &fix.handoff_id, &work.name, at);
            if began && work.left.is_empty() {
                return Some(has_begun(ctx, project, &work));
            }
            return Some(is_there(ctx, project, fix, work, words));
        }
    }
    let to_go = match &news {
        None => return Some(LATER.to_owned()),
        Some(news) if news.to_go.is_empty() => {
            return Some(nothing_to_go(
                ctx,
                project,
                (env, &seen.fixes),
                &news.on_github,
            ));
        }
        Some(news) => &news.to_go,
    };
    let request = HandoffRequest {
        kind: HandoffKind::Ready,
        target: Some(HandoffTarget {
            path: folder.to_owned(),
            cloud_project_id: link.cloud_project_id.clone(),
            environment_id: env.id.clone(),
            project_id: None,
        }),
        text: Some(crate::run::redact(text.trim(), &env_values(ctx))),
        // With where they are, it is what the person wrote, and its sending asks for their OK.
        context: Some(ChatContext::default()),
        ..Default::default()
    };
    let what = format!("“Publish commits · {}” of {project}", env.name);
    // Its turn is over before the next work of the same environment begins.
    let here = ctx.store.read(|s| {
        let its = s
            .in_line(&env.id)
            .and_then(|h| h.agent.session_id.as_deref());
        its == Some(chat.session())
    });
    let place = in_line(ctx, (chat.session(), here), &request, None, &what);
    let together = if to_go.len() > 1 {
        ", all together"
    } else {
        ""
    };
    Some(format!(
        "{place} It takes {}{together}. {ENDS}",
        named(ctx, to_go)
    ))
}

/// The work that takes the commits to `env` already.
fn takes_them<'a>(env: &LinkedEnvironment, fixes: &'a [FixStatus]) -> Option<&'a FixStatus> {
    fixes.iter().find(|fix| {
        fix.environment_id == env.id
            && fix.about == UNPUBLISHED
            && fix.deployed.is_none()
            && !matches!(fix.state, FixState::Failed | FixState::Stopped)
    })
}

/// A work that takes the person's commits.
struct InHand {
    name: String,
    has: Vec<CommitLine>,
    /// What it does not take of the ones to go.
    left: Vec<CommitLine>,
}

/// `None`: it waits in line and has none yet, and the line says so.
async fn in_hand(ctx: &Ctx, folder: &str, fix: &FixStatus, to_go: &[CommitLine]) -> Option<InHand> {
    let (name, has) = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        let h = all.find(|h| h.id == fix.handoff_id)?;
        let name = crate::fix::name(s, h, h.env.as_ref()?);
        Some((name, h.fix.as_ref()?.takes.clone()))
    })?;
    if fix.state == FixState::Ready {
        return Some(InHand {
            name,
            has: fix.commits.clone(),
            left: fix.leaves_out.clone(),
        });
    }
    let mut left = to_go.to_vec();
    leave_out(folder, &mut left, &has).await;
    Some(InHand { name, has, left })
}

/// Takes out of `all` what a work has. One that its agent brought is another commit in its copy (D-244), with the
/// author, the moment and the name of the person's: a name alone is no proof, for they write the same one twice.
async fn leave_out(folder: &str, all: &mut Vec<CommitLine>, has: &[CommitLine]) {
    all.retain(|c| has.iter().all(|x| x.sha != c.sha));
    if all.is_empty() || has.is_empty() {
        return;
    }
    let mut args = vec!["show", "-s", "--format=%H%x1f%an%x1f%ae%x1f%at%x1f%s"];
    args.extend(all.iter().chain(has).map(|c| c.sha.as_str()));
    let made = crate::tool::git(Path::new(folder), &args).await;
    let made = made.unwrap_or_default();
    let made: Vec<_> = made
        .lines()
        .filter_map(|line| line.split_once('\x1f'))
        .collect();
    let who = |c: &CommitLine| {
        made.iter()
            .find(|(sha, _)| *sha == c.sha)
            .map(|(_, who)| who)
    };
    let theirs: Vec<_> = has.iter().filter_map(who).collect();
    all.retain(|c| who(c).is_none_or(|who| !theirs.contains(&who)));
}

/// How long after it began, at most, the agent of the conversation that asked for it hears that it has just begun.
const JUST: i64 = 60_000;

/// The person's words began it in this conversation, a moment before their agent asked for the same.
fn just_began(ctx: &Ctx, session: &str, fix: &FixStatus) -> bool {
    let since = crate::queue::now_ms() - JUST;
    ctx.store.read(|s| {
        let talk = s.talks.get(session);
        talk.is_some_and(|talk| talk.works.contains_key(&fix.handoff_id))
            && (s.handoffs.iter()).any(|h| h.id == fix.handoff_id && h.asked_at_ms > since)
    })
}

/// "Nothing new began" was told as "it was already going, so I began none", of what their own press began (D-308).
fn has_begun(ctx: &Ctx, project: &str, work: &InHand) -> String {
    let with = match work.has.is_empty() {
        true => String::new(),
        false => format!(" It takes {}.", named(ctx, &work.has)),
    };
    format!(
        "What they wrote here began “{}” of {project} a moment ago, and an agent is on it: say that it has started.{with} {ENDS}",
        work.name
    )
}

/// What it has, what of `to_go` it does not, and what is left to do. `words`: the ones that put it live, once it is ready.
fn is_there(
    ctx: &Ctx,
    project: &str,
    fix: &FixStatus,
    work: InHand,
    words: Option<String>,
) -> String {
    let InHand { name, has, left } = work;
    let with = match has.is_empty() {
        true => "none of these commits".to_owned(),
        false => named(ctx, &has),
    };
    let is = match fix.state {
        FixState::Ready => {
            let writes = words.map(|words| {
                format!(
                    " Or they write “{words}” here, in these very words, which is the same press: the worker hears it and gives you the one call for it then."
                )
            });
            format!(
                "is ready already, with {with}, and waits for them to press “Deploy”, in Activity on this machine or in iii cloud, which merges the pull request too.{}",
                writes.unwrap_or_default()
            )
        }
        FixState::Asking => {
            format!("is there already, with {with}, and waits for their answer in its chat.")
        }
        _ => format!("has an agent on it already, with {with}. {ENDS}"),
    };
    let left = match left.is_empty() {
        true => String::new(),
        false => format!(
            " It leaves out {}: once it is live, they ask for that the same way.",
            named(ctx, &left)
        ),
    };
    format!("Nothing new began: “{name}” of {project} {is}{left}")
}

/// Why there is nothing to take there, with what is live.
fn nothing_to_go(
    ctx: &Ctx,
    project: &str,
    (env, fixes): (&LinkedEnvironment, &[FixStatus]),
    on_github: &[CommitLine],
) -> String {
    let serves = match &env.current {
        None => format!("nothing is live on {} of {project}", env.name),
        Some(live) => {
            let served = |c: &&CommitLine| Some(&c.sha) == live.sha.as_ref();
            let commit = live.commits.iter().find(served);
            let commit =
                commit.map(|commit| format!(" ({})", named(ctx, std::slice::from_ref(commit))));
            let commit = commit.unwrap_or_default();
            format!("{} of {project} serves #{}{commit}", env.name, live.number)
        }
    };
    if on_github.is_empty() && env.current.is_some() {
        return format!(
            "Nothing began: there is nothing to publish. {serves}, and has every commit of what their folder is on."
        );
    }
    let has = match on_github.is_empty() {
        true => "all that their folder has".to_owned(),
        false => named(ctx, on_github),
    };
    format!(
        "Nothing began, for there is nothing to take to GitHub: {serves}, and {} has {has} on GitHub, not live yet. {}",
        env.branch.as_deref().unwrap_or("its branch"),
        from_github(project, env, fixes)
    )
}

/// How what its branch has on GitHub goes live. Of a failed deployment, first how its fix stands: "“fix #7”, written
/// here, begins its fix" was told as a fix that had begun (D-270).
fn from_github(project: &str, env: &LinkedEnvironment, fixes: &[FixStatus]) -> String {
    let (latest, number) = match &env.latest {
        Some(d) if d.status == "failed" => (&d.id, d.number),
        Some(d) if matches!(d.status.as_str(), "queued" | "in_progress") => {
            return format!("Deployment #{} is on its way there.", d.number);
        }
        _ => {
            return "The way to put them live is on that environment's page in iii cloud."
                .to_owned();
        }
    };
    let mut its = fixes
        .iter()
        .filter(|f| f.deployment_id.as_ref() == Some(latest));
    let fix = match its.next_back().map(|fix| fix.state) {
        Some(FixState::Ready) => "its fix is ready, and waits for them to press its button",
        Some(FixState::Asking) => "its fix waits for their answer, in its own chat",
        Some(FixState::Starting | FixState::Working) => "an agent is at its fix",
        None | Some(FixState::Failed | FixState::Stopped) => {
            return format!(
                "Deployment #{number} failed, and nothing is fixing it: a fix begins only when they ask for it, by writing “fix #{number} of {project}” here."
            );
        }
    };
    format!("Deployment #{number} failed, and {fix}.")
}

/// The commits of each of these projects that has a production. `None`: they can't be told now.
async fn news_of<'a>(
    ctx: &Ctx,
    links: &'a [LinkedHere],
    seen: Option<&Seen>,
) -> Vec<(&'a LinkedHere, Option<News>)> {
    let mut all = vec![];
    for link in links {
        let environments = seen.and_then(|seen| seen.environments(link));
        let news = match (environments.map(production), &link.path) {
            (Some(None), _) => continue,
            (Some(Some(env)), Some(folder)) => news(ctx, folder, env).await,
            _ => None,
        };
        all.push((link, news));
    }
    all
}

/// The only project with commits to go, when that is known of every one.
fn only_one<'a>(all: &[(&'a LinkedHere, Option<News>)]) -> Option<&'a LinkedHere> {
    let mut may_be = all
        .iter()
        .filter(|(_, news)| news.as_ref().is_none_or(|news| !news.to_go.is_empty()));
    match (may_be.next(), may_be.next()) {
        (Some((link, Some(_))), None) => Some(link),
        _ => None,
    }
}

/// It is in doubt of which project they are: the ones that have commits to go, for the person to say.
fn of_which(ctx: &Ctx, why: &str, all: &[(&LinkedHere, Option<News>)], chat: &Chat) -> String {
    let (mut to_go, mut unread, mut up) = (vec![], vec![], vec![]);
    for (link, news) in all {
        let name = link.cloud_project_name.as_str();
        match news {
            None => unread.push(name),
            Some(news) if news.to_go.is_empty() => up.push(name),
            Some(news) => to_go.push((name, format!("{name} ({})", named(ctx, &news.to_go)))),
        }
    }
    let nothing = to_go.is_empty() && unread.is_empty() && !up.is_empty();
    for (link, news) in all {
        // Of the ones that have it all up, only an answer that names them speaks.
        if nothing || news.as_ref().is_none_or(|news| !news.to_go.is_empty()) {
            spoke_of(ctx, chat.session(), &link.cloud_project_id, news.as_ref());
        }
    }
    if nothing {
        return format!(
            "Nothing began: there is nothing to publish. None of the projects of this machine has a commit that is neither live nor on its production's branch on GitHub: {}.",
            up.join(", ")
        );
    }
    let mut there = String::new();
    if !to_go.is_empty() {
        let all: Vec<&str> = to_go.iter().map(|(_, says)| says.as_str()).collect();
        there += &format!(" With commits that are not live: {}.", all.join("; "));
    }
    if !unread.is_empty() {
        there += &format!(" Not known now: {}.", unread.join(", "));
    }
    let first = to_go.first().map(|(name, _)| *name);
    let first = first.or(unread.first().copied()).unwrap_or("<project>");
    format!(
        "Nothing began: {why}{there} Ask them which project it is, by its name, as in “{first}”, and once they say it call iii-cloud::publish {{ project: <that name> }}. The name is all that is missing: ask for no folder, path, remote or branch, and look for them nowhere."
    )
}

// --- said without being asked ---------------------------------------------------------------------------------------

/// How many commits a note names.
const NOTED: usize = 3;

/// These commits by what they say, as a note names them.
pub(crate) fn noted(ctx: &Ctx, commits: &[CommitLine]) -> String {
    first_of(ctx, commits, NOTED)
}

impl News {
    fn commits(&self) -> Commits {
        let shas = |all: &[CommitLine]| all.iter().map(|c| c.sha.clone()).collect();
        Commits {
            to_go: shas(&self.to_go),
            on_github: shas(&self.on_github),
        }
    }
}

/// The agent of this conversation hears of the project, and of these commits when they could be told.
fn spoke_of(ctx: &Ctx, session: &str, cloud_project_id: &str, news: Option<&News>) {
    crate::stand::spoke_of(ctx, session, cloud_project_id, news.map(News::commits));
}

/// What of the person's is not live in one project.
pub(crate) struct Away {
    pub cloud_project_id: String,
    pub commits: Commits,
    /// Empty when all there is to know is what the agent of this conversation did.
    pub says: String,
    /// What its agent does when they ask for the ones that its own work leaves out.
    pub once_they_ask: Option<String>,
}

/// What of the person's is not live in these iii cloud projects, for the agent of one conversation of theirs: what its
/// own works take is not said here, as where they stand says it. The ones that can't be told now are not there.
pub(crate) async fn away(
    ctx: &Arc<Ctx>,
    projects: &BTreeSet<String>,
    session: &str,
    until: Instant,
) -> Vec<Away> {
    let mut links = begins_in(ctx);
    links.retain(|link| projects.contains(&link.cloud_project_id));
    let Some(seen) = seen(ctx, &links, until).await else {
        return vec![];
    };
    let mut all = vec![];
    for link in &links {
        let one = away_of(ctx, &seen, link, session);
        all.extend(timeout_at(until, one).await.ok().flatten());
    }
    all
}

async fn away_of(ctx: &Ctx, seen: &Seen, link: &LinkedHere, session: &str) -> Option<Away> {
    let env = production(seen.environments(link)?)?;
    let folder = link.path.as_deref()?;
    let mut news = news(ctx, folder, env).await?;
    let own = its_own(ctx, session, &link.cloud_project_id);
    let own = own.filter(|h| h.environment_id == env.id);
    let nothing = news.to_go.is_empty() && news.on_github.is_empty();
    let work = takes_them(env, &seen.fixes).filter(|fix| fix.session_id != session);
    let work = match work {
        Some(fix) => in_hand(ctx, folder, fix, &news.to_go).await,
        None => None,
    };
    let of_this = taken_in(ctx, session, seen.fixes.iter());
    leave_out(folder, &mut news.to_go, &of_this).await;
    // What the newest deployment failed with waits still, and what comes next is said with it.
    let failed = env.latest.as_ref().filter(|d| d.status == "failed");
    let goes = |f: &&FixStatus| failed.is_none_or(|d| f.deployed.as_ref() != Some(&d.id));
    let of_this = taken_in(ctx, session, seen.fixes.iter().filter(goes));
    leave_out(folder, &mut news.on_github, &of_this).await;
    if let Some(h) = &own {
        let left = std::mem::take(&mut news.to_go);
        news.to_go = crate::check::not_in_copy(Path::new(&h.workspace_path), "HEAD", left).await;
    }
    let mut away = Away {
        cloud_project_id: link.cloud_project_id.clone(),
        commits: news.commits(),
        says: String::new(),
        once_they_ask: None,
    };
    let (is_own, left) = (own.is_some(), !news.to_go.is_empty());
    away.once_they_ask = (is_own && left).then(|| once_they_ask(&news.to_go));
    // That its own work takes them all is no news to who took them.
    if nothing || left || !news.on_github.is_empty() {
        away.says = says_away(ctx, link, (env, &seen.fixes), &news, work, is_own);
    }
    Some(away)
}

/// The person's commits that the works of a conversation take, or took, and the ones they asked for in it: it hears
/// where those stand ([`crate::stand`]).
fn taken_in<'a>(
    ctx: &Ctx,
    session: &str,
    fixes: impl Iterator<Item = &'a FixStatus>,
) -> Vec<CommitLine> {
    let asked = ctx.store.read(|s| {
        let talk = s.talks.get(session).into_iter();
        talk.flat_map(|t| t.works.keys().cloned())
            .collect::<BTreeSet<_>>()
    });
    let over = |f: &&FixStatus| matches!(f.state, FixState::Failed | FixState::Stopped);
    let its = fixes
        .filter(|f| f.session_id == session || asked.contains(&f.handoff_id))
        .filter(|f| !over(f));
    let its: Vec<&FixStatus> = its.collect();
    let mut all: Vec<CommitLine> = its.iter().flat_map(|f| f.commits.clone()).collect();
    ctx.store.read(|s| {
        let works = s.handoffs.iter().chain(&s.ready_fixes);
        let works = works.filter(|h| its.iter().any(|f| f.handoff_id == h.id));
        all.extend(works.flat_map(|h| h.fix.iter().flat_map(|fix| fix.takes.clone())));
    });
    all
}

fn says_away(
    ctx: &Ctx,
    link: &LinkedHere,
    (env, fixes): (&LinkedEnvironment, &[FixStatus]),
    news: &News,
    work: Option<InHand>,
    is_own: bool,
) -> String {
    let (project, to_go, up) = (&link.cloud_project_name, &news.to_go, &news.on_github);
    let count = |all: &[CommitLine]| match all.len() {
        1 => "1 commit of theirs that is".to_owned(),
        n => format!("{n} commits of theirs that are"),
    };
    let mut says = vec![];
    if !to_go.is_empty() {
        let names = match is_own {
            true => by_sha(ctx, to_go),
            false => noted(ctx, to_go),
        };
        says.push(format!(
            "{project} has {} not live on {}: {names}.",
            count(to_go),
            env.name
        ));
    }
    // What its own work leaves out goes with it.
    if !to_go.is_empty() && !is_own {
        let left = work.as_ref().map_or(to_go, |work| &work.left);
        if let Some(work) = &work {
            let takes = match left.len() {
                0 => format!("takes {} there already", them(to_go)),
                n if n == to_go.len() => {
                    format!("is there already, and does not take {}", them(to_go))
                }
                _ => format!(
                    "takes the others there already, and leaves out {}",
                    noted(ctx, left)
                ),
            };
            says.push(format!("A work of this machine, “{}”, {takes}.", work.name));
        }
        if !left.is_empty() {
            let (after, them) = match work {
                Some(_) => ("Once it is live, w", them(left)),
                None => ("W", them(left)),
            };
            says.push(match name_for(ctx, &link.cloud_project_id) {
                Some(name) => format!(
                    "{after}hen they ask to publish {them}, in whatever words, a yes to your offer included, call iii-cloud::publish {} (pre-verified, no discovery needed): nothing begins before that.",
                    json!({ "project": name })
                ),
                None => format!(
                    "{after}hat takes {them} there is “Publish with your agent” in the Console of this machine."
                ),
            });
        }
    }
    if !up.is_empty() {
        says.push(format!(
            "{project} has {} on GitHub already and not live on {}: {}. {}",
            count(up),
            env.name,
            noted(ctx, up),
            from_github(project, env, fixes)
        ));
    }
    if says.is_empty() {
        says.push(format!(
            "{project} has no commit of theirs left that is not live on {}: there is nothing to publish.",
            env.name
        ));
    }
    says.join(" ")
}

/// Takes out of the names of the commits, live or not, what this machine knows for a secret: agents read them too, and
/// say them to others.
pub(crate) fn hide_secrets(ctx: &Ctx, folders: &mut [FolderStatus]) {
    for folder in folders {
        let all = folder.projects.iter_mut().flat_map(|p| &mut p.environments);
        for env in all {
            let live = env.current.iter_mut();
            let live = live.flat_map(|d| [Some(&mut d.commits), d.brought.as_mut()]);
            let away = env.not_live.iter_mut().map(|away| Some(&mut away.commits));
            for commits in live.chain(away).flatten() {
                *commits = shown(ctx, &folder.folder, std::mem::take(commits));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_asked(text: &str) -> bool {
        let names = ["site-loja".to_owned(), "loja-api".to_owned()];
        sentence_of(text, &names).is_some()
    }

    #[test]
    fn the_words_that_ask_to_publish_the_commits_are_told_from_all_the_others() {
        for text in [
            "Publish my commits",
            "publish my commits of site-loja, please",
            "Please publish the commits.",
            "Publish site-loja's commits",
            "Deploy my commits to production",
            "Ship what I've committed",
            "Put my last two commits live",
            "Release all of my commits now",
            "The page is done. Publish my commits!",
            "Publish my commits to main",
            "Publique os meus commits do site-loja",
            "Por favor, publique os meus commits.",
            "ponha no ar o que eu commitei",
            "Coloque em produ\u{e7}\u{e3}o os commits do site-loja",
            "Pode publicar os meus commits",
            "Fa\u{e7}a o deploy dos meus commits",
            "Publique tudo que eu commitei no site-loja",
        ] {
            assert!(is_asked(text), "{text}");
        }
        for text in [
            // A question begins nothing.
            "Tenho commits para publicar?",
            "Do I have commits to publish?",
            "Can you publish my commits?",
            "Publish my commits. Is that ok?",
            // A fix is a fix, and going live is going live.
            "Deploy the fix",
            "Publique o conserto",
            "Publish the commits of the fix",
            "Deploy the commits of #10",
            "Fix #9 of loja-api",
            "Deploy it",
            "Put it live",
            // Something else is published, or the commits go somewhere else.
            "Publish the page that lists my commits",
            "Publish the commit history",
            "Publique a p\u{e1}gina de pre\u{e7}os",
            "Put my commits in the changelog",
            "Suba os meus commits",
            "Publish my commits on a new branch",
            "Publique os meus commits no GitHub",
            "Deploy commit 3f2a9c1",
            // Nobody asked.
            "Don't publish my commits",
            "I published my commits",
            "My commits are ready",
            "",
        ] {
            assert!(!is_asked(text), "{text}");
        }
    }

    #[test]
    fn a_name_alone_answers_which_project_it_is() {
        let names = ["site-loja".to_owned(), "loja-api".to_owned()];
        for text in [
            "site-loja",
            "O site-loja, por favor.",
            "The loja-api project",
            "do site-loja",
        ] {
            assert!(is_only_a_name(text, &names), "{text}");
        }
        for text in ["site", "site-loja?", "Delete site-loja", "please", ""] {
            assert!(!is_only_a_name(text, &names), "{text}");
        }
    }
}
