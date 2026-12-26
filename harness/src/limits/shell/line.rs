//! The words that name the commands of a line: of each command in it, of what
//! a wrapper runs (`env -u HOME x`, `find … -exec x`), and of a line handed to
//! another shell (`sh -c '…'`, `eval`, a here-document of `bash`). It reads as
//! bash and zsh do, and runs nothing: what a word becomes only when the shell
//! runs is `hidden`.

/// The word that names a command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Word {
    /// Its quotes taken off. A part that only the shell knows is left as it is
    /// written, or is a [`SUBSTITUTE`].
    pub text: String,
    /// It has a variable, a substitution, a pattern or a brace.
    pub hidden: bool,
    /// Some of it was quoted: it is no keyword.
    quoted: bool,
    /// The shell may make several words of it, or none.
    splits: bool,
}

/// In the place of `$(…)`, `` `…` ``, `${…}` and `$'…'`. Hidden when the text
/// it stands in is read again.
const SUBSTITUTE: &str = "$_";
/// Lines handed on inside lines handed on. Past this the name counts as hidden.
const DEEPEST: usize = 8;
/// How far an option that is not seen as one may move a command.
const FEW: usize = 3;

const KEYWORDS: [&str; 17] = [
    "!",
    "{",
    "}",
    "if",
    "then",
    "elif",
    "else",
    "fi",
    "while",
    "until",
    "do",
    "done",
    "esac",
    // zsh's, before a command.
    "-",
    "noglob",
    "nocorrect",
    "coproc",
];

/// A command that runs the command written after it.
struct Runner {
    name: &'static str,
    /// Its options that take the next word, by their letter and their name.
    letters: &'static str,
    names: &'static [&'static str],
    /// Words of its own before the command.
    operands: usize,
    /// A shell reads what follows, as one line.
    line: bool,
}

const fn runs(
    name: &'static str,
    letters: &'static str,
    names: &'static [&'static str],
    operands: usize,
) -> Runner {
    Runner {
        name,
        letters,
        names,
        operands,
        line: false,
    }
}

const fn lines(
    name: &'static str,
    letters: &'static str,
    names: &'static [&'static str],
    operands: usize,
) -> Runner {
    Runner {
        line: true,
        ..runs(name, letters, names, operands)
    }
}

const RUNNERS: &[Runner] = &[
    runs("builtin", "", &[], 0),
    runs("busybox", "", &[], 0),
    runs("caffeinate", "tw", &[], 0),
    runs("chronic", "", &[], 0),
    runs("chroot", "", &["userspec", "groups"], 1),
    runs("command", "", &[], 0),
    runs("doas", "uC", &[], 0),
    runs("env", "uC", &["unset", "chdir"], 0),
    runs("exec", "a", &[], 0),
    runs("flock", "wE", &["timeout", "wait", "conflict-exit-code"], 1),
    runs("function", "", &[], 1),
    runs("ionice", "cnpPu", &["class", "classdata"], 0),
    runs("nice", "n", &["adjustment"], 0),
    runs("nohup", "", &[], 0),
    runs("nsenter", "tSG", &["target", "setuid", "setgid"], 0),
    runs(
        "runuser",
        "ugG",
        &["user", "group", "supp-group", "shell"],
        0,
    ),
    runs("setsid", "", &[], 0),
    runs("stdbuf", "ioe", &["input", "output", "error"], 0),
    runs("strace", "aeEIoOpPsSuUXb", &["output", "trace"], 0),
    runs(
        "sudo",
        "aCcDghpRrTtUu",
        &[
            "user",
            "group",
            "host",
            "prompt",
            "chdir",
            "chroot",
            "close-from",
            "role",
            "type",
            "other-user",
            "command-timeout",
        ],
        0,
    ),
    runs("systemd-inhibit", "", &["what", "who", "why", "mode"], 0),
    runs("systemd-run", "EHMpu", &["unit", "property", "setenv"], 0),
    runs("taskset", "", &[], 1),
    runs("time", "fo", &["format", "output"], 0),
    runs("timeout", "ks", &["signal", "kill-after"], 1),
    runs("unshare", "", &[], 0),
    runs(
        "xargs",
        "adEILnPs",
        &[
            "arg-file",
            "delimiter",
            "max-args",
            "max-procs",
            "max-chars",
            "process-slot-var",
        ],
        0,
    ),
    lines("eval", "", &[], 0),
    lines("parallel", "jSaP", &["jobs", "sshlogin", "arg-file"], 0),
    lines("ssh", "BbcDEeFIiJLlmOoPpQRSWw", &[], 1),
    lines("trap", "", &[], 0),
    lines("watch", "nq", &["interval", "equexit"], 0),
];

const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "dash", "ash", "ksh", "mksh", "fish"];

/// The words that name what `text` runs.
pub fn names(text: &str) -> Vec<Word> {
    let mut found = Vec::new();
    named(text, 0, &mut found);
    found
}

fn named(text: &str, depth: usize, found: &mut Vec<Word>) {
    if depth > DEEPEST {
        found.push(Word::unnamed());
        return;
    }
    let mut line = Line::default();
    Reader::new(text, &mut line).list(None);
    let mut texts = line.texts;
    // A shell here takes its commands from what it is fed.
    let mut fed = false;
    let mut left = line.commands.clone();
    while let Some(words) = left.pop() {
        let words = after_prefixes(&words);
        let Some((name, args)) = words.split_first() else {
            continue;
        };
        found.push(name.clone());
        if name.hidden {
            continue;
        }
        match what_it_runs(program(&name.text), args) {
            Runs::Nothing => {}
            Runs::Unnamed => found.push(Word::unnamed()),
            Runs::Fed => fed = true,
            Runs::Commands(commands) => left.extend(commands),
            Runs::Line(line) => named(&line, depth + 1, found),
        }
    }
    if fed {
        let words = line.commands.iter().flatten();
        // `cat $file | sh` is a script, not a name.
        let written = words.filter(|word| !word.hidden || word.text.contains(char::is_whitespace));
        texts.extend(written.map(|word| word.text.clone()));
        for text in texts {
            named(&text, depth + 1, found);
        }
    }
}

/// The name of a program without the way to it.
pub fn program(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The words from the one that names the command: without what may stand before
/// it, keywords and assignments.
fn after_prefixes(words: &[Word]) -> &[Word] {
    let before = |word: &&Word| {
        !word.quoted && KEYWORDS.contains(&word.text.as_str()) || is_assignment(&word.text)
    };
    &words[words.iter().take_while(before).count()..]
}

/// `name=…`, `name+=…`, `name[…]=…`. zsh takes any letter in a name.
fn is_assignment(word: &str) -> bool {
    let letter = |c: char| c.is_alphanumeric() || c == '_';
    let after = word.trim_start_matches(letter);
    let named = after.len() < word.len() && !word.starts_with(|c: char| c.is_ascii_digit());
    // `a[=b]c` is a pattern.
    let index = |c: char| letter(c) || "$@*".contains(c);
    let after = match after.strip_prefix('[') {
        Some(rest) => rest.trim_start_matches(index).strip_prefix(']'),
        None => Some(after),
    };
    named && after.is_some_and(|after| after.starts_with('=') || after.starts_with("+="))
}

/// What parts words: no other space does.
fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

enum Runs {
    Nothing,
    /// Something whose name only the shell knows.
    Unnamed,
    /// What it reads: here-documents, here-strings, a pipe.
    Fed,
    Commands(Vec<Vec<Word>>),
    Line(String),
}

fn what_it_runs(name: &str, args: &[Word]) -> Runs {
    if SHELLS.contains(&name) {
        return shell(args);
    }
    let line = |words: &[Word]| {
        let words: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
        Runs::Line(words.join(" "))
    };
    match name {
        "su" if moves(args, &[]) => return Runs::Unnamed,
        "su" => {
            let commands = (0..args.len()).filter_map(|at| handed(&args[at..]));
            let commands: Vec<&str> = commands.collect();
            return match commands.is_empty() {
                true => Runs::Fed,
                false => Runs::Line(commands.join("\n")),
            };
        }
        // The words after the script are its own.
        "." | "source" => return args.first().map_or(Runs::Nothing, script),
        "command"
            if args
                .first()
                .is_some_and(|arg| ["-v", "-V"].contains(&&*arg.text)) =>
        {
            return Runs::Nothing;
        }
        "alias" => {
            let values = args.iter().filter_map(|word| word.text.split_once('='));
            let values: Vec<&str> = values.map(|(_, value)| value).collect();
            return Runs::Line(values.join("\n"));
        }
        // `find $X`: its `-exec` may be in there.
        "find"
            if args
                .iter()
                .any(|word| word.splits && word.text.contains('$')) =>
        {
            return Runs::Unnamed;
        }
        "find" => {
            let runs = |word: &Word| ["-exec", "-execdir", "-ok", "-okdir"].contains(&&*word.text);
            let after = args.iter().enumerate().filter(|(_, word)| runs(word));
            return Runs::Commands(after.map(|(at, _)| args[at + 1..].to_vec()).collect());
        }
        _ => {}
    }
    let Some(runner) = RUNNERS.iter().find(|runner| runner.name == name) else {
        return Runs::Nothing;
    };
    let mut rest = args;
    // An option this table doesn't know may take the next word: what stands
    // after that one is looked at as well.
    let mut unsure = Vec::new();
    let mut operands = runner.operands;
    while let Some((word, after)) = rest.split_first() {
        let option = word.text.strip_prefix('-').filter(|name| !name.is_empty());
        match option {
            Some("-") => {
                rest = after;
                if operands == 0 {
                    break;
                }
            }
            // `env -S 'x y' z` is `env x y z`.
            Some(option) if name == "env" && splits(option).is_some() => {
                if moves(args, rest) {
                    return Runs::Unnamed;
                }
                let after = after.iter().map(|word| word.text.as_str());
                let words: Vec<&str> = splits(option).into_iter().chain(after).collect();
                // It parts words at these too, where a shell doesn't.
                let line = words.join(" ").replace(['\u{b}', '\u{c}', '\r'], " ");
                return Runs::Line(format!("env {line}"));
            }
            // `flock file -c '…'`, `runuser user -c '…'`.
            Some(_) if ["flock", "runuser"].contains(&name) && handed(rest).is_some() => {
                return match moves(args, rest) {
                    true => Runs::Unnamed,
                    false => Runs::Line(handed(rest).unwrap_or_default().to_string()),
                };
            }
            Some(option) => {
                let takes_next = match option.strip_prefix('-') {
                    // Its first letters will do.
                    Some(long) => runner.names.iter().any(|name| name.starts_with(long)),
                    // The last letter of a cluster: `-n1` has its value.
                    None => {
                        let first = option.find(|c| runner.letters.contains(c));
                        first.is_some_and(|at| at + 1 == option.len())
                    }
                };
                rest = after;
                if takes_next {
                    rest = after.get(1..).unwrap_or_default();
                } else if !option.contains('=') && after.len() > 1 {
                    unsure = vec![&after[1..]];
                }
            }
            // Whatever stands before the `=`, but zsh's `=x`.
            None if ["env", "sudo"].contains(&name)
                && word.text.contains('=')
                && !(word.hidden && word.text.starts_with('=')) =>
            {
                rest = after;
            }
            None if operands > 0 => {
                operands -= 1;
                rest = after;
            }
            None => break,
        }
    }
    if moves(args, rest) {
        return Runs::Unnamed;
    }
    unsure.retain(|words| super::is_iii(&words[0].text));
    let commands = unsure.into_iter().chain([rest]).map(<[Word]>::to_vec);
    let mut commands: Vec<Vec<Word>> = commands.collect();
    if ["xargs", "parallel"].contains(&name) {
        let mark = mark(&args[..args.len() - rest.len()]);
        commands.iter_mut().for_each(|words| fill(words, mark));
    }
    if runner.line {
        return match commands.pop() {
            Some(rest) if !rest.is_empty() => line(&rest),
            _ => Runs::Fed,
        };
    }
    Runs::Commands(commands)
}

/// A file a shell takes its commands from.
fn script(word: &Word) -> Runs {
    match word {
        word if word.splits || may_be_an_option(word) => Runs::Unnamed,
        // What it is fed.
        word if ["/dev/", "/proc/"]
            .iter()
            .any(|way| word.text.starts_with(way)) =>
        {
            Runs::Fed
        }
        // What a script does is not on this line.
        _ => Runs::Nothing,
    }
}

/// What `xargs -I` puts what it reads in the place of.
fn mark(options: &[Word]) -> Option<&str> {
    let mut words = options.iter();
    while let Some(word) = words.next() {
        let text = word.text.as_str();
        if let Some(mark) = text.strip_prefix("--replace") {
            return Some(mark.strip_prefix('=').unwrap_or("{}"));
        }
        let cluster = text.strip_prefix('-').filter(|text| !text.starts_with('-'));
        let Some((_, mark)) = cluster.and_then(|text| text.split_once(['I', 'i'])) else {
            continue;
        };
        return match mark {
            "" if text.ends_with('I') => words.next().map(|word| word.text.as_str()),
            "" => Some("{}"),
            mark => Some(mark),
        };
    }
    None
}

/// Put what `xargs` reads in `words`: in the place of its `mark`, or at the end.
fn fill(words: &mut Vec<Word>, mark: Option<&str>) {
    let Some(mark) = mark.filter(|mark| !mark.is_empty()) else {
        if !words.is_empty() {
            let mut read = Word::default();
            read.hide(SUBSTITUTE);
            words.push(read);
        }
        return;
    };
    for word in words.iter_mut().filter(|word| word.text.contains(mark)) {
        word.text = word.text.replace(mark, SUBSTITUTE);
        word.hidden = true;
    }
}

/// The line that `args` hand to a shell with their first word, an option of
/// `su`, `runuser` or `flock`: `-c line`, `-lc line`, `-cline`, `--command=line`.
fn handed(args: &[Word]) -> Option<&str> {
    let (word, after) = args.split_first()?;
    let next = || Some(after.first()?.text.as_str());
    let option = word.text.strip_prefix('-')?;
    let Some(long) = option.strip_prefix('-') else {
        let (_, line) = option.split_once('c')?;
        return if line.is_empty() { next() } else { Some(line) };
    };
    let (name, line) = match long.split_once('=') {
        Some((name, line)) => (name, Some(line)),
        None => (long, None),
    };
    // `--co` may be another's.
    let named = |full: &str| name.len() > 2 && full.starts_with(name);
    let named = named("command") || named("session-command");
    named.then(|| line.or_else(next))?
}

/// Whether the command `rest` begins with, of `args`, may begin elsewhere: a
/// word before it is several, or an option.
fn moves(args: &[Word], rest: &[Word]) -> bool {
    let named = |word: &Word| word.hidden && may_be_iii(&word.text) || super::is_iii(&word.text);
    let before = &args[..args.len() - rest.len()];
    let mut hidden = before.iter().enumerate().filter(|(_, word)| word.hidden);
    hidden.any(|(at, word)| {
        word.splits || may_be_an_option(word) && args[at + 1..].iter().take(FEW).any(named)
    })
}

/// Whether the shell may make `iii` of a hidden word: not of `*.rs`.
fn may_be_iii(text: &str) -> bool {
    let end = text.rsplit(['*', '?', ']', ')']).next().unwrap_or(text);
    text.contains(['$', '{', '=']) || "iii".ends_with(end)
}

/// `"$X"` may be `-c`; `"$DIR/run.sh"` is a file.
fn may_be_an_option(word: &Word) -> bool {
    word.hidden && word.text.starts_with('$') && !word.text.contains('/')
}

/// What `env -S` and `--split-string` hold, of an option without its first `-`.
fn splits(option: &str) -> Option<&str> {
    match option.strip_prefix('-') {
        Some(long) => {
            let (name, text) = long.split_once('=').unwrap_or((long, ""));
            "split-string".starts_with(name).then_some(text)
        }
        None => option.split_once('S').map(|(_, text)| text),
    }
}

/// `sh [options] -c line`, `sh script`, or `sh` that reads.
fn shell(args: &[Word]) -> Runs {
    let mut takes_line = false;
    let mut args = args.iter();
    while let Some(word) = args.next() {
        let Some(option) = word.text.strip_prefix(['-', '+']) else {
            return match takes_line {
                true => Runs::Line(word.text.clone()),
                // It may be the `-c` itself.
                false => script(word),
            };
        };
        match option.strip_prefix('-') {
            Some("rcfile" | "init-file") => _ = args.next(),
            Some(long) => {
                if let Some(text) = long.strip_prefix("command=") {
                    return Runs::Line(text.to_string());
                }
                takes_line |= long == "command";
            }
            None => {
                takes_line |= option.contains('c');
                if option.ends_with(['o', 'O']) {
                    args.next();
                }
            }
        }
    }
    Runs::Fed
}

#[derive(Default)]
struct Line {
    commands: Vec<Vec<Word>>,
    /// Here-documents and here-strings.
    texts: Vec<String>,
}

struct Reader<'a> {
    chars: Vec<char>,
    at: usize,
    line: &'a mut Line,
    /// Here-documents that start after this line: their last line, whether it
    /// was quoted, whether tabs before it count.
    awaited: Vec<(String, bool, bool)>,
}

impl<'a> Reader<'a> {
    fn new(text: &str, line: &'a mut Line) -> Self {
        Self {
            chars: text.chars().collect(),
            at: 0,
            line,
            awaited: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn sees(&self, text: &str) -> bool {
        let mut at = self.at;
        text.chars().all(|c| {
            at += 1;
            self.chars.get(at - 1) == Some(&c)
        })
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek();
        self.at += usize::from(c.is_some());
        c
    }

    /// Commands up to an unquoted `end`, or to the end of the text.
    fn list(&mut self, end: Option<char>) {
        let mut words: Vec<Word> = Vec::new();
        // How many `case … esac` are open.
        let mut cases = 0_usize;
        loop {
            let Some(c) = self.peek() else {
                self.line.commands.push(words);
                return;
            };
            if Some(c) == end && (c != '}' || words.is_empty()) {
                self.at += 1;
                self.line.commands.push(words);
                return;
            }
            match c {
                ' ' | '\t' => self.at += 1,
                '\\' if self.sees("\\\n") => self.at += 2,
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '\n' => {
                    self.at += 1;
                    self.line.commands.push(std::mem::take(&mut words));
                    self.here_documents();
                }
                '&' if self.sees("&>") => {
                    self.at += 1;
                    self.redirect();
                }
                ';' | '&' | '|' => {
                    let ends_case = self.sees(";;") || self.sees(";&") || self.sees(";|");
                    self.at += 1;
                    self.line.commands.push(std::mem::take(&mut words));
                    if ends_case && cases > 0 {
                        while self.peek().is_some_and(|c| ";&|".contains(c)) {
                            self.at += 1;
                        }
                        self.pattern();
                    }
                }
                '(' if self.sees("((") && self.arithmetic(2) => {}
                '(' => {
                    self.at += 1;
                    let named = words.len() == 1 && self.closes_at_once();
                    let command = std::mem::take(&mut words);
                    if !named {
                        self.line.commands.push(command);
                        self.list(Some(')'));
                    }
                }
                // Of nothing that was opened here.
                ')' => {
                    self.at += 1;
                    self.line.commands.push(std::mem::take(&mut words));
                }
                '<' | '>' if !(self.sees("<(") || self.sees(">(")) => self.redirect(),
                _ => {
                    let Some(word) = self.word() else {
                        continue;
                    };
                    let first = after_prefixes(&words).is_empty() && !word.quoted;
                    words.push(word);
                    let at = |at: usize| words.get(at).map(|word| word.text.as_str());
                    if first && words.last().is_some_and(|word| word.text == "[[") {
                        self.test();
                    } else if first && words.last().is_some_and(|word| word.text == "esac") {
                        cases = cases.saturating_sub(1);
                    } else if words.len() >= 3
                        && at(words.len() - 3) == Some("case")
                        && at(words.len() - 1) == Some("in")
                    {
                        cases += 1;
                        self.line.commands.push(std::mem::take(&mut words));
                        self.pattern();
                    }
                }
            }
        }
    }

    /// `()` of a function's definition, past its `(`.
    fn closes_at_once(&mut self) -> bool {
        let mut at = self.at;
        while self.chars.get(at).is_some_and(|c| " \t".contains(*c)) {
            at += 1;
        }
        let closes = self.chars.get(at) == Some(&')');
        if closes {
            self.at = at + 1;
        }
        closes
    }

    /// `((…))`: no commands but those of its substitutions. `false`: it is not
    /// that, and nothing was read. `open`: how many brackets it starts with.
    fn arithmetic(&mut self, open: usize) -> bool {
        let start = self.at;
        let (mut at, mut depth) = (start + open, open);
        while depth > 0 {
            match self.chars.get(at) {
                Some('(') => depth += 1,
                Some(')') if depth == 2 && self.chars.get(at + 1) != Some(&')') => return false,
                Some(')') => depth -= 1,
                Some(_) => {}
                None => return false,
            }
            at += 1;
        }
        let inner: String = self.chars[start + open..at - 2].iter().collect();
        Reader::new(&inner, self.line).quoted(None);
        self.at = at;
        true
    }

    /// A pattern of `case`, to past its `)`.
    fn pattern(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\n' | '(' | '|') => self.at += 1,
                Some(')') => {
                    self.at += 1;
                    return;
                }
                Some(c) if "&;<>".contains(c) => self.at += 1,
                Some('e') if self.sees("esac") => return,
                Some(_) => _ = self.word(),
                None => return,
            }
        }
    }

    /// `[[ … ]]`, past its first word.
    fn test(&mut self) {
        while let Some(c) = self.peek() {
            if " \t\n&|<>();".contains(c) {
                self.at += 1;
            } else if self.word().is_some_and(|word| word.text == "]]") {
                return;
            }
        }
    }

    /// A redirection and the word it goes to.
    fn redirect(&mut self) {
        let here_string = self.sees("<<<");
        let here_document = !here_string && self.sees("<<");
        let mut tabs = false;
        while self.peek().is_some_and(|c| "<>&|".contains(c)) {
            self.at += 1;
        }
        if here_document && self.peek() == Some('-') {
            self.at += 1;
            tabs = true;
        }
        while self.peek().is_some_and(|c| " \t".contains(c)) {
            self.at += 1;
        }
        if self.peek().is_none_or(|c| "\n;()".contains(c)) {
            return;
        }
        let word = self.word().unwrap_or_default();
        if here_document {
            self.awaited.push((word.text, word.quoted, tabs));
        } else if here_string {
            self.line.texts.push(word.text);
        }
    }

    fn here_documents(&mut self) {
        for (last, quoted, tabs) in std::mem::take(&mut self.awaited) {
            let mut text = String::new();
            while self.peek().is_some() {
                let mut line = String::new();
                while let Some(c) = self.next().filter(|c| *c != '\n') {
                    line.push(c);
                }
                let line = match tabs {
                    true => line.trim_start_matches('\t'),
                    false => &line,
                };
                if line == last {
                    break;
                }
                text.push_str(line);
                text.push('\n');
            }
            if !quoted {
                text = Reader::new(&text, self.line).quoted(None).text;
            }
            self.line.texts.push(text);
        }
    }

    /// The next word. `None`: the number of a redirection.
    fn word(&mut self) -> Option<Word> {
        let start = self.at;
        let mut word = Word::default();
        while let Some(c) = self.peek() {
            match c {
                '<' | '>' if self.at == start && self.chars.get(start + 1) == Some(&'(') => {
                    self.at += 2;
                    self.list(Some(')'));
                    word.hide_one(SUBSTITUTE);
                }
                '<' | '>' => {
                    let number = !word.quoted && word.text.chars().all(|c| c.is_ascii_digit());
                    return (!number).then_some(word);
                }
                ' ' | '\t' | '\n' | ';' | '&' | '|' | ')' => break,
                '(' if word.text.ends_with(['@', '!', '*', '?', '+']) && self.at > start => {
                    self.brackets();
                    word.hide("");
                }
                '(' if is_assignment(&word.text) && word.text.ends_with('=') => {
                    self.at += 1;
                    self.elements();
                }
                '(' if self.at > start => break,
                '(' => {
                    self.at += 1;
                    break;
                }
                '\'' => {
                    self.at += 1;
                    word.quoted = true;
                    while let Some(c) = self.next().filter(|c| *c != '\'') {
                        word.text.push(c);
                    }
                }
                '"' => {
                    self.at += 1;
                    word.add(self.quoted(Some('"')));
                }
                '\\' => {
                    self.at += 1;
                    match self.next() {
                        Some('\n') | None => {}
                        Some(c) => {
                            word.quoted = true;
                            word.text.push(c);
                        }
                    }
                }
                '$' | '`' => self.expansion(&mut word),
                '*' | '?' => {
                    self.at += 1;
                    word.hide(&c.to_string());
                }
                '[' => {
                    self.at += 1;
                    word.text.push(c);
                    let test = ["[", "[["].contains(&word.text.as_str())
                        && self.peek().is_none_or(|c| c == '[' || is_blank(c));
                    if !test {
                        word.hide("");
                    }
                }
                '{' => {
                    self.at += 1;
                    word.text.push(c);
                    let group = word.text == "{" && self.peek().is_none_or(is_blank);
                    if !group {
                        word.hide_one("");
                        // `{}` is one word, for xargs and find to fill in.
                        word.splits |= self.peek() != Some('}');
                    }
                }
                // zsh: `=x` is the path to x.
                '=' if word.text.is_empty() && !word.quoted => {
                    self.at += 1;
                    word.text.push(c);
                    let ends = |c| is_blank(c) || "=;&|<>()".contains(c);
                    word.hidden |= self.peek().is_some_and(|c| !ends(c));
                }
                c => {
                    self.at += 1;
                    word.text.push(c);
                }
            }
        }
        Some(word)
    }

    /// What a double-quoted text says, up to `end` and past it.
    fn quoted(&mut self, end: Option<char>) -> Word {
        let mut word = Word {
            quoted: true,
            ..Word::default()
        };
        while let Some(c) = self.peek() {
            if Some(c) == end {
                self.at += 1;
                break;
            }
            match c {
                '\\' => {
                    self.at += 1;
                    match self.next() {
                        Some('\n') | None => {}
                        Some(c) if "\"\\$`".contains(c) => word.text.push(c),
                        Some(c) => word.text.extend(['\\', c]),
                    }
                }
                '$' if [Some(&'\''), Some(&'"')].contains(&self.chars.get(self.at + 1)) => {
                    self.at += 1;
                    word.text.push(c);
                }
                '$' | '`' => {
                    let start = self.at;
                    let splits = word.splits;
                    self.expansion(&mut word);
                    word.splits = splits || is_many(&self.chars[start..self.at]);
                }
                c => {
                    self.at += 1;
                    word.text.push(c);
                }
            }
        }
        word
    }

    /// At a `$` or a backtick: what it stands for, whose commands count too.
    fn expansion(&mut self, word: &mut Word) {
        if self.sees("`") {
            self.at += 1;
            let mut inner = String::new();
            while let Some(c) = self.next().filter(|c| *c != '`') {
                match (c, self.peek()) {
                    ('\\', Some(next)) if "`\\$".contains(next) => {
                        self.at += 1;
                        inner.push(next);
                    }
                    _ => inner.push(c),
                }
            }
            Reader::new(&inner, self.line).list(None);
            return word.hide(SUBSTITUTE);
        }
        let next = self.chars.get(self.at + 1).copied();
        match next {
            Some('\'') => {
                self.at += 2;
                while let Some(c) = self.next().filter(|c| *c != '\'') {
                    if c == '\\' {
                        self.at += 1;
                    }
                }
                word.quoted = true;
                word.hide_one(SUBSTITUTE);
            }
            Some('"') => {
                self.at += 2;
                word.add(self.quoted(Some('"')));
            }
            Some('(') => {
                self.at += 1;
                if !(self.sees("((") && self.arithmetic(2)) {
                    self.at += 1;
                    self.list(Some(')'));
                }
                word.hide(SUBSTITUTE);
            }
            Some('{') => {
                self.at += 2;
                // `${ x; }` of a newer bash runs x.
                if self.peek().is_some_and(|c| c == '|' || is_blank(c)) {
                    self.at += 1;
                    self.list(Some('}'));
                } else {
                    self.parameter();
                }
                word.hide(SUBSTITUTE);
            }
            Some(c) if c.is_alphanumeric() || "_@*#?-$!".contains(c) => {
                self.at += 1;
                word.hide("$");
                // One of a single character: `$*` is no pattern.
                if !(c.is_alphabetic() || c == '_') {
                    self.at += 1;
                    word.text.push(c);
                }
            }
            _ => {
                self.at += 1;
                word.text.push('$');
            }
        }
    }

    /// `${…}` past its `{`.
    fn parameter(&mut self) {
        while let Some(c) = self.peek() {
            match c {
                '}' => {
                    self.at += 1;
                    return;
                }
                '\\' => self.at += 2,
                '\'' => {
                    self.at += 1;
                    while self.next().is_some_and(|c| c != '\'') {}
                }
                '"' => {
                    self.at += 1;
                    self.quoted(Some('"'));
                }
                '$' | '`' => self.expansion(&mut Word::default()),
                _ => self.at += 1,
            }
        }
    }

    /// `(…)` that belongs to a word: a pattern, or what zsh wants of a file.
    fn brackets(&mut self) {
        let mut depth = 0;
        while let Some(c) = self.peek() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                '$' | '`' => {
                    self.expansion(&mut Word::default());
                    continue;
                }
                _ => {}
            }
            self.at += 1;
            if depth == 0 {
                return;
            }
        }
    }

    /// The elements of `name=(…)`, past its `(`.
    fn elements(&mut self) {
        while let Some(c) = self.peek() {
            match c {
                ')' => {
                    self.at += 1;
                    return;
                }
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                c if c.is_whitespace() || ";&|<>(".contains(c) => self.at += 1,
                _ => _ = self.word(),
            }
        }
    }
}

/// Whether what stands in double quotes is several words all the same: `$@`,
/// `${a[@]}`, zsh's `${=a}` and `${(f)a}`.
fn is_many(expansion: &[char]) -> bool {
    match expansion {
        ['$', '@', ..] => true,
        ['$', '{', inner @ ..] => {
            let plain = inner
                .first()
                .is_some_and(|c| c.is_alphanumeric() || *c == '_');
            !plain || inner.contains(&'@')
        }
        _ => false,
    }
}

impl Word {
    fn unnamed() -> Self {
        Self {
            hidden: true,
            ..Self::default()
        }
    }

    fn hide(&mut self, text: &str) {
        self.hide_one(text);
        self.splits = true;
    }

    fn hide_one(&mut self, text: &str) {
        self.hidden = true;
        self.text.push_str(text);
    }

    fn add(&mut self, part: Word) {
        self.text.push_str(&part.text);
        self.hidden |= part.hidden;
        self.splits |= part.splits;
        self.quoted = true;
    }
}
