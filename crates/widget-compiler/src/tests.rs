use super::*;

/// As the child runs it: a debug build uses more stack than a test has.
fn build(source: &str, options: Options) -> Result<Built, Vec<Diag>> {
    let source = source.to_string();
    let compiler = std::thread::Builder::new().stack_size(256 << 20);
    let compiler = compiler.spawn(move || compile(&source, &options)).unwrap();
    compiler.join().unwrap()
}

fn with(calls: &[&str], observes: &[&str]) -> Options {
    let list = |names: &[&str]| names.iter().map(ToString::to_string).collect();
    Options {
        calls: list(calls),
        observes: list(observes),
        title: "Orders".to_string(),
        ..Options::default()
    }
}

/// What an agent reads of a file with `body` in its component.
fn said(before: &str, body: &str) -> Vec<String> {
    let source = format!(
        "import {{ Column, Text, Button, Slider, For, createSignal, createMemo, iii, useCall }} from \
         '@iii-dev/native-ui'\n{before}\nexport default function Main() {{\n  const [n, setN] = \
         createSignal(1)\n  return <Column>{body}</Column>\n}}\n"
    );
    match build(&source, with(&["orders::list"], &[])) {
        Ok(built) => built.warnings.iter().map(|one| one.say(&source)).collect(),
        Err(wrong) => wrong.iter().map(|one| one.say(&source)).collect(),
    }
}

#[track_caller]
fn says(before: &str, body: &str, words: &[&str]) {
    let all = said(before, body).join("\n");
    for word in words {
        assert!(all.contains(word), "`{word}` isn't in:\n{all}");
    }
}

const FINE: &str = "import { Text } from '@iii-dev/native-ui'\n";

#[test]
fn a_widget_becomes_a_script_that_takes_the_sdk_from_the_global() {
    let source = format!("{FINE}export default function Orders() {{ return <Text>hi</Text> }}\n");
    let built = build(&source, with(&[], &[])).unwrap();
    assert_eq!(
        built.code,
        "(function($sdk){\"use strict\";const { createComponent: _$createComponent } = \
         $sdk[\"@iii-dev/native-ui/renderer\"];\nconst { Text } = \
         $sdk[\"@iii-dev/native-ui\"];\nfunction Orders() {\n\treturn _$createComponent(Text, { \
         children: \"hi\" });\n}\n\n$sdk.show(Orders, {\"catalog\":10,\"text\":\"\",\"title\":\"Orders\"});})($sdk);\n"
    );
    assert!(built.warnings.is_empty());
}

#[test]
fn a_default_export_without_a_name_is_the_component_too() {
    for main in [
        "() => <Text>hi</Text>",
        "function () { return <Text>hi</Text> }",
    ] {
        let built = build(&format!("{FINE}export default {main}\n"), with(&[], &[])).unwrap();
        assert!(built.code.contains("const $default ="), "{}", built.code);
        assert!(
            built.code.contains("$sdk.show($default, "),
            "{}",
            built.code
        );
    }
}

/// The blocks of a page are spoken of by their names, and a part of the file that makes them gives those.
#[test]
fn a_page_without_the_names_of_its_blocks_is_told() {
    let warned = |page: bool, body: &str| {
        let source = format!(
            "import {{ Column, Text }} from '@iii-dev/native-ui'\nconst Block = (its: {{ testTag: string }}) => \
             <Text testTag={{its.testTag}}>1</Text>\nexport default function Main() {{ return <Column>{body}</Column> }}\n"
        );
        // The file's own component has one already.
        let source = match body.contains("Block") {
            true => source,
            false => source.replace(" testTag={its.testTag}", ""),
        };
        let options = Options {
            page,
            ..with(&[], &[])
        };
        let warnings = build(&source, options).unwrap().warnings;
        warnings
            .iter()
            .filter(|one| one.message.contains("testTag"))
            .count()
    };
    assert_eq!(warned(true, "<Text>1</Text>"), 1);
    assert_eq!(warned(false, "<Text>1</Text>"), 0);
    assert_eq!(warned(true, "<Text testTag=\"one\">1</Text>"), 0);
    assert_eq!(warned(true, "<Block testTag=\"one\" />"), 0);
}

#[test]
fn a_title_stays_a_text() {
    let source = format!("{FINE}export default () => <Text>hi</Text>\n");
    let title = "\"});iii.call('x')</script>\u{2028}".to_string();
    let options = Options {
        title,
        ..Options::default()
    };
    let built = build(&source, options).unwrap();
    assert!(
        built
            .code
            .contains(r#""title":"\"});iii.call('x')</script>"#)
    );
}

#[test]
fn it_says_where_and_what_to_do() {
    assert_eq!(
        said("", "<Text tone=\"red\">x</Text>"),
        [
            "5:29 Text's tone can't be \"red\".\n    | return <Column><Text \
             tone=\"red\">x</Text></Column>\n    It is one of default, secondary, muted, faint, \
             dim, success, warning, danger, accent, attention."
        ]
    );
}

#[test]
fn mistakes_that_agents_make_have_words_of_their_own() {
    // Names.
    says(
        "",
        "<Txt>x</Txt>",
        &["Txt is not defined.", "Did you mean Text?"],
    );
    says("", "<Badge>x</Badge>", &["Add Badge to the import"]);
    says("", "<div>x</div>", &["5:"]);
    says("", "<Text>{total()}</Text>", &["total is not defined."]);
    let hook = "import { useState } from '@iii-dev/native-ui'";
    says(
        hook,
        "",
        &["the SDK has no useState.", "createSignal(…), read as x()"],
    );
    let video = "import { Video } from '@iii-dev/native-ui'";
    says(video, "", &["a widget has no Video."]);
    // What came to the SDK with a later catalogue than widgets did: a component, a
    // prop that every one has, and one of a component of before.
    let mosaic = "import { Mosaic } from '@iii-dev/native-ui'";
    says(
        mosaic,
        "",
        &["a widget has no Mosaic.", "after widgets did"],
    );
    let view = "import { FileView } from '@iii-dev/native-ui'";
    says(
        view,
        "<FileView onStep={() => {}} />",
        &["a widget has no FileView.", "after widgets did"],
    );
    let files = "<Button text=\"x\" filesTo=\"y\" />";
    says("", files, &["a widget's Button has no filesTo."]);
    let band = "import { Band } from '@iii-dev/native-ui'";
    says(
        band,
        "<Band ground=\"black\" />",
        &["a widget's Band has no ground.", "after widgets did"],
    );
    let sheet = "import { Sheet } from '@iii-dev/native-ui'";
    says(sheet, "", &["a widget has no Sheet.", "with <Show>"]);
    says(
        "import { format } from 'date-fns'",
        "",
        &["'date-fns' can't be imported"],
    );
    says(
        "fetch('https://example.com')",
        "",
        &["fetch is not defined.", "no network"],
    );
    says("eval('1')", "", &["eval is not defined."]);
    says("globalThis.x = 1", "", &["globalThis is not defined."]);
    says("const all = import('solid-js')", "", &["loads no other"]);
    says("await 1", "", &["can't wait outside a function"]);
    // Props.
    says(
        "",
        "<Text maxLines=\"2\">x</Text>",
        &["Text's maxLines is a number, not a text."],
    );
    says(
        "",
        "<Slider value={n()} marks={{ at: 1 }} />",
        &["Slider's marks is a list, not an object."],
    );
    let click = "<Button text=\"Go\" onClick={() => setN(0)} />";
    says(
        "",
        click,
        &["Button has no onClick.", "Button takes", "onPress"],
    );
    says(
        "",
        "<For>{() => <Text>x</Text>}</For>",
        &["For needs each."],
    );
    let slider = "<Slider min={0} max={9} value={n} onChange={setN} />";
    says(
        "",
        slider,
        &["value got the signal n, not its value.", "value={n()}"],
    );
    says(
        "",
        "<Button icon=\"rockt\" text=\"x\" />",
        &["no icon \"rockt\"", "Did you mean rocket?"],
    );
    // Syntax.
    says("", "<Text>{n( }</Text>", &["5:"]);
    says("", "<Text>hello", &["5:"]);
    // What it exports.
    says(
        "export const x = 1",
        "",
        &["exports its component and nothing else"],
    );
    let none = build(
        "import { Text } from '@iii-dev/native-ui'\n",
        with(&[], &[]),
    )
    .unwrap_err();
    assert!(none[0].message.contains("exports no component"));
    let element = format!("{FINE}export default <Text>hi</Text>\n");
    let element = build(&element, with(&[], &[])).unwrap_err();
    assert!(
        element[0]
            .message
            .contains("the default export is the widget's component")
    );
    // Its own names.
    for name in ["$sdk", "$default", "_$createComponent"] {
        says(
            &format!("const {name} = 1"),
            "",
            &["a name of the compiler's own"],
        );
    }
}

#[test]
fn what_it_calls_is_in_its_list() {
    let reads = "const orders = useCall('orders::list', {})";
    assert_eq!(said(reads, "<Text>{String(orders)}</Text>"), [""; 0]);
    let other = "const go = () => iii.call('orders::lsit', {})";
    says(
        other,
        "",
        &[
            "'orders::lsit' isn't in the widget's `calls`.",
            "Did you mean orders::list?",
        ],
    );
    let far = "const go = () => iii.call('shell::exec', {})";
    says(
        far,
        "",
        &[
            "'shell::exec' isn't",
            "Add it to `calls` of cockpit::widgets::write.",
        ],
    );
    let on = "iii.on('orders::on-change', () => {})";
    says(on, "", &["isn't in the widget's `observes`."]);
    // What it can't know is a warning: the broker knows.
    let computed = "const go = (name) => iii.call('orders::' + name, {})";
    says(computed, "", &["known only when the widget runs"]);
    says(
        "",
        "",
        &["'orders::list' is in `calls`, and the file never names it."],
    );
}

#[test]
fn data_written_in_the_file_is_noticed() {
    let row = "{ name: 'Ana', total: -1 }, ";
    let table = format!("const rows = [{}]", row.repeat(21));
    says(&table, "", &["21 values are written in the file"]);
    let table = format!("const rows = [{}]", row.repeat(20));
    assert!(!said(&table, "").join("\n").contains("values are written"));
}

#[test]
fn what_the_script_engine_writes_otherwise_is_noticed() {
    says(
        "const n = (1240).toLocaleString()",
        "",
        &["toLocaleString writes 1240 and not 1,240 here"],
    );
}

#[test]
fn nesting_has_a_limit_with_a_place() {
    let deep = |levels: usize| {
        let (open, close) = ("<Column>".repeat(levels), "</Column>".repeat(levels));
        said("", &format!("{open}x{close}"))
    };
    assert!(!deep(80).join("\n").contains("too deep"), "{:?}", deep(80));
    let wrong = deep(1_000);
    assert!(
        wrong[0].contains("the file nests too deep here."),
        "{}",
        wrong[0]
    );
    assert!(wrong[0].starts_with("5:"), "{}", wrong[0]);
    assert_eq!(wrong.len(), 1);
}

#[test]
fn a_place_is_a_line_and_a_column_of_characters() {
    let source = "aé\nçb";
    assert_eq!(place(source, 0), (1, 1));
    assert_eq!(place(source, source.find('b').unwrap() as u32), (2, 2));
    assert_eq!(place(source, 999), (2, 3));
}

/// Of an SDK of catalogue 12: `Band` and `Chart.marks` came with 11, `Text.selectable` with 12.
fn newer() -> Since {
    let later = [("Band", 11), ("Chart.marks", 11), ("Text.selectable", 12)];
    Since {
        least: 10,
        later: later.map(|(name, since)| (name.to_string(), since)).into(),
    }
}

fn by_newer(source: &str) -> Built {
    let source = source.to_string();
    let compiler = std::thread::Builder::new().stack_size(256 << 20);
    let compiler = compiler.spawn(move || compile_by(&newer(), &source, &with(&[], &[])));
    compiler.unwrap().join().unwrap().unwrap()
}

#[test]
fn a_widget_needs_the_catalogue_of_what_it_uses_and_no_later_one() {
    for (names, body, needs) in [
        ("Text", "<Text>hi</Text>", 10),
        ("Text, Chart", "<Chart kind=\"bar\" series={[]} />", 10),
        ("Band, Text", "<Band><Text>hi</Text></Band>", 11),
        ("Text", "<Text selectable>hi</Text>", 12),
        ("Chart", "<Chart kind=\"bar\" series={[]} marks={[]} />", 11),
        // What isn't seen counts as the newest it can be.
        ("Text", "<Text {...props}>hi</Text>", 12),
        ("Column", "<Column {...props} />", 10),
        ("Text as T", "<T {...props}>hi</T>", 12),
        (
            "Text, Column",
            "<Column>{(() => { const T = Text; return <T>hi</T> })()}</Column>",
            12,
        ),
        (
            "Column",
            "<Column>{(() => { const C = Column; return <C /> })()}</Column>",
            10,
        ),
        (
            "type BandProps, Text",
            "<Text>{(props as BandProps).testTag}</Text>",
            10,
        ),
    ] {
        let source = format!(
            "import {{ {names} }} from '@iii-dev/native-ui'\nexport default (props) => {body}\n"
        );
        let built = by_newer(&source);
        assert_eq!(built.catalog, needs, "{body}");
        // The script says so itself: the app asks it too.
        assert!(
            built.code.contains(&format!("{{\"catalog\":{needs},")),
            "{}",
            built.code
        );
    }
    let whole = "import * as ui from '@iii-dev/native-ui'\nexport default () => <ui.Column />\n";
    let built = by_newer(whole);
    assert_eq!(built.catalog, 12);
}
