//! First-line defense against side-channel transaction finalization.
//!
//! `transactionExecute` and `transactionQuery` accept caller-supplied SQL and
//! run it on a connection that the worker holds inside `BEGIN ... COMMIT`.
//! If a caller submits raw `COMMIT` / `ROLLBACK` / `BEGIN` / `SAVEPOINT` /
//! `SET TRANSACTION` / `START TRANSACTION`, the driver executes it server-
//! side — finalizing or restarting the transaction without the `TxRegistry`
//! ever finding out. The next handler call then operates on a pinned conn
//! whose txn state no longer matches the registry's view, silently breaking
//! the atomicity contract.
//!
//! [`is_transaction_control_sql`] returns `true` for any SQL whose first
//! non-comment token is a transaction-control keyword, letting handlers
//! reject with `INVALID_PARAM` before the registry lookup.
//!
//! Coverage:
//!   - Plain keyword forms: `BEGIN`, `COMMIT`, `ROLLBACK`, `ABORT`
//!     (Postgres), `END`, `SAVEPOINT`, `RELEASE`, two-token forms
//!     `SET TRANSACTION ...` and `START TRANSACTION ...` (ANSI / MySQL
//!     spelling of `BEGIN`).
//!   - Comments before, between and after them, read as the server reads them
//!     (`driver::read_sql`).
//!
//! Not each caller knows its backend yet, so a statement is refused if any
//! backend would find transaction control in it. The worst case is a refusal
//! too many, for a statement whose comments read differently.

use crate::config::DriverKind;
use crate::driver::read_sql::{code_comment, skip_noise, word};

/// Returns `true` if the first non-comment, non-whitespace, non-`;` token
/// of `sql` is a transaction-control keyword. The two-token forms
/// `SET TRANSACTION ...` and `START TRANSACTION ...` are matched only when
/// the second token is exactly `TRANSACTION` (case-insensitive) — bare
/// `SET LOCAL ...` (legitimate per-tx session settings) and MySQL
/// replication's `START SLAVE` / `START REPLICA` are left alone.
pub(super) fn is_transaction_control_sql(sql: &str) -> bool {
    [DriverKind::Mysql, DriverKind::Postgres, DriverKind::Sqlite]
        .into_iter()
        .any(|driver| starts_with_control(driver, sql))
}

fn starts_with_control(driver: DriverKind, sql: &str) -> bool {
    let mut rest = skip_noise(driver, sql);
    let in_code = code_comment(driver, rest).is_some();
    loop {
        // MySQL runs a code comment or skips it, by its version. So look at
        // its first word, and then at what follows each `*/`.
        while let Some(inside) = code_comment(driver, rest) {
            rest = skip_noise(driver, inside);
        }
        if is_control(driver, rest) {
            return true;
        }
        match rest.find("*/") {
            Some(end) if in_code => rest = skip_noise(driver, &rest[end + 2..]),
            _ => return false,
        }
    }
}

fn is_control(driver: DriverKind, sql: &str) -> bool {
    let first = word(sql);
    match first.to_ascii_uppercase().as_str() {
        "BEGIN" | "COMMIT" | "ROLLBACK" | "ABORT" | "END" | "SAVEPOINT" | "RELEASE" => true,
        "SET" | "START" => {
            let next = skip_noise(driver, &sql[first.len()..]);
            // A code comment that starts or ends here can hold the word, or
            // hide it.
            word(next).eq_ignore_ascii_case("TRANSACTION")
                || code_comment(driver, next).is_some()
                || next.starts_with("*/")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Existing keyword coverage (no regression) -------------------------

    #[test]
    fn flags_plain_finalization_keywords() {
        assert!(is_transaction_control_sql("COMMIT"));
        assert!(is_transaction_control_sql(" rollback "));
        assert!(is_transaction_control_sql("ROLLBACK TO SAVEPOINT foo"));
        assert!(is_transaction_control_sql(
            "BEGIN ISOLATION LEVEL SERIALIZABLE"
        ));
        assert!(is_transaction_control_sql("end;"));
        // The Postgres spelling of ROLLBACK.
        assert!(is_transaction_control_sql("ABORT"));
        assert!(is_transaction_control_sql("abort/**/work"));
        assert!(is_transaction_control_sql("SAVEPOINT s1"));
        assert!(is_transaction_control_sql("RELEASE SAVEPOINT s1"));
        assert!(is_transaction_control_sql("SET TRANSACTION READ ONLY"));
        assert!(is_transaction_control_sql(
            "set transaction isolation level serializable"
        ));
    }

    #[test]
    fn passes_normal_dml() {
        assert!(!is_transaction_control_sql("INSERT INTO t (n) VALUES (1)"));
        assert!(!is_transaction_control_sql("UPDATE t SET n = 2"));
        assert!(!is_transaction_control_sql("DELETE FROM t"));
        assert!(!is_transaction_control_sql("SELECT 1"));
        // Bare `SET` for per-tx session settings — second token isn't TRANSACTION.
        assert!(!is_transaction_control_sql("SET LOCAL search_path = foo"));
        assert!(!is_transaction_control_sql("SET search_path TO foo"));
    }

    // --- Finding #3: START TRANSACTION (MySQL/ANSI spelling) ---------------

    #[test]
    fn flags_start_transaction() {
        assert!(is_transaction_control_sql("START TRANSACTION"));
        assert!(is_transaction_control_sql("start transaction"));
        assert!(is_transaction_control_sql(
            "START TRANSACTION ISOLATION LEVEL SERIALIZABLE"
        ));
        assert!(is_transaction_control_sql("start transaction;"));
        assert!(is_transaction_control_sql("START\tTRANSACTION"));
    }

    #[test]
    fn passes_start_other_than_transaction() {
        // MySQL replication ops use START with a different second token —
        // not finalization, must pass through.
        assert!(!is_transaction_control_sql("START SLAVE"));
        assert!(!is_transaction_control_sql("START REPLICA SQL_THREAD"));
        // Bare `START` with nothing after isn't a real statement, but it
        // also isn't transaction-control.
        assert!(!is_transaction_control_sql("START"));
    }

    // --- Finding #1: comment-prefixed bypass --------------------------------

    #[test]
    fn flags_block_comment_prefixed_finalization() {
        assert!(is_transaction_control_sql("/* sneak */COMMIT"));
        assert!(is_transaction_control_sql("/* sneak */ COMMIT"));
        assert!(is_transaction_control_sql("/**/ COMMIT"));
        assert!(is_transaction_control_sql("/*\n multi\n line\n*/ ROLLBACK"));
        // Chained block comments.
        assert!(is_transaction_control_sql("/* a *//* b */ COMMIT"));
        assert!(is_transaction_control_sql("/* a */ /* b */ /* c */ COMMIT"));
        // Mixed with whitespace and `;`.
        assert!(is_transaction_control_sql(
            ";  /* foo */ ;; /* bar */COMMIT"
        ));
        // Postgres-style nested block comments must strip completely.
        assert!(is_transaction_control_sql(
            "/* outer /* inner */ outer */ COMMIT"
        ));
    }

    #[test]
    fn flags_line_comment_prefixed_finalization() {
        assert!(is_transaction_control_sql("-- sneak\nCOMMIT"));
        assert!(is_transaction_control_sql("-- foo\n  -- bar\nROLLBACK"));
        // Mixed line + block comments.
        assert!(is_transaction_control_sql("-- foo\n/* bar */ COMMIT"));
        assert!(is_transaction_control_sql("/* bar */-- foo\nCOMMIT"));
    }

    #[test]
    fn flags_comment_prefixed_start_transaction() {
        // Combine finding #1 and finding #3: a comment-prefixed
        // START TRANSACTION must also be rejected (otherwise MySQL would
        // implicitly commit the outer txn).
        assert!(is_transaction_control_sql("/* */ START TRANSACTION"));
        assert!(is_transaction_control_sql("-- skip\nSTART TRANSACTION"));
    }

    #[test]
    fn passes_comment_only_or_unterminated() {
        // A SQL string that's *only* comments has no command — driver will
        // no-op or error; we don't need to reject.
        assert!(!is_transaction_control_sql("/* just a comment */"));
        assert!(!is_transaction_control_sql("-- end-of-line comment\n"));
        assert!(!is_transaction_control_sql("-- no newline"));
        // Unterminated block comment: strip consumes the rest, no token left.
        assert!(!is_transaction_control_sql("/* unterminated COMMIT"));
        assert!(!is_transaction_control_sql(""));
        assert!(!is_transaction_control_sql("   "));
        assert!(!is_transaction_control_sql(";;;;"));
    }

    #[test]
    fn passes_comment_prefixed_dml() {
        // Stripping must not turn benign comment-prefixed DML into a flag.
        assert!(!is_transaction_control_sql("/* note */ SELECT 1"));
        assert!(!is_transaction_control_sql(
            "-- note\nINSERT INTO t VALUES (1)"
        ));
        assert!(!is_transaction_control_sql(
            "/* a */ /* b */ UPDATE t SET n=1"
        ));
    }

    #[test]
    fn flags_comments_as_each_backend_reads_them() {
        for sql in [
            // After the keyword.
            "COMMIT/**/",
            "COMMIT-- x",
            "START/**/TRANSACTION",
            "SET /* x */ TRANSACTION READ ONLY",
            // Postgres ends a line comment at `\r` too, and nests.
            "-- x\rCOMMIT",
            "/* a /* b */ c */ COMMIT",
            // MySQL and SQLite do not nest; `#` is MySQL's.
            "/* /* */ COMMIT -- */",
            "# x\nCOMMIT",
            // SQLite reads a byte order mark as a blank.
            "\u{feff}COMMIT",
            // MySQL runs these as code.
            "/*!COMMIT */",
            "/*!50000 COMMIT*/",
            "/*M!100000 COMMIT */",
            "/* x */ /*! /* y */ COMMIT */",
            "/*!50000 START */ TRANSACTION",
            "START /*!50000 TRANSACTION */",
            // Or skips them.
            "/*!99999 SELECT 1 */ COMMIT",
            "/*!99999 a /* b */ c */ COMMIT",
            "/*!99999 x */ /*!50000 COMMIT */",
        ] {
            assert!(is_transaction_control_sql(sql), "{sql:?}");
        }
    }

    #[test]
    fn passes_the_code_comments_of_a_dump() {
        for sql in [
            "/*!40101 SET NAMES utf8 */",
            "/*!40014 SET @OLD_UNIQUE_CHECKS=@@UNIQUE_CHECKS, UNIQUE_CHECKS=0 */;",
            "/*!40000 ALTER TABLE `t` DISABLE KEYS */",
            "/*!50003 CREATE*/ /*!50020 DEFINER=`a`@`b`*/ /*!50003 TRIGGER x BEFORE INSERT ON t \
             FOR EACH ROW BEGIN SET @a = 1; END */",
            "CREATE TABLE t (a INT) /*!50100 PARTITION BY HASH (a) */",
        ] {
            assert!(!is_transaction_control_sql(sql), "{sql:?}");
        }
    }

    // --- UTF-8 safety -------------------------------------------------------

    #[test]
    fn handles_utf8_inside_comments() {
        // Multi-byte characters inside the comment body must not break
        // byte-level scanning. The string after `/* … */` is just `COMMIT`.
        assert!(is_transaction_control_sql("/* 漢字 🔥 مرحبا */ COMMIT"));
        assert!(is_transaction_control_sql("-- 漢字 emoji 🚀\nROLLBACK"));
    }

    #[test]
    fn handles_utf8_in_statement_body() {
        // UTF-8 chars *after* the keyword must also survive (regression
        // safety net for the byte-scan implementation).
        assert!(!is_transaction_control_sql("SELECT '漢字 🔥' AS n"));
        assert!(!is_transaction_control_sql(
            "INSERT INTO t VALUES ('مرحبا')"
        ));
    }
}
