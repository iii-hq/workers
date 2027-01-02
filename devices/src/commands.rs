//! The few things that need a command on the computer with the devices. There is
//! no way to run any other: what runs there runs as the person who started the
//! pool, or whom `ssh` logs in as.
//!
//! None names a device. The pool puts in the lease's own, and for a machine
//! over SSH [`line`] does.

use serde_json::{Value, json};

use crate::models::Platform;

#[derive(Debug, Clone, Copy)]
pub enum Do<'a> {
    Screenshot,
    Launch(&'a str),
    Terminate(&'a str),
    OpenUrl(&'a str),
    /// Put a text on the clipboard, for letters no key has.
    Copy(&'a str),
}

/// The body of an `exec` call, or why it can't be done.
pub fn exec(platform: Platform, what: Do<'_>) -> Result<Value, String> {
    let mut body = match platform {
        Platform::Ios => json!({ "tool": "simctl", "args": simctl(what)? }),
        Platform::Android => json!({ "tool": "adb", "args": adb(what)? }),
    };
    // A picture is no text.
    body["output"] = "bytes".into();
    if let Do::Copy(text) = what {
        body["stdin"] = text.into();
    }
    Ok(body)
}

/// A command as a machine's own shell runs it, for this one device: its words.
pub fn line(platform: Platform, device: &str, what: Do<'_>) -> Result<Vec<String>, String> {
    let (mut words, args) = match platform {
        Platform::Ios => (vec!["xcrun".to_string(), "simctl".into()], simctl(what)?),
        Platform::Android => (
            vec!["adb".to_string(), "-s".into(), device.into()],
            adb(what)?,
        ),
    };
    words.extend(args);
    if platform == Platform::Ios {
        // `simctl` wants it after the command's name.
        words.insert(3, device.to_string());
    }
    Ok(words)
}

/// Why one failed. What it wrote can hold paths of that computer.
pub fn failed(what: Do<'_>) -> &'static str {
    match what {
        Do::Launch(_) | Do::Terminate(_) => "no such app on this device, or it did not start",
        Do::OpenUrl(_) => "no app on this device opens that address",
        Do::Screenshot | Do::Copy(_) => "the device did not answer; try again",
    }
}

fn simctl(what: Do<'_>) -> Result<Vec<String>, String> {
    let args = match what {
        Do::Screenshot => vec!["io", "screenshot", "--type=png", "-"],
        Do::Launch(app) => vec!["launch", app_id(app)?],
        Do::Terminate(app) => vec!["terminate", app_id(app)?],
        Do::OpenUrl(url) => vec!["openurl", web_address(url)?],
        Do::Copy(_) => vec!["pbcopy"],
    };
    Ok(args.into_iter().map(str::to_string).collect())
}

fn adb(what: Do<'_>) -> Result<Vec<String>, String> {
    let line = match what {
        Do::Screenshot => return Ok(["exec-out", "screencap", "-p"].map(String::from).to_vec()),
        Do::Launch(app) => format!(
            "monkey -p {} -c android.intent.category.LAUNCHER 1 2>&1; true",
            app_id(app)?
        ),
        Do::Terminate(app) => format!("am force-stop {}", app_id(app)?),
        Do::OpenUrl(url) => format!(
            "am start -a android.intent.action.VIEW -d {} 2>&1",
            quoted(web_address(url)?)
        ),
        Do::Copy(_) => {
            return Err("Android takes only letters a US keyboard has".into());
        }
    };
    Ok(vec!["shell".into(), line])
}

/// `com.example.App`: nothing an option or a shell could be made of.
pub(crate) fn app_id(id: &str) -> Result<&str, String> {
    let fine = id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.len() <= 255
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if fine {
        Ok(id)
    } else {
        Err("that is no app id, such as com.example.App".into())
    }
}

pub(crate) fn web_address(url: &str) -> Result<&str, String> {
    let (scheme, _) = url.split_once(':').unwrap_or_default();
    let fine = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !url.chars().any(|c| c.is_control() || c == ' ');
    if !fine {
        return Err("that is no address, such as https://example.com or myapp://open".into());
    }
    // The device would read its computer's or its own files.
    if scheme.eq_ignore_ascii_case("file") {
        return Err("a file can't be opened by its address".into());
    }
    Ok(url)
}

/// One word for the device's shell, whatever is in it.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// What Android's own tools say instead of failing.
pub fn complaint(platform: Platform, said: &[u8]) -> Option<String> {
    if platform == Platform::Ios {
        return None;
    }
    let said = String::from_utf8_lossy(said);
    if said.contains("No activities found") {
        return Some("no such app on this device".into());
    }
    if said.contains("unable to resolve Intent") {
        return Some("no app on this device opens that address".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_command_is_the_one_meant_and_names_no_device() {
        let args = |platform, what| exec(platform, what).unwrap()["args"].clone();
        use Platform::{Android, Ios};
        assert_eq!(
            args(Ios, Do::Screenshot),
            json!(["io", "screenshot", "--type=png", "-"])
        );
        assert_eq!(
            args(Ios, Do::Launch("com.example.App")),
            json!(["launch", "com.example.App"])
        );
        assert_eq!(
            args(Android, Do::Terminate("com.example.app")),
            json!(["shell", "am force-stop com.example.app"])
        );
        assert_eq!(
            args(Android, Do::OpenUrl("https://example.com/?a='b'&c=$(id)")),
            json!([
                "shell",
                r"am start -a android.intent.action.VIEW -d 'https://example.com/?a='\''b'\''&c=$(id)' 2>&1"
            ])
        );
        let copy = exec(Ios, Do::Copy("grüße")).unwrap();
        assert_eq!(
            (copy["args"][0].as_str(), copy["stdin"].as_str()),
            (Some("pbcopy"), Some("grüße"))
        );
        assert!(exec(Android, Do::Copy("ü")).is_err());
    }

    #[test]
    fn on_a_machine_each_command_names_its_device() {
        use Platform::{Android, Ios};
        let words = |platform, device, what| line(platform, device, what).unwrap().join(" ");
        assert_eq!(
            words(Ios, "6F1D", Do::Screenshot),
            "xcrun simctl io 6F1D screenshot --type=png -"
        );
        assert_eq!(
            words(Ios, "6F1D", Do::OpenUrl("https://example.com")),
            "xcrun simctl openurl 6F1D https://example.com"
        );
        assert_eq!(
            words(Ios, "6F1D", Do::Copy("grüße")),
            "xcrun simctl pbcopy 6F1D"
        );
        assert_eq!(
            words(Android, "emulator-5554", Do::Terminate("com.example.app")),
            "adb -s emulator-5554 shell am force-stop com.example.app"
        );
        assert!(line(Android, "emulator-5554", Do::Launch("x;reboot")).is_err());
    }

    #[test]
    fn nothing_else_can_be_slipped_in() {
        for app in [
            "",
            "-w",
            "--console",
            "a b",
            "x;reboot",
            "$(id)",
            "a\nb",
            "../a",
            ".a",
        ] {
            for platform in [Platform::Ios, Platform::Android] {
                assert!(exec(platform, Do::Launch(app)).is_err(), "{app}");
            }
        }
        for url in [
            "",
            "example.com",
            "-d x:y",
            "file:///etc/passwd",
            "FILE:/x",
            "a b://x",
            "x:\ny",
        ] {
            for platform in [Platform::Ios, Platform::Android] {
                assert!(exec(platform, Do::OpenUrl(url)).is_err(), "{url}");
            }
        }
    }
}
