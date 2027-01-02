//! What a person calls this worker's functions.

use iii_canvas::boot;
use iii_canvas::config::Config;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let folder = tempfile::tempdir().unwrap();
    let settings = Config {
        data_dir: folder.path().display().to_string(),
        ..Config::default()
    };
    let functions = iii_function_titles::registered(async |iii| {
        boot::start(&iii, settings).expect("it starts")
    })
    .await;
    assert!(functions.contains_key("canvas::on-notes"), "{functions:?}");
    assert!(functions.contains_key("canvas::native-ui"), "{functions:?}");
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
