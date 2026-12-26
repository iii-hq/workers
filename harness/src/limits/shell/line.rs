//! A line taken apart as bash and zsh do: its commands, their words, and which
//! of them read what others write. It runs nothing: what a word becomes only
//! when the shell runs is `hidden`. Where it can't be sure of what the shell
//! makes of a text, it says so (`acts`, `passed`, `unsure`), so that nothing a
//! person could see in the line is taken for words that run nothing.

use std::ops::Range;

/// A word of a command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Word {
    /// Its quotes taken off. A part that only the shell knows is left as it is
    /// written, or is a [`SUBSTITUTE`].
    pub text: String,
    /// It has a variable, a substitution, a pattern or a brace.
    pub hidden: bool,
    /// Some of it was quoted: it is no keyword.
    pub quoted: bool,
    /// The shell may make several words of it, or none.
    pub splits: bool,
    /// The shell may run what is written in it (zsh's `*(e:'…':)`), or read
    /// it otherwise than here.
    pub acts: bool,
    /// As it is written.
    pub source: String,
}

/// A command as it stands in its line.
#[derive(Debug, Clone, Default)]
pub struct Command {
    pub words: Vec<Word>,
    /// Its here-documents and here-strings.
    pub texts: Vec<Word>,
    /// What it writes stays somewhere: a file, something opened before.
    pub keeps: bool,
    /// It reads a file, or something opened before.
    pub reads: bool,
    redirected: bool,
    awaited: Vec<Awaited>,
    /// How many of its words stand before the one that names it.
    before: usize,
}

/// A here-document that starts after this line.
#[derive(Debug, Clone)]
struct Awaited {
    last: Word,
    /// Tabs before a line of it don't count.
    tabs: bool,
}

/// In the place of `$(…)`, `` `…` ``, `${…}` and `$'…'`. Hidden when the text
/// it stands in is read again.
pub const SUBSTITUTE: &str = "$_";
/// Substitutions, groups and quotes inside one another. An agent writes the
/// line, and each is a call of this reader inside another.
const DEEPEST: usize = 64;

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

/// The keywords that open several commands, and those that close them.
const OPENERS: [&str; 13] = [
    "{", "if", "then", "elif", "else", "while", "until", "do", "for", "foreach", "select", "case",
    "repeat",
];
const CLOSERS: [&str; 5] = ["}", "fi", "done", "esac", "end"];

/// The name of a program without the way to it.
pub fn program(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The words from the one that names the command: without what may stand before
/// it, keywords and assignments.
pub fn after_prefixes(words: &[Word]) -> &[Word] {
    &words[words.iter().take_while(|word| is_prefix(word)).count()..]
}

fn is_prefix(word: &Word) -> bool {
    !word.quoted && KEYWORDS.contains(&word.text.as_str()) || is_assignment(&word.text)
}

/// `name=…`, `name+=…`, `name[…]=…`. zsh takes any letter in a name.
pub fn is_assignment(word: &str) -> bool {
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

/// A letter of a variable's name.
fn is_name(c: &char) -> bool {
    c.is_alphanumeric() || *c == '_'
}

/// What parts words: no other space does.
fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

#[derive(Debug, Default)]
pub struct Line {
    pub commands: Vec<Command>,
    /// Which commands write, and which may read it: their places in `commands`.
    pub flows: Vec<(Range<usize>, Range<usize>)>,
    /// What it left out of the commands, for it runs none as a shell reads it.
    pub passed: Vec<String>,
    /// It gives a command a meaning of its own: a function.
    pub defines: bool,
    /// Some of it can't be read: it is nested too deep, or doesn't end.
    pub unsure: bool,
    /// The commands in `>(…)`: whatever the line writes may go there.
    sinks: Option<Range<usize>>,
}

impl Line {
    pub fn read(text: &str) -> Self {
        let mut line = Self::default();
        Reader::new(text, &mut line, 0).list(None);
        if let Some(sinks) = line.sinks.take() {
            line.flows.push((0..line.commands.len(), sinks));
        }
        line
    }
}

/// The commands between an opening and its close, as they are read.
struct List {
    from: usize,
    /// Where each part of the pipeline that is being read begins.
    stages: Vec<usize>,
    /// Commands that are several (`{ …; }`, a loop) read or write as one here.
    /// Which of them does is not told apart.
    mixed: bool,
}

struct Reader<'a> {
    chars: Vec<char>,
    at: usize,
    line: &'a mut Line,
    depth: usize,
    /// Here-documents that start after this line, and whose they are.
    awaited: Vec<(usize, Awaited)>,
}

impl<'a> Reader<'a> {
    fn new(text: &str, line: &'a mut Line, depth: usize) -> Self {
        Self {
            chars: text.chars().collect(),
            at: 0,
            line,
            depth,
            awaited: Vec::new(),
        }
    }

    /// A reader of `text`, which stands in this one's.
    fn inner(&mut self, text: &str) -> Reader<'_> {
        Reader::new(text, self.line, self.depth)
    }

    /// Read what stands one level deeper. Every way back into this reader goes
    /// through here.
    fn deeper(&mut self, read: impl FnOnce(&mut Self)) {
        if self.depth == DEEPEST {
            self.line.unsure = true;
            self.at = self.chars.len();
            return;
        }
        self.depth += 1;
        read(self);
        self.depth -= 1;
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
        let outer = std::mem::take(&mut self.awaited);
        self.deeper(|reader| reader.commands(end));
        self.awaited.splice(0..0, outer);
    }

    fn commands(&mut self, end: Option<char>) {
        let from = self.line.commands.len();
        let mut list = List {
            from,
            stages: vec![from],
            mixed: false,
        };
        let mut command = Command::default();
        // How many `case … esac` are open.
        let mut cases = 0_usize;
        loop {
            let c = self.peek();
            if c.is_none() || c == end && (c != Some('}') || command.words.is_empty()) {
                self.at += usize::from(c.is_some());
                self.close(&mut command, &mut list, false);
                if list.mixed {
                    let all = list.from..self.line.commands.len();
                    self.line.flows.push((all.clone(), all));
                }
                return;
            }
            match c.unwrap_or_default() {
                ' ' | '\t' => self.at += 1,
                '\\' if self.sees("\\\n") => self.at += 2,
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '\n' => {
                    self.at += 1;
                    self.close(&mut command, &mut list, false);
                    self.here_documents();
                }
                '&' if self.sees("&>") => self.redirect(&mut command),
                c @ (';' | '&' | '|') => {
                    let ends_case = self.sees(";;") || self.sees(";&") || self.sees(";|");
                    let two = ["&&", "||", "|&"].iter().any(|two| self.sees(two));
                    let piped = c == '|' && !self.sees("||");
                    self.at += if two { 2 } else { 1 };
                    self.close(&mut command, &mut list, piped);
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
                    if !command.words.is_empty() && self.closes_at_once() {
                        self.line.defines = true;
                        // One name is the function's, and runs nothing here.
                        if command.words.len() == 1 {
                            command = Command::default();
                        }
                        continue;
                    }
                    // `cat =(…)`: one with the command before it.
                    if !command.words.is_empty() {
                        list.mixed = true;
                        self.close(&mut command, &mut list, false);
                    }
                    self.list(Some(')'));
                }
                // Of nothing that was opened here.
                ')' => {
                    self.at += 1;
                    self.close(&mut command, &mut list, false);
                }
                '<' | '>' if !(self.sees("<(") || self.sees(">(")) => self.redirect(&mut command),
                _ => {
                    let Some(word) = self.word() else {
                        continue;
                    };
                    let keyword = |name: &str| !word.quoted && word.text == name;
                    let named = &command.words[command.before..];
                    let first = named.is_empty();
                    let (test, esac) = (first && keyword("[["), first && keyword("esac"));
                    let case = keyword("in")
                        && matches!(named, [case, _] if !case.quoted && case.text == "case");
                    command.before += usize::from(first && is_prefix(&word));
                    command.words.push(word);
                    if test {
                        self.test(&mut command.words);
                    } else if esac {
                        cases = cases.saturating_sub(1);
                    } else if case {
                        cases += 1;
                        self.close(&mut command, &mut list, false);
                        self.pattern();
                    }
                }
            }
        }
    }

    /// The end of a command, and of its pipeline unless it is `piped` on.
    fn close(&mut self, command: &mut Command, list: &mut List, piped: bool) {
        let mut command = std::mem::take(command);
        let leads = |keywords: &[&str]| {
            let mut words = command.words.iter();
            words.any(|word| !word.quoted && keywords.contains(&word.text.as_str()))
        };
        let read = list.stages.len() > 1 && leads(&OPENERS);
        // zsh closes a group at `x}` too.
        let mut words = command.words.iter();
        let glued = words.any(|it| !it.quoted && it.text.ends_with('}') && !it.text.contains('{'));
        let closes = leads(&CLOSERS) || glued;
        list.mixed |= read || (piped || command.redirected) && closes;
        let stage = list.stages.last().copied().unwrap_or(list.from);
        let at = self.line.commands.len();
        if command.redirected || !command.words.is_empty() {
            // What stands in its words, or in brackets before a redirection.
            if stage < at {
                self.line.flows.push((stage..at, at..at + 1));
                if command.words.is_empty() {
                    self.line.flows.push((at..at + 1, stage..at));
                }
            }
            let awaited = command.awaited.drain(..).map(|awaited| (at, awaited));
            self.awaited.extend(awaited);
            self.line.commands.push(command);
        }
        let end = self.line.commands.len();
        if piped {
            return list.stages.push(end);
        }
        // `x |`, and the next line.
        if list.stages.len() > 1 && stage == end {
            return;
        }
        for stage in list.stages.windows(2) {
            self.line.flows.push((stage[0]..stage[1], stage[1]..end));
        }
        list.stages = vec![end];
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
        self.inner(&inner).quoted(None);
        self.line.passed.push(inner);
        self.at = at;
        true
    }

    /// A pattern of `case`, to past its `)`.
    fn pattern(&mut self) {
        let start = self.at;
        loop {
            match self.peek() {
                Some(')') => {
                    self.at += 1;
                    break;
                }
                Some(c) if " \t\n(|&;<>".contains(c) => self.at += 1,
                Some('e') if self.sees("esac") => break,
                Some(_) => _ = self.word(),
                None => break,
            }
        }
        let passed = self.chars[start..self.at].iter().collect();
        self.line.passed.push(passed);
    }

    /// The words of `[[ … ]]`, past its first.
    fn test(&mut self, words: &mut Vec<Word>) {
        while let Some(c) = self.peek() {
            if " \t\n&|<>();".contains(c) && !self.sees("<(") && !self.sees(">(") {
                self.at += 1;
                // A pattern's own bracket, in zsh.
                if let Some(word) = words.last_mut().filter(|_| c == '(') {
                    word.acts = true;
                }
            } else if let Some(word) = self.word() {
                words.push(word);
                if words.last().is_some_and(|word| word.text == "]]") {
                    return;
                }
            }
        }
    }

    /// A redirection and the word it goes to.
    fn redirect(&mut self, command: &mut Command) {
        let here_string = self.sees("<<<");
        let here_document = !here_string && self.sees("<<");
        let start = self.at;
        while self.peek().is_some_and(|c| "<>&|".contains(c)) {
            self.at += 1;
        }
        let operator: String = self.chars[start..self.at].iter().collect();
        let tabs = here_document && self.peek() == Some('-');
        self.at += usize::from(tabs);
        while self.peek().is_some_and(|c| " \t".contains(c)) {
            self.at += 1;
        }
        command.redirected = true;
        if self.peek().is_none_or(|c| "\n;()".contains(c)) {
            command.keeps = true;
            return;
        }
        let word = self.word().unwrap_or_default();
        if here_document {
            return command.awaited.push(Awaited { last: word, tabs });
        }
        if here_string {
            return command.texts.push(word);
        }
        command.keeps |= operator.contains('>') && !goes_nowhere(&operator, &word.text);
        command.reads |= operator.contains('<');
        if word.acts {
            command.words.push(word);
        }
    }

    fn here_documents(&mut self) {
        for (owner, Awaited { last, tabs }) in std::mem::take(&mut self.awaited) {
            let (mut source, mut ends) = (String::new(), false);
            while self.peek().is_some() {
                let mut line = String::new();
                while let Some(c) = self.next().filter(|c| *c != '\n') {
                    line.push(c);
                }
                let line = match tabs {
                    true => line.trim_start_matches('\t'),
                    false => &line,
                };
                if line == last.text {
                    ends = true;
                    break;
                }
                source.push_str(line);
                source.push('\n');
            }
            // Its last line may be one that this doesn't see as such.
            self.line.unsure |= !ends || last.hidden;
            let from = self.line.commands.len();
            let mut text = Word {
                text: source.clone(),
                ..Word::default()
            };
            if !last.quoted {
                text = self.inner(&source).quoted(None);
            }
            text.source = source;
            let to = self.line.commands.len();
            if from < to {
                self.line.flows.push((from..to, owner..owner + 1));
            }
            self.line.commands[owner].texts.push(text);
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
                    let from = self.line.commands.len();
                    self.list(Some(')'));
                    if c == '>' {
                        let to = self.line.commands.len();
                        let sinks = self.line.sinks.get_or_insert(from..to);
                        *sinks = sinks.start.min(from)..to;
                    }
                    word.hide_one(SUBSTITUTE);
                }
                '<' | '>' => {
                    let number = !word.quoted && word.text.chars().all(|c| c.is_ascii_digit());
                    if number {
                        return None;
                    }
                    break;
                }
                ' ' | '\t' | '\n' | ';' | '&' | '|' | ')' => break,
                '(' if word.text.ends_with(['@', '!', '*', '?', '+']) && self.at > start => {
                    self.brackets();
                    word.hide("");
                    word.acts = true;
                }
                '(' if is_assignment(&word.text) && word.text.ends_with('=') => {
                    self.at += 1;
                    self.deeper(Self::elements);
                    word.acts = true;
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
        word.source = self.chars[start..self.at].iter().collect();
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
        self.deeper(|reader| reader.expand(word));
    }

    fn expand(&mut self, word: &mut Word) {
        if self.sees("`") {
            self.at += 1;
            let mut inner = String::new();
            while let Some(c) = self.next().filter(|c| *c != '`') {
                // In double quotes some of these are read otherwise.
                word.acts |= c == '\\';
                match (c, self.peek()) {
                    ('\\', Some(next)) if "`\\$".contains(next) => {
                        self.at += 1;
                        inner.push(next);
                    }
                    _ => inner.push(c),
                }
            }
            self.inner(&inner).list(None);
            return word.hide(SUBSTITUTE);
        }
        let next = self.chars.get(self.at + 1).copied();
        match next {
            Some('\'') => {
                self.at += 2;
                while let Some(c) = self.next().filter(|c| *c != '\'') {
                    if c == '\\' {
                        self.next();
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
                    word.acts |= self.parameter();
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
            // zsh: `$~x`, `$=x`.
            Some('~' | '=' | '^' | '+') if self.chars.get(self.at + 2).is_some_and(is_name) => {
                self.at += 2;
                word.hide("$");
            }
            _ => {
                self.at += 1;
                word.text.push('$');
                // `$[1 + 1]`.
                word.acts |= next == Some('[');
            }
        }
    }

    /// `${…}` past its `{`. Whether it may do more than stand for a value: set
    /// it (`${x:=…}`), run it (`${x@P}`, zsh's `${(e)x}`), or hold a quote that
    /// double quotes around it may make a plain character.
    fn parameter(&mut self) -> bool {
        let start = self.at;
        let mut acts = self.peek() == Some('(');
        while let Some(c) = self.peek() {
            match c {
                '}' => {
                    let inner: String = self.chars[start..self.at].iter().collect();
                    self.at += 1;
                    let after = inner.trim_start_matches(|c| is_name(&c));
                    let after = match after.strip_prefix('[') {
                        Some(index) => index.split_once(']').map_or("", |(_, after)| after),
                        None => after,
                    };
                    let sets = after.trim_start_matches(':').starts_with('=');
                    return acts || sets || inner.ends_with("@P");
                }
                '\\' => self.at += 2,
                '\'' => {
                    acts = true;
                    self.at += 1;
                    while self.next().is_some_and(|c| c != '\'') {}
                }
                '"' => {
                    self.at += 1;
                    acts |= self.quoted(Some('"')).acts;
                }
                '$' | '`' => {
                    let mut inner = Word::default();
                    self.expansion(&mut inner);
                    acts |= inner.acts;
                }
                _ => self.at += 1,
            }
        }
        self.at = self.chars.len();
        true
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

/// Whether what a redirection writes is not kept: gone, or where the command's
/// other output goes.
fn goes_nowhere(operator: &str, to: &str) -> bool {
    match operator.ends_with('&') {
        true => ["1", "2", "-"].contains(&to),
        false => ["/dev/null", "/dev/stdout", "/dev/stderr", "/dev/tty"].contains(&to),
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
    pub fn hide(&mut self, text: &str) {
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
        self.acts |= part.acts;
        self.quoted = true;
    }
}
