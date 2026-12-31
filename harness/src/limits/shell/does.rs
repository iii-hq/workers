//! What a line does with iii: in the commands it runs, through wrappers and
//! lines handed to another shell, and in the text it gives to programs that
//! may run it.

use std::ops::Range;

use super::line::{Command, Line, Word, after_prefixes, is_assignment, program};
use super::programs::{Runs, what_it_runs};
use super::{CALLS, Call, ENGINE_VARIABLES, is_iii, loosely, opened, subcommands, texts};

/// Lines handed on inside lines handed on. Past this the name counts as hidden.
const DEEPEST: usize = 8;
/// Commands that the wrappers of one command run.
const WRAPPERS: usize = 64;
/// How much is read, the lines in lines too. No system takes a longer one.
const MOST: usize = 1 << 20;

/// Those that change what the names of other commands mean.
const REDEFINE: [&str; 7] = [
    "alias", "autoload", "enable", "eval", "function", "hash", "trap",
];

pub struct Does {
    /// It writes a call of the `iii` command line.
    pub calls: bool,
    /// It uses the command line in another way, or gives a program a text that
    /// may.
    pub uses: bool,
    /// It says which engine the command line speaks to.
    pub engine: bool,
    /// The name of a command in it, or in a text it gives to a program that may
    /// run it, is known only when it runs.
    pub unnamed: bool,
    /// The calls it writes, as [`loosely`] reads them.
    pub made: Vec<Call>,
    left: usize,
}

/// A command of a line, with those its wrappers run.
#[derive(Default)]
struct Read {
    /// What it hands to programs that are not [`texts::only`]; for the others,
    /// what it would if its output did.
    given: Vec<String>,
    lines: Vec<String>,
    /// It takes its commands from what it is fed.
    fed: bool,
    /// It runs nothing of what it is given.
    only_text: bool,
    keeps: bool,
    redefines: bool,
}

impl Does {
    pub fn read(text: &str) -> Self {
        let mut does = Self {
            calls: false,
            uses: false,
            engine: false,
            unnamed: false,
            made: Vec::new(),
            left: MOST,
        };
        does.line(text, 0, false);
        does
    }

    /// `known`: its text reaches a program that may run it, whatever the line
    /// says.
    fn line(&mut self, text: &str, depth: usize, known: bool) {
        self.left = self.left.saturating_sub(text.len() + 1);
        if depth > DEEPEST || self.left == 0 {
            self.unnamed = true;
            return;
        }
        let line = Line::read(text);
        self.unnamed |= line.unsure;
        line.passed.iter().for_each(|text| self.given(text));
        let read: Vec<Read> = line.commands.iter().map(|it| self.command(it)).collect();
        let redefined = line.defines
            || read.iter().any(|read| read.redefines)
            || line.commands.iter().any(|command| {
                let mut words = command.words.iter();
                words.any(texts::redirects_programs)
            });
        let reached = reached(&line.flows, &read, known || redefined);
        let mut ends = vec![0_isize; read.len() + 1];
        for (_, to) in &line.flows {
            ends[to.start] += 1;
            ends[to.end] -= 1;
        }
        let mut into = 0;
        let mut unseen = false;
        for (at, (command, read)) in line.commands.iter().zip(&read).enumerate() {
            if reached[at] || !read.only_text {
                read.given.iter().for_each(|text| self.given(text));
            }
            for line in &read.lines {
                self.line(line, depth + 1, reached[at]);
            }
            into += ends[at];
            // All that it is fed is here.
            let runs_texts = read.fed && into == 0 && !command.reads && !command.texts.is_empty();
            unseen |= read.fed && !runs_texts;
            for text in &command.texts {
                if runs_texts {
                    self.line(&text.text, depth + 1, reached[at]);
                }
                if tells_less(text) || !runs_texts && (reached[at] || !read.only_text) {
                    self.given(&text.source);
                }
            }
        }
        if unseen {
            self.unseen(&line, depth);
        }
    }

    /// A shell of `line` runs what it is fed, which may be anything of it.
    fn unseen(&mut self, line: &Line, depth: usize) {
        self.unnamed = true;
        for command in &line.commands {
            let words = command.words.iter();
            // `cat $file | sh` is a script, not a name.
            let written = words.filter(|it| !it.hidden || it.text.contains(char::is_whitespace));
            for text in command.texts.iter().chain(written) {
                self.line(&text.text, depth + 1, true);
            }
        }
    }

    fn command(&mut self, command: &Command) -> Read {
        let mut read = Read {
            only_text: true,
            keeps: command.keeps,
            ..Read::default()
        };
        let mut left = vec![command.words.clone()];
        let mut count = 0;
        while let Some(words) = left.pop() {
            count += 1;
            if count > WRAPPERS {
                self.unnamed = true;
                read.only_text = false;
                break;
            }
            let all = words;
            let words = after_prefixes(&all);
            for word in &all[..all.len() - words.len()] {
                if is_assignment(&word.text) {
                    // Any program of the line may read it.
                    self.given(match tells_less(word) {
                        true => &word.source,
                        false => &word.text,
                    });
                    read.keeps |= words.is_empty();
                }
                // What it writes is read by its number.
                read.redefines |= word.text == "coproc";
            }
            let Some((name, args)) = words.split_first() else {
                continue;
            };
            self.named(words);
            let program = program(&name.text);
            read.redefines |= REDEFINE.contains(&program);
            let runs = match name.hidden {
                true => Runs::Unnamed,
                false => what_it_runs(program, args),
            };
            match runs {
                Runs::Nothing => {
                    read.only_text &= texts::only(words);
                    read.keeps |= texts::keeps(words);
                    if !is_iii(&name.text) {
                        read.given.push(sources(words));
                    }
                }
                Runs::Commands { own, commands } => {
                    let alone = commands.iter().all(Vec::is_empty);
                    // `exec > file`: what every command after it writes.
                    read.redefines |= alone && program == "exec" && command.keeps;
                    let assigns = own.iter().any(|word| is_assignment(&word.text));
                    read.only_text &= !alone && !assigns && !own.iter().any(|word| word.acts);
                    read.given.push(sources(&own));
                    left.extend(commands);
                }
                Runs::Line { own, line } => {
                    read.only_text = false;
                    read.given.push(sources(&own));
                    let hidden = words.iter().filter(|word| tells_less(word));
                    read.given.extend(hidden.map(|word| word.source.clone()));
                    read.lines.push(line);
                }
                Runs::Unnamed | Runs::Fed => {
                    self.unnamed |= matches!(runs, Runs::Unnamed);
                    read.fed |= matches!(runs, Runs::Fed);
                    read.only_text = false;
                    read.given.push(sources(words));
                }
            }
        }
        read.only_text &= !command.texts.iter().any(|text| text.acts);
        read
    }

    /// A command that runs, from the word that names it.
    fn named(&mut self, words: &[Word]) {
        let (name, args) = (&words[0], &words[1..]);
        let args: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
        let call = |word: &str| CALLS[..2].contains(&word);
        let mut calls = false;
        if is_iii(&name.text) {
            calls = subcommands(args.iter().copied()).any(call)
                || args.first() == Some(&"t")
                || args
                    .windows(2)
                    .any(|pair| pair[0] == "t" && pair[1].contains("::"));
            let help = matches!(
                args.as_slice(),
                ["-h" | "--help" | "-v" | "--version"] | ["help", ..]
            );
            self.uses |= !calls && !help;
        } else if name.hidden || name.text.to_ascii_lowercase().ends_with("iii") {
            // A copy of the command line, a link to it, a variable with it.
            calls = matches!(args.as_slice(),
                [call, id, ..] if CALLS.contains(call) && id.contains("::"));
        }
        self.calls |= calls;
        if calls && let Some(at) = args.iter().position(|arg| CALLS.contains(arg)) {
            self.made.extend(loosely(&args[at + 1..]));
        }
    }

    /// `text` reaches a program that may run it.
    fn given(&mut self, text: &str) {
        self.engine |= ENGINE_VARIABLES.iter().any(|name| text.contains(name));
        let texts = texts::as_run(text);
        let any = |may: fn(&str) -> bool| texts.iter().any(|text| may(text));
        self.uses |= !self.uses && any(texts::may_run_iii);
        self.unnamed |= !self.unnamed && any(opened::may_name_iii);
    }
}

/// Whether what is written in a word is not all in its text.
fn tells_less(word: &Word) -> bool {
    word.acts || word.source.contains("$'") || word.source.contains("${")
}

fn sources(words: &[Word]) -> String {
    let words: Vec<&str> = words.iter().map(|word| word.source.as_str()).collect();
    words.join(" ")
}

/// Which commands' text gets to one that is not [`texts::only`]: through a
/// pipe, a substitution, or a file or variable that such a command of the line
/// could read.
fn reached(flows: &[(Range<usize>, Range<usize>)], read: &[Read], known: bool) -> Vec<bool> {
    let others = read.iter().filter(|read| !read.only_text).count();
    let kept = |read: &Read| read.keeps && others > usize::from(!read.only_text);
    let mut reached: Vec<bool> = read.iter().map(|read| known || kept(read)).collect();
    loop {
        // How many before each place take it on.
        let mut before = vec![0; read.len() + 1];
        for (at, it) in read.iter().enumerate() {
            before[at + 1] = before[at] + usize::from(reached[at] || !it.only_text);
        }
        let mut changed = false;
        let on = |to: &Range<usize>| before[to.end] > before[to.start];
        for (from, _) in flows.iter().filter(|(_, to)| on(to)) {
            for at in from.clone() {
                changed |= !std::mem::replace(&mut reached[at], true);
            }
        }
        if !changed {
            return reached;
        }
    }
}
