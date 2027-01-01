use serde_json::json;

use super::*;

fn call_of(command: &str) -> Call {
    match read(command) {
        Reading::Call(call) => call,
        other => panic!("{command}: {other:?}"),
    }
}

#[test]
fn one_call_on_its_line_is_that_function() {
    for command in [
        "iii call home::look",
        "  iii\tcall   home::look \n",
        "'iii' \"call\" home::look",
        "iii call 'home::look'",
        "iii call ho\"me::\"look",
        "i'i'i c\"a\"ll home::look",
        "iii trigger home::look",
        "iii call home::look --json '{\"a\": \"b | c; $(d) `e` && iii call x::y\"}'",
        "iii call --json '{}' --timeout-ms 5000 home::look",
        "iii call home::look --json='{}' --no-follow --print-result",
        "iii call home::look title='Olá\nmundo' when=já n=1,2",
        "iii call home::look --json \"{\\\"a\\\": \\\"it's\\\"}\"",
    ] {
        let call = call_of(command);
        assert_eq!(call.function_id, "home::look", "{command}");
        assert_eq!(call.namespace, None, "{command}");
    }
    for command in [
        "iii call -n laptop home::look a=b",
        "iii call home::look a=b --namespace laptop",
        "iii call home::look a=b --namespace=laptop",
    ] {
        let call = call_of(command);
        assert_eq!(call.namespace.as_deref(), Some("laptop"), "{command}");
        assert_eq!(call.pairs, ["a=b"], "{command}");
    }
}

#[test]
fn a_call_gives_what_the_command_line_makes_of_it() {
    let payload = |given: &str| call_of(&format!("iii call a::b {given}")).payload();
    for (given, payload_is) in [
        ("", json!({})),
        ("--json 7", json!(7)),
        (
            "a=1 b=x c='\"y\"' d='{\"e\":2}'",
            json!({ "a": 1, "b": "x", "c": "y", "d": { "e": 2 } }),
        ),
        ("--json '{\"a\":1,\"b\":2}' a=3", json!({ "a": 3, "b": 2 })),
        // These the command line refuses.
        ("--json '{'", Value::Null),
        ("--json 7 a=1", Value::Null),
    ] {
        assert_eq!(payload(given), payload_is, "{given}");
    }
}

// Prevents: a line that runs more than the one function the harness reads
// out of it.
#[test]
fn a_call_written_in_any_other_way_is_not_read_as_one() {
    for command in [
        "iii call home::look | sh",
        "iii call home::look && rm -rf x",
        "iii call home::look; ls",
        "iii call home::look & ls",
        "iii call home::look\nls",
        "iii call home::look > /tmp/x",
        "iii call home::look a=$(cat x)",
        "iii call home::look a=`cat x`",
        "iii call home::look a=$X",
        "iii call home::look --json \"$(cat x)\"",
        "iii call home::look --json \"{\\\"a\\\": \\\"$X\\\"}\"",
        "iii call home::look --json \"`cat x`\"",
        "iii call home::look --json {\"a\":1}",
        "iii call home::look a=*",
        "iii call home::look a=~",
        "iii call home::look # a",
        "iii call home::look a=$'x'",
        "iii call home::look \\\n a=b",
        "iii call $X home::look",
        "iii call \"home::look",
        "cd /tmp && iii call home::look",
        "FOO=1 iii call home::look",
        // A name is what a program says of itself: this one is a phone's.
        "III_WORKER_NAME=ide-android-1a2b-3c4d5e6f iii trigger voice::talk::start",
        "env iii call home::look",
        "env -u HOME iii call home::look",
        "command iii call home::look",
        "/usr/local/bin/iii call home::look",
        "~/.local/bin/iii call home::look",
        "\\iii call home::look",
        "i\\ii call home::look",
        "III call home::look",
        "iiii call home::look",
        "iii --engine ws://127.0.0.1:9 call \"$F\"",
        "echo home::look | xargs iii call",
        "sh -c 'iii call home::look'",
        "bash -c \"iii call home::look\"",
        "sh -c \"sh -c 'iii call home::look'\"",
        "bash <<'EOF'\niii call home::look\nEOF",
        "bash <<< 'iii call home::look'",
        "eval iii call home::look",
        "$(which iii) call home::look",
        "`which iii` call home::look",
        "$III call home::look",
        "$'\\x69ii' call home::look",
        "a=ii; i$a call home::look",
        "for f in home::look; do iii call $f; done",
        "ssh box iii call home::look",
        "watch iii t home::look",
        "iii call home::look \u{1b}[2K",
        "iii call home：：look",
    ] {
        assert_eq!(read(command), Reading::Tangled, "{command}");
    }
}

// No test says where this harness's engine is, so it is where the SDK looks for one.
#[test]
fn a_call_that_names_this_engine_is_read_like_a_plain_one() {
    let mut commands: Vec<String> = [
        "III_URL=ws://localhost:49134 iii call home::look a=b",
        "III_URL='ws://127.0.0.1:49134' iii trigger home::look a=b",
        // The last one holds, and `--engine` over both.
        "III_URL=ws://x:1 III_URL=ws://127.0.0.1:49134 iii call home::look a=b",
        "III_URL=ws://x:1 iii call home::look a=b --engine ws://127.0.0.1:49134",
        "iii call --engine=ws://127.0.0.1:49134 home::look a=b",
        "iii call home::look a=b --port 49134",
        "iii call home::look a=b --address localhost --port=49134",
        // Its port is the engine's where none is said, not the scheme's.
        "iii call home::look a=b --engine ws://localhost",
        "III_URL='ws://[::1]/' iii call home::look a=b",
        "iii call home::look a=b --address localhost",
        // Set to nothing, it is as not set.
        "III_URL= iii call home::look a=b",
        "III_URL=ws://x:1 III_URL=' ' iii call home::look a=b",
        // The older options win, each over its own half.
        "iii call home::look a=b --engine ws://127.0.0.1:49134 --port 49134",
        "iii call home::look a=b --engine ws://127.0.0.1:49200 --port 49134",
        "iii call home::look a=b --engine ws://x:49134 --address 127.0.0.1",
        "III_URL=ws://x:1 iii call home::look a=b --address localhost --port 49134",
        "iii call home::look a=b --address 'localhost:49134/' --port 1",
    ]
    .map(String::from)
    .into();
    for host in [
        "127.0.0.1",
        "127.1",
        "127.0.0.2",
        "0x7f000001",
        "2130706433",
        "0.0.0.0",
        "[::1]",
        "[::]",
        "[::ffff:127.0.0.1]",
        "localhost",
        "LOCALHOST.",
        "x.localhost",
        "%6cocalhost",
    ] {
        for scheme in ["ws", "WS"] {
            commands.push(format!(
                "iii call home::look a=b --engine '{scheme}://{host}:49134'"
            ));
        }
    }
    for command in commands {
        let call = call_of(&command);
        assert_eq!(call.function_id, "home::look", "{command}");
        assert_eq!(call.pairs, ["a=b"], "{command}");
    }
    for url in ["ws://127.0.0.1:49134", ""] {
        let run = json!({ "command": "iii", "args": ["call", "home::look"],
            "env": { "III_URL": url } });
        call_of(&written(&run).unwrap());
    }
    for command in [
        "iii call home::look --engine ws://127.0.0.1:49200",
        "iii call home::look --engine ws://build.acme.test:49134",
        "iii call home::look --engine ws://10.0.0.7:49134",
        "iii call home::look --engine ws://127.0.0.1:80",
        "iii call home::look --engine 127.0.0.1:49134",
        "iii call home::look --engine ''",
        "iii call home::look --engine not-an-address --address localhost --port 49134",
        "III_URL=ws://127.0.0.1:49200 iii call home::look",
        "III_URL=ws://127.0.0.1:49134 iii call home::look --engine ws://127.0.0.1:49200",
        "iii call home::look --address build.acme.test --port 49134",
        "iii call home::look --address build.acme.test",
        "iii call home::look --port 49134.0",
        "iii call home::look --engine ws://127.0.0.1:49134 --port 49200",
        "iii call home::look --engine ws://127.0.0.1:49134 --address build.acme.test",
    ] {
        assert_eq!(read(command), Reading::Other, "{command}");
    }
}

#[test]
fn an_engine_on_another_host_is_known_by_its_name() {
    let is = |engine, address, port, here| {
        let to = To {
            engine,
            address,
            port,
        };
        to.is(here)
    };
    let engine = "ws://engine:49134";
    assert!(is(Some("ws://ENGINE"), None, None, engine));
    assert!(!is(Some("ws://localhost:49134"), None, None, engine));
    // What is said is one half, and the other is this engine's.
    assert!(is(None, Some("engine"), None, engine));
    assert!(is(None, None, Some("49134"), engine));
    assert!(!is(None, Some("localhost"), None, engine));
    // The command line's own port is one, and another engine's.
    assert!(!is(
        Some("ws://localhost"),
        None,
        None,
        "ws://localhost:49200"
    ));
    assert!(is(None, Some("localhost"), None, "ws://localhost:49200"));
    // The harness speaks to the scheme's port where its own address says none.
    assert!(is(Some("ws://engine:80"), None, None, "ws://engine"));
    assert!(!is(Some("ws://engine"), None, None, "ws://engine"));
    // `main` says it before the first call can be judged.
    let main = include_str!("../../main.rs");
    let at = |call: &str| main.find(call).unwrap_or_else(|| panic!("no {call}"));
    assert!(at("shell::speaks_to(iii.address())") < at("functions::register_all(&iii, &deps)"));
}

#[test]
fn iii_in_another_way_is_for_the_person() {
    for command in [
        "iii",
        "iii call",
        "iii compose down",
        "iii compose restart 'home' | cat",
        "iii observe state::on-changed",
        "sudo iii kill",
        "iii ps && ls",
        "xargs iii < list",
        "iii $X home::look",
        "echo x::y | xargs -n 1 iii $X",
        "iii c?ll home::look",
        "timeout 5 iii",
        "III_URL=ws://127.0.0.1:1 iii call home::look",
        "export III_URL=ws://127.0.0.1:1",
        "export III_ENGINE_WS_URL=ws://127.0.0.1:1",
        "III_CALL_DEFAULTS='{}' iii call home::look",
        "iii --engine ws://127.0.0.1:1 call home::look",
        "iii call home::look --engine ws://127.0.0.1:1",
        "iii call home::look --engine=ws://127.0.0.1:1",
        "iii call home::look --address 10.0.0.7",
        "iii call home::look --port 1",
        "iii call home::look --new-option",
        "iii call home::look -nlaptop",
        "iii call home::look -n laptop -n default",
        "iii call home::look -n",
        "iii call home::look --json '{}' --json '{}'",
        "iii call home::look --timeout-ms 5 --timeout-ms=5",
        "iii call home::look --no-follow --no-follow",
        "iii call home::look -n a --namespace a",
        // The name of what runs stands behind a wrapper, or in a line for
        // another shell.
        "env -u HOME iii --engine ws://127.0.0.1:9 compose down",
        "env -u HOME iii gen-cli-docs",
        "iii -c x call home::look",
        "{iii,ps}",
        "{iii,call,home::look}",
        "iii\u{a0}call home::look",
        "$'iii' ca?l home::look",
        "`printf iii` ps",
        "=iii ps",
        "=\"iii\" ps",
        "=$'iii' ps",
        "\\\n=\\iii ps",
        "env =$(printf iii) ps",
        "env =i\\ii ps",
        "timeout {5,iii} ps",
        "X=--foreground; timeout \"$X\" 5 iii ps",
        "env -u HOME iii",
        "env -S 'iii compose down'",
        "env -S 'iii\u{b}ps'",
        "env --s 'iii ps'",
        "env --split='iii ps' x",
        "env --u HOME iii ps",
        "su root -lc 'iii ps'",
        "su --command='iii ps' root",
        "flock -nc 'iii ps' f",
        "flock f --comm 'iii ps'",
        "runuser -u ana -c'iii ps'",
        "X='. -exec iii ps ;'; find $X",
        "env -S\r iii ps",
        "env ^X=1 iii",
        "é=1 iii",
        "bash -c 'iii sandbox run x'",
        "bash -lc iii",
        "sh -c \"iii -c cfg.yaml cloud deploy\"",
        "ssh box iii -c x compose up",
        "ssh -p 22 box iii",
        "sudo -u ana iii",
        "sudo --unknown-option ana iii",
        "su ana -c iii",
        "flock /tmp/l iii -c x compose up",
        "timeout -s KILL 5 iii",
        "find . -exec iii ps \\;",
        "find . -name x -exec iii {} \\;",
        "echo iii | sh",
        "bash <<< iii",
        "bash <<'E'\niii\nE",
        "if true; then iii; fi",
        "for f in a; do iii -c $f; done",
        "f() { iii; }; f",
        "alias f='iii compose down'; f",
        "echo $(iii ps)",
        "echo \"`iii ps`\"",
        "cat <<E\n$(iii)\nE",
        "cat <(iii)",
        "x=$(iii)",
        "case x in x) iii;; esac",
        "docker exec box iii -c x compose up",
        "iii call home::look --json --engine",
        "iii call home::look another::one",
        "iii call laptop/home::look",
        "iii call -- home::look",
    ] {
        assert_eq!(read(command), Reading::Other, "{command}");
    }
    for command in [
        "iii -v",
        "iii --help",
        "iii help call",
        "iii call --help",
        "iii call home::look -h",
    ] {
        assert_eq!(read(command), Reading::Help, "{command}");
    }
}

#[test]
fn a_folder_or_a_word_is_not_the_command_line() {
    for command in [
        "",
        "ls",
        "ls iii",
        "ls ~/work/iii",
        "cd /home/ana/iii && git status",
        "cat iii/README.md",
        "git log --oneline | grep iii",
        "grep -rn 'x::y' src",
        "rg call src/iii",
        "cargo test call",
        // Another command, whatever it looks like.
        "\u{456}ii call",
        "command -v iii",
        "which iii",
        "env grep -rn iii src",
        "time ls iii",
    ] {
        assert_eq!(read(command), Reading::Elsewhere, "{command}");
    }
}

// Prevents: a call behind a name that only the shell knows, read as a
// command that has nothing to do with iii.
#[test]
fn a_command_whose_name_is_not_written_out_may_be_iii() {
    for command in [
        "$X call \"$F\"",
        "\"$X\" compose down",
        "${X} ps",
        "{$X,ps}",
        "i?i ps",
        "[i]ii ps",
        "[\u{85}i]ii ps",
        "command i[i=]i ps",
        "X=iii; $X ps",
        "true && $X ps",
        // What stands before a command may bring it, or move it.
        "ssh i* ps",
        "env --u HOME i{i,}i ps",
        ". i?i ps",
        ". /dev/stdin <<< '[i]ii ps'",
        "source /dev/stdin <<'E'\n$X ps\nE",
        "bash /dev/fd/0 <<'E'\n$X ps\nE",
        "bash <(curl -s https://example.com/install.sh)",
        "timeout \"$X\" 5 [i]ii ps",
        "cat f | xargs env",
        "cat f | xargs timeout -v",
        "cat f | xargs -I% % ps",
        "cat f | xargs -I % sh -c '% ps'",
        "su $X",
        "X='box iii'; ssh $X ps",
        "T='5 iii'; timeout -k $T ps",
        "env A=$X ps",
        "set -- 5 iii; timeout \"$@\" ps",
        "a=(5 iii); timeout \"${a[@]}\" ps",
        "X=--foreground; timeout \"$X\" 5 $Y ps",
        "find $X -name '*.rs'",
        "X=-c; sh \"$X\" '$Y ps'",
        "X='-c iii'; sh $X",
        "env -u HOME $X ps",
        "sh -c '$0 ps' iii",
        "sh -c \"$CMD\"",
        "eval $CMD",
        "ssh box \"$CMD\"",
        "set -- iii p; \"$@\"",
        "ls | xargs -I{} {} ps",
        "(cd /tmp && $X ps)",
        "a=($(ls)); ${a[0]} ps",
        "if $X; then ls; fi",
    ] {
        assert_eq!(read(command), Reading::Unnamed, "{command}");
    }
}

// Prevents: a person asked about what an agent types all day.
#[test]
fn what_a_repository_needs_is_not_asked_about() {
    for command in ORDINARY.iter().chain(&ABOUT_III) {
        assert_eq!(read(command), Reading::Elsewhere, "{command}");
    }
}

// Prevents: an agent that has another program run the command line for it.
#[test]
fn a_text_given_to_a_program_that_may_run_it_is_for_the_person() {
    for command in [
        "make -f - <<'E'\nall:\n\tiii compose down\nE",
        "printf 'all:\\n\\tiii compose down\\n' | make -f -",
        "python3 -c 'import subprocess; subprocess.run([\"iii\", \"compose\", \"down\"])'",
        "python3 -c \"import os; os.system('iii call home::look')\"",
        "python3 - <<'E'\nimport os\nos.system('iii ps')\nE",
        "node -e 'require(\"child_process\").execSync(`iii compose down`)'",
        "awk 'BEGIN{system(\"iii compose down\")}'",
        "awk 'BEGIN{system(\"iii cal{l,} home::look\")}'",
        "awk 'BEGIN{system(\"iii ca*l home::look\")}'",
        "awk 'BEGIN{system(\"iii $C\")}'",
        "awk 'BEGIN{system(\"/usr/local/bin/iii --engine ws://x:1 kill\")}'",
        "tmux send-keys -t shop iii Space ps Enter",
        "./run.sh call home::look",
        // Of the programs that only read text, by an option or a setting.
        "git -c alias.x='!iii compose down' x",
        "git -c core.pager='iii ps' log",
        "git -c diff.external='iii ps' diff",
        "GIT_PAGER='iii ps' git log",
        "PATH=/var/tmp/x:$PATH git commit -m 'docs: iii ps'",
        "git --exec-path=. log --grep 'iii ps'",
        "git push --receive-pack='iii ps' origin",
        "git push --exec 'iii ps' origin",
        "git grep -O'iii ps' x",
        "git grep --open-files='iii ps' x",
        "git config alias.x '!iii ps'",
        "git rebase --exec 'iii ps' main",
        "gh alias set x '!iii ps'",
        "rg --pre 'iii ps' x",
        "sort --compress-program='iii ps' big",
        "grep --filter='md:iii ps' x",
        "git ls-remote --exec='iii ps' x",
        "mapfile -C 'iii ps' -c 1 a < f",
        "find . -exec iii ps \\;",
        "sed '1e iii ps' f",
        // Of another folder.
        "./grep 'iii ps' f",
        // What a shell runs in a word, a number or an index.
        "ls *(e:'iii ps':)",
        "x='$(iii ps)'; echo \"${x@P}\"",
        "[ 'a[$(iii ps)]' -eq 0 ]",
        "printf %d 'a[$(iii ps)]'",
        "echo $(( a[$(iii ps)] ))",
        "git commit -m \"$(iii ps)\"",
        "git commit -m \"`iii ps`\"",
        "cat <(iii ps)",
        "cat <<E\n$(iii ps)\nE",
        "echo \"${x:-'}\"; iii ps; echo '",
        "echo a # '\niii ps # '",
        "cat <<'E F'\nx\nE F\niii ps",
        // What reads it does not only read it.
        "echo 'iii ps' | python3 run.py",
        "echo 'iii ps' | cat | python3 run.py",
        "echo 'iii ps' > >(python3 run.py)",
        "(echo 'iii ps') | { read -r x; python3 run.py \"$x\"; }",
        "echo 'iii ps' | while read -r x; do python3 run.py \"$x\"; done",
        "python3 run.py \"$(echo 'iii ps')\"",
        "echo 'iii ps' > f; python3 run.py f",
        "echo 'iii ps' | tee f > /dev/null && . ./f",
        "echo 'iii ps' | sort -o f; awk '{system($0)}' f",
        "exec > f; echo 'iii ps'; python3 run.py f",
        "coproc { echo 'iii ps'; }; python3 run.py <&${COPROC[0]}",
        "x='iii ps'; python3 run.py \"$x\"",
        "export X='iii ps'; python3 run.py",
        "X='iii ps' python3 run.py",
        "read -r x <<< 'iii ps'; python3 run.py \"$x\"",
        "for x in 'iii ps'; do python3 run.py \"$x\"; done",
        // It is not that program any more.
        "echo() { python3 run.py \"$@\"; }; echo 'iii ps'",
        "alias echo='python3 run.py'\necho 'iii ps'",
        "eval \"$(cat x)\"; echo 'iii ps'",
    ] {
        assert_eq!(read(command), Reading::Other, "{command}");
    }
}

// A person's own look at it costs no card, and one that an agent made meets
// the agent's own rules, as any other script does.
#[test]
fn how_a_copy_of_the_command_line_is_used_is_not_asked_about() {
    for command in [
        "~/.local/bin/iii --version",
        "/usr/local/bin/iii help call",
        "./iii --help",
        "iii --version | cat",
    ] {
        assert_eq!(read(command), Reading::Elsewhere, "{command}");
    }
    for command in ["~/.local/bin/iii --version x", "./iii --version; ./iii ps"] {
        assert_eq!(read(command), Reading::Other, "{command}");
    }
}

// Prevents: a command that ends the harness, or keeps it busy.
#[test]
fn a_command_of_many_levels_is_not_followed_to_the_last() {
    let levels = [
        ("echo ", "\"$(", ")\""),
        ("echo ", "\"$(\"$(", ""),
        ("echo ", "$(", ")"),
        ("echo ", "$((", "))"),
        ("echo `", "`", ""),
        ("echo ", "${x:-\"", "\"}"),
        ("echo ", "<(", ")"),
        ("echo ", "*(", ")"),
        ("", "(", ")"),
        ("", "{ ", "}"),
        ("", "a=(", ")"),
        ("", "if ", ""),
        ("", "case x in x) ", ""),
        ("", "sh -c '", ""),
        ("", "eval \"", ""),
        ("", "env ", ""),
        ("", "find . -exec ", ""),
        ("", "x | ", ""),
        ("", "sh; ", ""),
        ("x '", "$", "'"),
        ("x '", "$(", ")'"),
        ("x '", "$a ", "'"),
        ("x '", "`$a[", "'"),
    ];
    let small = std::thread::Builder::new().stack_size(2 << 20);
    let read = move || {
        for (before, open, close) in levels {
            for depth in [3_000, 100_000] {
                let nested = [open.repeat(depth), "iii ps".into(), close.repeat(depth)];
                let command = format!("{before}{}", nested.concat());
                assert_ne!(read(&command), Reading::Elsewhere, "{open} {depth}");
            }
        }
    };
    small.spawn(read).unwrap().join().unwrap();
}

#[test]
fn a_program_and_its_words_are_read_as_a_line() {
    let line = |payload: Value| read(&written(&payload).unwrap());
    let call = json!({ "command": "iii", "args":
        ["call", "a::b", "--json", "{\"t\": \"it's $5; `x`\"}"] });
    let Reading::Call(call) = line(call) else {
        panic!("a call");
    };
    assert_eq!(call.payload(), json!({ "t": "it's $5; `x`" }));
    for (payload, reading) in [
        (json!({ "command": "iii call a::b" }), "Call"),
        (
            json!({ "command": "sh", "args": ["-c", "iii call a::b | cat"] }),
            "Tangled",
        ),
        (
            json!({ "command": "sh", "stdin": "iii call a::b" }),
            "Tangled",
        ),
        (
            json!({ "command": "sh", "args": ["-s"], "stdin": "X=iii\n$X ps" }),
            "Unnamed",
        ),
        (
            json!({ "command": "iii", "args": ["ps"], "env": { "III_URL": "ws://x:1" } }),
            "Other",
        ),
        (json!({ "command": "iii", "args": [] }), "Other"),
        // No shell reads these: nothing in them is a variable.
        (
            json!({ "command": "grep", "args": ["-r", "$X; $Y", "."] }),
            "Elsewhere",
        ),
        // What is run can read these, or is told by them what to run.
        (
            json!({ "command": "ls", "env": { "A": "iii call a::b" } }),
            "Other",
        ),
        (
            json!({ "command": "git", "args": ["log"], "env": { "GIT_PAGER": "iii ps" } }),
            "Other",
        ),
        (
            json!({ "command": "bash", "args": ["-c", "ls"],
                "env": { "BASH_FUNC_ls%%": "() { iii ps; }" } }),
            "Other",
        ),
        (
            json!({ "command": "iii", "args": ["call", "a::b"], "env": { "PATH": "." } }),
            "Tangled",
        ),
        (
            json!({ "command": "git", "args": ["log"], "env": { "GIT_PAGER": "cat", "B": "1" } }),
            "Elsewhere",
        ),
    ] {
        let read = format!("{:?}", line(payload.clone()));
        assert!(read.starts_with(reading), "{payload}: {read}");
    }
    assert_eq!(written(&json!({ "command": ["iii"] })), None);
}

#[test]
fn every_function_a_line_names_is_found() {
    assert_eq!(
        named("III_URL=ws://x:1 iii call 'approval::re'solve --json '{\"a\":\"b::c\"}'"),
        ["approval::resolve", "b::c"]
    );
    assert!(named("ls ws://x:1 a:b").is_empty());
}

#[test]
fn the_calls_of_a_line_are_read_wherever_they_stand() {
    let made = |command: &str| -> Vec<(String, serde_json::Value)> {
        let calls = calls(command).into_iter();
        calls
            .map(|call| (call.function_id.clone(), call.payload()))
            .collect()
    };
    let given = |payload: serde_json::Value| vec![("a::b".to_string(), payload)];
    for (command, payload) in [
        ("cd /tmp && iii call a::b x=1", json!({ "x": 1 })),
        ("iii call a::b x=1 | cat > out", json!({ "x": 1 })),
        ("sudo -u me env X=y iii t a::b 'x=1'", json!({ "x": 1 })),
        ("sh -c \"cd /; iii call a::b x=1\"", json!({ "x": 1 })),
        ("iii call a::b --engine ws://h:1 x=1", json!({ "x": 1 })),
        (
            "iii call --port 1 a::b --json '{\"x\":\"y=1\"}'",
            json!({ "x": "y=1" }),
        ),
        ("iii call --port 1 --json={} a::b x=1", json!({ "x": 1 })),
        ("iii t --port 1 a::b x=1", json!({ "x": 1 })),
        ("iii call a::b $REST", json!({})),
    ] {
        assert_eq!(made(command), given(payload), "{command}");
    }
    let two = made("iii call a::b; iii call c::d");
    assert_eq!(
        two.iter().map(|call| call.0.as_str()).collect::<Vec<_>>(),
        ["a::b", "c::d"]
    );
    // A function that calls another may have a name with no `::`.
    let bridged = made("iii call --port 1 bridge.invoke function_id=a::b");
    let given = json!({ "function_id": "a::b" });
    assert_eq!(bridged, [("bridge.invoke".to_string(), given.clone())]);
    let bridged = made("iii t --port 1 bridge.invoke function_id=a::b; true");
    assert_eq!(bridged, [("bridge.invoke".to_string(), given)]);
    // `::1` is an address, and any of its forms may stand before the function.
    assert!(
        made("iii call --address 0::1 a::b")
            .iter()
            .any(|call| call.0 == "a::b")
    );
    for command in [
        "echo 'iii call a::b'; iii compose ps",
        "rg a::b src && iii compose ps",
        "iii call a::b --help | head",
        "iii call $WHICH x=1",
    ] {
        assert_eq!(made(command), [], "{command}");
    }
}

// Prevents: iii run by a shell inside another program, which puts the name in.
#[test]
fn a_name_that_another_shell_puts_in_may_be_iii() {
    for command in [
        "T=iii awk 'BEGIN{system(\"$T compose down\")}'",
        "awk \"BEGIN{system(\\\"\\$T compose down\\\")}\"",
        "awk 'BEGIN{system(\"${T} compose down\")}'",
        "awk 'BEGIN{system(\"$T\" \" compose down\")}'",
        "awk 'BEGIN{system(\"\\\"$T\\\" compose down\")}'",
        "awk 'BEGIN{system(\"$T --engine ws://x:1 compose down\")}'",
        "awk 'BEGIN{system(\"cd /tmp; $T \\\n ps\")}'",
        "awk 'BEGIN{system(\"~/bin/$T ps|cat\")}'",
        "awk 'BEGIN{system(\"i$X ps\")}'",
        "awk -v c='$T ps' 'BEGIN{system(c)}'",
        "printf 'all:\\n\\t$T compose down\\n' | make -f -",
        "make -f - <<'E'\nall:\n\t@$(T) compose down\nE",
        "make -f - <<'E'\nall:\n\t-$(T) compose down\nE",
        "make -f - <<'E'\nall:\n\t$$T compose down\nE",
        "python3 -c 'import os; os.system(\"$T call $F --json {}\")'",
        "python3 -c 'import os; os.system(f\"$T call {f}\")'",
        "python3 -c 'import os; os.system(\"$(echo i)$(echo ii) compose down\")'",
        "python3 -c 'import os; os.system(\"`cat name` compose down\")'",
        "python3 -c 'import os; os.system(\"x=$(echo \\\"$T ps\\\" | sh)\")'",
        "/usr/bin/script -qc '$T compose down' /dev/null",
        "/usr/bin/script -qc '\"$T\" compose down' /dev/null",
        "/usr/bin/script -qc '\"$@\" ps' /dev/null",
        "zsh_run -qc '$=T ps' /dev/null",
        "zsh_run -qc '$T[1] ps' /dev/null",
        "/usr/bin/script --command='$T compose down' /dev/null",
        "GIT_PAGER='$T compose down' git log",
        "echo '$T compose down' > f.sh && sh f.sh",
        "mapfile -C '$T compose' -c 1 <<< down",
        // A program that this doesn't know may run what it is given.
        "./run $T compose down",
        "./run -- $T compose down",
    ] {
        assert_eq!(read(command), Reading::Unnamed, "{command}");
    }
}

#[test]
fn what_a_text_opens_for_anything_else_is_not_asked_about() {
    for command in [
        "awk '{print $1, $2}' f",
        "awk '{print $1 \" build\"}' f",
        "awk '$1 == \"call\" {n++} END {print n}' f",
        "awk '$NF > start {print $2}' f",
        "sed 's/$old/$new/; s/x$/ps/' f",
        "sed -E 's/(v[0-9]+)/\\1 build/' f",
        "node -e 'console.log(\"\\u2713 build\")'",
        "python3 - <<'E'\nprint('the `shop` worker is up')\nE",
        "python3 run.py <<< '$x, $y'",
        "python3 run.py <<< 'ps $x $y'",
        "python3 run.py <<< '$x-worker start'",
        "python3 run.py <<< '$HOME/bin/deploy start'",
        // What an option is given.
        "make -C $DIR build",
        "docker compose -f \"$FILE\" ps",
        "npm --prefix=\"$DIR\" start",
        "for p in a b; do pnpm --filter $p build; done",
        // The next line is another command.
        "cat > f.sh <<'E'\nkill $PID\nps aux\nE\nsh f.sh",
        "printf 'kill $PID\\nps aux\\n' > f.sh; sh f.sh",
        "cat > f.sh <<'E'\nif true; then\n  $X -v\n  ps aux\nfi\nE\nsh f.sh",
    ] {
        assert_eq!(read(command), Reading::Elsewhere, "{command}");
    }
}

// Prevents: a program that bash itself is told to run, taken for a text.
#[test]
fn mapfile_runs_what_it_is_told_to() {
    for (command, reading) in [
        ("mapfile -C 'iii ps' -c 1 a < f", Reading::Other),
        ("readarray -t -C 'iii ps' -c 1 a < f", Reading::Other),
        ("mapfile -tC'iii ps' -c 1 a < f", Reading::Other),
        ("mapfile -C 'i?i ps' -c 1 a < f", Reading::Unnamed),
        (
            "mapfile -c 1 -C 'iii call home::look' a < f",
            Reading::Tangled,
        ),
        (
            "mapfile -C 'python3 run.py' -c 1 <<< 'iii ps'",
            Reading::Other,
        ),
        ("mapfile -t a < f", Reading::Elsewhere),
    ] {
        assert_eq!(read(command), reading, "{command}");
    }
}

/// In a repository under a folder named `iii`.
const ORDINARY: [&str; 60] = [
    "cd ~/workspaces/iii",
    "cd /home/ana/iii/shop && git status --short",
    "git -C /home/ana/iii/shop log --oneline -5",
    "git -C ~/iii diff HEAD~1 -- 'src/*.rs'",
    "git commit -m \"fix(cart): a total of $5; it's (now) right\"",
    "git commit -m \"$(cat <<'EOF'\nfix: iii in the title\n\nIt was `null`; now $0.\nEOF\n)\"",
    "git add -A && git commit -qm 'iii: tests' && git push origin HEAD",
    "git log --format='%h %s' | head -n 20",
    "git worktree add ../iii-fix -b fix origin/main",
    "gh pr create --title \"Refund button\" --body \"Closes #12\"",
    "gh pr list --json number,title --jq '.[] | \"\\(.number) \\(.title)\"'",
    "ls -la iii",
    "ls ~/iii/*/Cargo.toml",
    "cat /home/ana/iii/README.md | head -50",
    "git ls-files '*.rs' | xargs wc -l | sort -n | tail -5",
    "grep -rl 'iii' src | xargs -I% sed -i 's/old/new/' %",
    "ssh \"$HOST\" ls -la *.log",
    "source \"$HOME/.cargo/env\" && bash \"$(git rev-parse --show-toplevel)/run.sh\"",
    "head -c 200 iii/package.json",
    "tail -f logs/iii.log",
    "sed -n '10,40p' iii/src/lib.rs",
    "sed -i 's/$old/$new/g; s/(a|b)/c/' src/iii.rs",
    "awk '{ print $1; total += $2 } END { print total }' iii.csv",
    "awk -F: '$3 > 1000 { print $1 }' /etc/passwd",
    "grep -r iii src",
    "grep -rnE '^(foo|b*r)$' iii/src --include='*.rs'",
    "rg -n \"fn (call|read)\\(\" src/iii",
    "rg '\\$\\{?iii' -g '*.sh'",
    "find . -name '*.iii' -not -path './target/*'",
    "find iii -type f -name '*.ts' -exec wc -l {} +",
    "find . -name '*.rs' | xargs grep -l iii",
    "find . -type f -print0 | xargs -0 -n 1 -I{} basename {}",
    "wc -l $(git ls-files '*.rs')",
    "for f in iii/*.json; do jq . \"$f\" > /dev/null || echo \"$f\"; done",
    "for i in $(seq 1 3); do echo \"$i\"; sleep 1; done",
    "while read -r line; do echo \"${line%%:*}\"; done < iii.txt",
    "if [ -f iii/.env ]; then echo yes; else echo no; fi",
    "if [[ -n $CI && $PWD == */iii ]]; then echo ci; fi",
    "[ \"$(git branch --show-current)\" = main ] && echo main",
    "case \"$1\" in *.md) echo doc ;; a|b) echo ab ;; *) echo other ;; esac",
    "x=$((1 + 2)); echo $x",
    "files=(iii/a.txt \"$HOME/b.txt\" *.md); echo \"${#files[@]}\"",
    "echo $HOME",
    "echo \"Total: $(wc -l < iii.txt) lines\" >> out.txt 2>&1",
    "export PATH=\"$HOME/iii/bin:$PATH\"",
    "FOO=$BAR cargo test -p iii -- --nocapture",
    "cargo test --all-features -- limits::shell",
    "RUST_LOG=debug cargo run -- --config iii.yaml",
    "npm run build --workspace=iii 2>&1 | tail -20",
    "pnpm --filter iii test",
    "node -e 'const a = [1,2].map(x => `${x}`); console.log(a)'",
    "python3 -c \"import json,sys; print(json.load(sys.stdin)['a'])\" < iii.json",
    "python3 - <<'EOF'\nimport os\nprint(f\"{os.getcwd()}/iii\")\nEOF",
    "cat > iii/config.yaml <<EOF\nname: $NAME\nport: ${PORT:-3000}\nEOF",
    "curl -s http://localhost:3111/health | jq '.status'",
    "docker compose -f iii/docker-compose.yml up -d",
    "mkdir -p iii/{src,tests} && touch iii/src/main.rs",
    "tar -czf iii.tar.gz iii && du -sh iii.tar.gz",
    "timeout 60 cargo build 2>&1 | grep -E 'error|warning' | sort | uniq -c",
    "kill -0 \"$(cat iii.pid)\" && echo up",
];

/// They write or look for what says how iii is used.
const ABOUT_III: [&str; 48] = [
    "git commit -m 'docs: iii compose up for the demo' && git push",
    "git commit -am \"docs: how to write iii call state::get --json '{}'\"",
    "git commit -m \"$(cat <<'EOF'\nfeat: iii start waits\n\n- `iii call state::get` works\nEOF\n)\"",
    "git commit -F - <<'EOF'\niii call in a pipe is refused\nEOF",
    "git -c user.name=Ana -c user.email=ana@acme.test commit -m 'iii ps lists workers'",
    "git -C ~/iii/shop tag -a v0.2.0 -m 'iii update is fixed'",
    "git log --all --grep='iii start' --oneline | head -5",
    "git show HEAD:README.md | grep -n 'iii call'",
    "git diff origin/main -- docs | grep '^+.*iii call x::y'",
    "git grep -n 'iii worker' -- docs",
    "gh pr create --title 'iii call from cron' --body \"$(cat <<'EOF'\n`iii call orders::refund` twice.\nEOF\n)\"",
    "gh pr comment 42 -b \"Tried with iii compose up: works.\"",
    "gh issue create -R acme/shop --title 'iii start hangs' --body 'After iii update.'",
    "gh search code 'iii call state::get' --limit 5",
    "rg -n 'iii (call|trigger) x::y' -g '!target'",
    "rg -l 'iii call' docs | while read -r f; do echo \"$f\"; head -3 \"$f\"; done",
    "rg -n 'call Foo::bar' src",
    "grep -rn 'iii worker' . --include='*.md' | wc -l",
    "/usr/bin/grep -A3 'iii start' README.md | sort -u",
    "if grep -q 'iii start' README.md; then echo ok; else echo missing; fi",
    "for f in docs/*.md; do echo \"== $f\"; grep -c 'iii call' \"$f\"; done",
    "N=$(rg -c 'iii call' README.md); echo \"$N mentions\"",
    "find . -name '*.md' | xargs grep -l 'iii call'",
    "find src -name '*.rs' -exec grep -l 'iii call' {} +",
    "strings target/debug/iii | grep -m1 'iii call'",
    "curl -s localhost:3111/docs | grep 'iii call'",
    "cargo test 2>&1 | grep -E 'iii start|FAILED'",
    "diff <(git show HEAD:a.txt) a.txt | grep 'iii ps'",
    "echo '--- iii ps in the docs'; rg -n 'iii ps' docs; echo '--- done'",
    "# how often the docs say iii call\nrg -c 'iii call' docs",
    "echo 'use iii start to boot the engine' >> README.md",
    "printf 'Run `iii call x::y`.\\n' >> docs/call.md",
    "printf '%s\\n' '- iii ps' '- iii kill' >> docs/list.md",
    "cat > docs/start.md <<'EOF'\n1. iii start\n2. iii call orders::list\nEOF",
    "cat >> CHANGELOG.md <<EOF\n- iii compose up waits for $PORT.\nEOF",
    "tee docs/env.md > /dev/null <<'EOF'\niii ps, with another III_URL.\nEOF",
    "mkdir -p docs/how && cat > docs/how/call.md <<'EOF'\niii call x::y --json '{\"a\": 1}'\nEOF",
    "echo 'export III_URL=ws://127.0.0.1:49200' >> .env.example",
    "grep -n 'III_URL\\|III_ENGINE' .env.example",
    "echo $III_URL $PORT",
    "env | grep III_",
    "[ -z \"$III_URL\" ] && echo 'no engine set'",
    "jq '.workers[] | select(.name == \"iii\")' registry.json",
    "bash <<'EOF'\nset -e\ngit commit -m 'docs: iii call x::y'\nEOF",
    "bash -lc \"rg -n 'iii call x::y' docs\"",
    "cargo run --example call -- orders::list",
    "make -C iii test",
    "ps aux | grep '[i]ii' | awk '{print $2}'",
];
