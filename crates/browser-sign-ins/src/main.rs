//! `copy-sign-ins`: a person starts it in a terminal on the computer their
//! browser is on.

use std::process::ExitCode;

use iii_browser_sign_ins::front::{self, Ended, RealTerminal};
use iii_browser_sign_ins::{Console, Host, NOTICES, SystemKeys, no_crash_dumps};

const USAGE: &str = "\
Usage: copy-sign-ins [--version | --notices]

Copies your sign-ins for the sites you pick from a browser on this computer to
iii's browser. It asks for everything it needs.

  --version  print the version
  --notices  print the third-party notices
";

fn main() -> ExitCode {
    // SAFETY: the first thing the program does, before any thread.
    let console = unsafe { Console::without_token() };
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    match arguments.as_slice() {
        [] => {}
        [only] if only == "--version" => {
            println!("copy-sign-ins {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        [only] if only == "--notices" => {
            print!("{NOTICES}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    // Before anything is looked at.
    let Some(mut terminal) = RealTerminal::open() else {
        eprintln!("Start copy-sign-ins yourself, in a terminal. It doesn't run for a program.");
        return ExitCode::from(2);
    };
    let Some(host) = Host::of_this_person() else {
        eprintln!("There is no home folder to look for browsers in.");
        return ExitCode::FAILURE;
    };
    // A crash must not write to the disk what is never written there on purpose.
    if no_crash_dumps().is_err() {
        eprintln!("Crash dumps can't be switched off here, so this doesn't go on.");
        return ExitCode::FAILURE;
    }

    let Some(console) = console else {
        eprintln!("This computer gives out no random numbers, so this doesn't go on.");
        return ExitCode::FAILURE;
    };

    let ended = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .and_then(|runtime| {
            runtime.block_on(async {
                let ended = front::run(&mut terminal, &host, &SystemKeys, &console).await;
                console.close().await;
                ended
            })
        });
    match ended {
        Ok(Ended::Sent | Ended::Stopped) => ExitCode::SUCCESS,
        Ok(Ended::Doubtful | Ended::Failed) => ExitCode::FAILURE,
        Err(_) => {
            eprintln!("The terminal was closed.");
            ExitCode::FAILURE
        }
    }
}
