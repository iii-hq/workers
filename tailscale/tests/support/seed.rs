use std::fs;
use std::time::Duration;

use crate::isolated::{Process, Project};

pub const ENTRY: &str = "project-tailscale";

impl Project {
    pub fn start_seed(&self, contents: Option<&str>) -> Process {
        let file = self.folder.join("seed.yaml");
        if let Some(contents) = contents {
            fs::write(file, contents).unwrap();
        } else if file.exists() {
            fs::remove_file(file).unwrap();
        }
        fs::write(self.folder.join("tailscale.log"), "").unwrap();
        self.tailscale(&[("III_CONFIG_NAME", ENTRY), ("RUST_LOG", "info")])
    }

    pub fn worker_log(&self) -> String {
        let log = fs::read_to_string(self.folder.join("tailscale.log")).unwrap();
        assert!(!log.contains("pasted-secret"));
        log
    }
}

impl Process {
    pub async fn expect_failure(mut self) {
        let status = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(status) = self.0.try_wait().unwrap() {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("worker exits");
        assert!(!status.success(), "{status}");
    }
}
