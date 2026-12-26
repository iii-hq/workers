//! What a read may cost. Nobody looks at one that runs without a question,
//! and nothing holds its memory: `jq '[range(1e9)]'` is a read by what it
//! shows, and takes all there is.
//!
//! So a filter of `jq` runs only when it is a way into the document and a
//! choice of what is there ([`is_simple_filter`]), and a pattern only when
//! it is about as large as it is written ([`are_light_patterns`]) and, for
//! git, makes few sets of places ([`are_light_for_git`]). `rg` and
//! `jq` read on for as long as they are let: in the background, where
//! nothing stops them, no read runs without a question.

/// How many copies of a part the patterns of one command may ask for. (GNU
/// grep took 600 MB for 2,000 of them, `git grep` as much for 500, in 30 s.)
const COPIES: usize = 250;

/// How many bytes they may be written in.
const LONG: usize = 8 * 1024;
const LONG_FOR_GIT: usize = 1_000;

/// How much git's patterns may make ([`are_light_for_git`]). Measured on 8 MiB
/// of text: 110 MB for this much, 1.3 GB for 24 times as much.
const SETS: usize = 1 << 22;

/// The number after the `{` that `rest` begins behind, the larger of two.
fn counted(rest: &[char]) -> Option<usize> {
    let counts: String = rest
        .iter()
        .take_while(|c| c.is_ascii_digit() || **c == ',')
        .collect();
    let count = |count: &str| match count {
        "" => 0,
        count => count.parse().unwrap_or(usize::MAX),
    };
    let most = counts.split(',').map(count).max().unwrap_or(0).max(1);
    (!counts.is_empty()).then_some(most)
}

/// Whether `patterns` cost little in `git grep`, `git log --grep` or `diff
/// -I`. Those read with the C library's expressions, which keep every set of
/// places in the pattern that a text brings them to, for as long as they
/// run: there are twice as many with each part that may match in more than
/// one way (`(a|b)*a[ab]{20}c` took 2.5 GB in seconds), and each is as large
/// as the pattern is long (`a*` 4,000 times, 4 GB). `grep` and `rg` begin
/// again when they hold too many.
pub fn are_light_for_git(patterns: &[&str]) -> bool {
    let (mut loose, mut size) = (0usize, 0usize);
    for pattern in patterns {
        let chars: Vec<char> = pattern.chars().collect();
        // Of words side by side (`TODO|FIXME`) one goes on, whichever it is.
        let groups = chars.contains(&'(');
        let (mut own_loose, mut own_size, mut times) = (0usize, 0usize, 1usize);
        let mut at = 0;
        while at < chars.len() {
            let escaped = chars[at] == '\\';
            at += usize::from(escaped);
            let part = chars.get(at).copied().unwrap_or('\\');
            at += 1;
            if part == '{'
                && let Some(most) = counted(&chars[at..])
            {
                if chars[..at - 1].iter().rev().find(|c| **c != '\\') == Some(&')') {
                    times = times.saturating_mul(most);
                } else {
                    own_loose = own_loose.saturating_add(most);
                    own_size = own_size.saturating_add(most);
                }
                continue;
            }
            let many = match (escaped, part) {
                (false, '[') => {
                    // `[]a]` and `[^]a]` have a `]` in them.
                    let inside = chars.iter().skip(at + 1).position(|c| *c == ']');
                    at = inside.map_or(chars.len(), |inside| at + 1 + inside + 1);
                    true
                }
                (false, '.' | '*') | (_, '?' | '+') => true,
                (true, part) => "wWsSbB<>".contains(part) || part == '|',
                (false, part) => part == '|' && groups,
            };
            own_loose += usize::from(many);
            own_size += 1;
        }
        loose = loose.saturating_add(own_loose.saturating_mul(times));
        size = size.saturating_add(own_size.saturating_mul(times));
    }
    let sets = u32::try_from(loose)
        .ok()
        .and_then(|loose| 1usize.checked_shl(loose));
    let written: usize = patterns.iter().map(|pattern| pattern.len()).sum();
    written <= LONG_FOR_GIT
        && are_light_patterns(patterns)
        && sets.is_some_and(|sets| sets.saturating_mul(size.saturating_mul(size)) <= SETS)
}

/// Whether `patterns`, of any syntax, are no larger once their `{n,m}` are
/// written out, and name no group again (`\1`), which has no bound at all.
pub fn are_light_patterns(patterns: &[&str]) -> bool {
    let written: usize = patterns.iter().map(|pattern| pattern.len()).sum();
    if written > LONG {
        return false;
    }
    // Of what a group holds there are as many copies as all the counts on
    // groups make together: they may be one in the other.
    let (mut of_groups, mut of_parts) = (1usize, 0usize);
    for pattern in patterns {
        let chars: Vec<char> = pattern.chars().collect();
        for at in 0..chars.len() {
            let next = chars.get(at + 1);
            if chars[at] == '\\'
                && next.is_some_and(|c| ('1'..='9').contains(c) || "gk".contains(*c))
            {
                return false;
            }
            if chars[at] != '{' {
                continue;
            }
            let Some(most) = counted(&chars[at + 1..]) else {
                continue;
            };
            // `a{9}`, `.{9}`, `[a-z]{9}`, `\w\{9\}`: of one character.
            let before = chars[..at].strip_suffix(&['\\']).unwrap_or(&chars[..at]);
            let one = |c: &char| c.is_alphanumeric() || matches!(c, '.' | ']');
            if before.last().is_some_and(one) {
                of_parts = of_parts.saturating_add(most);
            } else {
                of_groups = of_groups.saturating_mul(most);
            }
        }
    }
    let held = if of_groups > 1 { written } else { 0 };
    of_groups.saturating_mul(held.saturating_add(of_parts)) <= COPIES
}

/// How large the files may be that `program` takes into memory whole: of each
/// byte `jq` may make 140, and as many again wherever the filter builds
/// something of it, and `diff` four.
pub fn held_whole(program: &str) -> Option<u64> {
    const MIB: u64 = 1024 * 1024;
    match program {
        "jq" => Some(MIB),
        "diff" => Some(64 * MIB),
        _ => None,
    }
}

/// Whether `filter` takes a document apart and does nothing else: no word of
/// it makes something out of nothing (`range`), says how to go on (`def`),
/// or reads elsewhere (`env`, `input`), and what it copies it copies a few
/// times, not a few times over and over (`[.,.]|[.,.]|…` doubles each time).
pub fn is_simple_filter(filter: &str) -> bool {
    let mut rest = Filter {
        text: filter,
        depth: 0,
        copies: 0,
        items: 0,
        builds: 0,
    };
    rest.pipe(true).is_some()
        && rest.at_end()
        && rest.copies <= 2
        && rest.items <= 30
        && rest.builds <= 4
}

/// Words that say something of what they get, no longer than that.
const WORDS: [&str; 35] = [
    "add",
    "all",
    "any",
    "arrays",
    "ascii_downcase",
    "ascii_upcase",
    "booleans",
    "false",
    "first",
    "flatten",
    "floor",
    "from_entries",
    "input_filename",
    "keys",
    "keys_unsorted",
    "last",
    "length",
    "max",
    "min",
    "not",
    "null",
    "nulls",
    "numbers",
    "objects",
    "reverse",
    "scalars",
    "sort",
    "strings",
    "to_entries",
    "tonumber",
    "tostring",
    "true",
    "type",
    "unique",
    "values",
];

/// What is left to read of a filter, and what it did up to here.
struct Filter<'a> {
    text: &'a str,
    depth: usize,
    /// Places that name what they get more than once: `.a, .b`, `{a, b}`.
    copies: usize,
    /// How often, in all of them.
    items: usize,
    /// Places that make a list or an object for each thing they get.
    builds: usize,
}

/// Each reads one form of `jq`'s, or says no. `each`: it may go through a
/// list here (`.[]`). Where two of these would meet, each of the one would
/// come with each of the other.
impl<'a> Filter<'a> {
    fn at_end(&mut self) -> bool {
        self.text = self.text.trim_start();
        self.text.is_empty()
    }

    fn takes(&mut self, token: &str) -> bool {
        self.text = self.text.trim_start();
        match self.text.strip_prefix(token) {
            Some(rest) => {
                self.text = rest;
                true
            }
            None => false,
        }
    }

    fn needs(&mut self, token: &str) -> Option<()> {
        self.takes(token).then_some(())
    }

    fn run_of(&mut self, is: impl Fn(char) -> bool) -> &'a str {
        let end = self.text.find(|c| !is(c)).unwrap_or(self.text.len());
        let (found, rest) = self.text.split_at(end);
        self.text = rest;
        found
    }

    fn name(&mut self) -> Option<&'a str> {
        let starts = |c: char| c.is_ascii_alphabetic() || c == '_';
        self.text.starts_with(starts).then_some(())?;
        Some(self.run_of(|c| c.is_ascii_alphanumeric() || c == '_'))
    }

    fn pipe(&mut self, each: bool) -> Option<()> {
        self.list(each)?;
        while self.takes("|") {
            self.list(each)?;
        }
        Some(())
    }

    fn list(&mut self, each: bool) -> Option<()> {
        self.compared(each)?;
        let mut items = 1;
        while self.takes(",") {
            self.compared(each)?;
            items += 1;
        }
        self.copied(if items > 1 { items } else { 0 });
        Some(())
    }

    fn copied(&mut self, items: usize) {
        self.copies += usize::from(items > 0);
        self.items += items;
    }

    fn compared(&mut self, each: bool) -> Option<()> {
        self.term(each)?;
        loop {
            const BETWEEN: [&str; 7] = ["==", "!=", "<=", ">=", "<", ">", "//"];
            let one = BETWEEN.iter().any(|between| self.takes(between));
            if !one && !self.word("and") && !self.word("or") {
                return Some(());
            }
            self.term(false)?;
        }
    }

    /// The word `word`, whole.
    fn word(&mut self, word: &str) -> bool {
        let before = self.text;
        self.text = self.text.trim_start();
        if self.name() == Some(word) {
            return true;
        }
        self.text = before;
        false
    }

    fn term(&mut self, each: bool) -> Option<()> {
        self.depth += 1;
        (self.depth <= 12).then_some(())?;
        self.text = self.text.trim_start();
        let digit = |c: char| c.is_ascii_digit();
        if self.takes("(") {
            self.pipe(each)?;
            self.needs(")")?;
        } else if self.takes("[") {
            self.builds += 1;
            if !self.takes("]") {
                self.pipe(true)?;
                self.needs("]")?;
            }
        } else if self.takes("{") {
            self.object()?;
        } else if self.text.starts_with('"') {
            self.string(true)?;
        } else if self.takes("@") {
            // Of a list alone, so each doubling of a quote costs a list.
            matches!(self.name()?, "csv" | "tsv" | "text").then_some(())?;
        } else if self.text.starts_with(digit) || self.text.starts_with('-') {
            self.takes("-");
            let number = self.run_of(|c| c.is_ascii_digit() || c == '.');
            number.starts_with(digit).then_some(())?;
        } else if self.takes(".") {
            if self.text.starts_with('"') {
                self.string(false)?;
            } else {
                self.name();
            }
        } else {
            self.call()?;
        }
        self.depth -= 1;
        self.further(each)
    }

    /// `.a`, `."a"`, `[]`, `[0]`, `[1:3]`, `["a"]`, `?` after a term.
    fn further(&mut self, each: bool) -> Option<()> {
        loop {
            if self.text.starts_with('.') {
                self.text = &self.text[1..];
                if self.text.starts_with('"') {
                    self.string(false)?;
                } else {
                    self.name()?;
                }
            } else if self.takes("[") {
                if self.takes("]") {
                    each.then_some(())?;
                    continue;
                }
                if self.text.trim_start().starts_with('"') {
                    self.text = self.text.trim_start();
                    self.string(false)?;
                } else {
                    let at = self.run_of(|c| c.is_ascii_digit() || "-: ".contains(c));
                    (!at.trim().is_empty()).then_some(())?;
                }
                self.needs("]")?;
            } else if !self.takes("?") {
                return Some(());
            }
        }
    }

    /// `"…"`, and what is in its `\(…)`. How long the text in it is.
    fn string(&mut self, says: bool) -> Option<usize> {
        self.needs("\"")?;
        let (mut items, mut long) = (0, 0);
        loop {
            long += self.run_of(|c| c != '"' && c != '\\').len();
            if self.text.starts_with('"') {
                self.text = &self.text[1..];
                self.copied(items);
                return Some(long);
            }
            self.needs("\\")?;
            if self.text.starts_with('(') {
                says.then_some(())?;
                self.text = &self.text[1..];
                self.pipe(false)?;
                self.needs(")")?;
                items += 1;
            } else {
                let mut chars = self.text.chars();
                chars.next()?;
                self.text = chars.as_str();
                long += 1;
            }
        }
    }

    /// `{a, "b": .c, d: (.e | length)}`, past its first brace.
    fn object(&mut self) -> Option<()> {
        self.builds += 1;
        let mut items = 0;
        while !self.takes("}") {
            (items == 0 || self.takes(",")).then_some(())?;
            self.text = self.text.trim_start();
            if self.text.starts_with('"') {
                self.string(false)?;
            } else {
                self.name()?;
            }
            if self.takes(":") {
                self.term(false)?;
                while self.takes("|") {
                    self.term(false)?;
                }
            }
            items += 1;
        }
        self.copied(items);
        Some(())
    }

    fn call(&mut self) -> Option<()> {
        let name = self.name()?;
        if !self.takes("(") {
            self.builds += usize::from(name == "to_entries");
            return WORDS.contains(&name).then_some(());
        }
        match name {
            "map" | "map_values" => {
                self.builds += 1;
                self.pipe(true)?;
            }
            "select" => self.pipe(false)?,
            "sort_by" | "group_by" | "unique_by" | "min_by" | "max_by" => {
                self.builds += 1;
                self.pipe(false)?;
            }
            "has" | "contains" | "startswith" | "endswith" | "ltrimstr" | "rtrimstr" => {
                self.text = self.text.trim_start();
                self.string(false)?;
            }
            // Between any two: a long one makes a short list long.
            "join" => {
                self.text = self.text.trim_start();
                (self.string(false)? <= 8).then_some(())?;
            }
            _ => return None,
        }
        self.needs(")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_that_takes_a_document_apart_is_simple() {
        for filter in [
            ".",
            ".name",
            ".scripts.test",
            ".\"a b\".c",
            ".a[\"b\"]",
            ".[0]",
            ".[-1].id",
            ".[2:5]",
            ".a[]?.b",
            ".dependencies | keys",
            "keys[0]",
            "length",
            ".name, .version",
            ".a // \"none\"",
            "[.[] | .name] | unique | length",
            ".[] | select(.name == \"x\") | .version",
            ".[] | select(.a > 3 and (.b | not) or .c != null)",
            ".[] | select(.name | startswith(\"x\"))",
            "[.[] | {name, version, size: (.files | length)}]",
            ".scripts | to_entries | .[] | \"\\(.key): \\(.value)\"",
            ".scripts|to_entries[]|\"\\(.key)=\\(.value)\"",
            "map(.id) | join(\", \")",
            "map(select(.done | not)) | sort_by(.at) | first",
            "group_by(.kind) | map({kind: .[0].kind, n: length})",
            ".[] | [.a, .b] | @tsv",
            "input_filename",
        ] {
            assert!(is_simple_filter(filter), "{filter}");
        }
    }

    // Prevents: a read that takes all the memory there is (`[range(1e9)]` is
    // 4 GB and more), or shows what is no document of its own.
    #[test]
    fn a_filter_that_makes_more_of_it_is_not() {
        let doubled = vec!["[.,.]"; 30].join("|");
        let deep = format!("{}.{}", "[".repeat(5_000), "]".repeat(5_000));
        let nested = format!("{}.{}", "(".repeat(15_000), ")".repeat(15_000));
        for filter in [
            "",
            "[range(1e9)]",
            "range(3)",
            "[limit(9; repeat(.))]",
            "def f: [., f]; f",
            "[.[] as $a | .[] as $b | [$a, $b]]",
            "reduce .[] as $x (0; . + $x)",
            "last(recurse([., .]))",
            "[.. | [..]]",
            ". * 1000000000",
            ". + .",
            "[combinations(9)]",
            "until(false; [., .])",
            "test(\"(a*)*b\")",
            "split(\"\") | join(\"xxxxxxxxxxxxxxxx\")",
            "[.[]] | join(\"a long text between any two\")",
            // Each of the one with each of the other.
            "{a: .[], b: .[], c: .[]}",
            "[.[] == .[]]",
            "\"\\(.[])\\(.[])\\(.[])\"",
            "[.[] | select(.[], .[])]",
            // Twice as much, over and over.
            &doubled,
            ".,. | .,. | .,.",
            "{a:.,b:.} | {a:.,b:.} | {a:.,b:.}",
            "to_entries | to_entries | to_entries | to_entries | to_entries",
            "@sh | @sh | @sh",
            "tojson | tojson",
            "env",
            "$ENV.HOME",
            "input",
            "[inputs]",
            "import \"a\" as $a; .",
            "include \"a\"; .",
            "debug",
            "halt_error",
            "input_line_number",
            "$__loc__",
            "getpath([\"a\"])",
            ".a = 1",
            ".a |= length",
            "del(.a)",
            ". # range",
            ".a .b",
            "(.a",
            "\"a",
            &deep,
            &nested,
        ] {
            assert!(!is_simple_filter(filter), "{filter}");
        }
    }

    // Prevents: a pattern of thirty letters that takes gigabytes.
    #[test]
    fn a_pattern_is_as_large_as_its_counts_make_it() {
        for pattern in [
            "KEY",
            "a|b|(c|d)*",
            r"\bfn \w+\(",
            "[0-9a-f]{40}",
            "[0-9a-f]{8}-([0-9a-f]{4}-){3}[0-9a-f]{12}",
            r"([0-9]{1,3}\.){3}[0-9]{1,3}",
            r"[0-9]\{4\}-[0-9]\{2\}",
            ".{0,100}KEY.{0,100}",
            "interface Props {",
            "use std::{fs, io}",
            "x{,3}",
        ] {
            assert!(are_light_patterns(&[pattern]), "{pattern}");
        }
        for pattern in [
            "((a{1000}){1000}){1000}",
            "(.{0,50}){0,40}q",
            r"\(a\{99\}\)\{99\}",
            "(((ab){6}){6})",
            "a{99}{99}",
            "a{99}*{99}",
            "(?x)(a{99}) {99}",
            "(((((((a{9}){9}){9}){9}){9}){9}){9})",
            ".{0,2000}",
            "a{99999999999999999999999}",
            "(.*)(.*)\\1\\2",
            r"(?<a>.*)\k<a>",
            r"(.*)\g{1}",
        ] {
            assert!(!are_light_patterns(&[pattern]), "{pattern}");
        }
        assert!(!are_light_patterns(&[".{0,100}"; 3]), "all of them count");
        assert!(are_light_patterns(&["a|".repeat(4_096).as_str()]));
        assert!(!are_light_patterns(&["a|".repeat(4_097).as_str()]));
    }

    // Prevents: `git grep` with a pattern of a few hundred letters that takes
    // gigabytes: it keeps every set of places it was in.
    #[test]
    fn a_pattern_of_gits_makes_few_sets_of_places() {
        let ten = (0..10).map(|n| format!("word{n}")).collect::<Vec<_>>();
        for pattern in [
            "KEY",
            "TODO|FIXME|HACK|XXX",
            &ten.join("|"),
            r"\bfn \w+\(",
            "export (default )?(async )?function \\w+",
            r"use (crate|super)::[a-z_]+(::[A-Z]\w*)?;",
            "[0-9]{4}-[0-9]{2}-[0-9]{2}",
            r"^(feat|fix|chore|docs|refactor)(\(.*\))?!?:",
            "a.*b.*c.*d",
            "[]a]x[^]b]",
            "interface Props {",
            &"a".repeat(1_000),
        ] {
            assert!(are_light_for_git(&[pattern]), "{pattern}");
        }
        for pattern in [
            "a*".repeat(4_000).as_str(),
            &"a*".repeat(100),
            &"a?".repeat(100),
            &r"a\?".repeat(100),
            &r"\w".repeat(100),
            &"a".repeat(1_001),
            "(a|b)*a[ab]{249}c",
            "(a|b)*a[ab]{16}c",
            &format!("(a|b)*a{}c", "[ab]".repeat(16)),
            &format!("(a|b)*a{}c", "(a|b)".repeat(16)),
            &format!(r"\(a\|b\)*a{}c", r"\(a\|b\)".repeat(16)),
            &format!("(a|b)*a[ab]{{8}}{}", "a".repeat(200)),
            "((a|b){4}){5}",
            r"\(\(a\|b\)\{4\}\)\{5\}",
            "a.{20}b",
            "(.*)\\1",
        ] {
            assert!(!are_light_for_git(&[pattern]), "{pattern}");
        }
        let half = "(a|b)*a[ab]{6}c";
        assert!(are_light_for_git(&[half]) && !are_light_for_git(&[half; 2]));
    }
}
