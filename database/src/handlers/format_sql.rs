//! `database::formatSql` — pretty-print SQL (the `sqlformat` crate).
//!
//! The answer is built from the pieces of the input ([`super::sql_pieces`]).
//! From the formatter comes only the white space between them, and only where
//! no server looks at it ([`space_is_free`]). At the end the pieces of both
//! texts must be the same ([`same_statements`]); if not, the answer is the
//! input.
//!
//! Keyword case is applied here too, not by the formatter: its keyword list
//! includes words that are routinely column names (`status`, `name`,
//! `type`, `date`, `key`). Only the words in [`RESERVED`] change case, and not
//! where the server can take them as a name ([`find_keywords`]); every
//! identifier, function name and non-reserved keyword keeps the case it was
//! written in.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlformat::{Dialect, FormatOptions, Indent, QueryParams};

use super::AppState;
use super::query::err_to_str;
use super::sql_pieces::{Kind, escapes, pieces};
use crate::config::DriverKind;
use crate::error::DbError;
use crate::pool::Pool;

/// Longest input accepted (a megabyte of SQL in a console editor is a mistake,
/// not a query).
const MAX_SQL_LEN: usize = 1_000_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FormatSqlReq {
    pub sql: String,
    /// A configured database whose driver picks the dialect.
    #[serde(default)]
    pub db: Option<String>,
    /// The dialect directly: `postgres`, `mysql` or `sqlite` (wins over `db`).
    #[serde(default)]
    pub driver: Option<DriverKind>,
    /// Uppercase keywords. Default true.
    #[serde(default)]
    pub uppercase: Option<bool>,
    /// Spaces per indent level, 1-8. Default 2.
    #[serde(default)]
    pub indent: Option<u8>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FormatSqlResp {
    pub sql: String,
}

pub async fn handle_format_sql(
    state: &AppState,
    req: FormatSqlReq,
) -> Result<FormatSqlResp, String> {
    if req.sql.len() > MAX_SQL_LEN {
        return Err(err_to_str(DbError::InvalidParam {
            index: 0,
            reason: format!("sql is longer than {MAX_SQL_LEN} bytes"),
        }));
    }
    let driver = match (req.driver, &req.db) {
        (Some(driver), _) => Some(driver),
        (None, Some(db)) => Some(match state.pool(db).await.map_err(err_to_str)? {
            Pool::Sqlite(_) => DriverKind::Sqlite,
            Pool::Postgres(_) => DriverKind::Postgres,
            Pool::Mysql(_) => DriverKind::Mysql,
        }),
        // Without a dialect a backslash or a quote cannot be lexed the way
        // the server will, and literal bytes could change.
        (None, None) => {
            return Err(err_to_str(DbError::InvalidParam {
                index: 0,
                reason: "formatSql needs `db` or `driver` to know the dialect".into(),
            }));
        }
    };
    let sql = tokio::task::spawn_blocking(move || {
        format(
            &req.sql,
            driver,
            req.uppercase.unwrap_or(true),
            req.indent.unwrap_or(2).clamp(1, 8),
        )
    })
    .await
    .expect("the work on the blocking thread ends")
    .map_err(|reason| err_to_str(DbError::InvalidParam { index: 0, reason }))?;
    Ok(FormatSqlResp { sql })
}

/// Deepest nesting of parentheses, brackets and `CASE` formatted. Each level
/// indents every line under it, so output grows with depth × lines; past this
/// the input is almost certainly generated, not written.
const MAX_DEPTH: usize = 100;
/// Ceiling on the formatted size, checked against an upper bound BEFORE
/// formatting so a hostile input never gets to allocate it.
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
/// Ceiling on the size of a text that is formatted, see [`Hidden::work`].
const MAX_WORK: usize = 4_000_000;

/// Format `sql` for `driver` (generic SQL when `None`). The answer has the
/// pieces of the input, each with the same bytes but for the case of a
/// keyword; only the white space between them is new. A large text, and one
/// that the server would read in another way, come back as they are. Refused:
/// NUL bytes, nesting deeper than [`MAX_DEPTH`], and input whose formatted
/// size could exceed [`MAX_OUTPUT_BYTES`].
pub fn format(
    sql: &str,
    driver: Option<DriverKind>,
    uppercase: bool,
    indent: u8,
) -> Result<String, String> {
    if sql.contains('\0') {
        return Err("sql contains a NUL byte".into());
    }
    let settings = escapes(driver);
    let input = read(sql, driver, settings[0]);
    let depth = max_depth(&input);
    if depth > MAX_DEPTH {
        return Err(format!(
            "parentheses and CASE nest {depth} deep; formatSql formats up to {MAX_DEPTH} levels"
        ));
    }
    let hidden = hide(&input);
    if input.is_empty() || hidden.work > MAX_WORK {
        return Ok(sql.to_string());
    }
    // Every token can land on its own line, indented once per level, and
    // operators gain a space on each side: an upper bound on the output.
    let bound = hidden
        .text
        .len()
        .saturating_mul(3 + depth * usize::from(indent));
    if bound > MAX_OUTPUT_BYTES {
        return Err(format!(
            "this statement could format to more than {} MB; format a smaller piece",
            MAX_OUTPUT_BYTES / (1024 * 1024)
        ));
    }
    let options = FormatOptions {
        indent: Indent::Spaces(indent),
        // Case is ours to apply (see the module doc): keep everything as
        // written here.
        uppercase: None,
        // A blank line between statements.
        lines_between_queries: 2,
        dialect: match driver {
            Some(DriverKind::Postgres) => Dialect::PostgreSql,
            _ => Dialect::Generic,
        },
        ..Default::default()
    };
    // An answer that is not the same comes from a panic too.
    let formatted =
        std::panic::catch_unwind(|| sqlformat::format(&hidden.text, &QueryParams::None, &options))
            .unwrap_or_default();
    let formatted = read(&formatted, driver, settings[0]);
    if formatted.len() == input.len() {
        let out = lay_out(&input, &formatted, uppercase);
        let same = |escapes: &&[u8]| same_with(escapes, sql, &out, driver);
        if same_statements(&input, &read(&out, driver, settings[0]))
            && (!sql.contains('\\') || settings[1..].iter().all(same))
        {
            return Ok(out);
        }
    }
    Ok(sql.to_string())
}

/// One piece of a text.
#[derive(Clone, Copy)]
struct Piece<'a> {
    kind: Kind,
    text: &'a str,
    /// The white space before it.
    gap: &'a str,
    /// Its case may change.
    keyword: bool,
}

impl Piece<'_> {
    fn is_comment(&self) -> bool {
        matches!(self.kind, Kind::BlockComment | Kind::LineComment)
    }
}

fn read<'a>(sql: &'a str, driver: Option<DriverKind>, escapes: &'a [u8]) -> Vec<Piece<'a>> {
    let mut read = Vec::new();
    let mut gap = "";
    for (kind, text) in pieces(sql, driver, escapes) {
        if kind == Kind::Space {
            gap = text;
        } else {
            read.push(Piece {
                kind,
                text,
                gap,
                keyword: false,
            });
            gap = "";
        }
    }
    find_keywords(&mut read, driver);
    read
}

fn max_depth(input: &[Piece]) -> usize {
    let (mut open, mut cases, mut max) = (0usize, 0usize, 0);
    for piece in input {
        match piece.text {
            "(" | "[" => open += 1,
            ")" | "]" => open = open.saturating_sub(1),
            text if piece.keyword && text.eq_ignore_ascii_case("CASE") => cases += 1,
            text if piece.keyword && text.eq_ignore_ascii_case("END") => {
                cases = cases.saturating_sub(1);
            }
            _ => {}
        }
        max = max.max(open + cases);
    }
    max
}

const PIECE_WORK: usize = 40;

/// What the formatter gets.
struct Hidden {
    text: String,
    /// About how many bytes the formatter reads: some for each piece, and for
    /// a word what is behind it.
    work: usize,
}

/// The input with a string in place of each literal and of each name that is
/// also a keyword, and a short comment of the same kind in place of each
/// comment: the formatter does not read them as each server does.
fn hide(input: &[Piece]) -> Hidden {
    let mut text = String::new();
    let mut words = Vec::new();
    let mut spaces = Vec::new();
    let mut before: Option<&Piece> = None;
    for piece in input {
        // The formatter reads a row of signs as one operator, also when a
        // comment starts in it. Behind a `,` it writes white space itself.
        // Two marks without a space would be one string.
        let apart = before.is_some_and(|before| {
            before.text == ","
                || is_mark(piece) && matches!(before.kind, Kind::Literal | Kind::Word)
                || is_mark(before) && piece.kind == Kind::Word
                || before.text.ends_with(is_operator_sign)
                    && piece.text.starts_with(is_operator_sign)
        });
        let gap = if piece.gap.is_empty() && apart {
            " "
        } else {
            piece.gap
        };
        if !gap.is_empty() {
            spaces.push(text.len());
        }
        text.push_str(gap);
        match piece.kind {
            _ if is_mark(piece) => text.push_str("'__iii_literal__'"),
            Kind::BlockComment => text.push_str("/*__iii_comment__*/"),
            Kind::LineComment => text.push_str("-- __iii_comment__\n"),
            _ => {
                if piece.kind == Kind::Word && !piece.text.starts_with(|c: char| c.is_ascii_digit())
                {
                    words.push(text.len());
                }
                text.push_str(piece.text);
            }
        }
        before = Some(piece);
    }
    let len = text.len();
    let mut next_space = 0;
    let work = words.iter().map(|&at| {
        while spaces.get(next_space).is_some_and(|&space| space <= at) {
            next_space += 1;
        }
        let fourth = spaces.get(next_space + 3).copied().unwrap_or(len);
        fourth - at + (len - at) / 350
    });
    Hidden {
        work: input.len() * PIECE_WORK + work.sum::<usize>(),
        text,
    }
}

fn is_mark(piece: &Piece) -> bool {
    piece.kind == Kind::Literal
        || piece.kind == Kind::Word
            && !piece.keyword
            && is_reserved(&piece.text.to_ascii_uppercase())
}

fn is_operator_sign(c: char) -> bool {
    "!<>=|:-~*&@^?#/%".contains(c)
}

/// The pieces of the input with the white space of the formatted text.
fn lay_out(input: &[Piece], formatted: &[Piece], uppercase: bool) -> String {
    let mut gaps: Vec<&str> = formatted.iter().map(|piece| piece.gap).collect();
    // The formatter moves a line comment behind a `;` to a line of its own,
    // after the break between the statements. It stays on the line of the `;`.
    for at in 1..input.len() {
        let piece = &input[at];
        if input[at - 1].text == ";" && piece.kind == Kind::LineComment && !piece.gap.contains('\n')
        {
            let line_break = std::mem::replace(&mut gaps[at], " ");
            if let Some(next) = gaps.get_mut(at + 1) {
                *next = line_break;
            }
        }
    }
    let mut out = String::new();
    let mut before: Option<&Piece> = None;
    for (piece, gap) in input.iter().zip(gaps) {
        out.push_str(match before {
            None => "",
            Some(before) if space_is_free(before, piece) => gap,
            Some(_) if piece.gap.is_empty() => "",
            Some(_) if gap.is_empty() => " ",
            Some(_) => gap,
        });
        match (piece.keyword, uppercase) {
            (false, _) => out.push_str(piece.text),
            (true, true) => out.push_str(&piece.text.to_ascii_uppercase()),
            (true, false) => out.push_str(&piece.text.to_ascii_lowercase()),
        }
        before = Some(piece);
    }
    out
}

/// Whether a server with another setting for a backslash in a string reads the
/// same in both texts too: the same statements up to one that it refuses.
fn same_with(escapes: &[u8], input: &str, output: &str, driver: Option<DriverKind>) -> bool {
    // A string with no end then ends with this space.
    let (input, output) = (format!("{input} "), format!("{output} "));
    let input = read(&input, driver, escapes);
    let output = read(&output, driver, escapes);
    let ((input, refused), (output, also)) = (before_an_error(&input), before_an_error(&output));
    refused == also && same_statements(input, output)
}

/// The statements before the first one with a string that has no end or with a
/// backslash outside of a string, and whether there is such a statement.
fn before_an_error<'a, 'b>(pieces: &'a [Piece<'b>]) -> (&'a [Piece<'b>], bool) {
    let error = |piece: &Piece| {
        piece.kind == Kind::Literal && piece.text.ends_with(' ')
            || piece.text.starts_with('\\') && piece.text != "\\N"
    };
    let Some(error) = pieces.iter().position(error) else {
        return (pieces, false);
    };
    let end = pieces[..error].iter().rposition(|piece| piece.text == ";");
    (&pieces[..end.map_or(0, |end| end + 1)], true)
}

/// Whether the server reads the same in both texts. The formatter is a library
/// with its own view of SQL, and a person runs the text that it gives.
fn same_statements(input: &[Piece], output: &[Piece]) -> bool {
    let mut before = None;
    input.len() == output.len()
        && input.iter().zip(output).all(|(a, b)| {
            let free = before.is_none_or(|before| space_is_free(before, a));
            before = Some(a);
            a.kind == b.kind
                && (a.text == b.text || a.keyword && a.text.eq_ignore_ascii_case(b.text))
                && (free || a.gap.is_empty() == b.gap.is_empty())
        })
}

/// Whether no server looks if there is white space between two pieces. Else it
/// can have a meaning: for mysql, `count (a)` is not a call, and `@ a` is not
/// `@a`.
fn space_is_free(left: &Piece, right: &Piece) -> bool {
    let operator = |piece: &Piece| {
        piece.kind == Kind::Sign
            && !matches!(piece.text, "@" | "#" | ":")
            && piece.text.chars().all(is_operator_sign_or_plus)
    };
    let one = |text: &str| left.text == text || right.text == text;
    if left.is_comment() || right.is_comment() || one(",") || one(";") {
        return true;
    }
    if one(".") {
        return false;
    }
    matches!(left.text, "(" | ")" | "[")
        || matches!(right.text, ")" | "]")
        || left.keyword
        || right.keyword
        || operator(left)
        || operator(right)
}

fn is_operator_sign_or_plus(c: char) -> bool {
    c == '+' || is_operator_sign(c)
}

/// Words that are reserved (or structural) in SQL. Some of them can be names
/// for mysql or sqlite, see [`also_names`].
const RESERVED: &[&str] = &[
    "ADD",
    "ALL",
    "ALTER",
    "AND",
    "ANY",
    "AS",
    "ASC",
    "BETWEEN",
    "BIGINT",
    "BOOLEAN",
    "BY",
    "CASCADE",
    "CASE",
    "CAST",
    "CHECK",
    "COLLATE",
    "COLUMN",
    "COMMIT",
    "CONSTRAINT",
    "CREATE",
    "CROSS",
    "CURRENT_DATE",
    "CURRENT_TIME",
    "CURRENT_TIMESTAMP",
    "CURRENT_USER",
    "DECIMAL",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DISTINCT",
    "DROP",
    "ELSE",
    "END",
    "ESCAPE",
    "EXCEPT",
    "EXISTS",
    "EXPLAIN",
    "FALSE",
    "FETCH",
    "FOR",
    "FOREIGN",
    "FROM",
    "FULL",
    "FUNCTION",
    "GRANT",
    "GROUP",
    "HAVING",
    "IF",
    "ILIKE",
    "IN",
    "INDEX",
    "INNER",
    "INSERT",
    "INTEGER",
    "INTERSECT",
    "INTERVAL",
    "INTO",
    "IS",
    "JOIN",
    "LATERAL",
    "LEFT",
    "LIKE",
    "LIMIT",
    "MATERIALIZED",
    "NATURAL",
    "NOT",
    "NULL",
    "NUMERIC",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PARTITION",
    "PRIMARY",
    "PROCEDURE",
    "RECURSIVE",
    "REFERENCES",
    "REPLACE",
    "RESTRICT",
    "RETURNING",
    "RETURNS",
    "REVOKE",
    "RIGHT",
    "ROLLBACK",
    "SELECT",
    "SET",
    "SMALLINT",
    "SOME",
    "TABLE",
    "TEMPORARY",
    "THEN",
    "TRIGGER",
    "TRUE",
    "TRUNCATE",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VALUES",
    "VARCHAR",
    "VIEW",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

fn is_reserved(upper_word: &str) -> bool {
    RESERVED.binary_search(&upper_word).is_ok()
}

/// The words of [`RESERVED`] that the server also takes as a name. The case of
/// a name shows in the columns of an answer, and mysql finds a table by it.
/// postgres does not look at the case of a name.
fn also_names(driver: Option<DriverKind>) -> &'static [&'static str] {
    match driver {
        // Of mysql 5.7, 8 and MariaDB.
        Some(DriverKind::Mysql) => &[
            "ANY",
            "BOOLEAN",
            "CAST",
            "COMMIT",
            "END",
            "ESCAPE",
            "EXCEPT",
            "FULL",
            "FUNCTION",
            "ILIKE",
            "INTERSECT",
            "LATERAL",
            "MATERIALIZED",
            "OFFSET",
            "OVER",
            "RECURSIVE",
            "RETURNING",
            "RETURNS",
            "ROLLBACK",
            "SOME",
            "TEMPORARY",
            "TRUNCATE",
            "VIEW",
            "WINDOW",
        ],
        Some(DriverKind::Sqlite) => &[
            "ANY",
            "ASC",
            "BIGINT",
            "BOOLEAN",
            "BY",
            "CASCADE",
            "CAST",
            "COLUMN",
            "CROSS",
            "CURRENT_DATE",
            "CURRENT_TIME",
            "CURRENT_TIMESTAMP",
            "CURRENT_USER",
            "DECIMAL",
            "DESC",
            "END",
            "EXPLAIN",
            "FALSE",
            "FETCH",
            "FOR",
            "FULL",
            "FUNCTION",
            "GRANT",
            "IF",
            "ILIKE",
            "INNER",
            "INTEGER",
            "INTERVAL",
            "LATERAL",
            "LEFT",
            "LIKE",
            "MATERIALIZED",
            "NATURAL",
            "NUMERIC",
            "OFFSET",
            "OUTER",
            "OVER",
            "PARTITION",
            "PROCEDURE",
            "RECURSIVE",
            "REPLACE",
            "RESTRICT",
            "RETURNS",
            "REVOKE",
            "RIGHT",
            "ROLLBACK",
            "SMALLINT",
            "SOME",
            "TEMPORARY",
            "TRIGGER",
            "TRUE",
            "TRUNCATE",
            "VARCHAR",
            "VIEW",
            "WINDOW",
            "WITH",
        ],
        _ => &[],
    }
}

/// What is open at one level of parentheses.
#[derive(Clone, Copy, Default)]
struct Level {
    cases: usize,
    /// In `ORDER BY`.
    order: bool,
    /// In `LIMIT`.
    limit: bool,
}

/// Marks the words whose case may change. A word that can be a name is a
/// keyword only in a place where no name can be. `KEY` is a keyword after
/// `PRIMARY` / `FOREIGN` (it is a common column name). A word next to a `.` is
/// a part of a qualified name.
fn find_keywords(read: &mut [Piece], driver: Option<DriverKind>) {
    let names = also_names(driver);
    let code: Vec<usize> = (0..read.len()).filter(|&i| !read[i].is_comment()).collect();
    let mut levels = vec![Level::default()];
    for at in 0..code.len() {
        let piece = read[code[at]];
        match piece.text {
            "(" => levels.push(Level::default()),
            ")" if levels.len() > 1 => {
                levels.pop();
            }
            ";" => levels = vec![Level::default()],
            _ => {}
        }
        if piece.kind != Kind::Word {
            continue;
        }
        let word = piece.text.to_ascii_uppercase();
        if !is_reserved(&word) && word != "KEY" {
            continue;
        }
        let around = Around {
            read,
            code: &code,
            at,
            driver,
        };
        let level = levels.last_mut().expect("the first level stays");
        let keyword = if around.is(-1, &["."]) || around.is(1, &["."]) {
            false
        } else if word == "KEY" {
            around.is(-1, &["PRIMARY", "FOREIGN"])
        } else {
            !names.contains(&word.as_str()) || around.no_name(&word, *level)
        };
        if !keyword {
            continue;
        }
        match word.as_str() {
            "CASE" => level.cases += 1,
            "END" => level.cases = level.cases.saturating_sub(1),
            "ORDER" | "LIMIT" | "SELECT" | "RETURNING" => {
                level.order = word == "ORDER";
                level.limit = word == "LIMIT";
            }
            _ => {}
        }
        read[code[at]].keyword = true;
    }
}

/// The pieces around one word, without the comments.
struct Around<'a> {
    read: &'a [Piece<'a>],
    code: &'a [usize],
    at: usize,
    driver: Option<DriverKind>,
}

impl Around<'_> {
    fn piece(&self, distance: isize) -> Option<&Piece<'_>> {
        let at = self.at.checked_add_signed(distance)?;
        self.code.get(at).map(|&i| &self.read[i])
    }

    fn is(&self, distance: isize, texts: &[&str]) -> bool {
        self.piece(distance)
            .is_some_and(|piece| texts.iter().any(|t| piece.text.eq_ignore_ascii_case(t)))
    }

    /// The piece ends a value or the name of a table.
    fn ends_a_value(&self, distance: isize) -> bool {
        const VALUES: &[&str] = &[
            ")",
            "]",
            "?",
            "NULL",
            "TRUE",
            "FALSE",
            "END",
            "CURRENT_DATE",
            "CURRENT_TIME",
            "CURRENT_TIMESTAMP",
            "CURRENT_USER",
        ];
        self.is(distance, VALUES)
            || self.piece(distance).is_some_and(|piece| {
                matches!(piece.kind, Kind::Literal | Kind::Word) && !piece.keyword
            })
    }

    /// Whether a word that can be a name is a keyword in this place.
    fn no_name(&self, word: &str, level: Level) -> bool {
        const JOINS: &[&str] = &[
            "LEFT", "RIGHT", "FULL", "INNER", "OUTER", "CROSS", "NATURAL",
        ];
        let starts = self.at == 0 || self.is(-1, &[";"]);
        let after_a_value = self.ends_a_value(-1);
        match word {
            "ROLLBACK" | "COMMIT" | "TRUNCATE" | "EXPLAIN" | "WITH" => starts,
            "END" => starts || level.cases > 0 && after_a_value,
            "REPLACE" => self.is(1, &["INTO"]),
            "BY" => self.is(-1, &["ORDER", "GROUP", "PARTITION"]) && self.before_is_keyword(),
            "ASC" | "DESC" => level.order && after_a_value,
            "OFFSET" => level.limit && after_a_value,
            // `a like b`: a name has no value behind it.
            "LIKE" => {
                (after_a_value && !self.is(-1, &["COLUMN"])
                    || self.is(-1, &["NOT"]) && self.ends_a_value(-2))
                    && (self.is(1, &["(", "?"])
                        || self
                            .piece(1)
                            .is_some_and(|next| matches!(next.kind, Kind::Literal | Kind::Word))
                            && !self.next_is_reserved())
            }
            "LEFT" | "RIGHT" | "FULL" | "INNER" | "OUTER" | "CROSS" | "NATURAL" => {
                // For mysql `t full join u` gives the name `full` to `t`.
                (word != "FULL" || self.driver == Some(DriverKind::Sqlite))
                    && (self.is(1, &["JOIN"]) || self.is(1, JOINS))
                    && (after_a_value || self.is(-1, JOINS) && self.before_is_keyword())
            }
            "OVER" => self.is(-1, &[")"]) && self.is(1, &["("]),
            "PARTITION" => self.is(-2, &["OVER"]) && self.is(-1, &["("]) && self.is(1, &["BY"]),
            "RECURSIVE" => {
                self.is(-1, &["WITH"]) && self.before_is_keyword() && !self.is(1, &["AS", "("])
            }
            "IF" => self.is(1, &["EXISTS"]) || self.is(1, &["NOT"]) && self.is(2, &["EXISTS"]),
            "VIEW" | "TRIGGER" | "TEMPORARY" | "FUNCTION" | "PROCEDURE" => {
                self.is(-1, &["CREATE"])
                    || self.is(-2, &["CREATE"]) && self.is(-1, &["TEMP", "TEMPORARY"])
                    || self.is(-3, &["CREATE"]) && self.is(-1, &["REPLACE"])
                    || self.is(-1, &["DROP"]) && (self.at == 1 || self.is(-2, &[";"]))
            }
            "COLUMN" => self.is(-1, &["ADD", "DROP"]),
            "CASCADE" | "RESTRICT" => self.is(-1, &["DELETE", "UPDATE"]) && self.is(-2, &["ON"]),
            "EXCEPT" | "INTERSECT" => after_a_value && self.is(1, &["SELECT", "ALL"]),
            _ => false,
        }
    }

    fn before_is_keyword(&self) -> bool {
        self.piece(-1).is_some_and(|before| before.keyword)
    }

    /// `CASE`, `CAST`, `NULL` and the like start a value.
    fn next_is_reserved(&self) -> bool {
        self.piece(1).is_some_and(|next| {
            let word = next.text.to_ascii_uppercase();
            is_reserved(&word) && !matches!(word.as_str(), "CASE" | "CAST" | "NULL" | "REPLACE")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_comment_interiors_are_kept_byte_for_byte() {
        let sql = "/* header\n   keep this\n     indented */\nselect a,\n  /* inner\n     block */ b from t";
        let out = format(sql, Some(DriverKind::Postgres), true, 2).unwrap();
        assert!(
            out.starts_with("/* header\n   keep this\n     indented */\nSELECT"),
            "{out}"
        );
        assert!(out.contains("/* inner\n     block */"), "{out}");
        // One-line block comments pass through as before.
        let out = format("select /* x */ 1", None, true, 2).unwrap();
        assert!(out.contains("/* x */"), "{out}");
    }

    #[test]
    fn a_line_comment_after_a_statement_stays_on_its_line() {
        let out = format(
            "select a from t where x = 1; -- why\nselect 2 -- trailing\n",
            Some(DriverKind::Postgres),
            true,
            2,
        )
        .unwrap();
        assert_eq!(
            out,
            "SELECT\n  a\nFROM\n  t\nWHERE\n  x = 1; -- why\n\nSELECT\n  2 -- trailing"
        );
        let out = format(
            "select count(*) from orders group by status; -- per status",
            None,
            true,
            2,
        )
        .unwrap();
        assert!(out.ends_with("status; -- per status"), "{out:?}");
        // mysql `#` comments too; a `--` inside a string is not a comment.
        let out = format(
            "select '-- no'; # yes\nselect 2;",
            Some(DriverKind::Mysql),
            true,
            2,
        )
        .unwrap();
        assert!(
            out.starts_with("SELECT\n  '-- no'; # yes\n\nSELECT"),
            "{out:?}"
        );
    }

    #[tokio::test]
    async fn the_handler_needs_a_dialect() {
        let state = AppState {
            pools: Default::default(),
            config: Default::default(),
            handles: std::sync::Arc::new(crate::handle::HandleRegistry::new()),
            transactions: crate::transaction::TxRegistry::new(),
            log: iii_helpers::observability::Logger::new(),
            row_changes: None,
            runtime: Default::default(),
        };
        let req = |v: serde_json::Value| serde_json::from_value(v).unwrap();
        let err = handle_format_sql(&state, req(serde_json::json!({ "sql": "select 'a\\' x" })))
            .await
            .unwrap_err();
        assert!(err.contains("needs `db` or `driver`"), "{err}");
        let ok = handle_format_sql(
            &state,
            req(serde_json::json!({ "sql": "select 1", "driver": "postgres" })),
        )
        .await
        .unwrap();
        assert_eq!(ok.sql, "SELECT\n  1");
    }

    const DRIVERS: [DriverKind; 3] = [DriverKind::Postgres, DriverKind::Mysql, DriverKind::Sqlite];

    /// The formatter reads `*--` as one operator, and what follows as code.
    #[test]
    fn a_comment_right_after_an_operator_stays_a_comment() {
        let sql = "update t set price = 2 *-- double\n price, total = 0 where id = 1";
        for driver in DRIVERS {
            assert_eq!(
                format(sql, Some(driver), true, 2).unwrap(),
                "UPDATE\n  t\nSET\n  price = 2 * -- double\n  price,\n  total = 0\nWHERE\n  id = 1"
            );
            for operator in [
                "=", "<", ">", "<=", "<>", "!=", "*", "/", "%", "+", "-", "||", "&", "|",
            ] {
                // `---` is a comment from its first sign on.
                for comment in ["-- it's\n", "--\n", "/* it's */", "/* two\n   lines */"] {
                    let gap = if operator == "-" { " " } else { "" };
                    let sql = format!("select 'a--b' {operator}{gap}{comment}c, d from t");
                    let out = format(&sql, Some(driver), true, 2).unwrap();
                    assert_ne!(out, sql, "formatted");
                    assert!(out.contains(&format!("'a--b' {operator}")), "{out}");
                    assert!(out.contains(comment), "{sql:?}: {out:?}");
                    assert!(out.contains("c,\n  d\nFROM"), "{sql:?}: {out:?}");
                    assert!(!out.contains("__iii"), "{out}");
                }
            }
        }
        let out = format("select a #-- b\n1", Some(DriverKind::Postgres), true, 2).unwrap();
        assert_eq!(out, "SELECT\n  a # -- b\n  1");
        let out = format("select a *# b\n1", Some(DriverKind::Mysql), true, 2).unwrap();
        assert_eq!(out, "SELECT\n  a * # b\n  1");
        let out = format("select a *--", Some(DriverKind::Mysql), true, 2).unwrap();
        assert_eq!(out, "SELECT\n  a * --");
    }

    /// The formatter takes `-- fmt: off` as an order, and drops it.
    #[test]
    fn no_comment_is_an_order_for_the_formatter() {
        for comment in ["-- fmt: off", "-- fmt:on", "-- fmt: offset is new"] {
            for driver in DRIVERS {
                let sql = format!("select 1\n{comment} \r\nfrom  t");
                let out = format(&sql, Some(driver), true, 2).unwrap();
                assert!(out.contains(&format!("{comment}\n")), "{out:?}");
                assert!(out.ends_with("FROM\n  t"), "{out:?}");
            }
        }
    }

    #[test]
    fn what_the_formatter_reads_in_another_way_stays() {
        for (sql, driver, out) in [
            (
                "select 0xFF,1E5, a$b",
                DriverKind::Mysql,
                "SELECT\n  0xFF,\n  1E5,\n  a$b",
            ),
            (
                "select 5--1\n,  b",
                DriverKind::Mysql,
                "SELECT\n  5 - -1,\n  b",
            ),
            (
                "select a=@b and  .5",
                DriverKind::Mysql,
                "SELECT\n  a = @b\n  AND .5",
            ),
            (
                "select /* a /* b */  c */ 1",
                DriverKind::Postgres,
                "SELECT\n  /* a /* b */  c */\n  1",
            ),
            (
                "select 'a'\n  'b'",
                DriverKind::Postgres,
                "SELECT\n  'a'\n  'b'",
            ),
            (
                "select a->>'b', c@>d",
                DriverKind::Postgres,
                "SELECT\n  a ->> 'b',\n  c @> d",
            ),
            (
                "select @@version,@@global.sql_mode",
                DriverKind::Mysql,
                "SELECT\n  @@version,\n  @@global.sql_mode",
            ),
            ("select :from", DriverKind::Sqlite, "SELECT\n  :from"),
        ] {
            assert_eq!(format(sql, Some(driver), true, 2).unwrap(), out);
        }
    }

    #[test]
    fn a_text_that_would_change_for_the_server_comes_back() {
        // The formatter cuts a row of more than five signs.
        let sql = "select a  <<<<<<  b";
        assert_eq!(
            format(sql, Some(DriverKind::Postgres), true, 2).unwrap(),
            sql
        );
    }

    /// `NO_BACKSLASH_ESCAPES`, `ANSI_QUOTES` and `standard_conforming_strings`
    /// say where these strings end.
    #[test]
    fn a_text_is_the_same_with_each_setting_for_a_backslash() {
        for (sql, driver) in [
            (r"select 'a\' from b'", DriverKind::Postgres),
            (r"select 'a\', 'b' from c'", DriverKind::Postgres),
            (r"select 'a\' -- b' from c", DriverKind::Mysql),
            (r#"select "a\" -- b" from c"#, DriverKind::Mysql),
            (r"select 'a\' + \N -- b' from c", DriverKind::Mysql),
            (
                "select 'a\\' -- b' from c;\n; select 'it\\'s'",
                DriverKind::Mysql,
            ),
            (r"select /*! 'a\'' */ 1 from t", DriverKind::Mysql),
        ] {
            assert_eq!(format(sql, Some(driver), true, 2).unwrap(), sql);
        }
        // Another server refuses these: a string has no end, or a backslash is
        // outside of a string.
        for (sql, driver) in [
            (r"select 'C:\' from t", DriverKind::Postgres),
            (r"select 'C:\','D:\' from t", DriverKind::Postgres),
            (r"select E'it\'s','a\d\\' from t", DriverKind::Postgres),
            (r"select 'it\'s' from t", DriverKind::Mysql),
            (r"select 'a\' from b' from t", DriverKind::Mysql),
            (r"select 'it\'s','don\'t' from t", DriverKind::Mysql),
            (r#"select concat('\'',a,"\""),\N from t"#, DriverKind::Mysql),
            (r"select 'a\nb','c\\' from t", DriverKind::Mysql),
            (r"select 'a\' from t", DriverKind::Sqlite),
        ] {
            let out = format(sql, Some(driver), true, 2).unwrap();
            assert!(out.ends_with("\nFROM\n  t"), "{out}");
        }
    }

    #[test]
    fn a_column_with_the_name_case_is_no_level() {
        let sql = format!("select {}1 from t", "t.case, ".repeat(101));
        let out = format(&sql, Some(DriverKind::Mysql), true, 2).unwrap();
        assert!(out.ends_with("  t.case,\n  1\nFROM\n  t"), "{out}");
    }

    /// `$a::b` is one parameter of sqlite.
    #[test]
    fn a_text_that_the_layout_changes_comes_back() {
        let sql = "select $a :: b";
        let out = format(sql, Some(DriverKind::Sqlite), true, 2).unwrap();
        assert_eq!(out, sql);
    }

    /// White space can have a meaning: for mysql, `count (a)` is no call.
    #[test]
    fn what_was_together_stays_together() {
        for (sql, driver, out) in [
            (
                "select group_concat(a),count(*), max (b) from t",
                DriverKind::Mysql,
                "SELECT\n  group_concat(a),\n  count(*),\n  max (b)\nFROM\n  t",
            ),
            (
                "select @a.b$c,@@`sql_mode`,\\N, cast(a as char)",
                DriverKind::Mysql,
                "SELECT\n  @a.b$c,\n  @@`sql_mode`,\n  \\N,\n  cast(a AS char)",
            ),
            (
                "select `a`.`b`,'x' 'y',1from`t`where a in(1,2)",
                DriverKind::Mysql,
                "SELECT\n  `a`.`b`,\n  'x' 'y',\n  1from`t`\nWHERE\n  a IN (1, 2)",
            ),
            (
                "select $a::b(c,d),:a(b,c)",
                DriverKind::Sqlite,
                "SELECT\n  $a::b(c,d),\n  :a(b,c)",
            ),
            (
                "select início,orçamento.é,orçamento.b from orçamento",
                DriverKind::Mysql,
                "SELECT\n  início,\n  orçamento.é,\n  orçamento.b\nFROM\n  orçamento",
            ),
        ] {
            assert_eq!(format(sql, Some(driver), true, 2).unwrap(), out);
        }
    }

    /// The case of a name shows in the columns of the answer.
    #[test]
    fn a_word_that_can_be_a_name_keeps_its_case() {
        for driver in [DriverKind::Mysql, DriverKind::Sqlite] {
            let tidy = |sql: &str| format(sql, Some(driver), true, 2).unwrap();
            assert_eq!(
                tidy(
                    "select start, end, a as offset from view where end > 1 order by a desc limit 1 offset 2"
                ),
                "SELECT\n  start,\n  end,\n  a AS offset\nFROM\n  view\nWHERE\n  end > 1\nORDER BY\n  a DESC\nLIMIT\n  1 OFFSET 2"
            );
            assert_eq!(
                tidy("select case when end then 1 end end, 2 view from t"),
                "SELECT\n  CASE\n    WHEN end THEN 1\n  END end,\n  2 view\nFROM\n  t"
            );
            assert_eq!(
                tidy("select case when a then case when b then current_date end end end from t")
                    .matches("END")
                    .count(),
                2
            );
            for sql in [
                "CREATE VIEW v AS",
                "CREATE TEMPORARY TABLE t",
                "DROP VIEW v",
                "CREATE TABLE IF NOT EXISTS t",
                "WITH RECURSIVE x AS",
                "ORDER BY sum(a) OVER ( PARTITION BY b )",
                "t LEFT OUTER JOIN u",
                "WHERE a NOT LIKE 'b'",
                "REPLACE INTO t",
                "ALTER TABLE t ADD COLUMN a",
                "ON DELETE CASCADE",
                "a EXCEPT SELECT b",
                "ROLLBACK",
            ] {
                let out = tidy(&sql.to_ascii_lowercase());
                let words = |sql: &str| sql.split_whitespace().collect::<Vec<_>>().join(" ");
                let upper = |sql: &str| {
                    sql.split(' ')
                        .filter(|word| word.len() > 1 && *word == word.to_ascii_uppercase())
                        .map(String::from)
                        .collect::<Vec<_>>()
                };
                assert_eq!(upper(&words(&out)), upper(sql), "{driver:?} {out}");
            }
        }
        let sql = "select order.a, 1 from `order`";
        let out = format(sql, Some(DriverKind::Mysql), true, 2).unwrap();
        assert_eq!(out, "SELECT\n  order.a,\n  1\nFROM\n  `order`");
        // `full` is the name of `t` here.
        let sql = "select a from t full join u";
        let out = format(sql, Some(DriverKind::Mysql), true, 2).unwrap();
        assert!(out.contains("t full\n"), "{out}");
        let out = format(sql, Some(DriverKind::Sqlite), true, 2).unwrap();
        assert!(out.contains("FULL JOIN u"), "{out}");
        for sql in [
            "select not like cast from t",
            "alter table t rename column like to n",
        ] {
            let out = format(sql, Some(DriverKind::Sqlite), true, 2).unwrap();
            assert!(out.contains(" like"), "{out}");
        }
        let out = format("select left from left", Some(DriverKind::Sqlite), true, 2).unwrap();
        assert_eq!(out, "SELECT\n  left\nFROM\n  left");
    }

    #[test]
    fn a_large_text_comes_back_unchanged() {
        for sql in [
            format!("select {}b from t", "a,".repeat(400_000)),
            format!("select {}b from t", "a+".repeat(20_000)),
            format!("select {}b from t", "a€+".repeat(200_000)),
            format!("select '1'{}", "--'1'".repeat(190_000)),
        ] {
            assert_eq!(format(&sql, Some(DriverKind::Mysql), true, 2).unwrap(), sql);
        }
        let long = "a€".repeat(20_000);
        assert_eq!(
            format(&format!("select {long}"), None, true, 2).unwrap(),
            format!("SELECT\n  {long}")
        );
        let rows = format!("insert into t values {}(1,'a')", "(1,'a'),".repeat(5000));
        let out = format(&rows, Some(DriverKind::Mysql), true, 2).unwrap();
        assert!(
            out.starts_with("INSERT INTO\n  t\nVALUES\n  (1, 'a')"),
            "{out}"
        );
    }

    #[test]
    fn the_comparison_sees_each_change_for_the_server() {
        let same_for = |a, b, driver| {
            let read = |sql| read(sql, Some(driver), escapes(Some(driver))[0]);
            same_statements(&read(a), &read(b))
        };
        let same = |a, b| same_for(a, b, DriverKind::Postgres);
        assert!(same(
            "select a,'b' from t -- c",
            "SELECT\n  a,\n  'b'\nFROM\n  t -- c\n"
        ));
        for (a, b) in [
            ("a -- b\n, c", "a -- b, c"),
            ("a -- b\n, c", "a, c -- b"),
            ("a /* b */", "a"),
            ("'a  b'", "'a b'"),
            ("ab", "a b"),
            ("ab", "aB"),
            ("a < = b", "a <= b"),
            ("a; b", "a b"),
            ("a b", "a b c"),
        ] {
            assert!(!same(a, b), "{a:?} {b:?}");
        }
        for (a, b) in [
            ("count(a)", "count (a)"),
            ("a.b", "a . b"),
            ("select end", "select END"),
        ] {
            assert!(!same_for(a, b, DriverKind::Mysql), "{a:?} {b:?}");
        }
        assert!(same_for("a in(b)", "a IN ( b )", DriverKind::Mysql));
    }

    #[test]
    fn formats_keywords_and_keeps_comments_and_statements() {
        let out = format(
            "select a, b from t where x = 1 -- why\n/* keep */ ; select 2",
            None,
            true,
            2,
        )
        .unwrap();
        assert!(out.contains("SELECT"), "{out}");
        assert!(out.contains("-- why"), "{out}");
        assert!(out.contains("/* keep */"), "{out}");
        assert_eq!(out.matches("SELECT").count(), 2, "{out}");
        assert!(out.contains("FROM\n  t"), "{out}");
    }

    #[test]
    fn lowercase_and_indent_are_honoured() {
        let out = format("SELECT a FROM t", None, false, 4).unwrap();
        assert!(out.contains("select") && out.contains("\n    a"), "{out}");
    }

    #[test]
    fn postgres_casts_placeholders_and_dollar_bodies_survive() {
        let sql = "select a::int, $1 from t; create function f() returns int as $body$ select  1;  select 2 $body$ language sql";
        let out = format(sql, Some(DriverKind::Postgres), true, 2).unwrap();
        assert!(out.contains("a::int"), "{out}");
        assert!(out.contains("$1"), "{out}");
        assert!(out.contains("$body$ select  1;  select 2 $body$"), "{out}");
    }

    #[test]
    fn sqlite_bracket_identifiers_are_not_padded() {
        let out = format("select [col x] from t", Some(DriverKind::Sqlite), true, 2).unwrap();
        assert!(out.contains("[col x]"), "{out}");
    }

    #[test]
    fn mysql_hash_comments_and_backticks_survive() {
        let out = format(
            "select `a b` from t # note\nwhere c = 'x\\'y'",
            Some(DriverKind::Mysql),
            true,
            2,
        )
        .unwrap();
        assert!(out.contains("`a b`"), "{out}");
        assert!(out.contains("# note"), "{out}");
        assert!(out.contains("'x\\'y'"), "{out}");
    }

    #[test]
    fn identifiers_that_are_non_reserved_keywords_keep_their_case() {
        let out = format(
            "select status, name, type, key, date from orders where status = 'paid' order by date",
            Some(DriverKind::Postgres),
            true,
            2,
        )
        .unwrap();
        assert!(out.contains("  status,"), "{out}");
        assert!(out.contains("  name,"), "{out}");
        assert!(out.contains("  key,"), "{out}");
        assert!(out.contains("status = 'paid'"), "{out}");
        assert!(out.contains("ORDER BY"), "{out}");
        assert!(out.contains("SELECT") && out.contains("WHERE"), "{out}");
        // Function names keep their case too; strings and comments are data.
        let out = format(
            "select count(*), now() from t -- select from",
            None,
            true,
            2,
        )
        .unwrap();
        assert!(out.contains("count(*)") && out.contains("now()"), "{out}");
        assert!(out.contains("-- select from"), "{out}");
        let out = format(
            "create table t (id int primary key, key text)",
            None,
            true,
            2,
        )
        .unwrap();
        assert!(out.contains("PRIMARY KEY"), "{out}");
        assert!(out.contains("key text"), "{out}");
        // Lowercase on request.
        let out = format("SELECT Status FROM T", None, false, 2).unwrap();
        assert!(
            out.contains("select") && out.contains("Status") && out.contains("T"),
            "{out}"
        );
    }

    #[test]
    fn the_reserved_list_is_sorted_for_binary_search() {
        let mut sorted = RESERVED.to_vec();
        sorted.sort_unstable();
        assert_eq!(sorted, RESERVED);
    }

    #[test]
    fn literal_bytes_never_change() {
        // E-strings take backslash escapes: the quote after `\` does not
        // close it, and nothing inside (or in later literals) is recased.
        let sql =
            r"select E'it\'s select from', 'select lower' from t where x = E'a\\' and y = 'from'";
        let out = format(sql, Some(DriverKind::Postgres), true, 2).unwrap();
        for lit in [
            r"E'it\'s select from'",
            "'select lower'",
            r"E'a\\'",
            "'from'",
        ] {
            assert!(out.contains(lit), "{lit} changed: {out}");
        }
        assert!(out.contains("SELECT") && out.contains("WHERE"), "{out}");
        // mysql backslash escapes and double-quoted strings.
        let out = format(
            r#"select 'a\'b select', "c\"d from" from t"#,
            Some(DriverKind::Mysql),
            true,
            2,
        )
        .unwrap();
        assert!(
            out.contains(r"'a\'b select'") && out.contains(r#""c\"d from""#),
            "{out}"
        );
        // Prefixed literals stay glued to their prefix.
        let out = format(
            "select x'00ff', N'naïve select', U&'d\\0061ta'",
            None,
            true,
            2,
        )
        .unwrap();
        assert!(
            out.contains("x'00ff'")
                && out.contains("N'naïve select'")
                && out.contains("U&'d\\0061ta'"),
            "{out}"
        );
        // An unterminated literal is kept as typed.
        let out = format("select 'unterminated  select  ", None, true, 2).unwrap();
        assert!(out.ends_with("'unterminated  select  "), "{out:?}");
    }

    #[test]
    fn hostile_inputs_are_refused_before_formatting() {
        let err = format("select 1\0 from t", None, true, 2).unwrap_err();
        assert!(err.contains("NUL"), "{err}");
        let nested = format!("select {}1{}", "(".repeat(5000), ")".repeat(5000));
        let err = format(&nested, None, true, 2).unwrap_err();
        assert!(err.contains("nest"), "{err}");
        for part in ["case when ", "array["] {
            let err = format(&part.repeat(5000), Some(DriverKind::Postgres), true, 2).unwrap_err();
            assert!(err.contains("nest"), "{err}");
        }
        // Moderate depth on a large input: refused on the size bound.
        let sum = "a + b + ".repeat(1500);
        let wide = format!("select {}{sum} 1{}", "(".repeat(90), ")".repeat(90));
        let err = format(&wide, None, true, 8).unwrap_err();
        assert!(err.contains("MB"), "{err}");
        // Parentheses inside literals do not count.
        let quoted = format!("select '{}'", "(".repeat(5000));
        assert!(format(&quoted, None, true, 2).is_ok());
    }

    #[test]
    fn empty_input_is_returned_as_is() {
        assert_eq!(format("  \n", None, true, 2).unwrap(), "  \n");
    }
}
