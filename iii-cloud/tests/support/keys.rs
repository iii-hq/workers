//! The ways a private key may be written, each with `BODY` and `TAIL` in it.

pub const BODY: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj";
pub const TAIL: &str = "MzEfYyjiWA4R4/M2bS1GB4t7NXp98C3supV7wE9qZ0hT5bRkYtGfDsAqLmNoPcVx";

/// What is still shown of it: any ten signs, together or in fours.
pub fn shown(told: &str) -> Option<&'static str> {
    let told = told.replace(' ', "");
    [BODY, TAIL]
        .into_iter()
        .flat_map(|half| (0..=half.len() - 10).map(move |at| &half[at..at + 10]))
        .find(|piece| told.contains(piece))
}

/// Its name, a file it may be in, and the text.
pub fn ways() -> Vec<(&'static str, &'static str, String)> {
    let (b, t) = (BODY, TAIL);
    let begin = "-----BEGIN PRIVATE KEY-----";
    let end = "-----END PRIVATE KEY-----";
    let all = format!("{begin}\n{b}\n{t}\n{end}\n");
    let (b1, b2) = b.split_at(32);
    let (t1, t2) = t.split_at(32);
    let fours = |half: &str| -> String {
        let parts = half.as_bytes().chunks(4);
        parts
            .map(|p| format!("{} ", std::str::from_utf8(p).unwrap()))
            .collect()
    };
    let ssh = coded(&all.replace("PRIVATE", "OPENSSH PRIVATE"));
    let rsa = coded(&all.replace("PRIVATE", "RSA PRIVATE"));
    let after_a_break = coded(&format!("\n{all}"));
    let after_two = coded(&format!("  {all}"));
    let in_settings = coded(&format!(
        "{{\"kind\":\"service\",\"private_key\":\"{}\"}}",
        all.replace('\n', "\\n")
    ));
    let coded = coded(&all);
    vec![
        // As the review tried them.
        ("lines", "a.js", format!("const k = `{all}`;\n")),
        (
            "\\n in one string",
            "a.js",
            format!("const k = \"{begin}\\n{b}\\n{t}\\n{end}\";\n"),
        ),
        (
            "spaces in a program",
            "a.js",
            format!("const k = \"{begin} {b} {t} {end}\";\n"),
        ),
        (
            "spaces in settings",
            "app.yaml",
            format!("certificate: \"{begin} {b} {t} {end}\"\n"),
        ),
        (
            "joined with +",
            "A.java",
            format!("String k = \"{begin}\" +\n  \"{b}\" +\n  \"{t}\" +\n  \"{end}\";\n"),
        ),
        (
            "strings side by side",
            "a.py",
            format!("k = (\"{begin}\"\n  \"{b}\"\n  \"{t}\"\n  \"{end}\")\n"),
        ),
        (
            "a line that goes on",
            "a.sh",
            format!("K=\"{begin}\\\n{b}\\\n{t}\\\n{end}\"\n"),
        ),
        (
            "nothing between",
            "a.js",
            format!("const k = \"{begin}{b}{t}{end}\";\n"),
        ),
        (
            "a list of lines",
            "a.js",
            format!(
                "const k = [\n  \"{begin}\",\n  \"{b}\",\n  \"{t}\",\n  \"{end}\",\n].join(\"\\n\");\n"
            ),
        ),
        (
            "JSON in JSON",
            "a.json",
            format!("{{\"x\": \"{{\\\"k\\\":\\\"{begin}\\\\n{b}\\\\n{t}\\\\n{end}\\\"}}\"}}\n"),
        ),
        (
            "<br>",
            "a.html",
            format!("<p>{begin}<br>{b}<br>{t}<br>{end}</p>\n"),
        ),
        ("%0A", "a.txt", format!("k={begin}%0A{b}%0A{t}%0A{end}\n")),
        (
            "a tab before the break",
            "a.txt",
            format!("{begin}\t\n{b}\n{t}\n{end}\n"),
        ),
        (
            "Windows",
            "a.txt",
            format!("{begin}\r\n{b}\r\n{t}\r\n{end}\r\n"),
        ),
        (
            "a comment of --",
            "a.sql",
            format!("-- {begin}\n-- {b}\n-- {t}\n-- {end}\n"),
        ),
        (
            "a comment of ;",
            "a.ini",
            format!("; {begin}\n; {b}\n; {t}\n; {end}\n"),
        ),
        (
            "a quote",
            "a.md",
            format!("> {begin}\n> {b}\n> {t}\n> {end}\n"),
        ),
        (
            "a diff",
            "a.patch",
            format!("+{begin}\n+{b}\n+{t}\n+{end}\n"),
        ),
        (
            "the removed lines of a diff",
            "a.patch",
            format!("-{begin}\n-{b}\n-{t}\n-{end}\n"),
        ),
        ("dots", "a.txt", format!("{begin}...{b}{t}{end}\n")),
        // Its lines, written otherwise.
        (
            "&#10;",
            "a.xml",
            format!("<k>{begin}&#10;{b}&#10;{t}&#10;{end}</k>\n"),
        ),
        (
            "\\r\\n",
            "a.ts",
            format!("const k = '{begin}\\r\\n{b}\\r\\n{t}\\r\\n{end}'\n"),
        ),
        (
            "\\u000a",
            "a.json",
            format!("{{\"k\":\"{begin}\\u000a{b}\\u000a{t}\\u000a{end}\"}}\n"),
        ),
        (
            "PHP",
            "a.php",
            format!("$k = '{begin}' .\n  '{b}' .\n  '{t}' .\n  '{end}';\n"),
        ),
        (
            "C",
            "a.c",
            format!(
                "const char *k = \"{begin}\\n\"\n  \"{b}\\n\"\n  \"{t}\\n\"\n  \"{end}\\n\";\n"
            ),
        ),
        (
            "a table",
            "a.md",
            format!("| {begin} |\n| {b} |\n| {t} |\n| {end} |\n"),
        ),
        (
            "numbered lines",
            "a.txt",
            format!("  1 | {begin}\n  2 | {b}\n  3 | {t}\n  4 | {end}\n"),
        ),
        (
            "the time before each",
            "a.txt",
            format!(
                "10:05:03 app: {begin}\n10:05:03 app: {b}\n10:05:03 app: {t}\n10:05:03 app: {end}\n"
            ),
        ),
        (
            "colors",
            "a.txt",
            format!(
                "\u{1b}[32m{begin}\u{1b}[0m\n\u{1b}[32m{b}\u{1b}[0m\n\u{1b}[32m{t}\u{1b}[0m\n{end}\n"
            ),
        ),
        (
            "empty lines between",
            "a.txt",
            format!("{begin}\n\n{b}\n\n\n{t}\n\n{end}\n"),
        ),
        (
            "short lines",
            "a.txt",
            format!("{begin}\n{b1}\n{b2}\n{t1}\n{t2}\n{end}\n"),
        ),
        (
            "in fours",
            "a.txt",
            format!("{begin}\n{}\n{}\n{end}\n", fours(b), fours(t)),
        ),
        (
            "a list without its first line's own",
            "a.yaml",
            format!("key:\n  - {begin}\n  - {b}\n  - {t}\n  - {end}\n"),
        ),
        // Its first and last line, written otherwise.
        (
            "in an address",
            "a.txt",
            format!(
                "k=-----BEGIN%20PRIVATE%20KEY-----%0A{b}%0A{t}%0A-----END%20PRIVATE%20KEY-----\n"
            ),
        ),
        (
            "in a form",
            "a.txt",
            format!("k=-----BEGIN+PRIVATE+KEY-----%0A{b}%0A{t}%0A-----END+PRIVATE+KEY-----\n"),
        ),
        (
            "its name in two strings",
            "a.js",
            format!(
                "const k = \"-----BEGIN \" + \"PRIVATE KEY-----\" + \"{b}\" + \"{t}\" + \"-----END \" + \"PRIVATE KEY-----\";\n"
            ),
        ),
        (
            "its name on two lines",
            "A.java",
            format!(
                "String k = \"-----BEGIN \" +\n  \"PRIVATE KEY-----\\n\" +\n  \"{b}\\n\" +\n  \"{t}\\n\" +\n  \"-----END \" +\n  \"PRIVATE KEY-----\\n\";\n"
            ),
        ),
        (
            "its name in two pieces",
            "a.js",
            format!(
                "const k = \"-----BEGIN PRI\" + \"VATE KEY----- {b} {t} -----END PRI\" + \"VATE KEY-----\";\n"
            ),
        ),
        (
            "an editor's dashes",
            "a.md",
            format!("—–BEGIN PRIVATE KEY—–\n{b}\n{t}\n—–END PRIVATE KEY—–\n"),
        ),
        (
            "Markdown's dashes",
            "a.md",
            format!(
                "\\-\\-\\-\\-\\-BEGIN PRIVATE KEY\\-\\-\\-\\-\\- {b} {t} \\-\\-\\-\\-\\-END PRIVATE KEY\\-\\-\\-\\-\\-\n"
            ),
        ),
        (
            "ssh.com's",
            "id",
            format!(
                "---- BEGIN SSH2 ENCRYPTED PRIVATE KEY ----\nComment: \"ana\"\n{b}\n{t}\n---- END SSH2 ENCRYPTED PRIVATE KEY ----\n"
            ),
        ),
        (
            "PGP's",
            "a.asc",
            format!(
                "-----BEGIN PGP PRIVATE KEY BLOCK-----\nVersion: 5\n\n{b}\n{t}\n=aB3x\n-----END PGP PRIVATE KEY BLOCK-----\n"
            ),
        ),
        (
            "a locked one",
            "locked.txt",
            format!(
                "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-256-CBC,0011223344556677\n\n{b}\n{t}\n-----END RSA PRIVATE KEY-----\n"
            ),
        ),
        (
            "another last line",
            "a.txt",
            format!("{begin} {b} {t} -----END-----\n"),
        ),
        (
            "in fours, another last line",
            "a.txt",
            format!("{begin}\n{}\n{}\n-----END-----\n", fours(b), fours(t)),
        ),
        (
            "its own first line twice",
            "a.js",
            format!(
                "if (k.startsWith(\"{begin}\")) return k;\nreturn \"{begin} \" + \"{b}{t}\" + \" {end}\";\n"
            ),
        ),
        (
            "PuTTY's, in one line",
            "a.js",
            format!("const k = \"Private-Lines: 2 {b} {t} Private-MAC: 57\";\n"),
        ),
        // Without its last line, or its first.
        ("cut", "a.txt", format!("{begin}\n{b}\n{t}\n")),
        (
            "cut, spaces",
            "a.js",
            format!("const k = \"{begin} {b} {t}\n"),
        ),
        (
            "cut, joined",
            "A.java",
            format!("String k = \"{begin}\" +\n  \"{b}\" +\n  \"{t}\" +\n"),
        ),
        ("cut, --", "a.sql", format!("-- {begin}\n-- {b}\n-- {t}\n")),
        (
            "cut, <br>",
            "a.html",
            format!("<p>{begin}<br>{b}<br>{t}<br>\n"),
        ),
        ("cut, %0A", "a.txt", format!("k={begin}%0A{b}%0A{t}\n")),
        (
            "cut, the time before each",
            "a.txt",
            format!("10:05:03 app: {begin}\n10:05:03 app: {b}\n10:05:03 app: {t}\n"),
        ),
        (
            "its beginning cut",
            "a.txt",
            format!("{b}\n{t}\naB3x==\n{end}\n"),
        ),
        (
            "its beginning cut, in one line",
            "a.txt",
            format!("{b} {t} aB3x== {end}\n"),
        ),
        (
            "two of them",
            "a.txt",
            format!("{all}a: 1\n{begin} {b} {end}\n{begin}{t}\n"),
        ),
        (
            "beside its certificate",
            "a.txt",
            format!(
                "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n{begin} {b} {t} {end}\n-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n"
            ),
        ),
        (
            "PuTTY's, cut",
            "a.txt",
            format!("Private-Lines: 2 {b} {t}\n"),
        ),
        // In Base64 as a whole.
        ("in Base64", "app.yaml", format!("cert: {coded}\n")),
        ("OpenSSH's, in Base64", "app.yaml", format!("cert: {ssh}\n")),
        ("RSA's, in Base64", "app.yaml", format!("cert: {rsa}\n")),
        (
            "in lines of Base64",
            "app.yaml",
            format!(
                "cert: |\n  {}\n  {}\n  {}\n",
                &coded[..76],
                &coded[76..152],
                &coded[152..]
            ),
        ),
        // What is before it in there moves its letters.
        (
            "in Base64, after a break",
            "app.yaml",
            format!("cert: {after_a_break}\n"),
        ),
        (
            "in Base64, after two spaces",
            "app.yaml",
            format!("cert: {after_two}\n"),
        ),
        (
            "in Base64, in other settings",
            "app.yaml",
            format!("account: {in_settings}\n"),
        ),
        (
            "in Base64 for addresses",
            "app.yaml",
            format!(
                "cert: {}\n",
                after_a_break.replace('+', "-").replace('/', "_")
            ),
        ),
        (
            "\\u002d",
            "a.json",
            format!(
                "{{\"k\": \"{}\\n{b}\\n{t}\\n\"}}\n",
                begin.replace('-', "\\u002d")
            ),
        ),
    ]
}

/// `text` in Base64.
fn coded(text: &str) -> String {
    const SIGNS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in text.as_bytes().chunks(3) {
        let byte = |n: usize| u32::from(three.get(n).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for n in 0..4 {
            let sign = SIGNS[(bits >> (18 - 6 * n)) as usize & 63];
            out.push(if n > three.len() {
                '='
            } else {
                char::from(sign)
            });
        }
    }
    out
}

/// What is shown of its lines in Base64, wherever in three letters they begin.
pub fn coded_shown(told: &str) -> bool {
    ["", "n", "nn"].iter().any(|before| {
        let lines = coded(&format!("{before}{BODY}\n{TAIL}"));
        (4..lines.len() - 14).any(|at| told.contains(&lines[at..at + 10]))
    })
}
