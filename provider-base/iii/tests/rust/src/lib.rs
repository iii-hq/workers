//! Stands in for the crate of a Rust provider in that provider's own tests: `register_provider` starts the built program
//! in iii, and the workers that it calls, on the engine of the connection that the test gives it.
//!
//! Each file in `tests/` has the name of a provider.

pub mod register {
    use std::os::unix::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use iii_sdk::{IIIClient, errors::Error};

    fn start(worker: &str, url: &str) {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let program = repo.join(worker).join("iii/build").join(worker);
        let mut command = Command::new(&program);
        command.env("III_URL", url).stdin(Stdio::null());
        if let Ok(dir) = std::env::var("III_PROVIDER_CAPTURE_TEST") {
            command.env("PROVIDER_ANTHROPIC_CAPTURE_DIR", dir);
        }
        // Nothing of a test leaves this machine.
        command.env("HTTP_CLIENT_REACHES", "127.0.0.1");
        for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
            command.env_remove(name).env_remove(name.to_lowercase());
        }
        // It ends with the thread that starts it, which is the one that a test runs on.
        // SAFETY: between fork and exec it makes only this one system call.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            })
        };
        let mut process = command
            .spawn()
            .unwrap_or_else(|e| panic!("{}: {e}; `iiic build` it first", program.display()));
        std::thread::spawn(move || process.wait());
    }

    /// The provider that this test is of, by the name of its file.
    fn provider() -> String {
        let exe = std::env::current_exe().expect("a test has a program");
        let name = exe.file_stem().unwrap().to_string_lossy().into_owned();
        let name = name.rsplit_once('-').map_or(name.as_str(), |(n, _)| n);
        format!("provider-{}", name.replace('_', "-"))
    }

    pub async fn register_provider(iii: IIIClient) -> Result<(), Error> {
        start_all(&iii, &provider());
        Ok(())
    }
    pub fn start_all(iii: &IIIClient, provider: &str) {
        start_these(
            iii,
            &["http-client", "provider-base", "tokenizer", provider],
        );
    }
    pub fn start_these(iii: &IIIClient, workers: &[&str]) {
        for worker in workers {
            start(worker, &iii.address());
        }
    }
}
