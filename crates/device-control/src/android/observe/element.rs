//! One element as Android writes it: where it lies, and its line.

use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;

use super::Unread;
use super::words::{quote, role};

const MAX_LABEL: usize = 512;
const MAX_ASIDE: usize = 120;

/// A rectangle, such as the visible part of an element, in pixels of the screen as it is turned.
/// The right and lower edges are outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    /// From `[left,top][right,bottom]`, cut to the screen. `None` when nothing
    /// of it can be seen.
    pub(super) fn read(bounds: &str, (width, height): (i32, i32)) -> Option<Self> {
        let (from, to) = bounds
            .strip_prefix('[')?
            .strip_suffix(']')?
            .split_once("][")?;
        let pair = |s: &str| {
            let (x, y) = s.split_once(',')?;
            Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?))
        };
        let ((left, top), (right, bottom)) = (pair(from)?, pair(to)?);
        let area = Self {
            left: left.max(0),
            top: top.max(0),
            right: right.min(width),
            bottom: bottom.min(height),
        };
        (area.left < area.right && area.top < area.bottom).then_some(area)
    }

    pub(super) fn holds(&self, (x, y): (i32, i32)) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    /// The middle, then the middles of its four sides' halves: a row can have a
    /// button of its own in its middle.
    pub(super) fn points(&self) -> [(i32, i32); 5] {
        let (w, h) = (self.right - self.left, self.bottom - self.top);
        let (x, y) = (self.left + w / 2, self.top + h / 2);
        [
            (x, y),
            (self.left + w / 4, y),
            (self.left + w * 3 / 4, y),
            (x, self.top + h / 4),
            (x, self.top + h * 3 / 4),
        ]
    }
}

/// An element as Android writes it.
#[derive(Default)]
pub struct Written {
    pub package: String,
    pub class: String,
    pub id: String,
    pub text: String,
    pub description: String,
    /// Told since Android 16. Before, an empty field gives it as its text.
    pub hint: Option<String>,
    pub bounds: String,
    pub drawn: Option<i64>,
    pub password: bool,
    pub clickable: bool,
    pub long_clickable: bool,
    pub disabled: bool,
    pub focused: bool,
    pub checkable: bool,
    pub checked: bool,
    pub selected: bool,
    pub scrollable: bool,
    /// A field that holds something. What, nobody is told.
    pub filled: bool,
}

impl Written {
    pub fn read(tag: &BytesStart<'_>) -> Result<Self, Unread> {
        let mut el = Self::default();
        for attribute in tag.attributes() {
            let attribute = attribute.map_err(|_| Unread::Broken)?;
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|_| Unread::Broken)?;
            let yes = value == "true";
            match attribute.key.as_ref() {
                "package" => el.package = value.into_owned(),
                "class" => el.class = value.into_owned(),
                "resource-id" => el.id = value.into_owned(),
                "text" => el.text = value.into_owned(),
                "content-desc" => el.description = value.into_owned(),
                "hint" => el.hint = Some(value.into_owned()),
                "bounds" => el.bounds = value.into_owned(),
                // 0 is what Android writes when it doesn't know.
                "drawing-order" => el.drawn = value.parse().ok().filter(|n| *n > 0),
                "password" => el.password = yes,
                "clickable" => el.clickable = yes,
                "long-clickable" => el.long_clickable = yes,
                "enabled" => el.disabled = value == "false",
                "focused" => el.focused = yes,
                "checkable" => el.checkable = yes,
                "checked" => el.checked = yes,
                "selected" => el.selected = yes,
                "scrollable" => el.scrollable = yes,
                _ => {}
            }
        }
        // An empty field shows its hint, and Android gives that as its text.
        if el.is_field() && el.hint.as_ref() == Some(&el.text) {
            el.text.clear();
        }
        Ok(el)
    }

    /// Something one types into. Android calls some a password that no class
    /// tells.
    pub fn is_field(&self) -> bool {
        self.password || role(&self.class) == "text_field"
    }

    /// Whether a tap on it goes no further. A slider or a list takes one without
    /// being "clickable", and a list also when it has nothing to scroll.
    pub fn takes_taps(&self) -> bool {
        self.clickable
            || self.long_clickable
            || self.checkable
            || self.scrollable
            || matches!(
                role(&self.class),
                "slider" | "text_field" | "web_page" | "list" | "scroll_area" | "pages"
            )
    }

    /// Its line without the ref, or `None` when it says and does nothing.
    pub fn line(&self) -> Option<String> {
        let field = self.is_field();
        let role = if self.password {
            "password_field"
        } else {
            role(&self.class)
        };
        let (label, aside) = if field {
            let hint = self.hint.as_ref();
            let label = Some(&self.description).filter(|s| !s.trim().is_empty());
            (label.or(hint), None)
        } else if self.text.trim().is_empty() {
            (Some(&self.description), None)
        } else {
            let aside = Some(&self.description).filter(|d| **d != self.text);
            (Some(&self.text), aside)
        };
        let label = label.filter(|s| !s.trim().is_empty());
        let does = self.clickable || self.long_clickable || self.checkable || self.scrollable;
        if label.is_none() && !does && !field {
            return None;
        }

        let mut line = role.to_string();
        match label {
            Some(label) => line += &format!(" {}", quote(label, MAX_LABEL)),
            // An icon without a name often has a telling id.
            None => {
                let id = self.id.rsplit('/').next().unwrap_or_default();
                if !id.is_empty() {
                    line += &format!(" id={}", quote(id, MAX_ASIDE));
                }
            }
        }
        if let Some(aside) = aside.filter(|s| !s.trim().is_empty()) {
            line += &format!(" description={}", quote(aside, MAX_ASIDE));
        }
        let taps_by_nature = field || role == "button" || self.checkable;
        let flags: Vec<&str> = [
            (self.clickable && !taps_by_nature, "clickable"),
            (self.long_clickable && !field, "long-clickable"),
            (self.scrollable, "scrollable"),
            (self.disabled, "disabled"),
            (self.focused, "focused"),
            (field && self.filled && self.hint.is_some(), "filled"),
            // The hint of an empty one looks the same before Android 16.
            (
                field && self.filled && self.hint.is_none(),
                "filled or empty",
            ),
            (field && !self.filled, "empty"),
            (self.checkable && self.checked, "checked"),
            (self.checkable && !self.checked, "unchecked"),
            (self.selected, "selected"),
        ]
        .into_iter()
        .filter_map(|(holds, flag)| holds.then_some(flag))
        .collect();
        if !flags.is_empty() {
            line += &format!(" ({})", flags.join(", "));
        }
        Some(line)
    }
}
