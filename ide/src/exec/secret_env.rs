//! `secret_env` of `shell::exec` / `shell::exec_bg`: variables whose values
//! the `secrets` worker hands out right before the program starts. The caller
//! names a secret and isn't given it: the value goes into the program's
//! environment and nowhere else, and [`Active`] keeps it out of the output.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::calls::CallFwd;
use crate::exec::error::ExecError;
use crate::exec::policy::{is_invalid_env_key, refused_env_key};
use crate::exec::scrub::Active;
use crate::target::Target;

/// Variables one call may take from `secrets`.
const MAX_VARIABLES: usize = 8;
/// A reference is this and the 32 hex digits of the secret's id.
const REFERENCE: &str = "secret://once.";
const RESOLVE: &str = "secrets::resolve";
/// S-code of a call that didn't run because a secret could not be had.
const UNRESOLVED: &str = "S223";
/// What a call returns that was stopped after its secrets were read and before
/// the program started.
pub const STOPPED: &str = "the call was stopped before the command started, so nothing ran. A \
                           secret read for it is used up.";

/// What a secret is for, in the one form that counts: the object is saved with
/// the secret, shown to the person, and has to be equal (as JSON) when the
/// secret is read.
///
/// `command`, `args` and `cwd` are as the request wrote them: nothing is split
/// or resolved, and `cwd` is absolute. `var` is the variable the value goes
/// into, so each variable has an object, and a secret, of its own.
pub fn command_identity(command: &str, args: &[String], cwd: &str, var: &str) -> Value {
    json!({ "command": command, "args": args, "cwd": cwd, "var": var })
}

/// The rest of a call that `secret_env` is checked against, as the request
/// has it.
pub struct Call<'a> {
    pub target: &'a Target,
    pub command: &'a str,
    pub args: Option<&'a [String]>,
    pub cwd: Option<&'a str>,
    pub env: Option<&'a BTreeMap<String, String>>,
    pub has_stdin: bool,
}

impl Call<'_> {
    /// The [`command_identity`] of this call for the variable `var`, or why no
    /// secret can be used in it.
    fn identity(&self, var: &str) -> Result<Value, &'static str> {
        // These two change what the command does without being part of what
        // the person saw.
        if self.has_stdin || self.env.is_some_and(|env| !env.is_empty()) {
            return Err(
                "a secret is entered for one exact command, so env and stdin can't be added \
                 to it. Put them into command and args, where the person sees them",
            );
        }
        let Some(args) = self.args else {
            return Err(
                "secret_env needs args, a list with every argument on its own ([] for \
                 none), and only the program in command",
            );
        };
        // Any other folder could be a different one by the time the command runs.
        let Some(cwd) = self.cwd.filter(|cwd| Path::new(cwd).is_absolute()) else {
            return Err("secret_env needs cwd, the absolute path of the folder to run in");
        };
        Ok(command_identity(self.command, args, cwd, var))
    }
}

/// One variable of a checked `secret_env`.
#[derive(Debug)]
struct Wanted {
    name: String,
    reference: String,
    /// See [`command_identity`].
    identity: Value,
}

/// A checked `secret_env`: nothing is read yet.
#[derive(Debug)]
pub struct SecretEnv(Vec<Wanted>);

/// Whether `text` is `secret://once.<32 hex>`, as the `secrets` worker makes them.
fn is_reference(text: &str) -> bool {
    text.strip_prefix(REFERENCE).is_some_and(|id| {
        id.len() == 32
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}

impl SecretEnv {
    /// Checks the field against the rest of the call, `None` when it names
    /// nothing. No message repeats what stood where a reference belongs: it
    /// may be the value itself.
    pub fn check(
        secret_env: Option<BTreeMap<String, String>>,
        call: Call<'_>,
    ) -> Result<Option<Self>, ExecError> {
        let Some(references) = secret_env.filter(|names| !names.is_empty()) else {
            return Ok(None);
        };
        let refuse = |message: String| Err(ExecError::new("S210", message));
        if matches!(call.target, Target::Sandbox { .. }) {
            return refuse(
                "secret_env works on the host only: the sandbox exec protocol takes no \
                 environment. Drop secret_env, or use target: host."
                    .into(),
            );
        }
        if references.len() > MAX_VARIABLES {
            return refuse(format!(
                "secret_env takes at most {MAX_VARIABLES} variables"
            ));
        }
        let mut wanted: Vec<Wanted> = Vec::with_capacity(references.len());
        for (name, reference) in references {
            if is_invalid_env_key(&name) {
                return refuse(
                    "a key of secret_env is not an environment variable name \
                     ([A-Za-z_][A-Za-z0-9_]*)"
                        .into(),
                );
            }
            if !is_reference(&reference) {
                return refuse(format!(
                    "{name} in secret_env is not a secret://once.<id> reference. Only a secret \
                     the user entered for this command can be used here; ask for it with \
                     harness::ask::secret"
                ));
            }
            if let Some(reason) = refused_env_key(&name) {
                return refuse(format!("secret_env can't set {name}: {reason}"));
            }
            if let Some(other) = wanted.iter().find(|other| other.reference == reference) {
                return refuse(format!(
                    "{} and {name} name the same secret, which is for one variable and can be \
                     read once",
                    other.name
                ));
            }
            let identity = match call.identity(&name) {
                Ok(identity) => identity,
                Err(reason) => return refuse(reason.into()),
            };
            wanted.push(Wanted {
                name,
                reference,
                identity,
            });
        }
        #[cfg(target_os = "linux")]
        if crash_service_gets_dumps() {
            return refuse(
                "secret_env can't be used by this worker: Linux would hand a crashed program, \
                 with its environment, to the system's crash service. secret_env needs a hard \
                 limit for core dumps of 1 or more, and a core pattern \
                 (/proc/sys/kernel/core_pattern) that can be read and is no socket."
                    .into(),
            );
        }
        Ok(Some(Self(wanted)))
    }

    /// Reads every value, or none counts: the first failure ends it, and so does
    /// a call that is `stopped`. What was not read by then can still be used.
    pub async fn resolve(
        &self,
        secrets: &dyn CallFwd,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<SecretValues, ExecError> {
        let mut values: Vec<Variable> = Vec::with_capacity(self.0.len());
        for wanted in &self.0 {
            if stopped() {
                return Err(ExecError::new(UNRESOLVED, STOPPED));
            }
            let (value, open) = wanted.read(secrets).await.map_err(|reason| {
                let used_up = if values.is_empty() {
                    ""
                } else {
                    " A secret read before it is used up."
                };
                let Wanted {
                    name, reference, ..
                } = wanted;
                ExecError::new(
                    UNRESOLVED,
                    format!(
                        "{reference} for {name} could not be read: {reason}. The command did \
                         not run.{used_up}"
                    ),
                )
            })?;
            values.push(Variable {
                name: wanted.name.clone(),
                value,
                open,
            });
        }
        Ok(SecretValues(values))
    }
}

impl Wanted {
    async fn read(&self, secrets: &dyn CallFwd) -> Result<(String, bool), String> {
        let payload = json!({ "ref": self.reference, "for": self.identity });
        match secrets.call(RESOLVE, payload).await {
            Ok(reply) => value_in(reply),
            Err(error) => Err(why(&error)),
        }
    }
}

/// The value in a `secrets::resolve` answer, and whether it is an open one.
fn value_in(mut reply: Value) -> Result<(String, bool), String> {
    let is = |field: &str| reply.get(field) == Some(&Value::Bool(true));
    let open = is("open");
    // A saved secret can be read again and again, and nobody entered it for this
    // command.
    if !is("once") {
        return Err(
            "the `secrets` worker did not say that it is for one use; it may be too old for this"
                .into(),
        );
    }
    match reply.get_mut("value").map(Value::take) {
        Some(Value::String(value)) if value.contains('\0') => {
            Err("it holds a zero byte, which no environment variable can".into())
        }
        Some(Value::String(value)) if !value.is_empty() => Ok((value, open)),
        _ => Err("the `secrets` worker answered without a value".into()),
    }
}

/// Why a secret could not be read, in our words and with the code. The other
/// worker's message is never passed on.
fn why(error: &Error) -> String {
    let Error::Remote { code, .. } = error else {
        return "the `secrets` worker did not answer".into();
    };
    let words = match code.as_str() {
        "SECRET_NOT_FOUND" => {
            "the `secrets` worker does not know it: it was never saved or is forgotten, or that \
             worker is too old for this"
        }
        "SECRET_FORBIDDEN" => {
            "it was saved for another worker, command or variable; command, args, cwd and the \
             variable's name have to be exactly the ones it was saved for"
        }
        "SECRET_USED" => "it is used up; a secret is read once, whatever comes of it",
        "SECRET_EXPIRED" => "its time is up",
        "INVALID_REFERENCE" | "INVALID_REQUEST" => {
            "the `secrets` worker refuses the request; it may be too old for this"
        }
        "KEY_UNAVAILABLE" | "KEY_MISMATCH" | "VAULT_ERROR" | "DECRYPT_FAILED" => {
            "the `secrets` worker can't open its store"
        }
        code if code.eq_ignore_ascii_case("function_not_found") => {
            return "the `secrets` worker is not running".into();
        }
        // A code nobody here knows is another worker's text.
        _ => return "the `secrets` worker answered with an error".into(),
    };
    format!("{words} ({code})")
}

struct Variable {
    name: String,
    value: String,
    /// Entered in an open field, like a user name: only the command's own output
    /// is scrubbed of it.
    open: bool,
}

/// The values of one call.
pub struct SecretValues(Vec<Variable>);

impl SecretValues {
    /// Puts the values into the environment `command` starts with. As long as the
    /// returned guard lives, other commands' output is scrubbed of them, except for
    /// the open ones.
    pub fn give_to(&self, command: &mut Command) -> Active {
        for variable in &self.0 {
            command.env(&variable.name, &variable.value);
        }
        #[cfg(unix)]
        no_core_dump(command);
        let pairs = |with_open: bool| -> Vec<(String, String)> {
            self.0
                .iter()
                .filter(|variable| with_open || !variable.open)
                .map(|variable| (variable.name.clone(), variable.value.clone()))
                .collect()
        };
        Active::new(&pairs(true), &pairs(false))
    }
}

/// A core dump would write the program's environment to disk.
#[cfg(unix)]
fn no_core_dump(command: &mut Command) {
    // Linux hands dumps to a program whatever the limit is, except for a limit of
    // 1, which is too small for a file as well. [`SecretEnv::check`] refuses the
    // call where that is out of reach or doesn't help.
    let size: libc::rlim_t = if cfg!(target_os = "linux") { 1 } else { 0 };
    // SAFETY: the hook runs in the forked child before exec and only makes two
    // plain system calls on a struct of its own.
    unsafe {
        command.pre_exec(move || {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit(libc::RLIMIT_CORE, &mut limit) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            // A hard limit can only go down.
            limit.rlim_max = limit.rlim_max.min(size);
            limit.rlim_cur = limit.rlim_max;
            if libc::setrlimit(libc::RLIMIT_CORE, &limit) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Whether a crash of a program started here would reach a crash service, which
/// can read the environment as well as the dump.
#[cfg(target_os = "linux")]
fn crash_service_gets_dumps() -> bool {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: a plain system call on a struct of its own.
    if unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) } == -1 {
        return true;
    }
    let pattern = std::fs::read_to_string("/proc/sys/kernel/core_pattern").ok();
    gets_dumps(pattern.as_deref(), limit.rlim_max, || {
        limit.rlim_max = 1;
        // SAFETY: as above. The soft limit stays.
        unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) == 0 }
    })
}

/// [`crash_service_gets_dumps`] for the system's core pattern, `None` where it
/// can't be read, and a hard limit, which this worker may be allowed to raise to 1.
#[cfg(target_os = "linux")]
fn gets_dumps(pattern: Option<&str>, hard: libc::rlim_t, raise: impl FnOnce() -> bool) -> bool {
    match pattern.and_then(|pattern| pattern.chars().next()) {
        // A socket gets the dump whatever the limit is, and it can be one where
        // the pattern can't be read.
        Some('@') | None => true,
        // A program gets it for any limit but 1.
        Some('|') => hard == 0 && !raise(),
        // A file, for which 0 and 1 are both too small.
        Some(_) => false,
    }
}

/// The names only.
impl fmt::Debug for SecretValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(self.0.iter().map(|variable| &variable.name))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static HOST: Target = Target::Host;
    const ROOT: &str = if cfg!(windows) { "C:\\" } else { "/" };

    const ONCE: &str = "secret://once.00112233445566778899aabbccddeeff";
    const OTHER: &str = "secret://once.ffeeddccbbaa99887766554433221100";

    /// A call a secret can be for.
    fn call(env: Option<&BTreeMap<String, String>>, has_stdin: bool) -> Call<'_> {
        Call {
            target: &HOST,
            command: "true",
            args: Some(&[]),
            cwd: Some(ROOT),
            env,
            has_stdin,
        }
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    fn refusal(pairs: &[(&str, &str)]) -> String {
        let error = SecretEnv::check(Some(map(pairs)), call(None, false)).unwrap_err();
        assert_eq!(error.code, "S210");
        error.message
    }

    #[test]
    fn a_secret_is_bound_to_command_folder_and_variable() {
        assert_eq!(
            command_identity("npm", &["publish".into()], "/app/../app", "NPM_TOKEN"),
            json!({
                "command": "npm",
                "args": ["publish"],
                "cwd": "/app/../app",
                "var": "NPM_TOKEN",
            })
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_crash_service_gets_no_program_with_a_secret() {
        const PROGRAM: Option<&str> = Some("|/usr/lib/systemd/systemd-coredump %P");
        const SOCKET: Option<&str> = Some("@/run/coredump.socket");
        for (pattern, hard, may_raise, gets) in [
            (PROGRAM, 0, false, true),
            (PROGRAM, 0, true, false),
            (PROGRAM, 1, false, false),
            (None, 0, true, true),
            (None, libc::RLIM_INFINITY, false, true),
            (SOCKET, 1, true, true),
            (SOCKET, libc::RLIM_INFINITY, true, true),
            (Some("core.%p"), 0, false, false),
        ] {
            let seen = gets_dumps(pattern, hard, || may_raise);
            assert_eq!(seen, gets, "{pattern:?} {hard} {may_raise}");
        }
    }

    #[test]
    fn nothing_named_is_nothing_to_do() {
        for none in [None, Some(BTreeMap::new())] {
            assert!(SecretEnv::check(none, call(None, true)).unwrap().is_none());
        }
    }

    #[test]
    fn anything_but_a_one_use_reference_is_refused_and_not_repeated() {
        for other in [
            "made-up-value-1234",
            "env://MADE_UP",
            "secret://MADE_UP",
            "secret://once.",
            "secret://once.00ff",
            "secret://once.00112233445566778899AABBCCDDEEFF",
            "secret://once.00112233445566778899aabbccddeeff0",
            " secret://once.00112233445566778899aabbccddeeff",
        ] {
            let message = refusal(&[("TOKEN", other)]);
            assert!(message.contains("TOKEN"), "{message}");
            assert!(message.contains("harness::ask::secret"), "{message}");
            assert!(!message.replace("secret://once.<id>", "").contains(other));
        }
        // Neither is a value that stands where the name belongs.
        let message = refusal(&[("made-up-value-1234", ONCE)]);
        assert!(!message.contains("made-up-value"), "{message}");
    }

    #[test]
    fn variables_that_choose_code_are_refused() {
        for name in [
            "PATH",
            "HOME",
            "LD_PRELOAD",
            "LD_ANYTHING",
            "DYLD_INSERT_LIBRARIES",
            "NODE_OPTIONS",
            "PYTHONPATH",
            "PERL5LIB",
        ] {
            let message = refusal(&[(name, ONCE)]);
            assert!(message.contains(name), "{message}");
            assert!(message.contains("which code"), "{message}");
        }
    }

    #[test]
    fn variables_that_send_the_value_away_or_run_it_are_refused() {
        for (name, reason) in [
            ("HTTP_PROXY", "traffic"),
            ("https_proxy", "traffic"),
            ("ALL_PROXY", "traffic"),
            ("NPM_CONFIG_REGISTRY", "the address"),
            ("npm_config_registry", "the address"),
            ("PIP_INDEX_URL", "the address"),
            ("GOPROXY", "the address"),
            ("LESSOPEN", "as a command"),
            ("LESSCLOSE", "as a command"),
            ("GIT_SSH_COMMAND", "as a command"),
            ("SSH_ASKPASS", "as a command"),
            ("GIT_CONFIG_VALUE_0", "git's settings"),
            ("CURL_HOME", "settings"),
        ] {
            let message = refusal(&[(name, ONCE)]);
            assert!(message.contains(name), "{message}");
            assert!(message.contains(reason), "{message}");
        }
        for name in ["NPM_TOKEN", "GIT_TOKEN", "DATABASE_URL", "GITHUB_TOKEN"] {
            let one = map(&[(name, ONCE)]);
            assert!(SecretEnv::check(Some(one), call(None, false)).is_ok());
        }
    }

    #[test]
    fn eight_variables_and_no_more() {
        let many = |count: usize| -> BTreeMap<String, String> {
            (0..count)
                .map(|i| (format!("V{i}"), format!("{REFERENCE}{i:032x}")))
                .collect()
        };
        assert!(SecretEnv::check(Some(many(8)), call(None, false)).is_ok());
        let error = SecretEnv::check(Some(many(9)), call(None, false)).unwrap_err();
        assert!(error.message.contains("at most 8"), "{}", error.message);
    }

    #[test]
    fn a_secret_takes_no_env_and_no_stdin() {
        let once = || Some(map(&[("TOKEN", ONCE)]));
        let env = map(&[("REGISTRY", "https://example.com")]);
        for call in [call(Some(&env), false), call(None, true)] {
            let error = SecretEnv::check(once(), call).unwrap_err();
            assert!(error.message.contains("one exact command"));
        }
        assert!(SecretEnv::check(once(), call(None, false)).is_ok());
    }

    #[test]
    fn a_secret_needs_args_and_an_absolute_folder() {
        let once = || Some(map(&[("TOKEN", ONCE)]));
        let without_args = Call {
            args: None,
            ..call(None, false)
        };
        let error = SecretEnv::check(once(), without_args).unwrap_err();
        assert!(error.message.contains("needs args"), "{}", error.message);
        for cwd in [None, Some("app"), Some("./app"), Some("~/app"), Some("")] {
            let elsewhere = Call {
                cwd,
                ..call(None, false)
            };
            let error = SecretEnv::check(once(), elsewhere).unwrap_err();
            assert!(error.message.contains("needs cwd"), "{}", error.message);
        }
    }

    #[test]
    fn a_secret_goes_into_one_variable() {
        let message = refusal(&[("A", ONCE), ("B", ONCE)]);
        assert!(message.contains("A and B"), "{message}");
        let two = map(&[("A", ONCE), ("B", OTHER)]);
        assert!(SecretEnv::check(Some(two), call(None, false)).is_ok());
    }

    #[test]
    fn a_sandbox_is_refused() {
        let target = Target::Sandbox {
            sandbox_id: uuid::Uuid::nil(),
        };
        let call = Call {
            target: &target,
            ..call(None, false)
        };
        let error = SecretEnv::check(Some(map(&[("TOKEN", ONCE)])), call).unwrap_err();
        assert_eq!(error.code, "S210");
        assert!(error.message.contains("host only"), "{}", error.message);
    }

    #[test]
    fn debug_shows_names_only() {
        let values = SecretValues(vec![Variable {
            name: "TOKEN".into(),
            value: "made-up-value-1234".into(),
            open: false,
        }]);
        assert_eq!(format!("{values:?}"), r#"{"TOKEN"}"#);
    }
}
