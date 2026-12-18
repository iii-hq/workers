//! The command line (design sections 3, 4, 12). `args` below is argv without
//! `argv[0]` (the door ignores its own `argv[0]`).
//!
//! ```text
//! iii-door --abi
//! iii-door v1 <vmm|jail> <payload-fd> <sig-fd|-> -- <mode> [arg…]
//! iii-door v1 check <vmm|jail> <payload-fd> <sig-fd|->
//! iii-door install [--trust-key <file>]… [--trust-dev-key] [--trust-build <folder>]
//! iii-door uninstall
//! ```
//!
//! - `--abi`, `install` and `uninstall` take nothing else than shown.
//! - `<payload-fd>`, `<sig-fd>`: decimal, no sign, no leading zero, 3 to
//!   `i32::MAX`, different from each other. `<sig-fd>` may be `-`: no
//!   signature (a pin must then match).
//! - The `--` is required before `<mode>`; `<mode>` is the payload's
//!   `argv[1]` and must be one of [`crate::Role::modes`].
//! - Role `vmm`: nothing after `<mode>` ([`DoorError::VmmArgs`]).
//! - `install`: options in any order; `--trust-key` may repeat;
//!   `--trust-dev-key` and `--trust-build` at most once. `<file>` is a
//!   65-byte public key file (`devkey::parse_key_file`). `<folder>` holds
//!   `sandbox-libkrun` (pinned as role vmm; read only by an x86_64 door) and
//!   `iii-jail` (pinned as role jail); a file that is read must exist.
//! - Errors: a bad role is [`DoorError::Role`], a bad mode
//!   [`DoorError::Mode`], a bad descriptor number [`DoorError::Fds`], anything
//!   else [`DoorError::Usage`].

use crate::{
    error::DoorError,
    role::{ArgRule, Role},
};
use std::ffi::OsString;
use std::path::PathBuf;

/// `v1 <role> …` and `v1 check <role> …`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub role: Role,
    pub payload_fd: i32,
    /// `None` for `-`.
    pub signature_fd: Option<i32>,
}

/// `install` options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallOptions {
    /// `--trust-key <file>`, in order.
    pub trust_keys: Vec<PathBuf>,
    /// `--trust-dev-key`.
    pub trust_dev_key: bool,
    /// `--trust-build <folder>`.
    pub trust_build: Option<PathBuf>,
}

/// One parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `v1 <role> <payload-fd> <sig-fd|-> -- <mode> [arg…]`.
    Exec {
        request: Request,
        /// The payload's `argv[1]`.
        mode: OsString,
        /// The payload's `argv[2..]`.
        args: Vec<OsString>,
    },
    /// `v1 check <role> <payload-fd> <sig-fd|->`.
    Check(Request),
    /// `--abi`.
    Abi,
    /// `install …`.
    Install(InstallOptions),
    /// `uninstall`.
    Uninstall,
}

/// Parse argv without `argv[0]`. Pure: opens nothing, checks no descriptor.
pub fn parse(args: &[OsString]) -> Result<Command, DoorError> {
    let bytes: Vec<&[u8]> = args.iter().map(|a| a.as_encoded_bytes()).collect();
    match bytes.as_slice() {
        [b"--abi"] => Ok(Command::Abi),
        [b"uninstall"] => Ok(Command::Uninstall),
        [b"install", rest @ ..] => parse_install(&args[1..], rest).map(Command::Install),
        [b"v1", b"check", rest @ ..] => {
            let [role, payload, sig] = rest else {
                return Err(match rest.first() {
                    Some(role) if Role::from_name(role).is_none() => DoorError::Role,
                    _ => DoorError::Usage,
                });
            };
            Ok(Command::Check(request(role, payload, sig)?))
        }
        [b"v1", role, rest @ ..] => {
            let role_value = Role::from_name(role).ok_or(DoorError::Role)?;
            let [payload, sig, b"--", mode, ..] = rest else {
                return Err(DoorError::Usage);
            };
            let request = request(role, payload, sig)?;
            if !role_value.allows_mode(mode) {
                return Err(DoorError::Mode);
            }
            let extra = &args[6..];
            if role_value.arg_rule() == ArgRule::None && !extra.is_empty() {
                return Err(DoorError::VmmArgs);
            }
            Ok(Command::Exec {
                request,
                mode: args[5].clone(),
                args: extra.to_vec(),
            })
        }
        _ => Err(DoorError::Usage),
    }
}

/// Whether argv is a `v1 check …` line: its errors exit with
/// [`DoorError::check_exit_code`].
pub fn is_check(args: &[OsString]) -> bool {
    args.len() >= 2 && args[0] == "v1" && args[1] == "check"
}

fn request(role: &[u8], payload: &[u8], sig: &[u8]) -> Result<Request, DoorError> {
    let role = Role::from_name(role).ok_or(DoorError::Role)?;
    let payload_fd = parse_fd(payload).ok_or(DoorError::Fds)?;
    let signature_fd = match sig {
        b"-" => None,
        _ => Some(parse_fd(sig).ok_or(DoorError::Fds)?),
    };
    if signature_fd == Some(payload_fd) {
        return Err(DoorError::Fds);
    }
    Ok(Request {
        role,
        payload_fd,
        signature_fd,
    })
}

/// `[1-9][0-9]*`, 3 to `i32::MAX`.
fn parse_fd(text: &[u8]) -> Option<i32> {
    let n = crate::sigfile::parse_epoch(text)?;
    let n = i32::try_from(n).ok()?;
    (n >= 3).then_some(n)
}

fn parse_install(args: &[OsString], bytes: &[&[u8]]) -> Result<InstallOptions, DoorError> {
    let mut options = InstallOptions::default();
    let mut i = 0;
    while i < bytes.len() {
        let value = || {
            args.get(i + 1)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .ok_or(DoorError::Usage)
        };
        match bytes[i] {
            b"--trust-key" => {
                options.trust_keys.push(value()?);
                i += 2;
            }
            b"--trust-build" if options.trust_build.is_none() => {
                options.trust_build = Some(value()?);
                i += 2;
            }
            b"--trust-dev-key" if !options.trust_dev_key => {
                options.trust_dev_key = true;
                i += 1;
            }
            _ => return Err(DoorError::Usage),
        }
    }
    Ok(options)
}

/// The door's `main`: parse, run, print at most one line on stderr (the
/// [`DoorError`] `Display`), and return the exit code. `--abi` prints
/// `abi::AbiLine::current().to_line()` on stdout. Returns only on refusal or
/// for the commands that do not exec.
///
/// | command          | success                     | failure                                  |
/// |------------------|-----------------------------|------------------------------------------|
/// | `--abi`          | the line on stdout, 0       | —                                        |
/// | `v1 <role> …`    | the payload runs (no return) | one stderr line, [`DoorError::exit_code`] |
/// | `v1 check …`     | nothing printed, 0          | one stderr line, [`DoorError::check_exit_code`] |
/// | `install`, `uninstall` | one stdout line per action, 0 | one stderr line, 1 (usage 2)     |
#[cfg(target_os = "linux")]
pub fn main_with(args: &[OsString]) -> i32 {
    use crate::error::EXIT_OK;
    let refuse = |e: DoorError, code: i32| {
        eprintln!("{e}");
        code
    };
    let command = match parse(args) {
        Ok(command) => command,
        Err(e) => {
            let code = if is_check(args) {
                e.check_exit_code()
            } else {
                e.exit_code()
            };
            return refuse(e, code);
        }
    };
    match command {
        Command::Abi => {
            print!("{}", crate::abi::AbiLine::current().to_line());
            EXIT_OK
        }
        Command::Check(request) => match crate::exec::admit(&request) {
            Ok(_) => EXIT_OK,
            Err(e) => {
                let code = e.check_exit_code();
                refuse(e, code)
            }
        },
        Command::Exec {
            request,
            mode,
            args,
        } => {
            let e = match crate::exec::admit(&request) {
                Ok(admitted) => crate::exec::exec(admitted, &request, &mode, &args),
                Err(e) => e,
            };
            let code = e.exit_code();
            refuse(e, code)
        }
        Command::Install(options) => report(crate::install::install(&options)),
        Command::Uninstall => report(crate::install::uninstall()),
    }
}

#[cfg(target_os = "linux")]
fn report(result: Result<Vec<String>, DoorError>) -> i32 {
    match result {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            crate::error::EXIT_OK
        }
        Err(e) => {
            eprintln!("{e}");
            e.exit_code()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &str) -> Vec<OsString> {
        line.split(' ').map(OsString::from).collect()
    }

    fn parsed(line: &str) -> Result<Command, DoorError> {
        parse(&argv(line))
    }

    fn req(role: Role, payload_fd: i32, signature_fd: Option<i32>) -> Request {
        Request {
            role,
            payload_fd,
            signature_fd,
        }
    }

    #[test]
    fn exec_lines() {
        assert_eq!(
            parsed("v1 vmm 3 4 -- __sealed-vmm"),
            Ok(Command::Exec {
                request: req(Role::Vmm, 3, Some(4)),
                mode: "__sealed-vmm".into(),
                args: vec![],
            })
        );
        assert_eq!(
            parsed("v1 jail 7 - -- run --ctl-fd 3 -- x"),
            Ok(Command::Exec {
                request: req(Role::Jail, 7, None),
                mode: "run".into(),
                args: argv("--ctl-fd 3 -- x"),
            })
        );
        for mode in ["__managed-v1", "run", "build", "probe"] {
            assert!(parsed(&format!("v1 jail 3 4 -- {mode}")).is_ok(), "{mode}");
        }
        assert_eq!(parsed("v1 jail 2147483647 3 -- probe").map(|_| ()), Ok(()));
    }

    #[test]
    fn exec_refusals() {
        let cases = [
            ("v1 vmm 3 4 -- __sealed-vmm x", DoorError::VmmArgs),
            ("v1 vmm 3 4 -- __sealed-vmm ", DoorError::VmmArgs),
            ("v1 vmm 3 4 -- __vmm-ns-v1", DoorError::Mode),
            ("v1 vmm 3 4 -- run", DoorError::Mode),
            ("v1 jail 3 4 -- __sealed-vmm", DoorError::Mode),
            ("v1 jail 3 4 -- install", DoorError::Mode),
            ("v1 jail 3 4 -- uninstall", DoorError::Mode),
            ("v1 jail 3 4 -- RUN", DoorError::Mode),
            ("v1 jail 3 4 -- ", DoorError::Mode),
            ("v1 jail 3 4 run", DoorError::Usage),
            ("v1 jail 3 4 --", DoorError::Usage),
            ("v1 jail 3 4", DoorError::Usage),
            ("v1 jail", DoorError::Usage),
            ("v1", DoorError::Usage),
            ("v1 VMM 3 4 -- __sealed-vmm", DoorError::Role),
            ("v1 iii-jail 3 4 -- run", DoorError::Role),
            ("v1 jail 2 4 -- run", DoorError::Fds),
            ("v1 jail 3 3 -- run", DoorError::Fds),
            ("v1 jail 03 4 -- run", DoorError::Fds),
            ("v1 jail +3 4 -- run", DoorError::Fds),
            ("v1 jail - 4 -- run", DoorError::Fds),
            ("v1 jail 3 -1 -- run", DoorError::Fds),
            ("v1 jail 2147483648 4 -- run", DoorError::Fds),
            ("v1 jail 3 0 -- run", DoorError::Fds),
            ("v2 jail 3 4 -- run", DoorError::Usage),
            ("", DoorError::Usage),
            ("--abi x", DoorError::Usage),
            ("uninstall x", DoorError::Usage),
            ("--help", DoorError::Usage),
        ];
        for (line, want) in cases {
            assert_eq!(parsed(line), Err(want), "{line:?}");
        }
        assert_eq!(parse(&[]), Err(DoorError::Usage));
    }

    #[test]
    fn check_lines() {
        assert_eq!(
            parsed("v1 check vmm 3 -"),
            Ok(Command::Check(req(Role::Vmm, 3, None)))
        );
        assert_eq!(
            parsed("v1 check jail 5 6"),
            Ok(Command::Check(req(Role::Jail, 5, Some(6))))
        );
        let cases = [
            ("v1 check jail 5 6 x", DoorError::Usage),
            ("v1 check jail 5 6 -- run", DoorError::Usage),
            ("v1 check jail 5", DoorError::Usage),
            ("v1 check", DoorError::Usage),
            ("v1 check foo 5 6", DoorError::Role),
            ("v1 check foo", DoorError::Role),
            ("v1 check jail 5 5", DoorError::Fds),
            ("v1 check jail x 5", DoorError::Fds),
        ];
        for (line, want) in cases {
            assert_eq!(parsed(line), Err(want), "{line:?}");
        }
        assert!(is_check(&argv("v1 check foo")));
        assert!(!is_check(&argv("v1 jail check")));
        // The exit codes of a check line: 2 for usage, 3 for the rest.
        assert_eq!(DoorError::Usage.check_exit_code(), 2);
        assert_eq!(DoorError::Role.check_exit_code(), 3);
    }

    #[test]
    fn install_lines() {
        assert_eq!(
            parsed("install"),
            Ok(Command::Install(InstallOptions::default()))
        );
        assert_eq!(
            parsed("install --trust-key a.pub --trust-build /b --trust-key /c.pub --trust-dev-key"),
            Ok(Command::Install(InstallOptions {
                trust_keys: vec!["a.pub".into(), "/c.pub".into()],
                trust_dev_key: true,
                trust_build: Some("/b".into()),
            }))
        );
        for line in [
            "install --trust-key",
            "install --trust-build",
            "install --trust-key ",
            "install --trust-dev-key --trust-dev-key",
            "install --trust-build /a --trust-build /b",
            "install --trust-keys a",
            "install a",
            "install --abi",
            "install uninstall",
        ] {
            assert_eq!(parsed(line), Err(DoorError::Usage), "{line:?}");
        }
        assert_eq!(parsed("uninstall"), Ok(Command::Uninstall));
        assert_eq!(parsed("--abi"), Ok(Command::Abi));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn main_exit_codes_without_running_anything() {
        assert_eq!(main_with(&argv("--abi")), crate::error::EXIT_OK);
        assert_eq!(
            main_with(&argv("v1 jail 3 3 -- run")),
            crate::error::EXIT_ENTRY
        );
        assert_eq!(
            main_with(&argv("v1 check jail 3 3")),
            crate::error::EXIT_CHECK
        );
        assert_eq!(main_with(&argv("v1 check")), crate::error::EXIT_ENTRY);
        assert_eq!(main_with(&argv("bogus")), crate::error::EXIT_ENTRY);
        // The test runner is not a door caller: no no_new_privs, dumpable.
        assert_eq!(
            main_with(&argv("v1 check jail 3 -")),
            crate::error::EXIT_CHECK
        );
        assert_eq!(
            main_with(&argv("v1 jail 3 - -- run")),
            crate::error::EXIT_ENTRY
        );
    }
}
