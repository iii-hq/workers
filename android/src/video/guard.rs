//! Only a full lock check can allow a picture. Events can stop it sooner.

use std::process::Stdio;
use std::time::Duration;

use iii_device_control::android::lock::{self, Lock};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::time::{Instant, sleep_until, timeout};

use super::pictures::Pictures;
use crate::adb::{Adb, serial};

pub(super) const LOCKED: &str = "locked: unlock the device to watch the video";
pub(super) const UNKNOWN: &str = "locked: Android did not confirm that the device is unlocked";
const EVENTS: &str = "logcat -b events -T 1 -s wm_set_keyguard_shown power_screen_state";
const LIMIT: Duration = Duration::from_millis(800);

pub(super) struct Guard {
    pub adb: Adb,
    pub port: u16,
}

/// The output comes from the device. Limit it before looking at any of it.
pub(super) async fn query(adb: &Adb, port: u16, line: &str) -> Result<String, String> {
    const REFUSED: &str = "Android did not answer";
    let mut child = adb
        .command(&["-s", &serial(port), "shell", line])
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| REFUSED)?;
    let mut out = Vec::new();
    child
        .stdout
        .take()
        .ok_or(REFUSED)?
        .take(8193)
        .read_to_end(&mut out)
        .await
        .map_err(|_| REFUSED)?;
    if out.len() > 8192 || !child.wait().await.is_ok_and(|status| status.success()) {
        return Err(REFUSED.into());
    }
    String::from_utf8(out).map_err(|_| REFUSED.into())
}

impl Guard {
    pub async fn open(&self) -> Result<(), String> {
        match timeout(LIMIT, query(&self.adb, self.port, lock::ASK)).await {
            Ok(Ok(out)) => match lock::read(&out) {
                Lock::Open => Ok(()),
                Lock::Locked | Lock::Dark => Err(LOCKED.into()),
                Lock::Unsure => Err(UNKNOWN.into()),
            },
            _ => Err(UNKNOWN.into()),
        }
    }

    pub async fn watch(&self, pictures: &Pictures) -> Result<(), String> {
        loop {
            let next = Instant::now() + Duration::from_secs(1);
            self.open().await?;
            pictures.checked();
            sleep_until(next).await;
        }
    }

    pub async fn events(&self) -> Result<(), String> {
        let mut child = self
            .adb
            .command(&["-s", &serial(self.port), "shell", EVENTS])
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| UNKNOWN)?;
        let mut reader = BufReader::new(child.stdout.take().ok_or(UNKNOWN)?);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = (&mut reader)
                .take(4097)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| UNKNOWN)?;
            if n == 0 || n > 4096 {
                return Err(UNKNOWN.into());
            }
            if locked(std::str::from_utf8(&line).map_err(|_| UNKNOWN)?) {
                return Err(LOCKED.into());
            }
        }
    }
}

fn locked(line: &str) -> bool {
    let value = |position| {
        let (_, fields) = line.rsplit_once('[')?;
        fields.split([',', ']']).nth(position).map(str::trim)
    };
    if line.contains("wm_set_keyguard_shown") {
        value(1) != Some("0")
    } else {
        line.contains("power_screen_state") && value(0) != Some("1")
    }
}

#[test]
fn only_a_full_check_can_allow_a_picture() {
    assert!(locked("I wm_set_keyguard_shown: [0,1,0,1]"));
    assert!(locked("I power_screen_state: [0,3,0,0,0]"));
    assert!(locked("I wm_set_keyguard_shown: ?"));
    assert!(!locked("I wm_set_keyguard_shown: [0,0,0,1]"));
    assert!(!locked("I power_screen_state: [1,0,0,0,0]"));
}
