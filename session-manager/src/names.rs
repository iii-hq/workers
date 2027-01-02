//! The names of a session's files: no two files of a session share one
//! (`session::put-attachment`, `session::upload-start`), so a message can
//! point at a file by its name alone.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;

/// The longest name most file systems take, in bytes.
const MAX_FILE_NAME_BYTES: usize = 255;

/// The longest extension kept behind the number, in characters.
const MAX_EXTENSION_CHARS: usize = 12;

/// `name` as it is stored: trimmed and in NFC, so that a name typed on one
/// system and the same one read from another's disk are one string.
pub fn clean_name(name: &str) -> String {
    name.trim().nfc().collect()
}

/// What two names are compared by: some disks do not tell `Orders.json` from
/// `orders.json`.
fn key(name: &str) -> String {
    name.to_lowercase().nfc().collect()
}

/// `name` when nothing in `taken` has it, else the first of `name-2`,
/// `name-3`… nothing has, with the number before the extension.
pub fn unique_name<'a>(name: &str, taken: impl IntoIterator<Item = &'a str>) -> String {
    let name = clean_name(name);
    let taken: HashSet<String> = taken.into_iter().map(key).collect();
    if !taken.contains(&key(&name)) {
        return name;
    }
    let (stem, extension) = split_extension(&name);
    let longest = MAX_FILE_NAME_BYTES.max(name.len());
    (2u64..)
        .map(|n| {
            let tail = format!("-{n}{extension}");
            let room = longest.saturating_sub(tail.len());
            format!("{}{tail}", &stem[..stem.floor_char_boundary(room)])
        })
        .find(|candidate| !taken.contains(&key(candidate)))
        .expect("a session holds fewer files than there are numbers")
}

/// `name` cut before its extension, with `.tar.gz` and its like whole. No
/// extension: a leading dot only (`.env`), a dot in a folder's name, or
/// something with a space or longer than an extension is.
fn split_extension(name: &str) -> (&str, &str) {
    let Some(dot) = name.rfind('.') else {
        return (name, "");
    };
    let extension = &name[dot + 1..];
    let is_one = dot > 0
        && (1..=MAX_EXTENSION_CHARS).contains(&extension.chars().count())
        && !extension.contains(|c: char| c.is_whitespace() || matches!(c, '/' | '\\'));
    if !is_one {
        return (name, "");
    }
    let tar = dot.checked_sub(4).filter(|&start| {
        start > 0
            && name
                .get(start..dot)
                .is_some_and(|inner| inner.eq_ignore_ascii_case(".tar"))
    });
    name.split_at(tar.unwrap_or(dot))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str, taken: &[&str]) -> String {
        unique_name(name, taken.iter().copied())
    }

    /// The ADE tells by these names which of its own files a stored one is
    /// (`ade/web/src/lib/attachments/stored-name.ts`), and lets go of a file
    /// that is stored. Its tests read the same cases, so a change here changes
    /// them there too.
    #[test]
    fn the_cases_the_ade_shares() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../tests/stored-names.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let taken = case["taken"].as_array().unwrap().iter();
            let taken = taken.map(|name| name.as_str().unwrap());
            let stored = unique_name(case["name"].as_str().unwrap(), taken);
            assert_eq!(case["stored"], stored, "{case}");
        }
    }

    #[test]
    fn a_free_name_is_kept_and_a_taken_one_gets_the_next_number() {
        assert_eq!(named("report.pdf", &[]), "report.pdf");
        assert_eq!(named("  report.pdf \n", &["other.pdf"]), "report.pdf");
        assert_eq!(named("report.pdf", &["report.pdf"]), "report-2.pdf");
        assert_eq!(
            named(
                "report.pdf",
                &["report-3.pdf", "report.pdf", "report-2.pdf"]
            ),
            "report-4.pdf"
        );
        // The extension already tells them apart.
        assert_eq!(named("logo.png", &["logo.pdf"]), "logo.png");
        // A name that ends in a number is a name like any other.
        assert_eq!(named("a-2.png", &["a-2.png"]), "a-2-2.png");
    }

    #[test]
    fn the_number_goes_before_the_whole_extension() {
        for (name, second) in [
            ("backup.tar.gz", "backup-2.tar.gz"),
            ("Backup.TAR.zst", "Backup-2.TAR.zst"),
            ("notes", "notes-2"),
            (".env", ".env-2"),
            (".tar.gz", ".tar-2.gz"),
            ("v1.2 final notes", "v1.2 final notes-2"),
            ("ends.", "ends.-2"),
            ("a.b.c", "a.b-2.c"),
            ("café.tar.gz", "café-2.tar.gz"),
            ("é.tar", "é-2.tar"),
            ("folder.d/notes", "folder.d/notes-2"),
            ("..\\up.d\\notes", "..\\up.d\\notes-2"),
            ("../../etc/passwd", "../../etc/passwd-2"),
        ] {
            assert_eq!(named(name, &[name]), second);
        }
    }

    #[test]
    fn case_and_composition_do_not_make_another_name() {
        assert_eq!(named("orders.json", &["Orders.JSON"]), "orders-2.json");
        let (nfc, nfd) = ("caf\u{e9}.txt", "cafe\u{301}.txt");
        assert_eq!(named(nfd, &[]), nfc, "stored in NFC");
        assert_eq!(named(nfd, &[nfc]), "caf\u{e9}-2.txt");
        // A file stored before names were kept in NFC counts too.
        assert_eq!(named(nfc, &[nfd]), "caf\u{e9}-2.txt");
        assert_eq!(named("CAF\u{c9}.txt", &[nfd]), "CAF\u{c9}-2.txt");
    }

    #[test]
    fn a_numbered_name_is_never_longer_than_a_file_name_may_be() {
        let longest = format!("{}.pdf", "é".repeat(125)); // 254 bytes
        let second = named(&longest, &[&longest]);
        assert_eq!(second, format!("{}-2.pdf", "é".repeat(124)));
        assert!(second.len() <= MAX_FILE_NAME_BYTES);
        assert_eq!(
            named(&longest, &[&longest, &second]),
            format!("{}-3.pdf", "é".repeat(124))
        );
        // One that was longer already does not grow.
        let longer = "x".repeat(300);
        let second = named(&longer, &[&longer]);
        assert_eq!(second, format!("{}-2", "x".repeat(298)));
    }
}
