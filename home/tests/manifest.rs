//! What a project that names `home` gets by it.

const MANIFEST: &str = include_str!("../iii.worker.yaml");

#[test]
fn it_brings_cockpit_and_says_it_has_no_function() {
    assert!(MANIFEST.contains("\ndependencies:\n  cockpit: \"latest\"\n"));
    assert!(MANIFEST.contains("\nregistry_interface: false\n"));
}
