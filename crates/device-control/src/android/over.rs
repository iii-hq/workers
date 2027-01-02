//! Which part of the screen another window takes the touches of: a keyboard,
//! a bubble, the bars. `uiautomator` describes the window in front only and
//! says nothing of those.
//!
//! Android's input system lists its windows from the top down, with the places
//! each takes touches at (`InputDispatcher.cpp` and `WindowInfo.cpp`, the same
//! in Android 16 and 17). Some words in there are an app's own, such as a
//! window's title. So whatever doesn't read exactly as written there ends in
//! "unknown", and then nothing is tapped by ref.

use super::input::Upright;
use super::observe::Area;

/// Only these lines leave the phone: the same dump holds the last keys pressed.
pub const ASK: &str = "dumpsys input 2>/dev/null </dev/null | sed -n \
     -e '/^ *FocusedWindows:/,/^ *FocusRequests:/p' \
     -e '/^ *Display: 0$/,/^ *mMaximumObscuringOpacityForTouch:/p'";

/// The window in front, and what lies over it.
#[derive(Debug, PartialEq, Eq)]
pub struct Front {
    /// Where it takes touches itself.
    pub takes: Vec<Area>,
    /// Where another one takes them first.
    pub covered: Vec<Area>,
}

impl Front {
    pub fn is_touched_at(&self, (x, y): (u32, u32)) -> bool {
        self.takes.iter().any(|area| holds(area, x, y))
            && !self.covered.iter().any(|area| holds(area, x, y))
    }
}

fn holds(area: &Area, x: u32, y: u32) -> bool {
    let (x, y) = (i64::from(x), i64::from(y));
    (i64::from(area.left)..i64::from(area.right)).contains(&x)
        && (i64::from(area.top)..i64::from(area.bottom)).contains(&y)
}

struct Window<'a> {
    /// From the name on: it may hold anything, a comma and an `=` too.
    line: &'a str,
    config: &'a str,
    app: &'a str,
    touched: Vec<Area>,
}

/// Read what [`ASK`] answers, for the app `package` that `uiautomator`
/// described. `None` when it isn't certain.
pub fn read(out: &str, package: &str, upright: &Upright) -> Option<Front> {
    // On a phone that is turned the two count their pixels differently.
    if upright.turns != 0 || package.is_empty() {
        return None;
    }
    let mut lines = out.lines().map(str::trim);
    let focused = {
        lines.find(|line| *line == "FocusedWindows:")?;
        let name = lines.find_map(|line| line.strip_prefix("displayId=0, name='"))?;
        name.strip_suffix('\'')?
    };
    lines.find(|line| *line == "Display: 0")?;
    let size = lines.next()?.strip_prefix("logicalSize=")?;
    if size != format!("{}x{}", upright.width, upright.height) {
        return None;
    }
    lines.find(|line| *line == "Windows:")?;
    let windows = windows(lines)?;

    let is_front = |window: &Window| {
        let rest = window.line.strip_prefix(focused);
        rest.is_some_and(|rest| rest.starts_with(", id="))
    };
    let at = windows.iter().position(is_front)?;
    let front = &windows[at];
    if windows.iter().filter(|window| is_front(window)).count() != 1
        || !front.app.contains(&format!(" {package}/"))
    {
        return None;
    }
    let has = |window: &Window, flag: &str| window.config.split(" | ").any(|one| one == flag);
    let covered = windows[..at]
        .iter()
        // One that only watches lets the touch through.
        .filter(|w| {
            !["NOT_VISIBLE", "NOT_TOUCHABLE", "SPY"]
                .iter()
                .any(|f| has(w, f))
        })
        .flat_map(|window| window.touched.iter().copied())
        .collect();
    Some(Front {
        takes: front.touched.clone(),
        covered,
    })
}

/// The windows of one display, each on a line of its own with its number, and
/// between them nothing but how they are turned. A title with a line break in
/// it breaks that, and all of it is unknown.
fn windows<'a>(lines: impl Iterator<Item = &'a str>) -> Option<Vec<Window<'a>>> {
    let mut windows = Vec::new();
    for line in lines {
        if line.starts_with("mMaximumObscuringOpacityForTouch:") {
            return Some(windows);
        }
        if let Some(rest) = line.strip_prefix(&format!("{}: name=", windows.len())) {
            windows.push(window(rest)?);
            continue;
        }
        let is_a_row = line.split_whitespace().count() == 3
            && line.split_whitespace().all(|n| n.parse::<f64>().is_ok());
        if !(is_a_row || line.starts_with("transform (")) {
            return None;
        }
    }
    None
}

/// What an app writes itself stands before all of this, so each is looked for
/// from the end.
fn window(line: &str) -> Option<Window<'_>> {
    let (rest, touched) = line.rsplit_once(", touchableRegion=")?;
    let (touched, _) = touched.split_once(", ownerPid=")?;
    let (rest, app) = rest.rsplit_once(", applicationInfo.name=")?;
    let (rest, config) = rest.rsplit_once(", inputConfig=")?;
    let (config, _) = config.split_once(", alpha=")?;
    // The others stand on displays of their own.
    rest.ends_with(", displayId=0").then_some(())?;
    Some(Window {
        line,
        config,
        app,
        touched: region(touched)?,
    })
}

/// `<empty>`, or `[left,top][right,bottom]` with a `|` between them.
fn region(text: &str) -> Option<Vec<Area>> {
    if text == "<empty>" {
        return Some(Vec::new());
    }
    let area = |one: &str| {
        let (from, to) = one.strip_prefix('[')?.strip_suffix(']')?.split_once("][")?;
        let pair = |at: &str| {
            let (x, y) = at.split_once(',')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        };
        let ((left, top), (right, bottom)) = (pair(from)?, pair(to)?);
        Some(Area {
            left,
            top,
            right,
            bottom,
        })
    };
    text.split('|').map(area).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "ActivityRecord{1f2e u0 com.example.app/.Main t12}";

    fn line(name: &str, config: &str, app: &str, touched: &str) -> String {
        format!(
            "name={name}, id=7, displayId=0, inputConfig={config}, alpha=1, frame=[0,0][1080,2400], \
             globalScale=1, applicationInfo.name={app}, applicationInfo.token=0xb4, \
             touchableRegion={touched}, ownerPid=812, ownerUid=10120, dispatchingTimeout=5000ms, \
             token=0xb4, touchOcclusionMode=BLOCK_UNTRUSTED\n    transform (ROT_0) (TRANSLATE)\n        \
             1.0000  0.0000  -0.0000\n        0.0000  1.0000  -1541.0000\n        0.0000  0.0000  1.0000"
        )
    }

    fn dump(windows: &[String]) -> String {
        let list: String = windows
            .iter()
            .enumerate()
            .map(|(i, window)| format!("      {i}: {window}\n"))
            .collect();
        format!(
            "  FocusedWindows:\n    displayId=0, name='a1b2 Main'\n  FocusRequests: <none>\n  \
             Display: 0\n    logicalSize=1080x2400\n        transform (ROT_0) (IDENTITY)\n    \
             Windows:\n{list}  mMaximumObscuringOpacityForTouch: 0.800000\n"
        )
    }

    fn upright(turns: u8) -> Upright {
        Upright {
            width: 1080.0,
            height: 2400.0,
            turns,
        }
    }

    fn asked(windows: &[String]) -> Option<Front> {
        read(&dump(windows), "com.example.app", &upright(0))
    }

    fn main() -> String {
        line("a1b2 Main", "0x0", APP, "[0,0][1080,2400]")
    }

    #[test]
    fn a_keyboard_takes_its_part_and_what_can_t_be_touched_takes_none() {
        let front = asked(&[
            line(
                "1 Corners",
                "NOT_FOCUSABLE | NOT_TOUCHABLE",
                "",
                "[0,0][1080,2400]",
            ),
            line("2 Gone", "NOT_VISIBLE", "", "[0,0][1080,2400]"),
            line("3 Edge", "NOT_FOCUSABLE | SPY", "", "[0,0][1080,2400]"),
            line(
                "4 Bars",
                "NOT_FOCUSABLE | TRUSTED_OVERLAY",
                "",
                "[0,0][1080,84]|[0,2337][1080,2400]",
            ),
            line("5 InputMethod", "NOT_FOCUSABLE", "", "[0,1541][1080,2400]"),
            line("6 None", "NOT_FOCUSABLE", "", "<empty>"),
            main(),
            line("7 Below", "0x0", "", "[0,0][1080,2400]"),
        ])
        .unwrap();
        assert_eq!(front.covered.len(), 3);
        assert!(front.is_touched_at((500, 1540)) && !front.is_touched_at((500, 1541)));
        assert!(!front.is_touched_at((500, 83)) && !front.is_touched_at((1080, 500)));
    }

    #[test]
    fn whatever_isn_t_certain_is_unknown() {
        assert!(asked(&[main()]).is_some());
        // Turned, of another size, or of another app than the one described.
        let one = dump(&[main()]);
        assert_eq!(read(&one, "com.example.app", &upright(1)), None);
        assert_eq!(
            read(
                &one.replace("1080x2400", "1440x3120"),
                "com.example.app",
                &upright(0)
            ),
            None
        );
        assert_eq!(read(&one, "com.example", &upright(0)), None);
        assert_eq!(read(&one, "", &upright(0)), None);
        // The one in front is not there, or there twice.
        assert_eq!(asked(&[line("c3 Other", "0x0", APP, "[0,0][9,9]")]), None);
        assert_eq!(asked(&[main(), main()]), None);
        // Cut off, empty, or written another way.
        let whole = one.find("mMaximumObscuringOpacityForTouch:").unwrap();
        for cut in (0..whole).step_by(7) {
            assert_eq!(
                read(&one[..cut], "com.example.app", &upright(0)),
                None,
                "{cut}"
            );
        }
        for (from, to) in [
            (", ownerPid=", ", owner="),
            ("touchableRegion=[", "touchableRegion=Region(["),
            ("0: name=", "1: name="),
            ("transform (ROT_0) (T", "turned (ROT_0) (T"),
            ("displayId=0, inputConfig", "displayId=2, inputConfig"),
        ] {
            assert!(one.contains(from), "{from}");
            assert_eq!(
                read(&one.replacen(from, to, 1), "com.example.app", &upright(0)),
                None,
                "{to}"
            );
        }
    }

    #[test]
    fn a_window_s_own_words_don_t_make_it_disappear() {
        let whole = "[0,0][1080,2400]";
        for name in [
            "9 x, id=1, displayId=0, inputConfig=NOT_TOUCHABLE, alpha=1, touchableRegion=<empty>, ownerPid=1",
            "9 x, inputConfig=SPY, alpha=0",
            "a1b2 Main, id=5",
        ] {
            let front = asked(&[line(name, "NOT_FOCUSABLE", "", whole), main()]);
            assert!(
                front.is_none_or(|front| !front.is_touched_at((500, 500))),
                "{name}"
            );
        }
        for name in [
            "9 x\n  mMaximumObscuringOpacityForTouch: 1",
            "9 x, id=1, displayId=0, inputConfig=SPY, alpha=1, applicationInfo.name=, \
             touchableRegion=<empty>, ownerPid=1\n      1: name=y",
            "9 x\n    Windows:\n      0: name=a1b2 Main",
        ] {
            assert_eq!(
                asked(&[line(name, "NOT_FOCUSABLE", "", whole), main()]),
                None,
                "{name}"
            );
        }
    }
}
