//! Sources that no agent writes by mistake. The compiler runs in a process of
//! its own: whatever they do to it, the worker gets words back in time, and
//! compiles the next one.

use std::time::{Duration, Instant};

use iii_widget_compiler::child::{Broken, Compiler};
use iii_widget_compiler::{Built, Options};

/// What `cockpit::widgets::write` takes at most.
const LARGEST: usize = 64 << 10;

fn compiler() -> Compiler {
    Compiler::new(env!("CARGO_BIN_EXE_widget-compiler").into())
}

async fn compile(compiler: &Compiler, body: &str, calls: &[&str]) -> Result<Built, String> {
    let source = format!(
        "import {{ Column, Text, iii }} from '@iii-dev/native-ui'\n{body}\n\
         export default function Main() {{\n  return <Text>Hello, Mira</Text>\n}}\n"
    );
    let options = Options {
        calls: calls.iter().map(ToString::to_string).collect(),
        title: "Hello".to_string(),
        ..Options::default()
    };
    match compiler.compile(&source, &options).await {
        Ok(built) => Ok(built),
        Err(Broken::Source(wrong)) => {
            let all: Vec<_> = wrong.iter().map(|one| one.say(&source)).collect();
            Err(all.join("\n"))
        }
        Err(Broken::Compiler(why)) => panic!("not the source's fault: {why}"),
    }
}

/// `{before}{open × n}{middle}{close × n}{after}`, as large as a source may be.
fn nested(before: &str, open: &str, middle: &str, close: &str) -> String {
    let times = (LARGEST - 300) / (open.len() + close.len());
    let (open, close) = (open.repeat(times), close.repeat(times));
    format!("{before}{open}{middle}{close}")
}

#[tokio::test]
async fn nesting_without_end_is_refused_in_time() {
    let compiler = compiler();
    let sources = [
        nested("const x = ", "[", "1", "]"),
        nested("const x = ", "[", "", ""),
        nested("const x = ", "(", "1", ")"),
        nested("const x = ", "!", "1", ""),
        nested("const x = ", "1+", "1", ""),
        nested("const x = ", "{a:", "1", "}"),
        nested("const x = ", "()=>", "1", ""),
        nested("const x = ", "`${", "1", "}`"),
        nested("const x = ", "f(", "1", ")"),
        nested("const x = a", ".b", "", ""),
        nested("const x = ", "a?b:", "1", ""),
        nested("", "{", "", "}"),
        nested("", "if(a)", ";", ""),
        nested("", "function f(){", "", "}"),
        nested("type X = ", "[", "1", "]"),
        nested("type X = ", "A<", "1", ">"),
        nested("const x = () => ", "<Column>", "", "</Column>"),
        nested("const x = () => ", "<>", "", "</>"),
        nested("const x = () => ", "<Column header={", "1", "}/>"),
    ];
    for source in &sources {
        let started = Instant::now();
        let refused = compile(&compiler, source, &[]).await.unwrap_err();
        let start = &source[..30];
        assert!(started.elapsed() < Duration::from_secs(10), "{start}");
        // Words for an agent, and not its own file sent back to it.
        assert!(refused.len() < 4_000, "{start}: {}", refused.len());
        assert!(!refused.is_empty(), "{start}");
    }
    assert!(compile(&compiler, "", &[]).await.is_ok());
}

#[tokio::test]
async fn what_is_only_large_compiles() {
    let compiler = compiler();
    let long = "a".repeat(LARGEST - 400);
    let rows = "<Text>x</Text>".repeat(4_000);
    let names: String = (0..4_000).map(|n| format!("const n{n}={n}\n")).collect();
    for source in [
        format!("const x = '{long}'"),
        format!("const x = `{long}`"),
        format!("// {long}"),
        format!("const {long} = 1"),
        format!("const x = /{long}/"),
        format!("const rows = () => <Column>{rows}</Column>"),
        names,
    ] {
        let built = compile(&compiler, &source, &[]).await;
        let start = &source[..30];
        assert!(built.is_ok(), "{start}: {}", built.unwrap_err());
        let built = built.unwrap();
        assert!(built.code.len() < 1 << 20, "{start}: {}", built.code.len());
    }
}

/// The compiler reads the names: what it can't read, or what is no part of the
/// SDK, it doesn't take. This is help for an author: what holds a widget is
/// tested in `whole.rs`.
#[tokio::test]
async fn names_made_to_escape_are_refused() {
    let compiler = compiler();
    for (source, words) in [
        ("iii.call('state::set', {})", "state::set"),
        ("globalThis.__iiiui_request(1, {})", "globalThis"),
        ("__iiiui_request(1, {})", "__iiiui_request"),
        ("$sdk.show", "$sdk"),
        ("eval('1')", "eval"),
        ("new Function('return this')()", "Function"),
        ("Function('return this')()", "Function"),
        ("import('@iii-dev/native-ui')", ""),
        ("import.meta", "import.meta"),
        ("import x from 'https://example.com/x.js'", ""),
        ("import { use } from '@iii-dev/native-ui/renderer'", ""),
        ("import '@iii-dev/native-ui/host'", ""),
        ("export * from 'solid-js'", ""),
        ("export { x } from 'solid-js'", ""),
        ("fetch('https://example.com')", "fetch"),
        ("new WebSocket('wss://example.com')", "WebSocket"),
        ("process.env", "process"),
        ("require('fs')", "require"),
        ("window.x", "window"),
        ("self.x", "self"),
        ("with (iii) { call('state::set') }", ""),
        ("await 1", ""),
        ("\\u0065val('1')", "eval"),
    ] {
        match compile(&compiler, source, &["photos::pause"]).await {
            Ok(_) => panic!("compiled: {source}"),
            Err(said) => assert!(said.contains(words), "{source}: {said}"),
        }
    }
}

/// A name put together as the widget runs can't be read: these compile, and
/// each of them ends at the broker, which goes by the widget's list.
#[tokio::test]
async fn a_name_it_cant_read_is_for_the_broker() {
    let compiler = compiler();
    for source in [
        "iii['call']('state::set', {})",
        "iii[`ca${'ll'}`]('state::set', {})",
        "const { call } = iii; call('state::set', {})",
        "const f = iii.call; f('state::set', {})",
        "iii.call('state::' + 'set', {})",
        "iii.call(`state::${'set'}`, {})",
    ] {
        assert!(compile(&compiler, source, &[]).await.is_ok(), "{source}");
    }
}

/// Two bundles never see each other's names, nor can one end its own wrapper.
#[tokio::test]
async fn a_bundle_is_one_function_with_the_sdk_in_its_hand() {
    let compiler = compiler();
    for source in [
        "const x = '});globalThis.hers = 1;(function(){'",
        "const x = `});hers = 1;(function(){`",
        "// });hers = 1;(function(){",
        "/* });hers = 1;(function(){ */",
        "const x = /\\}\\);hers = 1;\\(function\\(\\)\\{/",
    ] {
        let built = compile(&compiler, source, &[]).await.unwrap();
        assert!(built.code.starts_with("(function($sdk){\"use strict\";"));
        assert!(built.code.ends_with("})($sdk);\n"));
        // Read again as a script: one statement and no more.
        assert_eq!(statements(&built.code), 1, "{source}");
    }
}

fn statements(code: &str) -> usize {
    let arena = oxc_allocator::Allocator::default();
    let read = oxc_parser::Parser::new(&arena, code, oxc_span::SourceType::cjs()).parse();
    assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
    read.program.body.len()
}
