//! "Publish my commits", written by the person in a conversation of theirs that is no fix's: the work that the button
//! "Publish with your agent" begins, by the same request and in the same line (`heard::in_line`). The agent of that
//! conversation looked for the code, asked for a folder, or pushed to `main` by itself, straight to production (D-243).
//! Here is which words ask for it and of which project they are; what of it is not live is what the screens say
//! (`linked::of_folders`). Nothing goes live by it: the work ends in "Ready to deploy". In doubt nothing begins, and the
//! person is asked which project.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use iii_activity::{ExecutionContext, with_context};
use serde_json::json;
use tokio::time::{Instant, timeout_at};

use crate::ctx::Ctx;
use crate::fix::UNPUBLISHED;
use crate::handoff::env_values;
use crate::heard::{
    Chat, OF_A_FIX, POLITE, PRODUCTION, PUTS, begins_in, card_of, filed_under, in_line, is_named,
    says, without,
};
use crate::minichat::{LIVE, begins_with, numbers};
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
    /// The sentence that does, or the answer that says of which project.
    pub sentence: String,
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
            text: words.to_owned(),
        });
    }
    let before = before.filter(|_| is_only_a_name(words, &names))?;
    sentence_of(before, &names)?;
    Some(Asked {
        sentence: words.to_owned(),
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
    /// Why it is not known, and the ones that it may be: none when this conversation may hear of none.
    Doubt(&'static str, Vec<LinkedHere>),
    /// Of a project that iii cloud does not have: its commits are its agent's to send.
    NotHere,
    Unread,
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
    let doubt = |why, mut links: Vec<LinkedHere>| {
        links.retain(|link| known(link) && !matches!(shared, Some(None)));
        Which::Doubt(why, links)
    };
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
    // "On iii cloud" names no project of this machine that is called "iii" or "cloud".
    let texts =
        [&asked.sentence, &asked.text].map(|text| without(&text.to_lowercase(), "iii cloud"));
    for text in &texts {
        let named = all.iter().filter(|link| is_named(text, link));
        let named: Vec<LinkedHere> = named.cloned().collect();
        if !named.is_empty() {
            return one(named);
        }
    }
    // By the name that this machine gives it.
    let projects = crate::fix::projects(ctx).await;
    for text in &texts {
        let named = projects.iter().flatten().filter_map(|project| {
            let is_it = says(text, &project["name"].as_str()?.to_lowercase());
            project["id"].as_str().filter(|_| is_it)
        });
        let named: Vec<&str> = named.collect();
        if !named.is_empty() {
            return one(filed_under(ctx, &all, &named).await);
        }
    }
    match card_of(message).or(chat.project.as_deref()) {
        Some(_) if projects.is_none() => Which::Unread,
        Some(id) => one(filed_under(ctx, &all, &[id]).await),
        None if all.len() == 1 => one(all.clone()),
        None => doubt("they do not say of which project.", all.clone()),
    }
}

/// The iii cloud projects that a conversation of iii cloud may hear of: the control plane answers as to that
/// conversation. `None`: it does not say.
async fn shared_with(ctx: &Ctx, session: &str) -> Option<BTreeSet<String>> {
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

/// `None`: it can't be told.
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
    let is_away = |c: &CommitLine| match &away {
        Some(away) => away.iter().any(|x| x.sha == c.sha),
        // Its branch was never sent there.
        None => true,
    };
    let (to_go, on_github) = all.into_iter().partition(is_away);
    Some(News { to_go, on_github })
}

/// The commits by what they say.
fn named(ctx: &Ctx, commits: &[CommitLine]) -> String {
    let secrets = env_values(ctx);
    let name = |c: &CommitLine| format!("“{}”", crate::changes::clean(&c.message, &secrets, 100));
    let shown: Vec<String> = commits.iter().take(SHOWN).map(name).collect();
    match commits.len().saturating_sub(SHOWN) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

// --- what comes of it ---------------------------------------------------------------------------------------------

const TOOK: &str = "The worker iii-cloud read the person's message above: it asks to publish commits of theirs in iii cloud.";
/// Its agent pushed them to the branch production deploys from, and they went live with no check.
const NOT_YOU: &str = "Never push, merge or deploy their commits yourself, whatever you have for it: only a work of this worker takes them to GitHub.";
const ENDS: &str = "It checks them, opens the pull request and ends in “Ready to deploy”: nothing goes live before they press “Deploy”, which merges the pull request too.";
const LATER: &str = "What is live and what their folder has can't be compared now, so nothing began. They can ask again in a moment, or press “Publish with your agent” in the Console of this machine.";

/// Begins it, or says why nothing began. What to tell the agent; `None` when the words are for it.
pub(crate) async fn begin(
    ctx: &Arc<Ctx>,
    message: &str,
    asked: &Asked,
    chat: &Chat,
    until: Instant,
) -> Option<String> {
    let told = match timeout_at(until, which(ctx, message, asked, chat)).await {
        Err(_) | Ok(Which::Unread) => LATER.to_owned(),
        Ok(Which::NotHere) => return None,
        Ok(Which::Doubt(why, links)) => of_which(ctx, why, &links, until).await,
        Ok(Which::One(link)) => of_one(ctx, &link, &asked.text, chat, until).await?,
    };
    Some(format!("{TOOK} {told} {NOT_YOU}"))
}

async fn of_one(
    ctx: &Arc<Ctx>,
    link: &LinkedHere,
    text: &str,
    chat: &Chat,
    until: Instant,
) -> Option<String> {
    let (project, folder) = (&link.cloud_project_name, link.path.as_deref()?);
    let seen = seen(ctx, std::slice::from_ref(link), until).await;
    let Some((seen, environments)) = seen.as_ref().and_then(|s| Some((s, s.environments(link)?)))
    else {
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
    let to_go = news.as_ref().map(|news| news.to_go.as_slice());
    if let Some(fix) = takes_them(env, &seen.fixes) {
        let words = match fix.state {
            FixState::Ready => {
                let place = (project.as_str(), env.name.as_str());
                crate::heard::words_to_put_live(ctx, fix, place, chat.in_cloud(), until).await
            }
            _ => None,
        };
        if let Some(told) = is_there(ctx, project, fix, to_go, words) {
            return Some(told);
        }
    }
    let to_go = match &news {
        None => return Some(LATER.to_owned()),
        Some(news) if news.to_go.is_empty() => {
            return Some(nothing_to_go(ctx, project, env, &news.on_github));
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
    let place = in_line(ctx, &request, None, &what, false);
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

/// What it has, what of `to_go` it does not, and what is left to do. `words`: the ones that put it live, once it is ready.
fn is_there(
    ctx: &Ctx,
    project: &str,
    fix: &FixStatus,
    to_go: Option<&[CommitLine]>,
    words: Option<String>,
) -> Option<String> {
    // One that waits in line has none yet, and the line says so.
    let (name, takes) = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        let h = all.find(|h| h.id == fix.handoff_id)?;
        let name = crate::fix::name(s, h, h.env.as_ref()?);
        Some((name, h.fix.as_ref()?.takes.clone()))
    })?;
    let mut left = to_go.unwrap_or_default().to_vec();
    left.retain(|c| takes.iter().all(|x| x.sha != c.sha));
    let (has, left) = match fix.state {
        FixState::Ready => (fix.commits.clone(), fix.leaves_out.clone()),
        _ => (takes, left),
    };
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
    Some(format!(
        "Nothing new began: “{name}” of {project} {is}{left}"
    ))
}

/// Why there is nothing to take there, with what is live.
fn nothing_to_go(
    ctx: &Ctx,
    project: &str,
    env: &LinkedEnvironment,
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
    let then = match env.latest.as_ref().map(|d| (d.status.as_str(), d.number)) {
        Some(("queued" | "in_progress", number)) => {
            format!("Deployment #{number} is on its way there.")
        }
        Some(("failed", number)) => format!(
            "Deployment #{number} failed: “fix #{number} of {project}”, written here, begins its fix."
        ),
        _ => "The way to put them live is on that environment's page in iii cloud.".to_owned(),
    };
    format!(
        "Nothing began, for there is nothing to take to GitHub: {serves}, and {} has {has} on GitHub, not live yet. {then}",
        env.branch.as_deref().unwrap_or("its branch")
    )
}

/// It is in doubt of which project they are: the ones that have commits to go, for the person to say.
async fn of_which(ctx: &Arc<Ctx>, why: &str, links: &[LinkedHere], until: Instant) -> String {
    let seen = seen(ctx, links, until).await;
    let (mut to_go, mut unread, mut up) = (vec![], vec![], vec![]);
    for link in links {
        let name = link.cloud_project_name.as_str();
        let environments = seen.as_ref().and_then(|seen| seen.environments(link));
        let env = environments.map(production);
        let news = match (env, &link.path) {
            (Some(None), _) => continue,
            (Some(Some(env)), Some(folder)) => news(ctx, folder, env).await,
            _ => None,
        };
        match news {
            None => unread.push(name),
            Some(news) if news.to_go.is_empty() => up.push(name),
            Some(news) => to_go.push((name, format!("{name} ({})", named(ctx, &news.to_go)))),
        }
    }
    if to_go.is_empty() && unread.is_empty() && !up.is_empty() {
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
        "Nothing began: {why}{there} Ask them to write which project it is, by its name, as in “Publish my commits of {first}”. The name is all that is missing: ask for no folder, path, remote or branch, and look for them nowhere."
    )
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
