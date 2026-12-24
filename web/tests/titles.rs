//! What a person calls the functions that watch a website.

use web::config::WebConfig;

#[tokio::test]
async fn every_watch_function_has_a_title() {
    let shared = WebConfig::default().into_shared();
    let mut functions =
        iii_function_titles::registered(async |iii| web::functions::register_all(&iii, &shared))
            .await;
    functions.retain(|id, _| id.starts_with("web::page::"));
    let ids: Vec<_> = functions.keys().map(String::as_str).collect();
    assert_eq!(
        ids,
        [
            "web::page::on-event",
            "web::page::unwatch",
            "web::page::watch",
            "web::page::watch-status"
        ]
    );
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
