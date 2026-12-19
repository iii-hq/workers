// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use clap::Parser;
use sandbox_libkrun::{Cli, Commands};

/// A `stderr` tracing writer that never reports I/O errors back to the fmt
/// layer. The fmt layer's sole error path is an `eprintln!`, which PANICS
/// when stderr is *also* a broken pipe: Compose owns the adapter's stdout and
/// stderr pipes, so once Compose is gone the next log line would panic the
/// adapter (exit 101) before it stops its VMs. Swallowing the write error
/// keeps it running until its shutdown signal; for a hand run it turns a
/// `… | head` EPIPE into a silent drop instead of a panic.
struct ResilientStderr;

impl std::io::Write for ResilientStderr {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::Write::write_all(&mut std::io::stderr(), buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        let _ = std::io::Write::flush(&mut std::io::stderr());
        Ok(())
    }
}

impl tracing_subscriber::fmt::MakeWriter<'_> for ResilientStderr {
    type Writer = ResilientStderr;
    fn make_writer(&self) -> Self::Writer {
        ResilientStderr
    }
}

fn main() -> anyhow::Result<()> {
    // FIRST: the sealed VMM exec is not dumpable (Linux) or not attachable
    // (macOS, PT_DENY_ATTACH) before any other work.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    sandbox_libkrun::cli::undumpable_first();
    // Single-threaded here: no thread or child keeps an inheritable or
    // ambient capability that a sealed entry check refuses.
    #[cfg(target_os = "linux")]
    sandbox_libkrun::drop_inherited_capabilities();
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__folder-host")) {
        anyhow::ensure!(
            std::env::args_os().nth(2).is_none(),
            "unexpected folder-host arguments"
        );
        return Ok(sandbox_libkrun::run_inherited_folder_host()?);
    }
    // R8 (C2): the folder proxy runs on macOS too.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__folder-proxy")) {
        anyhow::ensure!(
            std::env::args_os().nth(2).is_none(),
            "unexpected folder-proxy arguments"
        );
        // 0: the view closed or a revoke drained; 3: a stream fault.
        match sandbox_libkrun::run_inherited_folder_proxy()? {
            0 => return Ok(()),
            code => std::process::exit(code),
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(code) = sandbox_libkrun::try_fuse_server_early() {
        std::process::exit(code);
    }

    // FIRST, before the tokio runtime spawns worker threads: capture (and
    // scrub from the env) any inherited lifeline facts. The capture mutates
    // the process environment, which is only sound while single-threaded —
    // see daemon_exit::capture_early.
    sandbox_libkrun::daemon_exit::capture_early();

    #[cfg(any(target_os = "linux", sealed_hvf))]
    if let Some(code) = sandbox_libkrun::cli::try_vmm_early() {
        // This is the dedicated VMM exec, never the adapter process.
        std::process::exit(code);
    }
    // SAFETY: fresh exec, before starting any threads or opening app sockets.
    // The only adopted descriptor so far is the independently typed lifeline pipe.
    if let Some(result) = unsafe { sandbox_libkrun::cli::try_sealed_boot_early() } {
        // A run that ended by itself exits with its workload's code, not 1.
        if let Err(error) = &result
            && let Some(code) = sandbox_libkrun::cli::sealed_boot_exit_code(error)
        {
            let _ = std::io::Write::write_all(
                &mut std::io::stderr(),
                format!("Error: {error}\n").as_bytes(),
            );
            std::process::exit(code);
        }
        return Ok(result?);
    }

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async_main())
}

async fn async_main() -> anyhow::Result<()> {
    // Colour only a terminal. `__vm-boot`'s stderr is the pipe the daemon
    // turns into the VM's console log, and the daemon's own is usually a pipe
    // too: escapes there reach Compose and the console as text.
    // tracing-subscriber colours by default unless `NO_COLOR` is set.
    let ansi = std::io::IsTerminal::is_terminal(&std::io::stderr())
        && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    tracing_subscriber::fmt()
        .with_writer(ResilientStderr)
        .with_ansi(ansi)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli_args = Cli::parse();

    let exit_code = match cli_args.command {
        None => match sandbox_libkrun::sandbox_daemon::serve().await {
            Ok(()) => 0,
            Err(e) => {
                tracing::error!(error = %e, "sandbox-libkrun exited with error");
                1
            }
        },
        // Its own thread, which the launcher's PDEATHSIG is tied to, and
        // which never returns.
        #[cfg(target_os = "linux")]
        Some(Commands::JailBoot(args)) => {
            let handle = std::thread::Builder::new()
                .name("sandbox-libkrun-jail-boot".to_string())
                .spawn(move || sandbox_libkrun::cli::jail_boot::run(&args))
                .expect("failed to spawn jail-boot thread");
            let _ = handle.join();
            eprintln!("error: jail-boot returned without std::process::exit");
            std::process::exit(1);
        }
        #[cfg(target_os = "linux")]
        Some(Commands::JailBuild(args)) => {
            let handle = std::thread::Builder::new()
                .name("sandbox-libkrun-jail-build".to_string())
                .spawn(move || sandbox_libkrun::cli::jail_build::run(&args))
                .expect("failed to spawn jail-build thread");
            let _ = handle.join();
            eprintln!("error: jail-build returned without std::process::exit");
            std::process::exit(1);
        }
        Some(Commands::VmBoot(args)) => {
            // Run the VM on a dedicated OS thread: `msb_krun`'s virtio-blk
            // Drop impls call `tokio::Runtime::block_on` for async shutdown,
            // which panics inside our `#[tokio::main]` runtime. The std
            // thread gives those drops a runtime-free context.
            //
            // `vm_boot::run` is `-> !`; a clean join is a bug, exit 1.
            //
            // TODO(msb_krun upstream): remove this std::thread dispatch
            // once virtio-blk Drop uses `Handle::try_current()` instead
            // of unconditional `block_on`.
            let handle = std::thread::Builder::new()
                .name("sandbox-libkrun-vm-boot".to_string())
                .spawn(move || sandbox_libkrun::cli::vm_boot::run(&args))
                .expect("failed to spawn vm-boot thread");
            match handle.join() {
                Err(_) => {
                    eprintln!("error: vm-boot thread panicked");
                    std::process::exit(1);
                }
                Ok(_never) => {
                    eprintln!("error: vm-boot returned without std::process::exit");
                    std::process::exit(1);
                }
            }
        }
    };

    std::process::exit(exit_code);
}
