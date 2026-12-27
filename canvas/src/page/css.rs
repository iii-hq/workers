//! The addresses in a style: `url()` and `@import`. Everything else of it is
//! copied as it was written.

/// Where an address stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Url,
    Import,
}

/// What becomes of an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    Keep,
    /// Another address in its place.
    Address(String),
    /// Of an import: the style itself, in the import's place.
    Style(String),
    /// Of an import: nothing.
    Drop,
}

/// Goes through `css` and asks `turn` about each address in it.
pub fn rewrite(css: &str, turn: &mut dyn FnMut(Place, &str) -> Turn) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    // What stands before decides whether `url(` is a word of its own.
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let taken = if rest.starts_with("/*") {
            copy(&mut out, rest, comment(rest))
        } else if c == '"' || c == '\'' {
            copy(&mut out, rest, string(rest).0)
        } else if c == '\\' {
            copy(
                &mut out,
                rest,
                1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            )
        } else if starts(rest, "@import") && ends_word(&rest[7..]) {
            import(&mut out, rest, turn)
        } else if (starts(rest, "@namespace") && ends_word(&rest[10..]))
            || (starts(rest, "@charset") && ends_word(&rest[8..]))
        {
            copy(&mut out, rest, statement(rest))
        } else if !is_name(before) && starts(rest, "url(") {
            address(&mut out, rest, turn)
        } else {
            copy(&mut out, rest, c.len_utf8())
        };
        before = rest[..taken].chars().next_back().unwrap_or(' ');
        rest = &rest[taken..];
    }
    out
}

fn copy(out: &mut String, from: &str, length: usize) -> usize {
    out.push_str(&from[..length]);
    length
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

fn starts(text: &str, word: &str) -> bool {
    text.get(..word.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(word))
}

fn ends_word(after: &str) -> bool {
    !after.chars().next().is_some_and(is_name)
}

/// How long the comment at the start of `text` is.
fn comment(text: &str) -> usize {
    text[2..].find("*/").map_or(text.len(), |end| end + 4)
}

/// How long the string at the start of `text` is, and what it says. A line
/// break ends one that was never closed.
fn string(text: &str) -> (usize, String) {
    let quote = text.chars().next().unwrap_or('"');
    let mut said = String::new();
    let mut at = quote.len_utf8();
    while let Some(c) = text[at..].chars().next() {
        match c {
            c if c == quote => return (at + c.len_utf8(), said),
            '\n' => return (at, said),
            '\\' => at += escape(&text[at..], &mut said),
            c => {
                said.push(c);
                at += c.len_utf8();
            }
        }
    }
    (at, said)
}

/// Reads one `\` escape into `said` and says how long it is.
fn escape(text: &str, said: &mut String) -> usize {
    let hex: String = text[1..]
        .chars()
        .take(6)
        .take_while(char::is_ascii_hexdigit)
        .collect();
    if hex.is_empty() {
        let Some(c) = text[1..].chars().next() else {
            return 1;
        };
        if c != '\n' {
            said.push(c);
        }
        return 1 + c.len_utf8();
    }
    let c = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
    said.push(c.filter(|c| *c != '\0').unwrap_or('\u{fffd}'));
    let length = 1 + hex.len();
    let space = text[length..].starts_with([' ', '\n', '\t']);
    length + usize::from(space)
}

/// The end of a `url(`: its whole length and the address. `None` when it is
/// broken, which a browser drops too.
fn url(text: &str) -> Option<(usize, String)> {
    let inside = &text[4..];
    let start = inside.len() - inside.trim_start().len();
    let from = &inside[start..];
    let (length, said) = if from.starts_with(['"', '\'']) {
        string(from)
    } else {
        let mut said = String::new();
        let mut at = 0;
        loop {
            match from[at..].chars().next()? {
                ')' => break,
                '\\' => at += escape(&from[at..], &mut said),
                c if c.is_whitespace() => break,
                '"' | '\'' | '(' => return None,
                c => {
                    said.push(c);
                    at += c.len_utf8();
                }
            }
        }
        (at, said)
    };
    let after = &from[length..];
    let space = after.len() - after.trim_start().len();
    after[space..]
        .starts_with(')')
        .then_some((4 + start + length + space + 1, said))
}

fn address(out: &mut String, text: &str, turn: &mut dyn FnMut(Place, &str) -> Turn) -> usize {
    let Some((length, said)) = url(text) else {
        return copy(out, text, 4);
    };
    match turn(Place::Url, &said) {
        Turn::Address(address) => {
            write_url(out, &address);
            length
        }
        _ => copy(out, text, length),
    }
}

fn write_url(out: &mut String, address: &str) {
    out.push_str("url(\"");
    for c in address.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' | '\x0c' => out.push_str("\\a "),
            c => out.push(c),
        }
    }
    out.push_str("\")");
}

/// How long the statement at the start of `text` is, its `;` with it.
fn statement(text: &str) -> usize {
    let mut at = 0;
    let mut depth = 0_i32;
    while let Some(c) = text[at..].chars().next() {
        let here = &text[at..];
        if here.starts_with("/*") {
            at += comment(here);
            continue;
        }
        match c {
            '"' | '\'' => {
                at += string(here).0.max(1);
                continue;
            }
            '\\' => at += 1,
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth <= 0 => return at + 1,
            // An import that lost its `;` ends where the next rule opens.
            '{' | '}' if depth <= 0 => return at,
            _ => {}
        }
        at += text[at..].chars().next().map_or(0, char::len_utf8);
    }
    text.len()
}

fn import(out: &mut String, text: &str, turn: &mut dyn FnMut(Place, &str) -> Turn) -> usize {
    let length = statement(text);
    let said = text[7..length].trim_end_matches(';').trim();
    let found = if starts(said, "url(") {
        url(said)
    } else if said.starts_with(['"', '\'']) {
        Some(string(said))
    } else {
        None
    };
    let Some((to, address)) = found else {
        return copy(out, text, length);
    };
    match turn(Place::Import, &address) {
        Turn::Keep => copy(out, text, length),
        Turn::Drop => length,
        Turn::Address(address) => {
            out.push_str("@import ");
            write_url(out, &address);
            out.push_str(&said[to..]);
            out.push(';');
            length
        }
        Turn::Style(style) => {
            out.push_str(&under(said[to..].trim(), &style));
            length
        }
    }
}

/// `style` under what the import asked for: a layer, a support, a medium.
fn under(condition: &str, style: &str) -> String {
    let mut rest = condition;
    let mut around = Vec::new();
    if starts(rest, "layer(") {
        let end = rest.find(')').map_or(rest.len(), |end| end + 1);
        around.push(format!("@layer {}", rest[6..end].trim_end_matches(')')));
        rest = rest[end..].trim_start();
    } else if starts(rest, "layer") && ends_word(&rest[5..]) {
        around.push("@layer".to_string());
        rest = rest[5..].trim_start();
    }
    if starts(rest, "supports(") {
        let mut depth = 0_i32;
        let end = rest.char_indices().find_map(|(at, c)| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            (c == ')' && depth == 0).then_some(at + 1)
        });
        let end = end.unwrap_or(rest.len());
        around.push(format!("@supports {}", &rest[8..end]));
        rest = rest[end..].trim_start();
    }
    if !rest.is_empty() {
        around.push(format!("@media {rest}"));
    }
    let mut out = String::with_capacity(style.len() + 64);
    for around in &around {
        out.push_str(around);
        out.push('{');
    }
    out.push_str(style);
    out.push_str(&"}".repeat(around.len()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(css: &str) -> Vec<(Place, String)> {
        let mut found = Vec::new();
        let same = rewrite(css, &mut |place, address| {
            found.push((place, address.to_string()));
            Turn::Keep
        });
        assert_eq!(same, css, "what is kept is what was written");
        found
    }

    #[test]
    fn every_way_to_write_an_address_is_found() {
        let css = r#"
            .a { background: url(assets/a.png) , URL( "assets/b (1).png" ); }
            .b { background: url( 'assets/c\'s.png' ); src: url(assets/d\20 e.png) }
            @import "assets/base.css";
            @IMPORT url(assets/print.css) print;
        "#;
        assert_eq!(
            found(css),
            [
                (Place::Url, "assets/a.png".into()),
                (Place::Url, "assets/b (1).png".into()),
                (Place::Url, "assets/c's.png".into()),
                (Place::Url, "assets/d e.png".into()),
                (Place::Import, "assets/base.css".into()),
                (Place::Import, "assets/print.css".into()),
            ]
        );
    }

    #[test]
    fn what_only_looks_like_an_address_is_left_alone() {
        for css in [
            "/* url(a.png) */ .a{}",
            ".a::after{content:'url(a.png)'}",
            ".a{--x:my-url(a.png)}",
            "@namespace url(http://www.w3.org/1999/xhtml);",
            "@charset \"utf-8\";",
            ".a{background:url(a b.png)}",
            ".a{background:url(a(.png)}",
            "/* never closed url(a.png)",
            ".a{content:\"never closed\n}",
            "@importance url",
            "\\",
            "url(",
            "@import",
            "@import url(",
        ] {
            assert_eq!(found(css), [], "{css}");
        }
    }

    #[test]
    fn an_address_is_replaced_and_the_rest_stays() {
        let out = rewrite(".é{background:url(a.png) no-repeat}", &mut |_, _| {
            Turn::Address("data:image/png;base64,\"\\".into())
        });
        assert_eq!(
            out,
            ".é{background:url(\"data:image/png;base64,\\\"\\\\\") no-repeat}"
        );
    }

    #[test]
    fn an_import_brings_its_style_with_its_conditions() {
        let bring = |css: &str| rewrite(css, &mut |_, _| Turn::Style("p{margin:0}".to_string()));
        assert_eq!(bring("@import 'a.css';b{}"), "p{margin:0}b{}");
        assert_eq!(
            bring("@import url(a.css) screen and (min-width: 1px);"),
            "@media screen and (min-width: 1px){p{margin:0}}"
        );
        assert_eq!(
            bring("@import 'a.css' layer(base.x) supports(display: grid) print;"),
            "@layer base.x{@supports (display: grid){@media print{p{margin:0}}}}"
        );
        assert_eq!(bring("@import 'a.css' layer;"), "@layer{p{margin:0}}");
        assert_eq!(
            rewrite("@import 'a.css';b{}", &mut |_, _| Turn::Drop),
            "b{}"
        );
    }

    #[test]
    fn broken_styles_end_and_lose_nothing() {
        for css in [
            "@import 'a.css'",
            "@import 'a.css' .b{color:red}",
            "a{b:url('x",
            "a{b:url(x",
            "'\\",
            "a\\",
            "@import \"a\\",
            "@media{@import url(')');}",
            "😀url(x)😀",
        ] {
            found(css);
        }
    }
}
