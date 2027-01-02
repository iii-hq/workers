//! One reading of a phone's screen: a line for its shell, and what it answers.
//! And the way back, from a ref to the point to tap. No adb in here: a worker
//! runs the line and keeps what [`Reading::read`] gives it.

use std::fmt;

use super::input::Upright;
use super::observe::{self, Observed, Refused, Unread};
use super::{lock, over};

/// Only one dump runs at a time on a phone, so the file needs no name of its
/// own.
const FILE: &str = "/data/local/tmp/iii-screen.xml";

/// Deletes what a reading may have left on the phone: a line for a worker that
/// lets go of it. The reading does so itself unless the phone goes off or its
/// shell is killed outright.
pub const FORGET: &str = "rm -f /data/local/tmp/iii-screen.xml";

/// Whatever ends the shell deletes the file. `PIPE` is what the shell gets when
/// adb or the worker is gone and nobody reads its answer any more. A shell that
/// only had the first of these would go on after a signal.
const FORGET_AT_THE_END: &str =
    "trap 'rm -f /data/local/tmp/iii-screen.xml' EXIT; trap 'exit 1' HUP INT PIPE TERM; ";

/// What a screen says goes into the answer beside this module's own words. So
/// they are told apart by a mark that no screen can know.
pub struct Reading {
    mark: String,
}

impl Reading {
    /// `mark`: letters and digits that are new for every reading.
    pub fn new(mark: String) -> Self {
        Self { mark }
    }

    /// Asks for the lock before and after: a dump takes seconds, and the lock
    /// screen has a text as well.
    pub fn line(&self) -> String {
        let (mark, size, windows) = (&self.mark, Upright::ASK, over::ASK);
        // One byte more than is read, so that too much is known as that.
        let most = observe::MAX_XML + 1;
        let read = format!(
            "(umask 077; uiautomator dump {FILE} </dev/null 2>&1 | head -c 4096); \
             echo; echo {mark} xml; head -c {most} {FILE} 2>/dev/null; {FORGET}; \
             echo; echo {mark} size; {size}; echo; echo {mark} windows; {windows}; echo; \
             {}",
            lock::only_if_open(&format!("echo {mark} open"), &format!("echo {mark} shut"))
        );
        format!(
            "{}{FORGET_AT_THE_END}{FORGET}; {}",
            lock::DEFINE_IS_OPEN,
            lock::only_if_open(&read, &format!("echo {mark} shut"))
        )
    }

    /// Read what the line answered, whole. Give it nothing that was cut off.
    pub fn read(&self, out: &str) -> Result<Seen, NotSeen> {
        let mark = |what: &str| format!("\n{} {what}\n", self.mark);
        let out = format!("\n{}\n", out.replace("\r\n", "\n").trim_end());
        if out.ends_with(&mark("shut")) {
            return Err(NotSeen::Shut);
        }
        let parts = || {
            let out = out.strip_suffix(&mark("open"))?;
            let (said, out) = out.split_once(&mark("xml"))?;
            let (xml, out) = out.split_once(&mark("size"))?;
            let (size, windows) = out.split_once(&mark("windows"))?;
            Some((said, xml, size, windows))
        };
        let (said, xml, size, windows) = parts().ok_or(NotSeen::Unread(Unread::Broken))?;
        let upright = Upright::read(size).map_err(|_| NotSeen::Unread(Unread::Broken))?;
        let text = if xml.trim().is_empty() { said } else { xml };
        let observed = observe::read(text, &upright).map_err(NotSeen::Unread)?;
        let (width, height) = (upright.width as u32, upright.height as u32);
        let turned = upright.turns % 2 == 1;
        Ok(Seen {
            observed,
            size: if turned {
                (height, width)
            } else {
                (width, height)
            },
            front: over::read(windows, package(xml), &upright),
        })
    }
}

/// The app of the outermost element.
fn package(xml: &str) -> &str {
    let named = xml.split_once(" package=\"").and_then(|(_, rest)| {
        let (package, _) = rest.split_once('"')?;
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_');
        package.chars().all(plain).then_some(package)
    });
    named.unwrap_or_default()
}

/// Why there is no reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSeen {
    /// Locked, dark, or Android doesn't say: ask [`lock::ASK`] which.
    Shut,
    Unread(Unread),
}

/// A screen, and what lies over it.
#[derive(Debug)]
pub struct Seen {
    pub observed: Observed,
    /// Width and height of the screen as it is turned: the pixels of a
    /// screenshot and of a gesture.
    pub size: (u32, u32),
    front: Option<over::Front>,
}

impl Seen {
    /// Where to tap for `r`, a ref from `self`. `now` is the same screen, read
    /// again right before the tap.
    pub fn point(&self, r: &str, now: &Self) -> Result<(u32, u32), NoTap> {
        let covered = now.front.as_ref().map(|front| front.covered.as_slice());
        let at = self
            .observed
            .point(r, &now.observed, covered.unwrap_or(&[]));
        // A ref that is old says so, whatever is known of the windows.
        let at = at.map_err(NoTap::Refused)?;
        match &now.front {
            None => Err(NoTap::Unknown),
            Some(front) if !front.is_touched_at(at) => Err(NoTap::Refused(Refused::Covered)),
            Some(_) => Ok(at),
        }
    }
}

/// Why nothing was tapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoTap {
    Refused(Refused),
    /// Android doesn't say where a keyboard or another window lies, or not in a
    /// way known here. So it is on a screen that is turned.
    Unknown,
}

impl fmt::Display for NoTap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) => why.fmt(f),
            Self::Unknown => f.write_str(
                "nothing was tapped: Android doesn't say what lies over this screen; \
                 take a screenshot and tap by coordinate",
            ),
        }
    }
}

impl std::error::Error for NoTap {}

#[cfg(test)]
mod tests {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    use super::*;

    const SEARCH: &str = include_str!("observe/tests/android-17/search.xml");
    const LOCKED: &str = include_str!("observe/tests/android-17/locked.xml");
    const APP: &str = "com.android.settings.intelligence";

    fn windows(app: &str, over_it: &str) -> String {
        let window = |i: usize, name: &str, app: &str, touched: &str| {
            format!(
                "{i}: name={name}, id={i}, displayId=0, inputConfig=0x0, alpha=1, \
                 frame=[0,0][1080,2400], globalScale=1, applicationInfo.name={app}, \
                 applicationInfo.token=0x1, touchableRegion={touched}, ownerPid=1, ownerUid=1\n"
            )
        };
        format!(
            "  FocusedWindows:\n    displayId=0, name='a1 Search'\n  FocusRequests: <none>\n\
             Secret: key 7 was pressed\n  Display: 0\n    logicalSize=1080x2400\n    Windows:\n\
             {}{}  mMaximumObscuringOpacityForTouch: 0.8\nSecret: key 8\n",
            window(0, "b2 InputMethod", "", over_it),
            window(
                1,
                "a1 Search",
                &format!("ActivityRecord{{1 u0 {app}/.Search t5}}"),
                "[0,0][1080,2400]"
            ),
        )
    }

    /// The line for this machine's shell, with programs that answer from the
    /// files in `$D`.
    fn here(reading: &Reading, file: &std::path::Path) -> Command {
        let line = reading.line().replace(FILE, file.to_str().unwrap());
        // `locks` has a line for each time the lock is asked for.
        let programs = r#"
            dumpsys() { case "$1 $2" in
                "window policy") echo "  showing=$(head -n1 "$D/locks")"
                    tail -n +2 "$D/locks" > "$D/rest"; mv "$D/rest" "$D/locks" ;;
                "window displays") echo "mCurrentRotation=ROTATION_0" ;;
                "trust ") echo " (current): deviceLocked=0" ;;
                "input ") cat "$D/windows" ;;
            esac; }
            uiautomator() {
                cat "$D/says" >&2; [ ! -s "$D/xml" ] || cp "$D/xml" "$2"
                [ ! -e "$D/slow" ] || { touch "$D/dumped"; sleep 1; }
            }
            wm() { echo "Physical size: 1080x2400"; }
        "#;
        let mut shell = Command::new("bash");
        shell
            .args(["-c", &format!("{programs}\n{line}")])
            .env("D", file.parent().unwrap())
            // The programs of the system, whatever stands before them here.
            .env("PATH", "/usr/bin:/bin");
        // A shell can't trap a signal that was ignored when it started, as
        // under `nohup`.
        unsafe {
            shell.pre_exec(|| {
                for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGPIPE, libc::SIGTERM] {
                    libc::signal(signal, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        shell
    }

    /// A folder where the screen says `xml` and an old one lies.
    fn screen(xml: &str, says: &str, windows: &str, locks: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("iii-reading-{}", next()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("screen.xml");
        for (name, text) in [
            ("xml", xml),
            ("says", says),
            ("windows", windows),
            ("locks", locks),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        // An old screen lies there, and is never read.
        std::fs::write(&file, LOCKED).unwrap();
        file
    }

    /// Runs the line, and reads what it answered.
    fn run(xml: &str, says: &str, windows: &str, locks: &str) -> (String, Result<Seen, NotSeen>) {
        let file = screen(xml, says, windows, locks);
        let reading = Reading::new("m4rk".into());
        let ran = here(&reading, &file).output().unwrap();
        assert!(!file.exists(), "the screen was left lying there");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let out = String::from_utf8(ran.stdout).unwrap();
        let read = reading.read(&out);
        (out, read)
    }

    fn next() -> usize {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed) + std::process::id() as usize * 1000
    }

    const OPEN: &str = "false\nfalse\n";

    /// The ref of the line with these words.
    fn ref_of(seen: &Seen, words: &str) -> String {
        let line = seen
            .observed
            .text()
            .lines()
            .find(|line| line.contains(words));
        let (_, rest) = line.unwrap().split_once("[ref=").unwrap();
        rest.split_once(']').unwrap().0.to_string()
    }

    #[test]
    fn a_ref_is_tapped_where_the_keyboard_doesn_t_lie() {
        let read = |over_it: &str, app: &str| run(SEARCH, "dumped", &windows(app, over_it), OPEN);
        let (out, first) = read("<empty>", APP);
        assert!(!out.contains("Secret"), "more of the dump left the phone");
        let first = first.unwrap();
        let up = ref_of(&first, "Navigate up");
        let (x, y) = first.point(&up, &read("<empty>", APP).1.unwrap()).unwrap();
        assert!(x < 200 && y < 300, "{x} {y}");
        let below = read("[0,1500][1080,2400]", APP).1.unwrap();
        assert_eq!(first.point(&up, &below), Ok((x, y)));
        let over_it = read("[0,0][1080,300]", APP).1.unwrap();
        assert_eq!(
            first.point(&up, &over_it),
            Err(NoTap::Refused(Refused::Covered))
        );
        // Another app's window is in front than the one described.
        let other = read("<empty>", "com.example").1.unwrap();
        assert_eq!(first.point(&up, &other), Err(NoTap::Unknown));
        let nothing = run(SEARCH, "", "", OPEN).1.unwrap();
        assert_eq!(first.point(&up, &nothing), Err(NoTap::Unknown));
        assert_eq!(
            first.point("e0", &nothing),
            Err(NoTap::Refused(Refused::Unknown))
        );
    }

    #[test]
    fn a_phone_that_is_locked_before_or_meanwhile_is_not_read() {
        for locks in ["true\nfalse\n", "false\ntrue\n", "\n\n"] {
            let (out, seen) = run(SEARCH, "", &windows(APP, "<empty>"), locks);
            assert_eq!(seen.unwrap_err(), NotSeen::Shut, "{locks:?}");
            assert_eq!(out.contains("Navigate up"), locks == "false\ntrue\n");
        }
    }

    #[test]
    fn a_reading_that_is_broken_off_leaves_no_screen_on_the_phone() {
        assert_eq!(FORGET, format!("rm -f {FILE}"));
        assert!(FORGET_AT_THE_END.contains(&format!("'{FORGET}' EXIT")));
        for how in ["nobody reads", "HUP", "INT", "TERM"] {
            let file = screen(SEARCH, "", &windows(APP, "<empty>"), OPEN);
            let dir = file.parent().unwrap();
            std::fs::write(dir.join("slow"), "").unwrap();
            let mut shell = here(&Reading::new("m4rk".into()), &file)
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            for _ in 0..500 {
                if dir.join("dumped").exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(file.exists(), "{how}: the dump wasn't there yet");
            // adb or the worker is gone, or the shell is told to end.
            if how == "nobody reads" {
                drop(shell.stdout.take());
            } else {
                let kill = Command::new("kill")
                    .args(["-s", how, &shell.id().to_string()])
                    .status();
                assert!(kill.unwrap().success());
            }
            // Read to the end: one that goes on would wait for that forever.
            let ended = shell.wait_with_output().unwrap();
            assert!(!ended.status.success(), "{how}: it went on");
            assert!(!file.exists(), "{how}: the screen was left lying there");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn what_android_complains_about_is_told_and_an_old_screen_never() {
        for (says, why) in [
            ("ERROR: could not get idle state.\n", Unread::Moving),
            (
                "ERROR: null root node returned by UiTestAutomationBridge.\n",
                Unread::Nothing,
            ),
            ("", Unread::Nothing),
        ] {
            let (_, seen) = run("", says, &windows(APP, "<empty>"), OPEN);
            assert_eq!(seen.unwrap_err(), NotSeen::Unread(why), "{says}");
        }
    }

    #[test]
    fn an_answer_that_is_not_whole_is_no_screen() {
        let (out, seen) = run(SEARCH, "", &windows(APP, "<empty>"), OPEN);
        assert!(seen.is_ok());
        let reading = Reading::new("m4rk".into());
        for cut in (0..out.trim_end().len()).step_by(97) {
            assert!(reading.read(&out[..cut]).is_err(), "{cut}");
        }
        // The mark of another reading, as a screen could have it.
        assert!(Reading::new("other".into()).read(&out).is_err());
    }
}
