"""What a line of shell would run, read and never run: enough to tell a command from a text that quotes one."""
import re

# git's own options before its verb that take the next word.
GIT_TAKES = {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env", "--attr-source"}
# What somebody is told isn't done: a comment may well quote the command it refuses.
TOLD = {"git": r"(-\w*m|--message)$|(-m|--message=)", "gh": r"(--(body|title|notes|subject)|-[btn])$|--(body|title|notes|subject)=|body="}
GH_REPO = r"(-R|--repo)$|--repo="
SHELLS = {"bash", "sh", "zsh", "dash"}


def commands_in(text):
    """Every simple command the shell would run, as its words: also those in $(…), in backticks and in `bash -c`.
    What single quotes hold is only text, and so is the document of a `cat` that prints a message."""
    found = []
    scan(text, 0, None, False, found)
    # The list grows while it is read.
    for words in found:
        names = [name_of(word) for word in words]
        if "eval" in names:
            found += commands_in(" ".join(words[names.index("eval") + 1:]))
        shell = next((at for at, name in enumerate(names) if name in SHELLS), None)
        inline = shell is not None and next((at for at in range(shell + 1, len(words)) if re.match(r"-\w*c$", words[at])), None)
        if inline:
            found += commands_in(" ".join(words[inline + 1:inline + 2]))
    return [words for words in found if words]


def name_of(word):
    return word.rsplit("/", 1)[-1]


def scan(text, at, until, nested, found):
    """Put the commands from `at` up to `until` into `found`; where it went on from there. `nested`: its output is
    a part of another command."""
    words, word, documents = [], None, []

    def end_word():
        nonlocal word
        if word is not None:
            words.append(word)
        word = None

    def end_command():
        nonlocal words
        end_word()
        found.append(words)
        words = []

    while at < len(text):
        char, two = text[at], text[at:at + 2]
        if char == until:
            at += 1
            break
        if char == "\\":
            word = (word or "") + ("" if two[1:] == "\n" else two[1:])
            at += 2
        elif char == "'" or two == "$'":
            held = re.compile(r"'[^']*'?" if char == "'" else r"\$'(\\.|[^'\\])*'?", re.S).match(text, at)
            word = (word or "") + held.group().lstrip("$").strip("'")
            at = held.end()
        elif char == '"':
            more, at = expanded(text, at + 1, '"', found)
            word = (word or "") + more
        elif char == "`" or two == "$(":
            at = substitution(text, at, found)
            word = (word or "") + "$(…)"
        elif two == "<<" and (asked := re.compile(r"<<-?[ \t]*(['\"\\]?)([\w.-]+)['\"]?").match(text, at)):
            end_word()
            at = asked.end()
            piped = "|" in text[at:].split("\n", 1)[0]
            documents.append((words, asked[1], asked[2], piped))
        elif char == "(":
            end_command()
            at = scan(text, at + 1, ")", nested, found)
        elif char in ";|\n)" or (char == "&" and text[at - 1:at] not in (">", "<") and two != "&>"):
            end_command()
            at += 1
            while char == "\n" and documents:
                at = read_document(text, at, *documents.pop(0), nested, found)
        elif char in " \t\r":
            end_word()
            at += 1
        elif char in "<>":
            end_word()
            sign = re.compile(r"<+|>+").match(text, at)
            words.append(sign.group())
            at = sign.end()
        elif char == "#" and word is None:
            at = (text + "\n").find("\n", at)
        else:
            word = (word or "") + char
            at += 1
    end_command()
    return at


def expanded(text, at, until, found):
    """What stands in double quotes, or in a document: text, but its substitutions run."""
    held = ""
    while at < len(text) and text[at] != until:
        if text[at] == "\\" and text[at + 1:at + 2] in ('"', "\\", "$", "`", "\n"):
            held += text[at + 1].strip("\n")
            at += 2
        elif text[at] == "`" or text[at:at + 2] == "$(":
            at = substitution(text, at, found)
            held += "$(…)"
        else:
            held += text[at]
            at += 1
    return held, at + 1


def substitution(text, at, found):
    if text[at] == "$":
        return scan(text, at + 2, ")", True, found)
    held = re.compile(r"`((\\.|[^`\\])*)`?", re.S).match(text, at)
    scan(re.sub(r"\\([`$\\])", r"\1", held[1]), 0, None, True, found)
    return held.end()


def read_document(text, at, words, quote, end, piped, nested, found):
    """A here-document, which goes to the command with these `words`."""
    lines = text[at:].split("\n")
    count = next((index for index, line in enumerate(lines) if line.strip("\t ") == end), len(lines))
    body = "\n".join(lines[:count])
    if not quote:
        expanded(body, 0, None, found)
    names = {name_of(word) for word in words}
    if names & SHELLS:
        found += commands_in(body)
    elif not names & {"git", "gh"} and not (nested and words == ["cat"] and not piped):
        words.append(body)
    return at + len("\n".join(lines[:count + 1])) + 1


def plain(words):
    """A command without git's global options, gh's repository and what somebody is told."""
    at = next((at for at, word in enumerate(words) if name_of(word) in TOLD), None)
    if at is None:
        return " ".join(words)
    tool, kept, rest = name_of(words[at]), [], words[at + 1:]
    while rest:
        word = rest.pop(0)
        takes = False
        if tool == "git" and not kept and word.startswith("-"):
            takes = word in GIT_TAKES
        elif told := re.match(TOLD[tool] if tool == "git" else f"{TOLD[tool]}|{GH_REPO}", word):
            takes = told.end() == len(word) and not word.endswith("=")
        else:
            kept.append(word)
        if takes:
            rest = rest[1:]
    return " ".join([*words[:at], tool, *kept])
