//! What a person calls this worker's functions.

use cockpit::widgets::boot;
use iii_widget_compiler::child::Compiler;

#[tokio::test]
async fn every_function_has_a_title() {
    let folder = tempfile::tempdir().unwrap();
    let functions = iii_function_titles::registered(async |iii| {
        let compiler = Compiler::new(env!("CARGO_BIN_EXE_cockpit").into());
        let started = boot::start(&iii, folder.path().join("widgets"), compiler);
        started.unwrap_or_else(|refusal| panic!("{refusal}"))
    })
    .await;
    for id in ["cockpit::widgets::write", "widget::call", "widget::feed"] {
        assert!(functions.contains_key(id), "{functions:?}");
    }
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
