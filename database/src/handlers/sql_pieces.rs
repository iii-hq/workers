//! Cuts an SQL text into the pieces that the server of a driver reads.
//!
//! The servers differ where it matters for a text that is written again:
//! where a string ends, what starts a comment, which signs are one operator.
//! What does not end runs to the end of the text.

use crate::config::DriverKind::{self, Mysql, Postgres, Sqlite};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Space,
    /// A string, a quoted name, a dollar-quoted body, a number or a name with
    /// signs or letters in it (`0xFF`, `1e-5`, `.5`, `a$b`, `@a.b`, `é`), a
    /// variable of the server (`@@version`).
    Literal,
    BlockComment,
    /// Without the end of its line and the spaces before it.
    LineComment,
    /// A name, a keyword, a number, a parameter.
    Word,
    /// An operator, or one sign.
    Sign,
}

/// The quotes in which a backslash escapes, for each setting of the server
/// (`sql_mode` with none, `ANSI_QUOTES` and `NO_BACKSLASH_ESCAPES` of mysql,
/// `standard_conforming_strings` of postgres). Its default is first.
pub fn escapes(driver: Option<DriverKind>) -> &'static [&'static [u8]] {
    match driver {
        Some(Mysql) => &[b"'\"", b"'", b""],
        Some(Postgres) => &[b"", b"'"],
        _ => &[b""],
    }
}

/// `escapes` is one of [`escapes`].
pub fn pieces<'a>(
    sql: &'a str,
    driver: Option<DriverKind>,
    escapes: &'a [u8],
) -> impl Iterator<Item = (Kind, &'a str)> {
    let mut rest = sql;
    let mut before = None;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (kind, len) = first(rest, before, driver, escapes);
        let piece;
        (piece, rest) = rest.split_at(len);
        before = Some((kind, piece));
        before
    })
}

fn is_name(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

fn is_space(c: u8) -> bool {
    c.is_ascii_whitespace() || c == b'\x0b'
}

fn run(b: &[u8], of: impl Fn(u8) -> bool) -> usize {
    b.iter().position(|&c| !of(c)).unwrap_or(b.len())
}

/// The kind and the length of the first piece of a text that is not empty.
/// `before` is the piece before it.
fn first(
    sql: &str,
    before: Option<(Kind, &str)>,
    driver: Option<DriverKind>,
    escapes: &[u8],
) -> (Kind, usize) {
    let b = sql.as_bytes();
    if is_space(b[0]) {
        (Kind::Space, run(b, is_space))
    } else if starts_line_comment(b, driver) {
        (Kind::LineComment, line_comment(sql, driver))
    } else if b.starts_with(b"/*") {
        (Kind::BlockComment, block_comment(sql, driver, escapes))
    } else if let Some(len) = quoted(sql, driver, escapes).or_else(|| dollar_quoted(sql, driver)) {
        (Kind::Literal, len)
    } else if let Some(number) = number(b, before) {
        number
    } else if let Some(word) = word(b, driver) {
        word
    } else {
        (Kind::Sign, sign(sql, before, driver))
    }
}

/// mysql wants a space or a control character after `--`: `5--1` is code.
fn starts_line_comment(b: &[u8], driver: Option<DriverKind>) -> bool {
    match driver {
        Some(Mysql) => {
            let ends = |c: &u8| *c <= b' ' || *c == 0x7f;
            b[0] == b'#' || (b.starts_with(b"--") && b.get(2).is_none_or(ends))
        }
        _ => b.starts_with(b"--"),
    }
}

/// For postgres a carriage return alone ends the line too.
fn line_comment(sql: &str, driver: Option<DriverKind>) -> usize {
    let end = |c| c == '\n' || (c == '\r' && driver == Some(Postgres));
    let line = sql.split(end).next().unwrap_or(sql);
    line.trim_end_matches(|c: char| u8::try_from(c).is_ok_and(is_space))
        .len()
}

fn block_comment(sql: &str, driver: Option<DriverKind>, escapes: &[u8]) -> usize {
    let b = sql.as_bytes();
    let end = sql[2..].find("*/").map_or(b.len(), |p| p + 4);
    match driver {
        Some(Postgres) => {
            let (mut depth, mut i) = (1, 2);
            while depth > 0 && i < b.len() {
                (depth, i) = match &b[i..] {
                    [b'/', b'*', ..] => (depth + 1, i + 2),
                    [b'*', b'/', ..] => (depth - 1, i + 2),
                    _ => (depth, i + 1),
                };
            }
            i
        }
        // What is in it runs as code, and a string there can hold a `*/`. When
        // the end is not clear, it runs to the end of the text.
        Some(Mysql) if b.starts_with(b"/*!") || b.starts_with(b"/*M!") => {
            let mut i = 3;
            while i + 2 < end && !b[i..].starts_with(b"/*") {
                i += first(&sql[i..], None, driver, escapes).1;
            }
            if i + 2 == end { end } else { b.len() }
        }
        _ => end,
    }
}

/// A string or a quoted name, with its prefix (`E'…'`, `U&"…"`, `@'…'`,
/// ``@@`…` ``).
fn quoted(sql: &str, driver: Option<DriverKind>, escapes: &[u8]) -> Option<usize> {
    let b = sql.as_bytes();
    let start = match b {
        [b'\'' | b'"' | b'`', ..] => 0,
        [
            b'e' | b'E' | b'n' | b'N' | b'x' | b'X' | b'b' | b'B',
            b'\'',
            ..,
        ] => 1,
        [b'u' | b'U', b'&', b'\'' | b'"', ..] => 2,
        [b'@', b'\'' | b'"' | b'`', ..] if driver == Some(Mysql) => 1,
        [b'@', b'@', b'`', ..] if driver == Some(Mysql) => 2,
        [b'[', ..] if driver == Some(Sqlite) => {
            return Some(sql.find(']').map_or(b.len(), |p| p + 1));
        }
        _ => return None,
    };
    let quote = b[start];
    let backslash = escapes.contains(&quote)
        || driver == Some(Postgres) && quote == b'\'' && matches!(b[0], b'e' | b'E');
    let mut i = start + 1;
    while i < b.len() {
        if (backslash && b[i] == b'\\') || (b[i] == quote && b.get(i + 1) == Some(&quote)) {
            i += 2;
        } else if b[i] != quote {
            i += 1;
        } else if driver == Some(Postgres)
            && quote == b'\''
            && let Some(more) = goes_on(&b[i + 1..])
        {
            i += 1 + more;
        } else {
            return Some(i + 1);
        }
    }
    Some(b.len())
}

/// Two postgres strings are one when only white space with a line end, and
/// line comments, are between them. The length up to the second string, with
/// its quote.
fn goes_on(b: &[u8]) -> Option<usize> {
    let line_end = |c: u8| matches!(c, b'\n' | b'\r');
    let (mut gap, mut ended) = (0, false);
    loop {
        match &b[gap..] {
            [b'\'', ..] if ended => return Some(gap + 1),
            [b'-', b'-', ..] => gap += run(&b[gap..], |c| !line_end(c)),
            [c, ..] if is_space(*c) => {
                ended |= line_end(*c);
                gap += 1;
            }
            _ => return None,
        }
    }
}

/// `$$…$$` and `$tag$…$tag$` of postgres. `$1` is a parameter.
fn dollar_quoted(sql: &str, driver: Option<DriverKind>) -> Option<usize> {
    let b = sql.as_bytes();
    if driver != Some(Postgres) || b[0] != b'$' {
        return None;
    }
    let tag = 2 + run(&b[1..], |c| is_name(c) && c != b'$');
    if b.get(tag - 1) != Some(&b'$') || b[1].is_ascii_digit() {
        return None;
    }
    let (open, body) = sql.split_at(tag);
    Some(body.find(open).map_or(b.len(), |p| p + 2 * tag))
}

/// `.5` is a number, and in `t.5` the point is a sign: `before` says which.
fn number(b: &[u8], before: Option<(Kind, &str)>) -> Option<(Kind, usize)> {
    let of_a_name = |(_, piece): (_, &str)| {
        let last = piece.bytes().next_back();
        last.is_some_and(|c| is_name(c) || b"\"`]).".contains(&c))
    };
    let point = b[0] == b'.' && !before.is_some_and(of_a_name);
    if !b.get(usize::from(point))?.is_ascii_digit() {
        return None;
    }
    let digits = |from: usize| from + run(&b[from..], |c| c.is_ascii_digit());
    let mut end = digits(usize::from(point));
    if !point && b.get(end) == Some(&b'.') && b.get(end + 1) != Some(&b'.') {
        end = digits(end + 1);
    }
    let plain = end;
    if let [b'e' | b'E', b'+' | b'-', b'0'..=b'9', ..] = &b[end..] {
        end += 2;
    }
    end += run(&b[end..], is_name);
    let kind = if point || end > plain {
        Kind::Literal
    } else {
        Kind::Word
    };
    Some((kind, end))
}

/// A name, or a parameter with its sign (`:name`, `@name`, `@@name`, `?1`).
fn word(b: &[u8], driver: Option<DriverKind>) -> Option<(Kind, usize)> {
    let mysql = driver == Some(Mysql);
    let (sign, len) = match b {
        _ if driver == Some(Postgres) => (0, run(b, is_name)),
        [b'\\', b'N', ..] if mysql => return Some((Kind::Literal, 2)),
        [b'@', b'@', ..] => (2, 2 + run(&b[2..], is_name)),
        // The name of a variable can hold points.
        [b'@', name @ ..] if mysql => (1, 1 + run(name, |c| is_name(c) || c == b'.')),
        [b'@' | b':' | b'$' | b'#', ..] if driver == Some(Sqlite) => (1, sqlite_parameter(b)),
        [b'@' | b':' | b'?', name @ ..] => (1, 1 + run(name, is_name)),
        _ => (0, run(b, is_name)),
    };
    let simple = |c: &u8| is_name(*c) && *c != b'$';
    let name = &b[..len];
    let kind = if sign == 2 || !name.is_ascii() || !name.iter().skip(1).all(simple) {
        Kind::Literal
    } else {
        Kind::Word
    };
    (len > sign).then_some((kind, len))
}

/// sqlite takes the names of Tcl variables too: `$a::b(c)`.
fn sqlite_parameter(b: &[u8]) -> usize {
    let mut len = 1;
    loop {
        match &b[len..] {
            [c, ..] if is_name(*c) => len += 1,
            [b':', b':', c, ..] if is_name(*c) => len += 2,
            [b'(', index @ ..] if len > 1 => {
                let index = run(index, |c| !is_space(c) && c != b')');
                return (len + index + 2).min(b.len());
            }
            _ => return len,
        }
    }
}

/// The operators with more than one sign, the longer ones first.
const OPERATORS: [&str; 14] = [
    "<=>", "->>", "->", "<<", ">>", "<=", ">=", "<>", "!=", "==", "||", "&&", ":=", "::",
];

fn sign(sql: &str, before: Option<(Kind, &str)>, driver: Option<DriverKind>) -> usize {
    if driver == Some(Postgres)
        && let Some(len) = postgres_operator(sql.as_bytes(), before)
    {
        return len;
    }
    if driver == Some(Mysql)
        && let Some(len) = mysql_comparison(sql.as_bytes())
    {
        return len;
    }
    let operator = OPERATORS.iter().find(|o| sql.starts_with(**o));
    operator.map_or(1, |o| o.len())
}

/// mysql takes two signs, or three after a `<`, also when they are no operator
/// (`=!`).
fn mysql_comparison(b: &[u8]) -> Option<usize> {
    let is = |at: usize, signs: &[u8]| b.get(at).is_some_and(|c| signs.contains(c));
    let second = is(1, b"<>=!");
    match b[0] {
        b'<' if second && is(2, b">=!") => Some(3),
        b'<' | b'>' | b'=' | b'!' => Some(1 + usize::from(second)),
        _ => None,
    }
}

/// postgres takes the longest row of signs that has no start of a comment. A
/// `+` or `-` at its end is not a part of it, but for a row with one of the
/// signs that standard SQL does not use.
fn postgres_operator(b: &[u8], before: Option<(Kind, &str)>) -> Option<usize> {
    let is_sign = |c: u8| b"~!@#%^&|`?+-*/<>=".contains(&c);
    // The operator before it has left this sign, and so the others of the row.
    let left = |(kind, piece): (Kind, &str)| {
        kind == Kind::Sign && piece != ":=" && piece.bytes().next_back().is_some_and(is_sign)
    };
    if matches!(b[0], b'+' | b'-') && before.is_some_and(left) {
        return Some(1);
    }
    let comment = |i: usize| b[i..].starts_with(b"--") || b[i..].starts_with(b"/*");
    let ends = |i: &usize| !is_sign(b[*i]) || (*i > 0 && comment(*i));
    let row = &b[..(0..b.len()).find(ends).unwrap_or(b.len())];
    if row.iter().any(|c| b"~!@#%^&|`?".contains(c)) {
        return Some(row.len());
    }
    let end = row.iter().rposition(|c| !matches!(c, b'+' | b'-'));
    (!row.is_empty()).then(|| end.map_or(1, |last| last + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(sql: &str, driver: DriverKind) -> Vec<&str> {
        pieces(sql, Some(driver), escapes(Some(driver))[0])
            .filter(|(kind, _)| *kind != Kind::Space)
            .map(|(_, piece)| piece)
            .collect()
    }

    #[test]
    fn the_pieces_are_the_whole_text() {
        for sql in [
            "",
            " ",
            "select 'é\\",
            "a--",
            "/*",
            "/*!",
            "$",
            "$a",
            "@",
            "@@",
            "1e",
            "'é' é",
            ".",
            "\\",
        ] {
            for driver in [None, Some(Postgres), Some(Mysql), Some(Sqlite)] {
                let all: String = pieces(sql, driver, escapes(driver)[0])
                    .map(|(_, piece)| piece)
                    .collect();
                assert_eq!(all, sql, "{driver:?}");
            }
        }
    }

    #[test]
    fn comments_start_and_end_as_the_server_says() {
        assert_eq!(cut("5--1", Mysql), ["5", "-", "-", "1"]);
        assert_eq!(cut("5--1", Postgres), ["5", "--1"]);
        assert_eq!(cut("5-- 1\n+2", Mysql), ["5", "-- 1", "+", "2"]);
        assert_eq!(cut("a # b\n, c", Mysql), ["a", "# b", ",", "c"]);
        assert_eq!(cut("a # b", Postgres), ["a", "#", "b"]);
        assert_eq!(cut("-- a \r\nb", Sqlite), ["-- a", "b"]);
        assert_eq!(cut("-- a\rb", Postgres), ["-- a", "b"]);
        assert_eq!(cut("-- a\rb", Sqlite), ["-- a\rb"]);
        let nested = "/* a /* b */ c */ d";
        assert_eq!(cut(nested, Postgres), ["/* a /* b */ c */", "d"]);
        assert_eq!(cut(nested, Sqlite), ["/* a /* b */", "c", "*", "/", "d"]);
        assert_eq!(cut("/*!50003 a*/ b", Mysql), ["/*!50003 a*/", "b"]);
        // The string goes on after the `*/`: the end is not clear.
        assert_eq!(cut("/*! '*/' */ b", Mysql), ["/*! '*/' */ b"]);
    }

    #[test]
    fn strings_end_as_the_server_says() {
        assert_eq!(cut(r"'a\' b", Postgres), [r"'a\'", "b"]);
        assert_eq!(cut(r"E'a\' b' c", Postgres), [r"E'a\' b'", "c"]);
        assert_eq!(cut(r#"'a\' b' "c\" d""#, Mysql), [r"'a\' b'", r#""c\" d""#]);
        assert_eq!(cut("'a'' b' c", Sqlite), ["'a'' b'", "c"]);
        assert_eq!(cut("'a'\n  'b' 'c'", Postgres), ["'a'\n  'b'", "'c'"]);
        assert_eq!(cut("'a'\n'b'", Mysql), ["'a'", "'b'"]);
        let after_comment = "E'a' -- it's\n --\n'\\'b' c";
        assert_eq!(
            cut(after_comment, Postgres),
            [after_comment.strip_suffix(" c").unwrap(), "c"]
        );
        assert_eq!(cut("'a' -- c\nb", Postgres), ["'a'", "-- c", "b"]);
        assert_eq!(cut("$a$ $$ ' $a$ b", Postgres), ["$a$ $$ ' $a$", "b"]);
        assert_eq!(cut("a$b$ c", Postgres), ["a$b$", "c"]);
        assert_eq!(cut("$1$2", Postgres), ["$1$2"]);
        assert_eq!(cut("[a b] c", Sqlite), ["[a b]", "c"]);
        assert_eq!(cut("[a b]", Postgres), ["[", "a", "b", "]"]);
    }

    #[test]
    fn a_setting_says_in_which_quotes_a_backslash_escapes() {
        let cut = |sql, driver, setting: usize| -> Vec<&str> {
            pieces(sql, Some(driver), escapes(Some(driver))[setting])
                .map(|(_, piece)| piece)
                .collect()
        };
        let sql = r#"'a\'c'"c\"d""#;
        assert_eq!(cut(sql, Mysql, 0), [r"'a\'c'", r#""c\"d""#]);
        assert_eq!(cut(sql, Mysql, 1), [r"'a\'c'", r#""c\""#, "d", "\""]);
        assert_eq!(cut(sql, Mysql, 2), [r"'a\'", "c", r#"'"c\"d""#]);
        assert_eq!(cut("'a\\'c'", Postgres, 0), [r"'a\'", "c", "'"]);
        assert_eq!(cut("'a\\'c'", Postgres, 1), [r"'a\'c'"]);
        assert_eq!(cut("E'a\\'b'", Postgres, 0), [r"E'a\'b'"]);
    }

    /// Behind each string is the rest of the line.
    #[test]
    fn mysql_strings_do_not_go_on_behind_a_comment() {
        assert_eq!(cut("'1'--'1'", Mysql), ["'1'", "-", "-", "'1'"]);
        let start = std::time::Instant::now();
        let sql = format!("'1'{}", "--'1'".repeat(190_000));
        assert_eq!(cut(&sql, Mysql).len(), 1 + 3 * 190_000);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }

    #[test]
    fn names_numbers_and_parameters_are_one_piece() {
        assert_eq!(
            cut("0xFF 1e-5 1.5E3 1a 1.5", Sqlite),
            ["0xFF", "1e-5", "1.5E3", "1a", "1.5"]
        );
        assert_eq!(
            cut("t.5 .5 1..2", Postgres),
            ["t", ".", "5", ".5", "1", ".", ".", "2"]
        );
        assert_eq!(
            cut("a=@b @@c :d ?1", Mysql),
            ["a", "=", "@b", "@@c", ":d", "?1"]
        );
        assert_eq!(cut("'a'@'b'", Mysql), ["'a'", "@'b'"]);
        assert_eq!(cut("a$b", Sqlite), ["a$b"]);
        assert_eq!(cut("@@a.b", Mysql), ["@@a", ".", "b"]);
        assert_eq!(
            cut("@a.b$c @@`d e` \\N", Mysql),
            ["@a.b$c", "@@`d e`", "\\N"]
        );
        assert_eq!(
            cut("$a::b(c d :e(f)-1", Sqlite),
            ["$a::b(c ", "d", ":e(f)", "-", "1"]
        );
        assert_eq!(cut("a::b", Sqlite), ["a", "::", "b"]);
    }

    #[test]
    fn operators_are_those_of_the_server() {
        assert_eq!(
            cut("a->>'b'#>c@>d", Postgres),
            ["a", "->>", "'b'", "#>", "c", "@>", "d"]
        );
        assert_eq!(
            cut("a*-1 @-2 =+-3", Postgres),
            ["a", "*", "-", "1", "@-", "2", "=", "+", "-", "3"]
        );
        assert_eq!(cut("a:=+*b", Postgres), ["a", ":=", "+*", "b"]);
        assert_eq!(cut("a/* */+*b", Postgres), ["a", "/* */", "+*", "b"]);
        assert_eq!(cut("a*-- b", Postgres), ["a", "*", "-- b"]);
        assert_eq!(cut("a*/* b */c", Postgres), ["a", "*", "/* b */", "c"]);
        assert_eq!(cut("a::int", Postgres), ["a", "::", "int"]);
        assert_eq!(cut("a<=>-1", Mysql), ["a", "<=>", "-", "1"]);
        assert_eq!(
            cut("a=!b<<!c>=!d", Mysql),
            ["a", "=!", "b", "<<!", "c", ">=", "!", "d"]
        );
        assert_eq!(cut("a<>-1", Sqlite), ["a", "<>", "-", "1"]);
    }
}
