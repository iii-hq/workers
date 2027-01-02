use device_contract::is_upload_allowed;

#[test]
fn the_device_compares_scheme_host_and_port() {
    let origins = ["https://photos.example", "https://store.example:8443/"];
    for target in [
        "https://PHOTOS.example:443/upload?signature=abc",
        "https://store.example:8443/object",
    ] {
        assert!(is_upload_allowed(target, &origins), "{target}");
        assert!(!is_upload_allowed(target, &[]));
    }
    for target in [
        "https://store.example/object",
        "https://photos.example:8443/",
        "http://photos.example:443/",
        "https://photos.example.net/",
        "https://photos.example@other.example/",
        "https://user:pass@photos.example/",
        "https://@photos.example/",
        "https://photos.example\\@other.example/",
        "https://pho\ntos.example/",
        "https:///photos.example/",
        "https://photos.example:65536/",
        "https://photos.example/#fragment",
        "//photos.example/object",
        "file:///photos.example",
    ] {
        assert!(!is_upload_allowed(target, &origins), "{target}");
    }
}

#[test]
fn only_loopback_may_use_http_and_it_still_needs_a_match() {
    for origin in ["http://localhost", "http://127.0.0.1:8080", "http://[::1]"] {
        assert!(is_upload_allowed(&format!("{origin}/put"), &[origin]));
        assert!(!is_upload_allowed(origin, &["https://photos.example"]));
    }
    for origin in [
        "http://host.example",
        "http://localhost.example",
        "http://192.168.1.1",
        "ftp://localhost",
    ] {
        assert!(!is_upload_allowed(origin, &[origin]));
    }
    assert!(!is_upload_allowed(
        "http://localhost:8081",
        &["http://localhost:8080"]
    ));
    assert!(!is_upload_allowed(
        "https://localhost:8080",
        &["http://localhost:8080"]
    ));
}
