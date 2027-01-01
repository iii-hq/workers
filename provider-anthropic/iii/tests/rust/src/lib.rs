//! What the tests of the Rust worker use of it, over the worker in iii: `register_provider` starts the built program
//! (`III_PROVIDER_BIN`, `../../build/provider-anthropic` by default) on the engine of the connection that they give it.

pub mod register {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    use iii_sdk::{IIIClient, errors::Error};

    pub fn bin() -> String {
        std::env::var("III_PROVIDER_BIN").unwrap_or_else(|_| {
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../build/provider-anthropic"
            )
            .into()
        })
    }

    /// The program ends with the thread that starts it, which is the one that a test runs on.
    pub async fn register_provider(iii: IIIClient) -> Result<(), Error> {
        let mut program = Command::new(bin());
        program.env("III_URL", iii.address()).stdin(Stdio::null());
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
        // As with the Rust worker, its functions are there soon after this returns.
        Ok(())
    }
}
