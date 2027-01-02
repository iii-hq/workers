//! The helper on a machine: Expo's device hub in the version this worker was
//! tested with, put there and started by a script that comes from T3 Code.

use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::models::Platform;
use crate::source::{Failure, PlatformThere, Token, other};
use crate::ssh::{Broke, Ssh, quoted};

const HUB_VERSION: &str = "0.26.1";
const SCRIPT: &str = include_str!("helper.cjs");
/// Where the tools are, for a shell nobody logs in to: T3 Code's
/// `remoteDeviceEnvironment`.
const ENVIRONMENT: &str = include_str!("environment.sh");
const NO_NODE: &str = "no-node-here";

const PROBE_WITHIN: Duration = Duration::from_secs(45);
/// A first install takes a while on a slow line.
const START_WITHIN: Duration = Duration::from_secs(1_300);
const WINDOWS_WITHIN: Duration = Duration::from_secs(15);
const ANSWER: usize = 1024 * 1024;

/// `line` for the machine's shell, with the tools on its path.
pub(super) fn shell(line: &str) -> String {
    format!("sh -c {}", quoted(&format!("{ENVIRONMENT}{line}")))
}

#[derive(Deserialize)]
struct Probed {
    platforms: Vec<Platformed>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Started {
    hub_port: u16,
    hub_token: String,
    platforms: Vec<Platformed>,
}

#[derive(Deserialize)]
struct Platformed {
    platform: Platform,
    available: bool,
    #[serde(default)]
    reason: String,
}

pub(super) struct Helper {
    pub port: u16,
    pub token: Token,
    pub platforms: Vec<PlatformThere>,
}

/// The machine as its helper is asked for, by the name a person gave it.
pub(super) struct There<'a> {
    pub ssh: &'a Ssh,
    pub name: String,
    pub owner: String,
}

impl There<'_> {
    /// What is there. Puts nothing on it.
    pub async fn probe(&self) -> Result<Vec<PlatformThere>, Failure> {
        let probed: Probed = self.read(self.script("probe", PROBE_WITHIN).await?)?;
        Ok(told(probed.platforms))
    }

    /// Start the helper, or find it again. The first time it is installed.
    pub async fn start(&self) -> Result<Helper, Failure> {
        let started: Started = self.read(self.script("start", START_WITHIN).await?)?;
        Ok(Helper {
            port: started.hub_port,
            token: Token::new(started.hub_token),
            platforms: told(started.platforms),
        })
    }

    pub async fn stop(&self) -> Result<(), Failure> {
        self.script("stop", PROBE_WITHIN).await.map(|_| ())
    }

    async fn script(&self, mode: &str, limit: Duration) -> Result<Vec<u8>, Failure> {
        let line = format!(
            "command -v node >/dev/null 2>&1 || {{ echo {NO_NODE} >&2; exit 1; }}; exec node"
        );
        // The owner is hexadecimal, and the rest is ours.
        let script = format!(
            "const owner = \"{}\";\nconst mode = \"{mode}\";\n\
             const hubVersion = \"{HUB_VERSION}\";\n{SCRIPT}",
            self.owner
        );
        let line = shell(&line);
        match self
            .ssh
            .run(&line, Some(script.as_bytes()), limit, ANSWER)
            .await
        {
            Ok(answer) => Ok(answer),
            Err(Broke::Ssh(why)) => Err(why.failure(&self.name)),
            Err(Broke::Ended { code, said }) => Err(self.ended(code, &said).await),
        }
    }

    fn read<T: DeserializeOwned>(&self, answer: Vec<u8>) -> Result<T, Failure> {
        // Something at the login can write a greeting before it.
        let text = String::from_utf8_lossy(&answer);
        let last = text.trim().lines().last().unwrap_or_default();
        serde_json::from_str(last).map_err(|_| {
            other(format!(
                "the machine '{}' answered something this worker can't read",
                self.name
            ))
        })
    }

    /// Why the script ended, by what it says: in our words, as anything else
    /// there can write to the same place.
    async fn ended(&self, code: i32, said: &str) -> Failure {
        if self.is_windows(code).await {
            return other(format!(
                "the machine '{}' runs Windows; its devices can't be used over SSH, only those of \
                 a Mac or a Linux computer",
                self.name
            ));
        }
        other(self.words(said))
    }

    fn words(&self, said: &str) -> String {
        let name = &self.name;
        let says = |text: &str| said.contains(text);
        let log = format!("~/.iii/devices/hosts/{}/hub.log", self.owner);
        if says(NO_NODE) {
            format!(
                "the machine '{name}' has no Node.js where ssh finds it; install Node.js 22.12 or \
                 newer there"
            )
        } else if says("Node 22.12 or newer is required") {
            format!("the machine '{name}' has an older Node.js; install 22.12 or newer there")
        } else if says("npm is missing") {
            format!("the machine '{name}' has no npm where ssh finds it; install it there")
        } else if says("Installing expo-device-hub") || says("Missing installed entry") {
            format!(
                "the helper could not be installed on the machine '{name}'; check that npm reaches \
                 its registry from there"
            )
        } else if says("is still running after SIGKILL") {
            format!("the old helper on the machine '{name}' can't be ended; restart that machine")
        } else if says("did not become ready") || says("exited before becoming ready") {
            format!("the helper on the machine '{name}' doesn't start; {log} there says why")
        } else if says("iOS needs macOS") {
            format!(
                "the machine '{name}' has neither simulators nor emulators; it needs Xcode, or \
                 Android Studio with its command-line tools"
            )
        } else {
            format!("the helper on the machine '{name}' failed; try again")
        }
    }

    async fn hears(&self, line: &str) -> String {
        let said = self.ssh.run(line, None, WINDOWS_WITHIN, ANSWER).await;
        String::from_utf8_lossy(&said.unwrap_or_default()).into_owned()
    }

    /// Only `cmd` puts something in the place of `%OS%`, and only PowerShell in
    /// that of `$env:OS`. Git's Bash does neither, but its Node.js knows.
    async fn is_windows(&self, code: i32) -> bool {
        if !(1..=254).contains(&code) && code != 9009 {
            return false;
        }
        let said = self.hears("echo %OS% $env:OS").await;
        said.split_whitespace().any(|word| word == "Windows_NT")
            || self.hears("node -p process.platform").await.trim() == "win32"
    }
}

/// What is missing, in our words.
fn told(platforms: Vec<Platformed>) -> Vec<PlatformThere> {
    let missing = |reason: &str| {
        let says = |text: &str| reason.contains(text);
        if says("iOS needs macOS") {
            "needs a Mac with Xcode"
        } else if says("SDK was not found") {
            "no Android SDK; install Android Studio, or set ANDROID_HOME there"
        } else if says("Platform-Tools are missing") || says("failed to run") {
            "Android's Platform-Tools are missing or broken; install them in Android Studio"
        } else if says("Emulator is missing") {
            "the Android Emulator is missing; install it in Android Studio"
        } else if says("Command-line Tools") {
            "Android's Command-line Tools (latest) are missing; install them in Android Studio"
        } else {
            "not there"
        }
    };
    let each = platforms.into_iter().map(|p| PlatformThere {
        platform: p.platform.as_str().to_string(),
        missing: (!p.available).then(|| missing(&p.reason).to_string()),
    });
    each.collect()
}
