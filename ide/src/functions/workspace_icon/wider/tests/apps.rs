use super::{expect, expect_none};

#[test]
fn apps_have_icons_where_their_tools_put_them() {
    let set = "ios/App/Assets.xcassets/AppIcon.appiconset";
    let contents = r#"{"images":[{"size":"20x20"},{"filename":"a.png"},{"filename":"b.png"}]}"#;
    expect(
        &[
            (&format!("{set}/Contents.json"), contents),
            (&format!("{set}/a.png"), "1024x1024"),
            (&format!("{set}/b.png"), "180x180"),
        ],
        &format!("{set}/b.png"),
    );
    expect(
        &[
            ("app.json", r#"{"expo":{"icon":"./art/a.png"}}"#),
            ("art/a.png", "512x512"),
        ],
        "art/a.png",
    );
    expect(
        &[
            ("app.json", r#"{"expo":{"web":{"favicon":"b.png"}}}"#),
            ("b.png", "48x48"),
        ],
        "b.png",
    );
    let conf = "src-tauri/tauri.conf.json";
    for text in [
        r#"{"bundle":{"icon":["icons/32x32.png","icons/icon.icns","icons/b.png"]}}"#,
        r#"{"tauri":{"bundle":{"icon":["icons/b.png"]}}}"#,
    ] {
        expect(
            &[
                (conf, text),
                ("src-tauri/icons/32x32.png", "32x32"),
                ("src-tauri/icons/b.png", "128x128"),
            ],
            "src-tauri/icons/b.png",
        );
    }
}

#[test]
fn android_shows_its_launcher() {
    let files = [
        ("app/src/debug/res/mipmap-xxhdpi/ic_launcher.png", "144x144"),
        (
            "app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml",
            "<adaptive-icon/>",
        ),
        ("app/src/main/res/mipmap-hdpi/ic_launcher.png", "72x72"),
        ("app/src/main/res/mipmap-xxhdpi/ic_launcher.png", "144x144"),
        (
            "app/src/main/res/mipmap-xxhdpi/ic_launcher_round.png",
            "144x144",
        ),
        ("app/src/main/res/mipmap-xxxhdpi/ic_launcher.png", "192x192"),
    ];
    expect(&files, "app/src/main/res/mipmap-xxhdpi/ic_launcher.png");
    // Put together from parts: only what is a picture counts.
    expect_none(&files[1..2]);
    let store = ("app/src/main/ic_launcher-playstore.png", "512x512");
    expect(&[files[1], store], store.0);
}

#[test]
fn electron_builder_says_where_its_icon_is() {
    let electron = r#"{"devDependencies":{"electron":"1"}}"#;
    expect(
        &[
            ("app/desk/package.json", electron),
            ("app/desk/build/icon.png", "512x512"),
        ],
        "app/desk/build/icon.png",
    );
    expect(
        &[
            ("package.json", electron),
            ("build/icons/256x256.png", "256x256"),
            ("build/icons/512x512.png", "512x512"),
        ],
        "build/icons/256x256.png",
    );
    expect(
        &[
            (
                "package.json",
                r#"{"build":{"appId":"a","mac":{"icon":"art/a.png"}}}"#,
            ),
            ("art/a.png", "512x512"),
        ],
        "art/a.png",
    );
    expect(
        &[
            (
                "electron-builder.yml",
                "directories:\n  buildResources: art\nicon: a.png\n",
            ),
            ("art/a.png", "512x512"),
        ],
        "art/a.png",
    );
    // `build` is a script in any other project, and its folder is made by it.
    let script = r#"{"scripts":{"build":"make"}}"#;
    expect_none(&[("package.json", script), ("build/icon.png", "512x512")]);
}
