//! What a person calls this worker's functions.

use std::sync::Arc;

use iii_palette::bus::EngineBus;
use iii_palette::functions::{Palette, register};

#[tokio::test]
async fn every_function_has_a_title() {
    let functions = iii_function_titles::registered(async |iii| {
        let palette = Arc::new(Palette::new(Arc::new(EngineBus(iii.clone()))));
        register(&iii, &palette)
    })
    .await;
    assert!(functions.contains_key("palette::search"), "{functions:?}");
    assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
}
