//! A widget's TSX to one script, without Node: OXC reads, takes the types off
//! and prints, and `jsx` does Solid's part, equal to what
//! `babel-preset-solid` gives (`tests/babel.rs`).
//!
//! It is held to nobody's word: the source is written by an agent, which may
//! have read a stranger's page. So `child` runs it in a process of its own, and
//! nothing here is what keeps a widget from reaching the engine (`broker`).

pub mod check;
pub mod child;
pub mod jsx;
pub mod sdk;

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{
    ExportDefaultDeclaration, ExportDefaultDeclarationKind, ImportDeclaration,
    ImportDeclarationSpecifier, Program, Statement,
};
use oxc_ast_visit::Visit;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_diagnostics::OxcDiagnostic;
use oxc_parser::Parser;
use oxc_semantic::{Scoping, SemanticBuilder};
use oxc_span::{GetSpan, SourceType, Span};
use oxc_transformer::{TransformOptions, Transformer};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::sdk::{Since, TABLE};

pub const SDK: &str = "@iii-dev/native-ui";
pub const RENDERER: &str = "@iii-dev/native-ui/renderer";
/// What a widget may import. The renderer is for the compiled JSX alone.
pub const MODULES: [&str; 3] = [SDK, "solid-js", "solid-js/store"];

/// How deep a source may nest. What a person writes stays under 80; a phone's
/// own parser stops not far above this.
const DEEPEST: usize = 400;
/// Its default export, when it has no name of its own.
const MAIN: &str = "$default";

/// Something to say about the source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diag {
    /// Where in it, when it is about one place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    pub message: String,
    /// What to do about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

impl Diag {
    pub fn at(span: Span, message: impl Into<String>) -> Self {
        Self {
            start: Some(span.start),
            ..Self::about(message)
        }
    }

    /// Of the whole file.
    pub fn about(message: impl Into<String>) -> Self {
        Self {
            start: None,
            message: message.into(),
            help: None,
        }
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    fn of(diagnostic: &OxcDiagnostic) -> Self {
        let first = diagnostic.labels.first();
        Self {
            start: first.map(|label| label.offset()),
            message: diagnostic.message.to_string(),
            help: diagnostic.help.as_ref().map(ToString::to_string),
        }
    }

    /// As an agent reads it: where, what, the line, and what to do.
    pub fn say(&self, source: &str) -> String {
        let help = self.help.as_ref();
        let help = help.map_or(String::new(), |help| format!("\n    {help}"));
        let Some(start) = self.start else {
            return format!("{}{help}", self.message);
        };
        let (line, column) = place(source, start);
        let text = source.lines().nth(line - 1).unwrap_or_default().trim();
        let shown: String = text.chars().take(120).collect();
        format!("{line}:{column} {}\n    | {shown}{help}", self.message)
    }
}

/// `3:14`, both from 1, the column in characters.
pub fn place(source: &str, at: u32) -> (usize, usize) {
    let before = source.get(..at as usize).unwrap_or(source);
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |end| end + 1);
    (line, before[start..].chars().count() + 1)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Options {
    /// `import … from '@iii-dev/native-ui/renderer'`, for a bundler, and nothing
    /// checked: what Babel gives, for comparing with it.
    #[serde(default)]
    pub modules: bool,
    /// What the widget may call and observe, by its own list.
    #[serde(default)]
    pub calls: Vec<String>,
    #[serde(default)]
    pub observes: Vec<String>,
    /// It is a page of its own, of several blocks.
    #[serde(default)]
    pub page: bool,
    /// What people call the widget.
    #[serde(default)]
    pub title: String,
    /// It in words.
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Built {
    /// It takes the SDK from `$sdk`, which `sdk::SCRIPT` leaves there.
    pub code: String,
    /// The catalogue that an app needs for what it uses.
    pub catalog: u32,
    pub warnings: Vec<Diag>,
}

/// Compiles on this thread, which needs a stack as deep as the source nests.
pub fn compile(source: &str, options: &Options) -> Result<Built, Vec<Diag>> {
    compile_by(&TABLE.since, source, options)
}

fn compile_by(since: &Since, source: &str, options: &Options) -> Result<Built, Vec<Diag>> {
    let arena = Allocator::default();
    let read = Parser::new(&arena, source, SourceType::tsx()).parse();
    if !read.diagnostics.is_empty() {
        return Err(read.diagnostics.iter().map(Diag::of).collect());
    }
    let program = read.program;
    too_deep(&program)?;
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&program);
    if !semantic.diagnostics.is_empty() {
        return Err(semantic.diagnostics.iter().map(Diag::of).collect());
    }
    let scoping = semantic.semantic.into_scoping();

    let mut wrong = Vec::new();
    let mut warnings = Vec::new();
    let mut linked = Linked::default();
    let mut catalog = since.least;
    if !options.modules {
        catalog = check::check(
            source,
            &program,
            &scoping,
            options,
            since,
            &mut wrong,
            &mut warnings,
        );
        for statement in &program.body {
            linked.statement(statement, &scoping, &mut wrong);
        }
        if linked.main.is_none() && !linked.exports_something {
            let end = Span::empty(source.trim_end().len() as u32);
            wrong.push(
                Diag::at(
                    end,
                    "the file exports no component, so nothing would be drawn.",
                )
                .help("End it with: export default function Main() { return <Column>…</Column> }"),
            );
        }
        if !wrong.is_empty() {
            wrong.sort_by_key(|diag| diag.start);
            return Err(wrong);
        }
    }

    // The JSX, as text that keeps its lines.
    let mut starts = vec![0u32];
    let ends = source
        .bytes()
        .enumerate()
        .filter(|(_, byte)| *byte == b'\n');
    starts.extend(ends.map(|(at, _)| at as u32 + 1));
    let once = program
        .comments
        .iter()
        .filter(|comment| comment.content_span().source_text(source).trim() == "@once")
        .map(|comment| comment.attached_to)
        .collect();
    let mut jsx = jsx::Jsx::new(source, &scoping, once, &starts);
    jsx.program(&program, &linked.instead);
    if !jsx.diags.is_empty() {
        return Err(jsx.diags);
    }
    let helpers = |between: &str| {
        let names = jsx
            .helpers
            .iter()
            .map(|name| format!("{name}{between}_${name}"));
        names.collect::<Vec<_>>().join(", ")
    };
    let head = match options.modules {
        true if jsx.helpers.is_empty() => String::new(),
        true => format!("import {{ {} }} from \"{RENDERER}\";", helpers(" as ")),
        false => format!("const {{ {} }} = $sdk[\"{RENDERER}\"];", helpers(": ")),
    };
    let typed = format!("{head}{}", jsx.out);
    let code = without_types(&typed, options.modules, &starts)?;
    let code = match &linked.main {
        None => code,
        Some(main) => {
            let about = json!({ "title": options.title, "text": options.text, "catalog": catalog });
            format!(
                "(function($sdk){{\"use strict\";{code}\n$sdk.show({main}, {about});}})($sdk);\n"
            )
        }
    };
    Ok(Built {
        code,
        catalog,
        warnings,
    })
}

/// The types off, and printed.
fn without_types(typed: &str, modules: bool, starts: &[u32]) -> Result<String, Vec<Diag>> {
    let arena = Allocator::default();
    let kind = SourceType::ts().with_module(modules);
    let read = Parser::new(&arena, typed, kind).parse();
    // An error here is of this compiler: the text its first half wrote doesn't
    // read. It is on the line it came from.
    let ours = |diagnostic: &OxcDiagnostic| {
        let diag = Diag::of(diagnostic);
        let line = diag.start.map(|start| place(typed, start).0 - 1);
        Diag {
            start: line.map(|line| starts[line.min(starts.len() - 1)]),
            message: format!("this can't be compiled: {}", diag.message),
            help: Some("Write it in a simpler way.".to_string()),
        }
    };
    if !read.diagnostics.is_empty() {
        return Err(read.diagnostics.iter().map(ours).collect());
    }
    let mut program = read.program;
    let semantic = SemanticBuilder::new()
        .with_excess_capacity(2.0)
        .with_enum_eval(true)
        .build(&program);
    let options = TransformOptions::default();
    let done = Transformer::new(&arena, Path::new("widget.ts"), &options)
        .build_with_scoping(semantic.semantic.into_scoping(), &mut program);
    if !done.diagnostics.is_empty() {
        return Err(done.diagnostics.iter().map(ours).collect());
    }
    let printed = Codegen::new()
        .with_options(CodegenOptions {
            // The names stay, so that an error on a device says them.
            minify: false,
            ..CodegenOptions::default()
        })
        .build(&program);
    Ok(printed.code)
}

fn too_deep(program: &Program) -> Result<(), Vec<Diag>> {
    #[derive(Default)]
    struct Depth {
        now: usize,
        over: Option<Span>,
    }
    impl<'a> Visit<'a> for Depth {
        fn enter_node(&mut self, kind: AstKind<'a>) {
            self.now += 1;
            if self.now > DEEPEST {
                self.over.get_or_insert(kind.span());
            }
        }
        fn leave_node(&mut self, _: AstKind<'a>) {
            self.now -= 1;
        }
    }
    let mut depth = Depth::default();
    depth.visit_program(program);
    match depth.over {
        None => Ok(()),
        Some(span) => {
            Err(vec![Diag::at(span, "the file nests too deep here.").help(
                "Take what is inside into a component or a function of its own.",
            )])
        }
    }
}

/// The modules' part, without modules: imports are taken from `$sdk`, and the
/// default export is the component that is shown.
#[derive(Default)]
struct Linked {
    /// What stands in the place of a part of the source, in order.
    instead: Vec<(Span, String)>,
    /// What the component is called.
    main: Option<String>,
    /// Something else was wrong with what it exports, and was said.
    exports_something: bool,
}

impl Linked {
    fn statement(&mut self, statement: &Statement, scoping: &Scoping, wrong: &mut Vec<Diag>) {
        match statement {
            Statement::ImportDeclaration(import) => match imported(import, scoping) {
                Ok(text) => self.instead.push((import.span, text)),
                Err(diag) => wrong.push(diag),
            },
            Statement::ExportDefaultDeclaration(export) => match self.component(export) {
                Ok(main) => self.main = Some(main),
                Err(diag) => {
                    self.exports_something = true;
                    wrong.push(diag);
                }
            },
            other if other.is_module_declaration() => {
                let word = Span::sized(other.span().start, "export".len() as u32);
                wrong.push(
                    Diag::at(word, "a widget exports its component and nothing else.").help(
                        "Take `export` off, and keep one: export default function Main() { … }",
                    ),
                );
            }
            _ => {}
        }
    }

    fn component(&mut self, export: &ExportDefaultDeclaration) -> Result<String, Diag> {
        let kept = export.declaration.span();
        let word = Span::new(export.span.start, kept.start);
        let named = match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                function.id.as_ref().map(|id| id.name.to_string())
            }
            ExportDefaultDeclarationKind::ClassDeclaration(_)
            | ExportDefaultDeclarationKind::TSInterfaceDeclaration(_)
            | ExportDefaultDeclarationKind::JSXElement(_)
            | ExportDefaultDeclarationKind::JSXFragment(_)
            | ExportDefaultDeclarationKind::ObjectExpression(_) => {
                return Err(
                    Diag::at(word, "the default export is the widget's component.").help(
                        "Write: export default function Main() { return <Column>…</Column> }",
                    ),
                );
            }
            _ => None,
        };
        if let Some(name) = named {
            self.instead.push((word, String::new()));
            return Ok(name);
        }
        self.instead.push((word, format!("const {MAIN} = ")));
        // `export default function () {}` needs none at its end.
        let end = Span::empty(export.span.end);
        self.instead.push((end, ";".to_string()));
        Ok(MAIN.to_string())
    }
}

/// `import { A, B as C } from '@iii-dev/native-ui'` as
/// `const { A, B: C } = $sdk[…];`.
fn imported(import: &ImportDeclaration, scoping: &Scoping) -> Result<String, Diag> {
    let from = import.source.value.as_str().unwrap_or_default();
    if !MODULES.contains(&from) {
        let what =
            format!("'{from}' can't be imported: a widget is one file and has only the SDK.");
        return Err(Diag::at(import.source.span, what)
            .help(format!("Import from '{SDK}', or write it in this file.")));
    }
    if import.import_kind.is_type() {
        return Ok(String::new());
    }
    let mut names = Vec::new();
    for specifier in import.specifiers.iter().flatten() {
        match specifier {
            ImportDeclarationSpecifier::ImportSpecifier(one) => {
                let is_value = |id| {
                    let mut references = scoping.get_resolved_reference_ids(id).iter();
                    references.any(|id| scoping.get_reference(*id).is_value())
                };
                let used = one.local.symbol_id.get().is_none_or(is_value);
                if !one.import_kind.is_type() && used {
                    names.push(format!("{}: {}", one.imported.name(), one.local.name));
                }
            }
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(all) => {
                let from = jsx::quote(from);
                return Ok(format!("const {} = $sdk[{from}];", all.local.name));
            }
            ImportDeclarationSpecifier::ImportDefaultSpecifier(one) => {
                let help = format!("Write: import {{ {} }} from '{from}'", one.local.name);
                return Err(
                    Diag::at(one.span, format!("'{from}' has no default export.")).help(help),
                );
            }
        }
    }
    if names.is_empty() {
        return Ok(String::new());
    }
    let (names, from) = (names.join(", "), jsx::quote(from));
    Ok(format!("const {{ {names} }} = $sdk[{from}];"))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
