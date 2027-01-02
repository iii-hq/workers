//! What the tests of the Rust worker use of it, over the worker in iii: `register_provider` starts the built programs
//! `http-client`, `provider-base` and `provider-anthropic` on the engine of the connection that they give it.

pub mod register {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    use iii_sdk::{IIIClient, errors::Error};

    /// A built worker of this repository. It ends with the thread that starts it, which is the one that a test runs on.
    fn start(worker: &str, url: &str) {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../..");
        let mut program = Command::new(format!("{root}/{worker}/iii/build/{worker}"));
        program.env("III_URL", url).stdin(Stdio::null());
        if let Ok(dir) = std::env::var("III_PROVIDER_CAPTURE_TEST") {
            program.env("PROVIDER_ANTHROPIC_CAPTURE_DIR", dir);
        }
        // SAFETY: between fork and exec it makes only this one system call.
        unsafe {
            program.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            })
        };
        let mut process = program.spawn().expect("the built worker starts");
        std::thread::spawn(move || process.wait());
    }

    /// As with the Rust worker, its functions are there soon after this returns.
    pub async fn register_provider(iii: IIIClient) -> Result<(), Error> {
        for worker in ["http-client", "provider-base", "provider-anthropic"] {
            start(worker, &iii.address());
        }
        Ok(())
    }
}
