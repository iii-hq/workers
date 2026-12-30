//! A gh argv read as gh reads it (cobra and pflag): what is a flag, what is
//! its value, and what stands by itself. `--field a=b`, `--field=a=b`,
//! `-f a=b`, `-fa=b`, `-f=a=b` and `-if a=b` all name the same field.

/// Whether a flag takes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    Value,
    Nothing,
    /// Not known here: what follows may be its value.
    Perhaps,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part<'a> {
    Word(&'a str),
    Flag {
        /// `--field` or `-f`.
        name: String,
        value: Option<&'a str>,
        /// What is between the two: nothing, `=` or a space.
        joint: &'static str,
    },
}

pub(crate) fn parts(args: &[String], takes: impl Fn(&str) -> Takes) -> Vec<Part<'_>> {
    let mut out = Vec::new();
    let mut rest = args.iter().map(String::as_str).peekable();
    // A text in words is no flag, whatever it begins with.
    let is_value = |next: &&str| !next.starts_with('-') || next.contains(char::is_whitespace);
    while let Some(arg) = rest.next() {
        if arg == "--" {
            out.extend(rest.map(Part::Word));
            break;
        }
        if arg.len() < 2 || !arg.starts_with('-') {
            out.push(Part::Word(arg));
            continue;
        }
        if arg.starts_with("--") {
            let (name, value, joint) = match arg.split_once('=') {
                Some((name, value)) => (name, Some(value), "="),
                None => match takes(arg) {
                    Takes::Value => (arg, rest.next(), " "),
                    Takes::Perhaps => (arg, rest.next_if(is_value), " "),
                    Takes::Nothing => (arg, None, " "),
                },
            };
            out.push(Part::Flag {
                name: name.to_string(),
                value,
                joint,
            });
            continue;
        }
        let mut left = &arg[1..];
        while let Some(letter) = left.chars().next() {
            left = &left[letter.len_utf8()..];
            let name = format!("-{letter}");
            let takes = takes(&name);
            let (value, joint) = if let Some(value) = left.strip_prefix('=') {
                (Some(value), "=")
            } else if takes == Takes::Nothing {
                (None, " ")
            } else if left.is_empty() {
                let next = match takes {
                    Takes::Value => rest.next(),
                    _ => rest.next_if(is_value),
                };
                (next, " ")
            } else {
                if takes == Takes::Perhaps {
                    // It may stand for several, and the last one take a value.
                    rest.next_if(is_value);
                }
                (Some(left), "")
            };
            let more = takes == Takes::Nothing && value.is_none();
            out.push(Part::Flag { name, value, joint });
            if !more {
                break;
            }
        }
    }
    out
}

/// The flags of `gh api`, all of them.
pub(crate) fn of_api(name: &str) -> Takes {
    match name {
        "-f" | "--raw-field" | "-F" | "--field" | "-H" | "--header" | "-X" | "--method"
        | "--input" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview" | "--cache"
        | "--hostname" => Takes::Value,
        _ => Takes::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_is_one_in_every_spelling() {
        for line in [
            "--field a=b",
            "--field=a=b",
            "-F a=b",
            "-Fa=b",
            "-F=a=b",
            "-iF a=b",
            "-iFa=b",
        ] {
            let args: Vec<String> = line.split(' ').map(str::to_string).collect();
            let found = parts(&args, of_api);
            let Some(Part::Flag { name, value, .. }) = found.last() else {
                panic!("{line}: {found:?}");
            };
            assert!(name == "-F" || name == "--field", "{line}: {name}");
            assert_eq!(*value, Some("a=b"), "{line}");
        }
    }

    #[test]
    fn a_stack_write_has_one_path_and_a_body_on_stdin() {
        let args = [
            "api",
            "repos/o/r/stacks/7/add",
            "--hostname",
            "ghe.example",
            "-X",
            "POST",
            "--input",
            "-",
        ]
        .map(str::to_string);
        let words: Vec<_> = parts(&args, of_api)
            .into_iter()
            .filter_map(|part| match part {
                Part::Word(word) => Some(word),
                _ => None,
            })
            .collect();
        assert_eq!(words, ["api", "repos/o/r/stacks/7/add"]);
    }

    #[test]
    fn after_two_dashes_everything_is_a_word() {
        let args = ["-X", "GET", "--", "-f", "x"].map(str::to_string);
        assert_eq!(
            parts(&args, of_api)[1..],
            [Part::Word("-f"), Part::Word("x")]
        );
    }
}
