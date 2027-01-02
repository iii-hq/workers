//! Whether somebody unlocked the phone: asked from outside, and once more on the
//! phone itself in the same line that touches or types. It may be locked at any
//! moment in between, and what comes then would land on the lock screen: digits
//! as a try at its PIN.

/// Both services' own dumps, only the lines read here.
pub const ASK: &str = "dumpsys window policy 2>/dev/null | grep -E '^ *(showing|screenState)='; \
     dumpsys trust 2>/dev/null | grep -E 'deviceLocked='; exit 0";

/// The same question for a line on the phone itself: `iii_open` is true for
/// [`Lock::Open`] alone. It has to be sent once to the shell that uses it. The
/// shell may read its commands from its input, so nothing in here reads there.
pub const DEFINE_IS_OPEN: &str = "iii_open() { \
     w=$(dumpsys window policy 2>/dev/null </dev/null | grep -E '^ *(showing|screenState)='); \
     t=$(dumpsys trust 2>/dev/null </dev/null | grep -F '(current)'); \
     case \"$w\" in *showing=true*|*=SCREEN_STATE_OFF*) return 1 ;; *showing=false*) ;; \
     *) return 1 ;; esac; \
     case \"$t\" in *deviceLocked=1*) return 1 ;; esac; }\n";

/// What a command answers that [`only_if_open`] didn't run.
pub const SHUT: &str = "shut";

/// `line` if the phone is open at that moment, otherwise `otherwise`, for a
/// shell that knows [`DEFINE_IS_OPEN`].
pub fn only_if_open(line: &str, otherwise: &str) -> String {
    format!("if iii_open; then {line}; else {otherwise}; fi")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    Open,
    /// Not locked, and the screen is off.
    Dark,
    Locked,
    /// Android doesn't say. Never to be taken for open.
    Unsure,
}

/// `showing=true` is the lock screen's, `deviceLocked=1` the user's. Either
/// means locked: an alarm or a call may lie over the lock screen.
pub fn read(out: &str) -> Lock {
    let lines = || out.lines().map(str::trim);
    let showing = |what: &str| lines().any(|line| line.strip_prefix("showing=") == Some(what));
    let user = lines()
        .find(|line| line.contains("(current)") && line.contains("deviceLocked="))
        .and_then(|line| line.split("deviceLocked=").nth(1))
        .map(|rest| rest.starts_with('1'));
    if showing("true") || user == Some(true) {
        Lock::Locked
    } else if !showing("false") {
        Lock::Unsure
    } else if lines().any(|line| line == "screenState=SCREEN_STATE_OFF") {
        Lock::Dark
    } else {
        Lock::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As an emulator with Android 17 writes them.
    #[test]
    fn a_locked_phone_is_known_by_either_of_two_services() {
        let user = |locked: u8| {
            format!(
                " User \"Owner\" (id=0, flags=0xc13) (current): trusted=0, trustManaged=1, \
                 deviceLocked={locked}, strongAuthRequired=0x1\n"
            )
        };
        let other = " User \"Guest\" (id=10, flags=0x4): trusted=0, deviceLocked=1\n";
        let on = "screenState=SCREEN_STATE_ON\n";
        let off = "screenState=SCREEN_STATE_OFF\n";
        for (out, screen) in [
            (
                format!("      showing=false\n{on}{}{other}", user(0)),
                Lock::Open,
            ),
            (format!("      showing=true\n{on}{}", user(0)), Lock::Locked),
            (
                format!("      showing=false\n{on}{}", user(1)),
                Lock::Locked,
            ),
            (format!("      showing=true\n{off}"), Lock::Locked),
            (format!("      showing=false\n{off}"), Lock::Dark),
            (user(1), Lock::Locked),
            (on.to_string(), Lock::Unsure),
            (format!("{on}{}", user(0)), Lock::Unsure),
            (format!("showing=false\nshowing=true\n{on}"), Lock::Locked),
            (other.to_string(), Lock::Unsure),
            (String::new(), Lock::Unsure),
        ] {
            assert_eq!(read(&out), screen, "{out}");
            // The question on the phone itself says the same.
            let line = format!("dumpsys() {{ printf %s \"$OUT\"; }}; {DEFINE_IS_OPEN} iii_open");
            let there = std::process::Command::new("sh")
                .args(["-c", &line])
                .env("OUT", &out)
                .status()
                .unwrap();
            assert_eq!(there.success(), screen == Lock::Open, "{out}");
        }
    }
}
