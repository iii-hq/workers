//! Which merge ends which watch, through `github::pr::merge`, over a day of acme.
use super::*;
use crate::functions;
use crate::reads::demo::{Day, asked};

const HEAD: &str = "9f2c1ab000000000000000000000000000000000";

/// `w1` watches acme/shop#482, which can go in.
async fn watched(day: &Day, dir: &Path) -> Arc<Service> {
    // The day is there once something was read.
    let read = ["api", "repos/acme/shop/pulls/482"];
    day.gh(read.map(str::to_owned).to_vec()).await;
    day.change(|state| the_pull(state)["merge_state"] = json!("CLEAN"));
    let s = tests::service(dir).await;
    *s.cell.write().await = Arc::new(day.cfg.clone());
    tests::seed(&s);
    let of_the_day = |d: &mut Data| {
        let w = d.watches.get_mut("w1").unwrap();
        w.spec.repo = "acme/shop".into();
        w.spec.number = 482;
        Ok(())
    };
    s.store().unwrap().change(of_the_day).unwrap();
    Arc::new(s)
}
fn the_pull(state: &mut Value) -> &mut Value {
    let items = state["items"].as_array_mut().unwrap();
    items.iter_mut().find(|i| i["number"] == 482).unwrap()
}
fn code<T>(answer: std::result::Result<T, iii_sdk::Error>) -> String {
    match answer {
        Ok(_) => String::new(),
        Err(iii_sdk::Error::Remote { code, .. }) => code,
        Err(other) => panic!("{other}"),
    }
}

// Prevents: a merge into a branch that nobody has read, because the look at it was
// over before the call had waited for its turn.
#[tokio::test]
async fn the_branch_is_looked_at_when_nothing_else_is_waited_for() {
    let (day, dir) = (Day::new().await, tempfile::tempdir().unwrap());
    let s = watched(&day, dir.path()).await;
    // The only test that does: there is one for the whole process.
    merged::install(&s);
    let merge = json!({ "repo": "acme/shop", "number": 482, "method": "squash",
        "head_sha": HEAD, "base": "main", "watch_id": "w1" });
    let cfg = Arc::new(day.cfg.clone());
    let busy = s.operations.lock().await;
    let meanwhile = async {
        // Long enough for a look that does not wait.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        day.change(|state| the_pull(state)["base"] = json!("production"));
        drop(busy);
    };
    let (answer, ()) = tokio::join!(functions::merge(&cfg, asked(merge), false), meanwhile);
    assert_eq!(code(answer), "base_moved");
    assert_eq!(the_pull(&mut day.state())["state"], "OPEN");
    assert!(s.store().unwrap().read().unwrap().watches["w1"].live());
    s.iii.shutdown_async().await;
}

// Prevents: a merge that ends the watch of another pull request, and one that is
// refused because the call names the host that gh uses anyway.
#[tokio::test]
async fn only_a_watch_of_this_pull_request_is_taken() {
    let (day, dir) = (Day::new().await, tempfile::tempdir().unwrap());
    let s = watched(&day, dir.path()).await;
    let shop = (None, "Acme", "shop");
    assert_eq!(code(s.is_watch_of("w1", (shop, 482)).await), "");
    assert_eq!(
        code(s.is_watch_of("w9", (shop, 482)).await),
        "watch_not_found"
    );
    assert_eq!(code(s.is_watch_of("w1", (shop, 477)).await), "other_watch");
    let mailer = (None, "acme", "mailer");
    assert_eq!(
        code(s.is_watch_of("w1", (mailer, 482)).await),
        "other_watch"
    );
    let own = (Some("github.com"), "acme", "shop");
    assert_eq!(code(s.is_watch_of("w1", (own, 482)).await), "");
    let elsewhere = (Some("ghe.example.com"), "acme", "shop");
    assert_eq!(
        code(s.is_watch_of("w1", (elsewhere, 482)).await),
        "other_watch"
    );
    s.iii.shutdown_async().await;
}
