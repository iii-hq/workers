//! What the tests of the Rust worker use of it, over the worker in iii: `register::register_router` starts the built
//! program (`III_ROUTER_IN_III`, `../../build/llm-router` by default) on the engine and in the namespace of the client,
//! and ends it with the client.

pub use real::*;

pub mod register {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::sync::Mutex;
    use std::time::Duration;

    use iii_sdk::errors::Error;
    use iii_sdk::runtime::IIIConnectionState;
    use iii_sdk::{CallRequest, IIIClient};
    use serde_json::json;

    /// The engines on which a program of an earlier client has not ended yet.
    static RUNNING: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub async fn register_router(iii: IIIClient) -> Result<(), Error> {
        let bin = std::env::var("III_ROUTER_IN_III").unwrap_or_else(|_| {
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/llm-router").into()
        });
        // In the tests a router that is shut down is gone at once, and the next one comes after it.
        let engine = iii.address().to_string();
        while RUNNING.lock().unwrap().contains(&engine) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        RUNNING.lock().unwrap().push(engine.clone());
        let namespace = iii.namespace().unwrap_or_else(|| "default".into());
        let mut command = std::process::Command::new(bin);
        command
            .stdin(Stdio::null())
            .env("III_URL", iii.address())
            .env("III_NAMESPACE", &namespace);
        // SAFETY: between fork and exec it makes only this one system call.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            })
        };
        let failed = |why: String| Error::Runtime(why);
        let mut process = command.spawn().map_err(|e| failed(e.to_string()))?;
        let mut up = false;
        for _ in 0..500 {
            if let Ok(Some(status)) = process.try_wait() {
                return Err(failed(format!("the worker ended: {status}")));
            }
            let request = CallRequest {
                function_id: "router::provider::list".into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(2000),
            };
            up = iii.call(request.namespace(&namespace)).await.is_ok();
            if up {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // A plain thread: it outlives the runtime of the test that forgot to shut its client down.
        std::thread::spawn(move || {
            while !matches!(iii.get_connection_state(), IIIConnectionState::Disconnected) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = process.kill();
            let _ = process.wait();
            RUNNING.lock().unwrap().retain(|e| *e != engine);
        });
        up.then_some(())
            .ok_or_else(|| failed("the worker does not answer".into()))
    }
}
