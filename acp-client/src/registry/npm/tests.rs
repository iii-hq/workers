use super::*;

use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

use base64::Engine;

/// A made-up npm, which writes down and installs what a test says.
struct Desk {
    dir: tempfile::TempDir,
}

impl Desk {
    /// `ci`: what `npm ci` does, in the folder of the install.
    fn new(ci: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().display();
        fs::write(dir.path().join("lock"), list("1.0.0")).unwrap();
        let script = format!(
            "#!/bin/sh\nenv > '{at}/env'\nprintf '%s\\n' \"$@\" > '{at}/args'\npwd -P > '{at}/cwd'\ncase \"$1\" in\ninstall) cp '{at}/lock' package-lock.json ;;\nci)\n{ci}\n;;\nesac\n"
        );
        fs::write(dir.path().join("npm"), script).unwrap();
        let runs = fs::Permissions::from_mode(0o755);
        fs::set_permissions(dir.path().join("npm"), runs).unwrap();
        Self { dir }
    }

    fn npm(&self) -> Npm {
        let path = format!("relative:{}:/usr/bin:/bin", self.dir.path().display());
        Npm::find(Some(&path)).unwrap()
    }

    /// What the last npm noted under `name`.
    fn noted(&self, name: &str) -> String {
        fs::read_to_string(self.dir.path().join(name)).unwrap()
    }

    fn agents(&self) -> PathBuf {
        self.dir.path().join("agents")
    }

    async fn brings(&self) -> Result<Arrived, String> {
        let npm = self.npm();
        let locked = npm.lock(&package()).await.unwrap();
        let program = Program {
            address: locked.address().into(),
            ends_at: None,
            size: None,
            sha256: None,
            npm: Some(locked.shown()),
            folder: self.agents().join("made/1").display().to_string(),
            command: locked.command().map(str::to_string).into_iter().collect(),
            env: BTreeMap::new(),
        };
        npm.bring(&program, &locked, &|_| {}).await
    }

    fn is_empty(&self) -> bool {
        let left = fs::read_dir(self.agents().join("made"));
        left.map_or(true, |mut left| left.next().is_none())
    }
}

/// Puts the package where npm does.
const INSTALLS: &str = "mkdir -p node_modules/made && echo '{}' > node_modules/made/package.json && echo '#!/bin/sh' > node_modules/made/index.js";

fn package() -> Package {
    Package {
        name: "made".into(),
        version: "1.0.0".into(),
        launch: Default::default(),
        library: false,
    }
}

fn list(version: &str) -> String {
    let sum = base64::engine::general_purpose::STANDARD.encode([7; 64]);
    json!({"lockfileVersion": 3, "packages": {
        "": {"dependencies": {"made": version}},
        "node_modules/made": {"version": version, "bin": {"made": "index.js"},
            "resolved": format!("https://registry.npmjs.org/made/-/made-{version}.tgz"),
            "integrity": format!("sha512-{sum}")},
    }})
    .to_string()
}

#[tokio::test]
async fn npm_writes_down_what_comes_with_none_of_the_person_s_settings() {
    let desk = Desk::new("exit 1");
    let locked = desk.npm().lock(&package()).await.unwrap();
    assert!(locked.is_for(&package()));
    assert_eq!(locked.command(), Some("node_modules/made/index.js"));
    let from = locked.shown();
    let said = (from.package.as_str(), from.packages, from.scripts);
    assert_eq!(said, ("made@1.0.0", 1, 0));
    assert_eq!(from.list, format!("{:x}", Sha256::digest(list("1.0.0"))));

    let args = desk.noted("args");
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(args[..2], ["install", "--package-lock-only"]);
    for arg in [
        "--ignore-scripts",
        "--registry=https://registry.npmjs.org/",
        "--noproxy=",
        "--allow-git=none",
        "--no-audit",
    ] {
        assert!(args.contains(&arg), "{arg}");
    }
    let through = |name: &str| args.iter().find_map(|arg| arg.strip_prefix(name));
    let proxy = through("--https-proxy=").unwrap();
    assert!(proxy.starts_with("http://127.0.0.1:"), "{proxy}");
    assert_eq!(through("--proxy="), Some(proxy));

    let env = desk.noted("env");
    let set = |name: &str| {
        let line = env.lines().find_map(|line| line.strip_prefix(name));
        Path::new(line.expect(name))
    };
    let beside = set("npm_config_cache=").parent().unwrap().to_path_buf();
    assert_eq!(set("npm_config_userconfig=").parent(), Some(&*beside));
    assert_eq!(set("npm_config_globalconfig=").parent(), Some(&*beside));
    assert_eq!(set("TMPDIR=").parent(), Some(&*beside));
    // Its own folder first, where its node is.
    let own = format!("{}:", desk.dir.path().display());
    assert!(
        env.lines()
            .any(|line| line.starts_with(&format!("PATH={own}")))
    );
    // Cargo gives every test this one: npm gets nothing it isn't meant to.
    assert!(!env.contains("CARGO_MANIFEST_DIR"), "{env}");
    let cwd = desk.noted("cwd");
    assert!(cwd.trim_end().ends_with("/files"), "{cwd}");
    assert!(!beside.exists(), "its folder goes again");
}

#[tokio::test]
async fn what_was_written_down_is_installed_and_nothing_else_is_kept() {
    // It also leaves something where only npm's own things are.
    let desk = Desk::new(&format!("cp package-lock.json ../seen && {INSTALLS}"));
    let Arrived { new, seal } = desk.brings().await.unwrap();
    assert_eq!(desk.noted("args").lines().next(), Some("ci"));
    let seen = fs::read_to_string(new.at().join("seen")).unwrap();
    assert_eq!(seen, list("1.0.0"));
    let files = new.files();
    assert!(seal.holds(&files).unwrap());
    let program = files.join("node_modules/made/index.js");
    let mode = program.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o500);
    drop(new);
    assert!(desk.is_empty());
}

#[tokio::test]
async fn an_install_that_is_not_what_was_shown_leaves_nothing() {
    let leads_out = format!("{INSTALLS} && ln -sf /bin/sh node_modules/made/index.js");
    let no_program = format!("{INSTALLS} && rm node_modules/made/index.js");
    for (ci, why) in [
        (
            format!("{INSTALLS} && echo >> package-lock.json"),
            "something else",
        ),
        // npm says nothing when an optional package is left out.
        ("true".to_string(), "made, didn't arrive"),
        (no_program, "doesn't hold the program"),
        (leads_out, "doesn't hold the program"),
        (
            "echo 'npm error code EINTEGRITY' >&2; echo 'npm error made failed' >&2; exit 1".into(),
            "It said: made failed",
        ),
        ("exit 1".into(), "didn't say why"),
    ] {
        let desk = Desk::new(&ci);
        let failed = desk.brings().await.err().expect(why);
        assert!(failed.contains(why), "{failed}");
        assert!(desk.is_empty(), "{why}");
    }
}

#[tokio::test]
async fn an_npm_that_does_not_end_is_stopped() {
    let long = Duration::from_secs(60);
    for (does, bytes, time, why) in [
        ("sleep 60", 1 << 30, Duration::from_secs(1), "too long"),
        // Much larger than what came to it.
        (
            "head -c 3000000 /dev/zero > big && sleep 60",
            1_000_000,
            long,
            "unpacks to more",
        ),
        (
            "head -c 3000000 /dev/zero > big",
            1_000_000,
            long,
            "unpacks to more",
        ),
    ] {
        let desk = Desk::new(&format!("echo $$ > ../pid && {does}"));
        let work = tempfile::tempdir().unwrap();
        let files = work.path().join("files");
        fs::create_dir(&files).unwrap();
        let limits = Limits {
            bytes,
            time,
            ..Limits::default()
        };
        let job = Job {
            what: &["ci"],
            files: &files,
            beside: work.path(),
            max: 1,
            limits,
        };
        let told = Mutex::new(0_u64);
        let hear = |bytes: u64| *told.lock().unwrap() += bytes;
        let begun = Instant::now();
        let failed = desk.npm().run(job, &hear).await.unwrap_err();
        assert!(failed.contains(why), "{failed}");
        assert!(begun.elapsed() < Duration::from_secs(30));
        assert_eq!(*told.lock().unwrap(), 0);
        let pid = fs::read_to_string(work.path().join("pid")).unwrap();
        let pid = pid.trim().parse().unwrap();
        assert!(crate::process::group_is_gone(pid).await, "{does}");
    }
}

#[test]
fn only_an_npm_at_a_whole_path_counts() {
    let desk = Desk::new("true");
    let at = desk.dir.path().display().to_string();
    assert!(Npm::find(None).is_none());
    assert!(Npm::find(Some("/nowhere:relative")).is_none());
    // One that can't run is none.
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("npm"), "").unwrap();
    let path = format!("{}:{at}", other.path().display());
    let found = Npm::find(Some(&path)).unwrap();
    assert_eq!(found.program, desk.dir.path().join("npm"));
    assert!(found.path.starts_with(&at), "{}", found.path);
}
