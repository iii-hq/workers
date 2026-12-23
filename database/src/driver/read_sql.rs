//! Which statements the read surface sends to the server at all.
//!
//! The server refuses the writes of a read (`mysql.rs`, `postgres.rs`,
//! `sqlite.rs`). The keyword check refuses what a read-only transaction does
//! not cover.

use crate::config::DriverKind;
use crate::error::DbError;

fn verbs(driver: DriverKind) -> &'static [&'static str] {
    match driver {
        DriverKind::Mysql => &[
            "SELECT", "WITH", "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "TABLE", "VALUES", "CHECKSUM",
            "HELP",
        ],
        DriverKind::Postgres => &["SELECT", "WITH", "SHOW", "EXPLAIN", "TABLE", "VALUES"],
        DriverKind::Sqlite => &["SELECT", "WITH", "VALUES", "EXPLAIN", "PRAGMA"],
    }
}

pub(super) fn refused(driver: DriverKind, why: &str) -> DbError {
    DbError::DriverError {
        driver: driver.to_string(),
        code: Some("READ_ONLY".into()),
        message: format!("database::query only runs read-only SQL; {why}"),
        failed_index: None,
    }
}

/// Refuse `sql` unless it starts with a reading keyword of `driver`.
pub(crate) fn check(driver: DriverKind, sql: &str) -> Result<(), DbError> {
    // A server may end a comment at a NUL byte.
    if sql.contains('\0') {
        return Err(refused(driver, "a NUL byte is not allowed"));
    }
    if driver == DriverKind::Mysql {
        check_mysql(sql)?;
    }
    let first = word(skip_noise(driver, sql)).to_ascii_uppercase();
    if verbs(driver).contains(&first.as_str()) {
        return Ok(());
    }
    Err(refused(
        driver,
        &format!(
            "a statement must start with one of {}; for anything else use database::execute",
            verbs(driver).join(", ")
        ),
    ))
}

/// What a mysql read may not carry past its first keyword: `INTO` and
/// `/*! … */`.
///
/// Inside a string, a quoted name or a comment they are only text. Where a
/// string ends depends on the server's `sql_mode`, so the statement is read in
/// each possible way, and it is refused if one of them finds code.
fn check_mysql(sql: &str) -> Result<(), DbError> {
    let sql = &sql.to_ascii_lowercase();
    if !["into", "/*!", "/*m!"].iter().any(|s| sql.contains(s)) {
        return Ok(());
    }
    // A server can force a double-byte character set on its clients. It then
    // can read the end of a character and the `\` or backtick after it as one.
    let merges = |w: &[u8]| !w[0].is_ascii() && matches!(w[1], b'\\' | b'`');
    if sql.as_bytes().windows(2).any(merges) {
        return Err(unclear());
    }
    // The strings in which `\` escapes: both kinds, not `"…"` (ANSI_QUOTES),
    // or none (NO_BACKSLASH_ESCAPES).
    for escaping in ["'\"", "'", ""] {
        scan_mysql(sql, escaping)?;
    }
    Ok(())
}

fn unclear() -> DbError {
    refused(
        DriverKind::Mysql,
        "the settings of the server decide whether this text holds an INTO; send texts as \
         parameters",
    )
}

/// One reading of the lowercased `sql`.
fn scan_mysql(sql: &str, escaping: &str) -> Result<(), DbError> {
    let mut rest = sql;
    while let Some(c) = rest.chars().next() {
        let len = if rest.starts_with(NO_CACHE) {
            NO_CACHE.len()
        } else if code_comment(DriverKind::Mysql, rest).is_some() {
            return Err(refused(
                DriverKind::Mysql,
                "`/*! … */` runs as code and is not allowed",
            ));
        } else if let Some(len) = comment_len(DriverKind::Mysql, rest) {
            len
        } else if ['\'', '"', '`'].contains(&c) {
            quoted_len(rest, c, escaping.contains(c))
        } else if c == '[' {
            // Starts a quoted name in mariadb's MSSQL mode.
            return Err(unclear());
        } else if rest.starts_with("\\n") {
            // NULL. The next word can follow without a blank.
            2
        } else {
            let word = word(rest);
            // A number too: `1.5INTO`.
            if word == "into" || (c.is_ascii_digit() && word.ends_with("into")) {
                return Err(refused(
                    DriverKind::Mysql,
                    "INTO is not allowed: it writes a file on the server or sets a variable \
                     (quote a name that is spelled so)",
                ));
            }
            word.len().max(c.len_utf8())
        };
        rest = &rest[len..];
    }
    Ok(())
}

/// The one code comment a read may hold: `mysqldump` writes it, and it only
/// says a word about the query cache.
const NO_CACHE: &str = "/*!40001 sql_no_cache */";

/// The inside of a comment that mysql runs as code, or skips, by its version
/// (`/*!50000 … */`, mariadb's `/*M! … */`), if `sql` starts with one.
pub(crate) fn code_comment(driver: DriverKind, sql: &str) -> Option<&str> {
    if driver != DriverKind::Mysql {
        return None;
    }
    ["/*!", "/*M!", "/*m!"]
        .iter()
        .find_map(|start| sql.strip_prefix(start))
        .map(|inside| inside.trim_start_matches(|c: char| c.is_ascii_digit()))
}

/// Length of the quoted span at the start of `sql`. A doubled quote reads as
/// two spans, which end at the same place.
fn quoted_len(sql: &str, quote: char, escapes: bool) -> usize {
    let b = sql.as_bytes();
    let mut i = 1;
    while i < b.len() {
        if escapes && b[i] == b'\\' {
            i += 2;
        } else if b[i] == quote as u8 {
            return i + 1;
        } else {
            i += 1;
        }
    }
    b.len()
}

/// The word at the start of `sql`, empty if there is none.
pub(crate) fn word(sql: &str) -> &str {
    let end = sql.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'));
    &sql[..end.unwrap_or(sql.len())]
}

const BLANKS: [char; 6] = [' ', '\t', '\n', '\r', '\x0b', '\x0c'];

/// `sql` from its first token on, past whitespace, `;`, `(` and comments.
pub(crate) fn skip_noise(driver: DriverKind, mut sql: &str) -> &str {
    loop {
        sql = sql.trim_start_matches(|c: char| {
            BLANKS.contains(&c)
                || c == ';'
                || c == '('
                // Sqlite reads a byte order mark as a blank.
                || (c == '\u{feff}' && driver == DriverKind::Sqlite)
        });
        match comment_len(driver, sql) {
            Some(len) => sql = &sql[len..],
            None => return sql,
        }
    }
}

/// Length of the comment at the start of `sql`, as `driver` reads it. The
/// three differ, and a comment that ends elsewhere for the server hides the
/// real first keyword. A [`code_comment`] is none.
fn comment_len(driver: DriverKind, sql: &str) -> Option<usize> {
    let b = sql.as_bytes();
    let line = match driver {
        // `--x` is two minus signs.
        DriverKind::Mysql => {
            b.starts_with(b"#")
                || (b.starts_with(b"--")
                    && b.get(2).is_none_or(|c| *c == b' ' || c.is_ascii_control()))
        }
        _ => b.starts_with(b"--"),
    };
    if line {
        let end = |c: char| c == '\n' || (c == '\r' && driver == DriverKind::Postgres);
        return Some(sql.find(end).unwrap_or(sql.len()));
    }
    if !b.starts_with(b"/*") || code_comment(driver, sql).is_some() {
        return None;
    }
    let mut depth = 1;
    let mut i = 2;
    while i < b.len() {
        if b[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return Some(i);
            }
        } else if b[i..].starts_with(b"/*") && driver == DriverKind::Postgres {
            depth += 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    Some(sql.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use DriverKind::*;

    fn ok(driver: DriverKind, sql: &str) {
        assert!(check(driver, sql).is_ok(), "{driver:?}: {sql:?}");
    }

    fn no(driver: DriverKind, sql: &str) {
        assert!(check(driver, sql).is_err(), "{driver:?}: {sql:?}");
    }

    #[test]
    fn only_reading_keywords_pass() {
        for driver in [Mysql, Postgres, Sqlite] {
            for sql in [
                "SELECT 1",
                " ;(( select 1))",
                "with x as (select 1) select * from x",
                "VALUES (1)",
                "explain select 1",
                "/* a */ -- b\n SELECT 1",
                "SELECT REPLACE(a, 'drop', ';') AS `update` FROM t",
            ] {
                ok(driver, sql);
            }
            for sql in [
                "",
                "-- SELECT",
                "/* SELECT",
                "DROP TABLE t",
                "CALL p()",
                "SELECTED",
                "select_1",
                "\u{a0}SELECT 1",
                "'SELECT' x",
                "COPY t TO '/x'",
                "SELECT 1\0",
            ] {
                no(driver, sql);
            }
        }
        ok(Sqlite, "PRAGMA table_info(t)");
        no(Postgres, "PRAGMA table_info(t)");
        ok(Mysql, "DESC t");
        ok(Mysql, "CHECKSUM TABLE t");
        ok(Mysql, "HELP 'select'");
        // It writes the statistics of a table, too: `ANALYZE TABLE t`.
        no(Mysql, "ANALYZE SELECT 1");
        ok(Sqlite, "\u{feff}SELECT 1");
        no(Sqlite, "\u{feff}DROP TABLE t");
        no(Postgres, "DESC t");
    }

    #[test]
    fn comments_end_where_the_server_ends_them() {
        // Only postgres nests, and only postgres ends a line at `\r`.
        let nested = "/* /* */ DROP TABLE t -- */ SELECT 1";
        no(Mysql, nested);
        no(Sqlite, nested);
        no(Postgres, "/* /* */ SELECT 1 */ DROP TABLE t");
        ok(Postgres, "/* /* */ DROP */ SELECT 1");
        no(Postgres, "-- x\rDROP TABLE t");
        no(Mysql, "-- x\rSELECT 1\nDROP TABLE t");
        no(Sqlite, "-- x\rSELECT 1\nDROP TABLE t");
        // `#` and `--x` are mysql's own.
        no(Mysql, "# SELECT\nDROP TABLE t");
        ok(Mysql, "# DROP\nSELECT 1");
        no(Mysql, "--SELECT 1\nSELECT 1");
        no(Postgres, "# x\nSELECT 1");
    }

    #[test]
    fn mysql_into_is_refused_in_every_spelling() {
        for target in ["OUTFILE '/x'", "DUMPFILE '/x'", "@a", "@@global.x"] {
            for before in [
                "SELECT 1 INTO ",
                "SELECT 1 into\n",
                "SELECT 1 INTO/**/",
                "SELECT 1 INTO\u{b}",
                "SELECT 1 INTO\u{1}",
                "SELECT 1 INTO\u{a0}",
                "SELECT 1 INTO(",
                "SELECT 1 INTO`",
                "SELECT 1 INTO -- x\n# y\n /* z */ ",
                "SELECT 'x'INTO ",
                "SELECT `x`INTO ",
                "SELECT (1)INTO ",
                "SELECT \u{e0}INTO ",
                "TABLE t INTO ",
                "WITH x AS (SELECT 1) SELECT * FROM x INTO ",
                "SELECT 1 /*!50000 INTO ",
                "SELECT /*!40001 SQL_NO_CACHE */ 1 INTO ",
                "SELECT /* /*!40001 SQL_NO_CACHE */ 1 INTO ",
                // A number and `\N` end without a blank.
                "SELECT 1.5INTO ",
                "SELECT 1e5INTO ",
                "SELECT .5e+5INTO ",
                "SELECT \\NINTO ",
                // Strings that end, for one server or another, before it.
                "SELECT 'a''b' INTO ",
                "SELECT 'a\\'b' INTO ",
                "SELECT '\\' INTO ",
                "SELECT \"\\\" INTO ",
                "SELECT \"\\\", '\\'', \" INTO ",
                "SELECT `\\` INTO ",
                // Comments, likewise.
                "SELECT 1 -- '\n INTO ",
                "SELECT 1 # '\n INTO ",
                "SELECT 1 /* ' */ INTO ",
                "SELECT 1 /* /* ' */ INTO ",
                "SELECT 1 --'1' INTO ",
                "SELECT /*+ QB_NAME(`a`) */ 1 INTO ",
                // A quoted name of mariadb's MSSQL mode.
                "SELECT 1 AS [' ] INTO ",
                // One character for a server that talks gbk.
                "SELECT '\u{4e01}\\' INTO ",
                "SELECT 1 AS `\u{4e01}` INTO ",
            ] {
                no(Mysql, &format!("{before}{target}"));
                no(Mysql, &format!("{before}{target} -- ' \" ` ] */"));
            }
        }
    }

    #[test]
    fn mysql_into_is_text_in_a_name_a_string_or_a_comment() {
        for sql in [
            "SELECT merged_into -- x\n FROM t",
            "SELECT merged_into /* x */ FROM t",
            "SELECT merged_into # x\n FROM t",
            "SELECT into_x, intox, x$into, into2 FROM t",
            "SELECT 'into the outfile', 'moved INTO -- x', \"into @a\" FROM t",
            "SELECT * FROM t WHERE a LIKE '%into #%'",
            "SELECT 'it''s into @a' AS `into`",
            "SELECT 'a\\\\', 'into @a'",
            "-- insert into\n/* copy into */ SELECT 1 # into @a",
            "SELECT 1 /* open into @a",
            "SELECT 'open into @a",
            "SELECT '\u{e9} into @a'",
        ] {
            ok(Mysql, sql);
        }
    }

    #[test]
    fn mysql_code_comments_are_refused() {
        for sql in [
            "/*!50000 DROP TABLE t */",
            "/*!99999 SELECT 1 */ DROP TABLE t",
            "/*M!100000 SELECT 1 */ DROP TABLE t",
            "SELECT /*! STRAIGHT_JOIN */ 1",
            "SELECT /*!40001 SQL_NO_CACHE, f() */ 1",
            "/* /*!40001 SQL_NO_CACHE */ DROP TABLE t",
        ] {
            no(Mysql, sql);
        }
        ok(Mysql, "SELECT /*!40001 SQL_NO_CACHE */ * FROM t");
        ok(Mysql, "SELECT '/*! x */' /* /*! x */");
        ok(Mysql, "SELECT /*+ NO_INDEX_MERGE(t) */ outfile FROM t");
    }

    /// One pass over the text, whatever it holds.
    #[test]
    fn a_long_mysql_text_is_read_in_linear_time() {
        let started = std::time::Instant::now();
        for piece in [
            "into/*", "x_into#", "'into", "/*+ ", "`into\"", "\\n1", "/*x*/",
        ] {
            let _ = check(Mysql, &format!("SELECT {}", piece.repeat(200_000)));
        }
        assert!(started.elapsed().as_secs() < 20);
    }
}
