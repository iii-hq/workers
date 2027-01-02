use std::path::PathBuf;

use serde_json::json;

use super::*;
use crate::cli::worker::tests_support::{notices, record_calls, worker};

const UUID: &str = "0b1c2d3e-0000-4000-8000-000000000000";

#[tokio::test]
async fn a_turn_names_the_folder() {
    let mut s = Sess::new("c1", "/w/shop");
    let mut named = |cwd: Value, delegated: bool| {
        s.delegated = delegated;
        from_turn(&mut s, &json!({ "cwd": cwd, "follow_folder": true }));
        s.goes_to.clone()
    };
    let there = Some("/w/shop.fix".to_string());
    assert_eq!(named(json!("/w/shop"), false), None);
    assert_eq!(named(json!("/w/shop.fix"), false), there);
    // Said by nobody: what was named before stands.
    for unsaid in [Value::Null, json!(""), json!("shop")] {
        assert_eq!(named(unsaid, false), there);
    }
    // Back before it went.
    assert_eq!(named(json!("/w/shop/"), false), None);
    assert_eq!(named(json!("/w/shop.fix"), true), None);
}

// Prevents: the folder picked last that is forgotten while the conversation is
// being taken to one: it is still in the first, and may never get to the second.
#[tokio::test]
async fn what_is_named_on_the_way_is_kept() {
    let mut s = Sess::new("c1", "/w/shop");
    s.going_to = Some("/w/shop.fix".into());
    let mut named = |cwd: &str| {
        from_turn(&mut s, &json!({ "cwd": cwd, "follow_folder": true }));
        s.goes_to.clone()
    };
    assert_eq!(named("/w/shop"), Some("/w/shop".into()));
    assert_eq!(named("/w/shop.fix"), Some("/w/shop.fix".into()));
}

// Prevents: a conversation taken to a folder that a newer turn just took back,
// where that turn's message would then be worked on.
#[tokio::test]
async fn it_sets_out_only_for_the_folder_still_named() {
    let to = "/w/shop.fix";
    let mut s = Sess::new("c1", "/w/shop");
    s.turn = Some(crate::cli::sess::Turn::new("t1", 0));
    let name = |s: &mut Sess, cwd: &str| {
        from_turn(s, &json!({ "cwd": cwd, "follow_folder": true }));
    };
    // The newer turn came first: it stays.
    name(&mut s, to);
    name(&mut s, "/w/shop");
    assert!(!sets_out(&mut s, to, Some("t1")));
    assert_eq!(s.going_to, None);
    // Not for a turn that was replaced or stopped, whatever is named.
    name(&mut s, to);
    assert!(!sets_out(&mut s, to, Some("t0")));
    s.turn.as_mut().unwrap().stopping = true;
    assert!(!sets_out(&mut s, to, Some("t1")));
    assert_eq!(s.going_to, None);
    s.turn.as_mut().unwrap().stopping = false;
    // It came after: what it named is kept, and is next.
    assert!(sets_out(&mut s, to, Some("t1")));
    assert_eq!(s.going_to.as_deref(), Some(to));
    name(&mut s, "/w/shop");
    assert_eq!(s.goes_to.as_deref(), Some("/w/shop"));
}

// Prevents: a Claude Code that starts in the old folder again, with what its last
// start there recorded, because the first start in the new one didn't come about.
#[tokio::test]
async fn what_the_last_start_recorded_is_not_for_the_new_folder() {
    let yard = Yard::new();
    yard.turn(1, "shop", "first").await;
    let launch = |yard: &Yard| {
        yard.w
            .with("c1", |s| s.launch.as_ref().unwrap().forgotten())
    };
    assert_eq!(launch(&yard), Some(false));
    // As if the daemon had kept it: nothing is forgotten there.
    let to = yard.at("shop.fix").to_string_lossy().into_owned();
    yard.w.with("c1", |s| {
        s.bg = None;
        s.goes_to = Some(to.clone());
    });
    yard.w.goes_to("c1", &to, None).await.unwrap();
    assert_eq!(launch(&yard), Some(true));
    let now = yard.w.with("c1", |s| {
        (s.cwd.clone(), s.going_to.clone(), s.goes_to.clone())
    });
    assert_eq!(now, Some((to, None, None)));
}

// Prevents: a folder that another chat's agent named, which an older harness
// hands on as it came.
#[tokio::test]
async fn it_stays_where_the_harness_does_not_say_that_the_folder_is_its_own() {
    let mut s = Sess::new("c1", "/w/shop");
    for says in [json!({}), json!({ "follow_folder": false })] {
        let mut turn = json!({ "cwd": "/w/elsewhere" });
        turn.as_object_mut()
            .unwrap()
            .extend(says.as_object().unwrap().clone());
        from_turn(&mut s, &turn);
        assert_eq!(s.goes_to, None);
    }
}

/// A process another test forks meanwhile may hold the file open for writing a
/// moment, and a call then fails without having run.
fn wait_until_it_runs(bin: &Path) {
    let runs = || std::process::Command::new(bin).status().is_ok();
    for _ in 0..100 {
        if runs() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the fake {} never ran", bin.display());
}

struct Yard {
    dir: tempfile::TempDir,
    w: Arc<Worker>,
}

impl Yard {
    /// A worker whose `claude` runs one background session: `--bg` starts it in
    /// the folder it is called in and writes its transcript there, `stop` ends it
    /// and `rm` forgets it. `calls` has what was called.
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let script = format!(
            r#"PATH=/usr/bin:/bin
R='{root}'; C="$R/claude-config"; U={UUID}
[ -n "$1" ] || exit 0
row() {{ printf '[{{"id":"fake1234","kind":"background","sessionId":"%s","cwd":"%s",%s}}]' $U "$(cat "$R/cwd")" "$1"; }}
case "$1" in
  --bg) if grep -qxs "$(pwd)" "$R/untrusted"; then echo 'Workspace not trusted'; exit 1; fi
    echo "start in $(pwd): $*" >> "$R/calls"; pwd > "$R/cwd"; touch "$R/runs" "$R/known"
    mkdir -p "$C/jobs/fake1234"; printf '{{"cwd":"%s"}}' "$(pwd)" > "$C/jobs/fake1234/state.json"
    P="$C/projects/$(pwd -P | sed 's/[^a-zA-Z0-9]/-/g')"; mkdir -p "$P"; [ -e "$P/$U.jsonl" ] || echo '{{"new":1}}' > "$P/$U.jsonl"
    echo 'backgrounded · fake1234' ;;
  agents) if [ -e "$R/runs" ]; then [ -e "$R/busy" ] && I=busy || I=idle; row "\"pid\":7,\"status\":\"$I\""
    elif [ -e "$R/known" ] && [ "$3" = --all ]; then row '"state":"stopped"'; else echo '[]'; fi ;;
  stop) echo stop >> "$R/calls"; rm "$R/runs" ;;
  rm) echo rm >> "$R/calls"; rm "$R/known" ;;
  attach) stty raw -echo 2>/dev/null; printf '\033[?2004h\342\235\257 \r\n? for shortcuts\r\n'; exec cat >> "$R/typed" ;;
esac
"#,
            root = root.display()
        );
        std::fs::write(root.join("claude.sh"), script).unwrap();
        let bin = root.join("claude");
        std::fs::write(&bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_it_runs(&bin);
        for folder in ["shop", "shop.fix"] {
            std::fs::create_dir(root.join(folder)).unwrap();
        }
        let w = worker(&root);
        record_calls(&w);
        Self { dir, w }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    fn read(&self, name: &str) -> String {
        let bytes = std::fs::read(self.at(name)).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn calls(&self) -> Vec<String> {
        let calls = self.read("calls");
        let short = |call: &str| call.split(':').next().unwrap_or_default().to_string();
        calls.lines().map(short).collect()
    }

    /// The transcript of the session in a folder.
    fn transcript(&self, folder: &str) -> PathBuf {
        let slug = slug_for(&self.at(folder).to_string_lossy());
        self.at("claude-config/projects")
            .join(slug)
            .join(format!("{UUID}.jsonl"))
    }

    /// Sends `text` in `folder`.
    async fn send(&self, n: usize, folder: &str, text: &str) {
        let turn = json!({
            "session_id": "c1", "turn_id": format!("t{n}"), "harness": "claude-code",
            "cwd": self.at(folder).to_string_lossy(), "follow_folder": true,
            "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
            "user_entry_id": format!("e{n}"),
        });
        assert_eq!(self.w.on_turn(turn).await, json!({ "accepted": true }));
    }

    /// Sends it, and waits until Claude Code has it.
    async fn turn(&self, n: usize, folder: &str, text: &str) {
        self.send(n, folder, text).await;
        self.eventually(text, || self.read("typed").contains(text))
            .await;
    }

    async fn eventually(&self, what: &str, done: impl Fn() -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done() {
            assert!(
                std::time::Instant::now() < until,
                "{what} never came: {:?}, {:?}",
                self.calls(),
                notices(&self.w)
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
}

// Prevents: a chat that shows its new worktree while Claude Code works on in the
// old folder, or that starts there without what was said before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_turn_goes_on_in_the_chats_new_folder() {
    let yard = Yard::new();
    let started = |folder: &str| format!("start in {}", yard.at(folder).display());
    yard.turn(1, "shop", "first").await;
    assert_eq!(yard.calls(), [started("shop")]);
    std::fs::write(yard.transcript("shop"), "{\"said\":1}\n").unwrap();
    let beside = yard.transcript("shop").with_extension("").join("subagents");
    std::fs::create_dir_all(&beside).unwrap();
    std::fs::write(beside.join("agent-1.jsonl"), "{}\n").unwrap();

    yard.turn(2, "shop.fix", "second").await;
    let went = [
        started("shop"),
        "stop".into(),
        "rm".into(),
        started("shop.fix"),
    ];
    assert_eq!(yard.calls(), went);
    assert!(yard.read("calls").contains(&format!("--resume {UUID}")));
    let there = yard.transcript("shop.fix");
    assert_eq!(std::fs::read_to_string(&there).unwrap(), "{\"said\":1}\n");
    assert!(
        there
            .with_extension("")
            .join("subagents/agent-1.jsonl")
            .exists()
    );
    assert_eq!(yard.w.jsonl_path("c1"), Some(there));
    let now = yard.at("shop.fix").to_string_lossy().into_owned();
    assert!(notices(&yard.w).iter().any(|said| said.contains(&now)));
    let folders = yard.w.with("c1", |s| (s.cwd.clone(), s.goes_to.clone()));
    assert_eq!(folders, Some((now, None)));

    // And stays there.
    yard.turn(3, "shop.fix", "third").await;
    assert_eq!(yard.calls(), went);
}

// Prevents: a chat that only hears "No conversation found" from its first message in a
// folder behind a link on: Claude Code looks for the transcript where the link leads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn behind_a_link_the_transcript_is_where_claude_code_looks() {
    let yard = Yard::new();
    std::os::unix::fs::symlink(yard.at("shop.fix"), yard.at("linked")).unwrap();
    yard.turn(1, "shop", "first").await;
    std::fs::write(yard.transcript("shop"), "{\"said\":1}\n").unwrap();

    yard.turn(2, "linked", "second").await;
    let there = yard.transcript("shop.fix");
    assert_eq!(std::fs::read_to_string(&there).unwrap(), "{\"said\":1}\n");
    assert!(!yard.transcript("linked").exists());
    assert_eq!(yard.w.jsonl_path("c1"), Some(there));
    let folders = yard.w.with("c1", |s| (s.cwd.clone(), s.goes_to.clone()));
    let real = yard.at("shop.fix").to_string_lossy().into_owned();
    assert_eq!(folders, Some((real, None)));

    // The next turn names the link again: it is there already.
    let calls = yard.calls();
    yard.turn(3, "linked", "third").await;
    assert_eq!(yard.calls(), calls);
}

// Prevents: a transcript in a folder that Claude Code calls something else.
#[test]
fn a_project_folder_is_named_as_claude_code_names_it() {
    assert_eq!(slug_for("/w/shop.fix_2"), "-w-shop-fix-2");
    assert_eq!(slug_for("/w/café 🦊"), "-w-caf----");
}

// Prevents: a Claude Code that is ended for a folder it cannot start in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_ends_for_a_folder_that_is_not_there() {
    let yard = Yard::new();
    yard.turn(1, "shop", "first").await;
    std::fs::remove_dir(yard.at("shop.fix")).unwrap();
    let to = yard.at("shop.fix").to_string_lossy().into_owned();
    yard.w.with("c1", |s| s.goes_to = Some(to.clone()));
    let failed = yard.w.ensure_claude("c1", &Default::default()).await;
    let crate::cli::turns::EnsureError::Failed(why) = failed.err().unwrap() else {
        panic!("another error");
    };
    assert_eq!(Some(why), no_way(&to));
    assert_eq!(yard.calls().len(), 1);
}

// Prevents: a session that goes on in two folders at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_still_runs_goes_nowhere() {
    let yard = Yard::new();
    yard.turn(1, "shop", "first").await;
    let to = yard.at("shop.fix").to_string_lossy().into_owned();
    yard.w.with("c1", |s| s.goes_to = Some(to.clone()));
    let refused = yard.w.goes_to("c1", &to, None).await.unwrap_err();
    assert!(refused.contains("still runs"), "{refused}");
    assert!(!yard.transcript("shop.fix").exists());
    let cwd = yard.w.with("c1", |s| s.cwd.clone());
    assert_eq!(cwd.as_deref(), yard.at("shop").to_str());
    // The next turn tries again.
    let still = yard
        .w
        .with("c1", |s| (s.going_to.clone(), s.goes_to.clone()));
    assert_eq!(still, Some((None, Some(to))));
}

// Prevents: a Claude Code that is ended for a folder whose transcripts it would look
// for under a shortened name.
#[test]
fn a_path_too_long_for_the_transcript_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let of_length = |length: usize| {
        let name = "a".repeat(length - root.to_string_lossy().len() - 1);
        let folder = root.join(name);
        std::fs::create_dir(&folder).unwrap();
        folder
    };
    assert_eq!(no_way(&of_length(200).to_string_lossy()), None);
    let long = of_length(201);
    // Where a link leads counts, not how short the link is.
    let link = root.join("link");
    std::os::unix::fs::symlink(&long, &link).unwrap();
    for folder in [long, link] {
        let why = no_way(&folder.to_string_lossy()).unwrap();
        assert!(why.contains("too long"), "{why}");
    }
}

// Prevents: Claude Code at work in a folder nobody trusted yet, because the chat
// had started in one that was trusted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_folders_trust_is_asked_before_anything_starts_there() {
    let yard = Yard::new();
    yard.turn(1, "shop", "first").await;
    let new = yard.at("shop.fix").to_string_lossy().into_owned();
    std::fs::write(yard.at("untrusted"), format!("{new}\n")).unwrap();

    yard.send(2, "shop.fix", "second").await;
    let asked = || {
        let calls = crate::cli::worker::tests_support::calls(&yard.w);
        calls.into_iter().any(|(_, payload)| {
            let said = payload.to_string();
            said.contains(crate::cli::cards::TRUST_PREFIX) && said.contains(&new)
        })
    };
    yard.eventually("the question", asked).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!yard.read("typed").contains("second"));
    assert_eq!(yard.calls()[1..], ["stop", "rm"]);
}

// Prevents: a chat that says nothing while its message goes to the old folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claude_code_at_work_is_left_there_and_the_chat_says_so() {
    let yard = Yard::new();
    yard.turn(1, "shop", "first").await;
    std::fs::write(yard.at("busy"), "").unwrap();
    yard.turn(2, "shop.fix", "second").await;
    yard.turn(3, "shop.fix", "third").await;
    assert_eq!(yard.calls().len(), 1);
    let said = notices(&yard.w);
    let later = said.iter().filter(|said| said.contains("still at work in"));
    assert_eq!(later.count(), 1, "{said:?}");
    std::fs::remove_file(yard.at("busy")).unwrap();
    yard.turn(4, "shop.fix", "fourth").await;
    let now = format!("start in {}", yard.at("shop.fix").display());
    assert_eq!(yard.calls().last(), Some(&now));
}
