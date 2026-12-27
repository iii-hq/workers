//! `iii-cloud::handoff::changes` and `iii-cloud::handoff::file`: what an agent's copy has, before it is a version.

mod support;

use std::path::{Path, PathBuf};

use iii_cloud::copy::*;
use iii_cloud::error::Res;
use iii_cloud::version::{FileState, VersionFileTexts};
use support::keys;
use support::live::*;
use support::repo::git;

/// A live fix at work, and its copy of courier.
struct Work {
    s: Setup,
    id: String,
    ws: PathBuf,
}

async fn work() -> Work {
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let ws = PathBuf::from(s.handoff(&id).workspace_path);
    Work { s, id, ws }
}

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

impl Work {
    fn commit(&self, message: &str) -> String {
        let who = ["-c", "user.name=Leo", "-c", "user.email=leo@example.test"];
        git(&self.ws, &["add", "-A", "-f"]);
        let args = [&who[..], &["commit", "-qm", message]].concat();
        git(&self.ws, &args);
        git(&self.ws, &["rev-parse", "HEAD"])
    }
    async fn changes(&self) -> Res<HandoffChanges> {
        let handoff_id = self.id.clone();
        as_person(Box::pin(changes(
            &self.s.h.ctx,
            HandoffChangesRequest {
                handoff_id,
                unasked: None,
            },
        )))
        .await
    }
    async fn file(&self, path: &str) -> Res<VersionFileTexts> {
        let request = HandoffFileRequest {
            handoff_id: self.id.clone(),
            path: path.into(),
        };
        as_person(Box::pin(file(&self.s.h.ctx, request))).await
    }
}

/// A private key is hidden however it is written, as the copy was when the agent began and as it is now.
#[tokio::test]
async fn an_agent_reads_no_private_key_however_it_is_written() {
    let w = work().await;
    let ways = keys::ways();
    for (n, (_, path, text)) in ways.iter().enumerate() {
        write(&w.ws, &format!("k{n}/{path}"), text);
    }
    let first = w.commit("keys");
    w.s.h.ctx.store.update(|s| {
        s.handoffs[0].live.base = Some(first.clone());
    });
    for (n, (_, path, text)) in ways.iter().enumerate() {
        write(&w.ws, &format!("k{n}/{path}"), &format!("{text}\nmore\n"));
    }
    w.commit("more");
    let chat = w.s.handoff(&w.id).live.chat.unwrap();
    let mut wrong = String::new();
    for (n, (name, path, _)) in ways.iter().enumerate() {
        let request = HandoffFileRequest {
            handoff_id: w.id.clone(),
            path: format!("k{n}/{path}"),
        };
        let read = Box::pin(file(&w.s.h.ctx, request));
        let told = as_agent(&chat, read).await.unwrap();
        for side in [told.from, told.to] {
            assert_eq!(side.state, FileState::Text, "{name}");
            assert!(side.hidden > 0, "{name}: {side:?}");
            let text = side.text.unwrap();
            if keys::shown(&text).is_some() || keys::coded_shown(&text) {
                wrong += &format!("── {name}:\n{text}\n");
            }
        }
    }
    assert!(ways.len() > 50 && wrong.is_empty(), "{wrong}");
}

#[tokio::test]
async fn what_the_agent_changed_before_it_is_a_version() {
    let w = work().await;
    let none = w.changes().await.unwrap();
    assert_eq!((none.commits.len(), none.files.len()), (0, 0));
    assert_eq!(
        (none.base.clone(), none.uncommitted),
        (none.commit, Some(0))
    );
    assert_eq!(none.base, w.s.v2);

    let compose = "containers:\n  orders:\n    worker: path://./orders\n    scale: 2\n";
    write(&w.ws, "worker-compose.yaml", compose);
    write(&w.ws, "orders.js", "pool(10)\nretry(3)\n");
    let commit = w.commit("A pool of 10");
    // It is still at these.
    write(&w.ws, "orders.js", "pool(12)\n");
    write(&w.ws, "notes/a b.txt", "later\n");
    let told = w.changes().await.unwrap();
    assert_eq!(told.handoff_id, w.id);
    assert_eq!(told.branch, w.s.handoff(&w.id).branch);
    assert_eq!((&told.base, &told.commit), (&w.s.v2, &commit));
    let titles: Vec<&str> = told.commits.iter().map(|c| c.message.as_str()).collect();
    assert_eq!(titles, ["A pool of 10"]);
    assert_eq!(told.undone, []);
    let paths: Vec<&str> = told.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["orders.js", "worker-compose.yaml"]);
    assert!(told.compose.is_some());
    assert_eq!(told.uncommitted, Some(2));
    assert!(!told.cut);

    // A file of it is as it was committed.
    let one = w.file("orders.js").await.unwrap();
    assert_eq!(one.to.text.as_deref(), Some("pool(10)\nretry(3)\n"));
    assert!(one.from.text.is_some_and(|t| t != "pool(10)\nretry(3)\n"));

    // It took back what it started from: that is told too.
    git(&w.ws, &["reset", "-q", "--hard", &w.s.v1]);
    let told = w.changes().await.unwrap();
    assert_eq!((told.commits.len(), told.undone.len()), (0, 1));
    assert_eq!(told.undone[0].sha, w.s.v2);
    let e = w.file("../.env").await.unwrap_err();
    assert_eq!(e.code, "INVALID_REQUEST");
}

/// A long `.env` of the copy, that isn't all text, hides its values from an agent like any other.
#[tokio::test]
async fn a_long_env_file_of_the_copy_is_read_too() {
    let w = work().await;
    let own = "tide-lamp-9431-orbit";
    let mut long = b"# \xff\n".repeat(1_200_000);
    long.extend(format!("ORDERS_PASSWORD={own}\n").bytes());
    std::fs::write(w.ws.join(".env"), long).unwrap();
    let secrets = iii_cloud::home::secrets(&w.s.h.ctx, std::slice::from_ref(&w.ws));
    assert!(secrets.iter().any(|v| v == own));
}

/// An agent can put a pipe or a device in place of its copy's `.env`: nothing waits for it nor reads it to its end, and
/// what is told says that a value may not be hidden.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_env_file_that_is_no_plain_file_holds_nothing_up() {
    for endless in [false, true] {
        let w = work().await;
        let file = w.ws.join(".env");
        let _ = std::fs::remove_file(&file);
        if endless {
            std::os::unix::fs::symlink("/dev/zero", &file).unwrap();
        } else {
            let made = std::process::Command::new("mkfifo").arg(&file).status();
            assert!(made.unwrap().success());
        }
        let (done, wait) = std::sync::mpsc::channel();
        let ctx = w.s.h.ctx.clone();
        let dirs = [w.ws.clone()];
        // What a hand-off that starts there takes out of its texts, and what every other text is told without.
        std::thread::spawn(move || {
            let all = [
                iii_cloud::home::secrets(&ctx, &dirs),
                iii_cloud::handoff::env_values(&ctx),
            ];
            done.send(all).unwrap();
        });
        let wait = move || wait.recv_timeout(std::time::Duration::from_secs(300));
        let told = tokio::task::spawn_blocking(wait).await.unwrap();
        assert!(told.is_ok(), "it waits for it: {endless}");
        let told = w.changes().await.unwrap();
        assert!(told.unhidden.is_some_and(|w| w.contains(".env")));
        assert!(w.file("orders.js").await.unwrap().unhidden.is_some());
    }
}

/// The agent's page reads its change by itself, each minute while it works: no pipe is opened for that.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_page_that_reads_the_change_by_itself_opens_no_pipe() {
    let w = work().await;
    let pipe = support::pipe::Pipe::giving(&w.ws.join(".env"), "PAY_KEY=tide-lamp-9431\n");
    let read = || {
        let request = HandoffChangesRequest {
            handoff_id: w.id.clone(),
            unasked: Some(true),
        };
        as_person(Box::pin(changes(&w.s.h.ctx, request)))
    };
    let unhidden = read().await.unwrap().unhidden;
    assert!(unhidden.is_some_and(|w| w.starts_with("`.env` wasn't opened, ")));
    assert_eq!(pipe.asked(), 0);
    // Somebody asked, and the page has it from now on.
    assert_eq!(w.changes().await.unwrap().unhidden, None);
    assert_eq!(read().await.unwrap().unhidden, None);
    assert_eq!(pipe.asked(), 1);
}

/// H13's rule for a version holds for a copy: by its name a secret file stays closed, and in any other a secret is
/// hidden, also one that only the copy's own `.env` tells is one.
#[tokio::test]
async fn a_secret_in_the_copy_is_hidden_wherever_it_stands() {
    let w = work().await;
    let own = "tide-lamp-9431-orbit";
    write(&w.ws, ".env", &format!("ORDERS_PASSWORD={own}\n"));
    let text =
        format!("const pay = [\"{SECRET}\"]\nconst own = [\"{own}\"]\nconst city = [\"Natal\"]\n");
    write(&w.ws, "orders.js", &text);
    write(&w.ws, "courier.pem", &format!("{own}\n"));
    w.commit(&format!("Use {own} and {SECRET}"));
    let one = w.file("orders.js").await.unwrap();
    assert_eq!(
        (one.to.text.as_deref(), one.to.hidden),
        (
            Some(
                "const pay = [\"[redacted]\"]\nconst own = [\"[redacted]\"]\nconst city = [\"Natal\"]\n"
            ),
            2
        )
    );
    for path in [".env", "courier.pem"] {
        let closed = w.file(path).await.unwrap();
        assert_eq!(
            (closed.to.state, closed.to.text),
            (FileState::Secret, None),
            "{path}"
        );
    }
    let told = serde_json::to_string(&w.changes().await.unwrap()).unwrap();
    assert!(!told.contains(own) && !told.contains(SECRET), "{told}");
    assert!(told.contains("courier.pem"), "it is named: {told}");
}

#[tokio::test]
async fn a_copy_that_is_gone_or_of_another_says_so() {
    let w = work().await;
    write(&w.ws, "orders.js", "pool(10)\n");
    let commit = w.commit("A pool of 10");
    // Another took the folder: what this one committed is told, and nothing of the other's.
    git(&w.ws, &["switch", "-qc", "iii-cloud/other"]);
    write(&w.ws, "orders.js", "of another\n");
    write(&w.ws, "other.js", "x\n");
    w.commit("Of another");
    let told = w.changes().await.unwrap();
    assert_eq!((told.commit, told.commits.len()), (commit, 1));
    assert_eq!(told.uncommitted, None);
    let one = w.file("orders.js").await.unwrap();
    assert_eq!(one.to.text.as_deref(), Some("pool(10)\n"));

    w.s.h.ctx.store.update(|st| {
        st.handoffs[0].workspace_path = w.s.root.path().join("gone").to_string_lossy().into();
    });
    assert_eq!(w.changes().await.unwrap_err().code, "NO_COPY");
    assert_eq!(w.file("orders.js").await.unwrap_err().code, "NO_COPY");
    let handoff_id = "00000000-0000-4000-8000-000000000000".to_string();
    let e = as_person(changes(
        &w.s.h.ctx,
        HandoffChangesRequest {
            handoff_id,
            unasked: None,
        },
    ))
    .await
    .unwrap_err();
    assert_eq!(e.code, "INVALID_REQUEST");
}

/// An agent reads its own copy and no other, and hears the same of another's and of one that is not there. (An
/// attacker's test, turned round: this read the other's file.)
#[tokio::test]
async fn an_agent_reads_no_copy_but_its_own() {
    let w = work().await;
    let other = iii_cloud::types::HandoffRequest {
        environment_id: Some(STAGING.into()),
        ..fix()
    };
    let other = w.s.start(other).await.id;
    let ws = PathBuf::from(w.s.handoff(&other).workspace_path);
    write(&ws, "orders.js", "margin(0.42)\n");
    let ctx = &w.s.h.ctx;
    let read = async |id: &str| {
        let handoff_id = id.to_string();
        let told = Box::pin(changes(
            ctx,
            HandoffChangesRequest {
                handoff_id,
                unasked: None,
            },
        ))
        .await;
        let paths = ["orders.js", ".env"].map(|path| HandoffFileRequest {
            handoff_id: id.into(),
            path: path.into(),
        });
        let [one, closed] = paths.map(|request| Box::pin(file(ctx, request)));
        [
            told.map(|c| c.handoff_id),
            one.await.map(|f| f.path),
            closed.await.map(|f| f.path),
        ]
    };
    let refused =
        |all: [Res<String>; 3]| all.map(|r| r.map_err(|e| (e.code, e.message)).unwrap_err());
    let chat = |id: &str| w.s.handoff(id).live.chat.unwrap();
    let mine = as_agent(&chat(&w.id), read(&w.id)).await;
    assert!(mine.iter().all(Result::is_ok), "{mine:?}");

    let none = "00000000-0000-4000-8000-000000000000";
    let not_there = refused(as_agent(&chat(&w.id), read(none)).await);
    assert!(not_there.iter().all(|(code, _)| code == "NOT_YOUR_HANDOFF"));
    for id in [&other, &other[..8], &none[..8]] {
        let told = refused(as_agent(&chat(&w.id), read(id)).await);
        assert_eq!(told, not_there, "{id}");
    }
    // What says neither which chat it is from, nor that it is a screen.
    for name in ["queue", "mcp-server", "anas-laptop:4242", "orders"] {
        let told = refused(as_caller(name, read(&w.id)).await);
        assert!(
            told.iter().all(|(code, _)| code == "NOT_YOUR_HANDOFF"),
            "{name}: {told:?}"
        );
    }

    // The person reads both, as long as they are of a team of theirs.
    for id in [&w.id, &other] {
        let told = as_person(read(id)).await;
        assert!(told.iter().all(Result::is_ok), "{told:?}");
    }
    // A screen's name is not enough: this one is called by others.
    w.s.hosts(&["orders::create"]);
    let told = refused(as_person(read(&w.id)).await);
    assert!(
        told.iter().all(|(code, _)| code == "NOT_YOUR_HANDOFF"),
        "{told:?}"
    );
    each_is_a_screen(&w.s.h.fake);
    ctx.store.update(|s| {
        s.handoffs
            .iter_mut()
            .for_each(|h| h.team_id = "another".into())
    });
    let told = refused(as_person(read(&w.id)).await);
    assert_eq!(told, refused(as_person(read(none)).await));
}
