//! How an app's words are written into a line.

/// Characters that aren't seen, or that turn the direction of what follows.
/// U+FE0F isn't among them: emoji are full of it.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{fe00}'..='\u{fe0e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// Whether what follows a bracket reads as "ref", with gaps or not. After a long
/// gap nobody looks any further, and it counts as one.
fn begins_a_ref(rest: &str) -> bool {
    const FAR: usize = 64;
    let letters: String = rest
        .chars()
        .take(FAR)
        .filter(|c| !c.is_whitespace() && !unseen(*c) && *c != '\u{fe0f}')
        .take(3)
        .collect();
    letters.eq_ignore_ascii_case("ref")
        || (letters.chars().count() < 3 && rest.chars().nth(FAR - 1).is_some())
}

/// Quoted on one line and cut to `max` characters with a trailing `…`. What
/// can't be seen is written out, and so is the bracket of a `[ref`: nothing an
/// app says looks like a line or a ref of ours.
pub fn quote(s: &str, max: usize) -> String {
    let mut out = String::from('"');
    for (n, (at, c)) in s.char_indices().enumerate() {
        if n == max {
            out.push('…');
            break;
        }
        let like_a_ref = c == '[' && begins_a_ref(&s[at + 1..]);
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            _ if c as u32 > 0xffff && unseen(c) => out += &format!("\\u{{{:x}}}", c as u32),
            _ if unseen(c) || like_a_ref => out += &format!("\\u{:04x}", c as u32),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What an element is, from its class. The class is the app's own word for it,
/// so it is only compared and never printed.
pub fn role(class: &str) -> &'static str {
    let name = class.rsplit(['.', '$']).next().unwrap_or_default();
    match name {
        "Button" | "ImageButton" | "FloatingActionButton" => "button",
        "CheckBox" | "CheckedTextView" => "check_box",
        "RadioButton" => "radio_button",
        "Switch" | "SwitchCompat" | "ToggleButton" => "switch",
        "SeekBar" | "RatingBar" => "slider",
        "ProgressBar" => "progress",
        "Spinner" => "combo_box",
        "Image" | "ImageView" => "image",
        "ListView" | "GridView" | "RecyclerView" => "list",
        "ScrollView" | "HorizontalScrollView" | "NestedScrollView" => "scroll_area",
        "ViewPager" | "ViewPager2" => "pages",
        "WebView" => "web_page",
        _ if name.ends_with("EditText") || name.ends_with("CompleteTextView") => "text_field",
        "TextView" => "text",
        _ => "view",
    }
}
