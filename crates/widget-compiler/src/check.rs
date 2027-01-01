//! What can be said about a widget without a type checker: its names against
//! the SDK's, its JSX against the table of the SDK's components, and what it
//! calls against its own list.

use std::collections::{HashMap, HashSet};

use oxc_ast::ast::{
    Argument, AwaitExpression, BindingIdentifier, BindingPattern, CallExpression, Expression,
    Function, IdentifierReference, ImportDeclarationSpecifier, ImportExpression, ImportMeta,
    JSXAttributeItem, JSXAttributeValue, JSXChild, JSXElement, JSXElementName, JSXExpression,
    JSXOpeningElement, LogicalOperator, Program, Statement, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use oxc_syntax::symbol::SymbolId;

use super::{Diag, Options, SDK, jsx};
use crate::sdk::{Component, Since, TABLE};

/// What the VM has besides ECMAScript, and what of it a widget has a use for.
const GLOBALS: &str = "console setTimeout clearTimeout setInterval clearInterval queueMicrotask performance \
undefined NaN Infinity Object Array Number String Boolean Symbol Math JSON Date RegExp Error \
AggregateError EvalError RangeError ReferenceError SyntaxError TypeError URIError Map Set WeakMap WeakSet WeakRef \
FinalizationRegistry Promise Proxy Reflect BigInt ArrayBuffer DataView Int8Array Uint8Array \
Uint8ClampedArray Int16Array Uint16Array Int32Array Uint32Array Float32Array Float64Array BigInt64Array \
BigUint64Array Iterator parseInt parseFloat isNaN isFinite encodeURIComponent decodeURIComponent encodeURI decodeURI \
arguments";

/// What every component takes: said once, and not for each.
const COMMON: [&str; 9] = [
    "visible",
    "testTag",
    "a11yLabel",
    "weight",
    "width",
    "height",
    "padding",
    "alignSelf",
    "ref",
];

/// The components that JSX finds without an import.
const BY_ITSELF: [&str; 8] = [
    "For",
    "Show",
    "Index",
    "Match",
    "Switch",
    "ErrorBoundary",
    "Suspense",
    "SuspenseList",
];

/// A list of literals longer than this is data, which comes from a function.
const LONGEST_TABLE: usize = 20;

/// What agents reach for and isn't here, with what is.
fn absent(name: &str) -> Option<&'static str> {
    Some(match name {
        "fetch" | "XMLHttpRequest" | "WebSocket" | "EventSource" => {
            "A widget has no network. Ask a worker, by a function in `calls`: iii.call('orders::list', { … })"
        }
        "document" | "window" | "navigator" | "location" | "HTMLElement" => {
            "There is no page here. Draw with the SDK's components."
        }
        "localStorage" | "sessionStorage" | "indexedDB" => {
            "A widget keeps nothing by itself. Keep it with a worker, by a function in `calls`."
        }
        "URL" | "URLSearchParams" => "Use parseUrl from the SDK.",
        "Intl" => {
            "Send the instant: Timestamp, Countdown and Timeline write it as the person reads it."
        }
        "alert" | "confirm" | "prompt" => {
            "A widget asks nothing by itself: the app asks before a call that needs the person's yes."
        }
        "require" | "process" | "Buffer" | "module" => "There is no Node here.",
        "eval" | "Function" => "Text can't become code here.",
        "globalThis" => {
            "There is nothing there for a widget. What it uses is imported from the SDK."
        }
        "React" => "This is Solid: createSignal, createMemo and createEffect, from the SDK.",
        "useState" => "This is Solid: const [x, setX] = createSignal(…), read as x().",
        "useEffect" => "This is Solid: createEffect(() => { … }), with no list of dependencies.",
        "useMemo" => "This is Solid: const x = createMemo(() => …), read as x().",
        "useRef" => "This is Solid: let node; … ref={(n) => (node = n)}",
        _ => return None,
    })
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let changed = last + usize::from(!x.eq_ignore_ascii_case(y));
            let new = changed.min(row[j] + 1).min(row[j + 1] + 1);
            last = row[j + 1];
            row[j + 1] = new;
        }
    }
    row[b.len()]
}

/// The name meant by one that is nearly it.
pub fn closest<'t>(name: &str, of: impl Iterator<Item = &'t str>) -> Option<&'t str> {
    if name.len() > 60 {
        return None;
    }
    let near = |(distance, _): &(usize, &str)| *distance <= (name.len() / 3).max(1);
    let all = of.map(|one| (distance(name, one), one));
    all.min().filter(near).map(|(_, one)| one)
}

fn did_you_mean(name: &str) -> String {
    format!("Did you mean {name}?")
}

fn values() -> impl Iterator<Item = &'static str> {
    TABLE.values.iter().map(String::as_str)
}

struct Check<'s> {
    source: &'s str,
    scoping: &'s Scoping,
    options: &'s Options,
    since: &'s Since,
    /// The catalogue that what was seen so far needs.
    catalog: u32,
    /// The file's own name of what the SDK exports.
    sdk: HashMap<SymbolId, String>,
    /// Signals and memos, which are read by a call.
    read: HashSet<SymbolId>,
    /// The functions it names, calls and observers apart.
    named: [HashSet<String>; 2],
    /// It has a name that is known only when it runs.
    computed: [bool; 2],
    functions: usize,
    /// Some part of it has a name of its own.
    tagged: bool,
    wrong: Vec<Diag>,
    warnings: Vec<Diag>,
}

/// Says what there is to say, and gives back the catalogue that the file needs.
pub fn check(
    source: &str,
    program: &Program,
    scoping: &Scoping,
    options: &Options,
    since: &Since,
    wrong: &mut Vec<Diag>,
    warnings: &mut Vec<Diag>,
) -> u32 {
    let mut check = Check {
        source,
        scoping,
        options,
        since,
        catalog: since.least,
        sdk: HashMap::new(),
        read: HashSet::new(),
        named: Default::default(),
        computed: [false; 2],
        functions: 0,
        tagged: false,
        wrong: Vec::new(),
        warnings: Vec::new(),
    };
    check.imports(program);
    check.visit_program(program);
    check.unused();
    check.blocks();
    wrong.append(&mut check.wrong);
    warnings.append(&mut check.warnings);
    check.catalog
}

/// What the file does with a function it names.
#[derive(Clone, Copy)]
enum Does {
    Call,
    Observe,
}

impl Does {
    /// By the SDK's own name of what is called.
    fn of(name: &str) -> Option<Self> {
        match name {
            "useCall" => Some(Self::Call),
            "useObserve" => Some(Self::Observe),
            _ => None,
        }
    }

    fn list(self) -> &'static str {
        match self {
            Self::Call => "calls",
            Self::Observe => "observes",
        }
    }
}

impl Check<'_> {
    fn imports(&mut self, program: &Program) {
        let mut began = false;
        for statement in &program.body {
            let Statement::ImportDeclaration(import) = statement else {
                began = true;
                continue;
            };
            if began {
                self.wrong(import.span, "imports come first in the file.", None);
            }
            if import.source.value.as_str() != Some(SDK) {
                continue;
            }
            for specifier in import.specifiers.iter().flatten() {
                let ImportDeclarationSpecifier::ImportSpecifier(one) = specifier else {
                    // What it takes of the whole isn't followed.
                    self.needs(self.since.any());
                    continue;
                };
                let name = one.imported.name().to_string();
                if TABLE.values.contains(&name) {
                    self.needs(self.since.of(&name));
                    if let Some(id) = one.local.symbol_id.get() {
                        self.sdk.insert(id, name);
                    }
                    continue;
                }
                if let Some(instead) = TABLE.left_out.get(&name) {
                    let what = format!("a widget has no {name}.");
                    self.wrong(one.span, what, Some(instead.clone()));
                } else if !TABLE.types.contains(&name) {
                    let near = || closest(&name, values()).map(did_you_mean);
                    let help = absent(&name).map(str::to_string).or_else(near);
                    self.wrong(one.span, format!("the SDK has no {name}."), help);
                }
            }
        }
    }

    fn needs(&mut self, catalog: u32) {
        self.catalog = self.catalog.max(catalog);
    }

    fn wrong(&mut self, span: Span, message: impl Into<String>, help: Option<String>) {
        self.wrong.push(Diag {
            help,
            ..Diag::at(span, message)
        });
    }

    fn symbol(&self, id: &IdentifierReference) -> Option<SymbolId> {
        let reference = id.reference_id.get()?;
        self.scoping.get_reference(reference).symbol_id()
    }

    /// What the SDK calls it, when it comes from there.
    fn sdk_name(&self, expression: &Expression) -> Option<&str> {
        let Expression::Identifier(id) = expression else {
            return None;
        };
        self.sdk.get(&self.symbol(id)?).map(String::as_str)
    }

    /// What is called or observed, and where its name is written.
    fn reaches(&mut self, call: &CallExpression) {
        let does = match call.callee.without_parentheses() {
            Expression::StaticMemberExpression(member)
                if self.sdk_name(&member.object) == Some("iii") =>
            {
                match member.property.name.as_str() {
                    "call" => Does::Call,
                    "on" => Does::Observe,
                    _ => return,
                }
            }
            callee => match self.sdk_name(callee).and_then(Does::of) {
                Some(does) => does,
                None => return,
            },
        };
        let listed = match does {
            Does::Call => &self.options.calls,
            Does::Observe => &self.options.observes,
        };
        let at = does as usize;
        let name = call.arguments.first().and_then(Argument::as_expression);
        let written = name.and_then(|name| match name.get_inner_expression() {
            Expression::StringLiteral(text) => text.value.as_str().map(str::to_string),
            Expression::TemplateLiteral(text) => {
                let text = text.single_quasi();
                text.and_then(|text| text.as_str().map(str::to_string))
            }
            _ => None,
        });
        let span = name.map_or(call.span, GetSpan::span);
        let Some(written) = written else {
            self.computed[at] = true;
            self.warnings.push(
                Diag::at(span, "this name is known only when the widget runs.").help(format!(
                    "Only a function in `{}` is let through. Write the name out.",
                    does.list()
                )),
            );
            return;
        };
        if !listed.contains(&written) {
            let near = closest(&written, listed.iter().map(String::as_str)).map(did_you_mean);
            let add = format!("Add it to `{}` of cockpit::widgets::write.", does.list());
            let what = format!("'{written}' isn't in the widget's `{}`.", does.list());
            self.wrong(span, what, Some(near.unwrap_or(add)));
        }
        self.named[at].insert(written);
    }

    /// Each one listed is one more thing the person is told that it can do.
    fn unused(&mut self) {
        for does in [Does::Call, Does::Observe] {
            let listed = match does {
                Does::Call => &self.options.calls,
                Does::Observe => &self.options.observes,
            };
            if self.computed[does as usize] {
                continue;
            }
            for function in listed {
                if !self.named[does as usize].contains(function) {
                    let what = format!(
                        "'{function}' is in `{}`, and the file never names it.",
                        does.list()
                    );
                    let diag = Diag::about(what).help("Take it off the list.");
                    self.warnings.push(diag);
                }
            }
        }
    }

    /// A part of a page is spoken of by its `testTag`.
    fn blocks(&mut self) {
        if self.options.page && !self.tagged {
            let diag = Diag::about("no block of this page has a `testTag`.").help(
                "Give each one its own, like <Card testTag=\"orders\">: it is the block's name in what the person \
                 asks for later.",
            );
            self.warnings.push(diag);
        }
    }

    fn props(&mut self, element: &JSXOpeningElement, children: &[JSXChild]) {
        self.tagged |= element.attributes.iter().any(|attribute| match attribute {
            JSXAttributeItem::Attribute(attribute) => jsx::attr_name(attribute) == "testTag",
            // It may bring one.
            JSXAttributeItem::SpreadAttribute(_) => true,
        });
        let JSXElementName::IdentifierReference(id) = &element.name else {
            return;
        };
        let name = match self.symbol(id).map(|symbol| self.sdk.get(&symbol)) {
            Some(Some(name)) => name.clone(),
            // The file's own component.
            Some(None) => return,
            None => id.name.to_string(),
        };
        let Some(component) = TABLE.components.get(&name) else {
            return;
        };
        let mut spread = false;
        let mut given = HashSet::new();
        for attribute in &element.attributes {
            let JSXAttributeItem::Attribute(attribute) = attribute else {
                spread = true;
                self.needs(self.since.any_prop(&name));
                continue;
            };
            let prop = jsx::attr_name(attribute);
            self.needs(self.since.prop(&name, &prop));
            let Some(known) = component.props.get(&prop) else {
                let left_out = TABLE.left_out.get(&format!("{name}.{prop}"));
                let (whose, help) = match left_out.or_else(|| TABLE.left_out.get(&prop)) {
                    // The SDK's own documentation has it.
                    Some(why) => ("a widget's ", why.clone()),
                    None => ("", Self::takes(&name, component, &prop)),
                };
                let what = format!("{whose}{name} has no {prop}.");
                self.wrong(attribute.name.span(), what, Some(help));
                continue;
            };
            let value = Value {
                name: &name,
                prop: &prop,
                kind: &known.kind,
                icon: known.written == "IconName",
            };
            match &attribute.value {
                None => self.is(&value, 'b', attribute.span),
                Some(JSXAttributeValue::StringLiteral(text)) => {
                    self.word(&value, text.value.as_str().unwrap_or_default(), text.span);
                }
                Some(JSXAttributeValue::ExpressionContainer(container)) => {
                    if let Some(expression) = container.expression.as_expression() {
                        self.value(&value, expression);
                    }
                }
                _ => {}
            }
            given.insert(prop);
        }
        let holds = children.iter().any(|child| match child {
            JSXChild::Text(text) => !text.span.source_text(self.source).trim().is_empty(),
            JSXChild::ExpressionContainer(container) => {
                !matches!(container.expression, JSXExpression::EmptyExpression(_))
            }
            _ => true,
        });
        if holds {
            given.insert("children".to_string());
            if !component.props.contains_key("children") {
                let what = format!("{name} takes nothing inside it.");
                self.wrong(element.span, what, None);
            }
        }
        if spread {
            return;
        }
        let needed = component.props.iter().filter(|(_, prop)| prop.needed);
        let missing: Vec<_> = needed
            .map(|(name, _)| name.as_str())
            .filter(|name| !given.contains(*name))
            .collect();
        if !missing.is_empty() {
            let what = format!("{name} needs {}.", missing.join(", "));
            self.wrong(element.name.span(), what, None);
        }
    }

    fn takes(name: &str, component: &Component, prop: &str) -> String {
        let all = || component.props.keys().map(String::as_str);
        if let Some(near) = closest(prop, all()) {
            return did_you_mean(near);
        }
        let own: Vec<_> = all().filter(|prop| !COMMON.contains(prop)).collect();
        let own = own.join(", ");
        format!(
            "{name} takes {own}, and what every component takes: {}.",
            COMMON.join(", ")
        )
    }

    /// What `expression` can come to, as far as it is written out.
    fn value(&mut self, of: &Value, expression: &Expression) {
        match expression.get_inner_expression() {
            Expression::StringLiteral(text) => {
                self.word(of, text.value.as_str().unwrap_or_default(), text.span)
            }
            Expression::NumericLiteral(number) => self.is(of, 'n', number.span),
            Expression::BooleanLiteral(yes) => self.is(of, 'b', yes.span),
            Expression::TemplateLiteral(text) if !text.expressions.is_empty() => {
                if !of.kind.contains("e:") {
                    self.is(of, 's', text.span);
                }
            }
            Expression::ArrowFunctionExpression(function) => self.is(of, 'f', function.span),
            Expression::ObjectExpression(object) => self.is(of, 'o', object.span),
            Expression::ArrayExpression(list) => {
                let words = of.kinds().find_map(|kind| kind.strip_prefix("a:"));
                let Some(words) = words else {
                    return self.is(of, 'l', list.span);
                };
                let one = Value {
                    kind: &format!("e:{words}"),
                    ..*of
                };
                for element in &list.elements {
                    if let Some(element) = element.as_expression() {
                        self.value(&one, element);
                    }
                }
            }
            Expression::ConditionalExpression(either) => {
                self.value(of, &either.consequent);
                self.value(of, &either.alternate);
            }
            Expression::LogicalExpression(either) => {
                if either.operator != LogicalOperator::And {
                    self.value(of, &either.left);
                }
                self.value(of, &either.right);
            }
            Expression::Identifier(id) => {
                // The signal itself where its value was due.
                let signal = self.symbol(id).is_some_and(|id| self.read.contains(&id));
                if signal && of.kind != "*" && !of.kinds().any(|kind| kind == "f") {
                    let (prop, name) = (of.prop, id.name.as_str());
                    let what = format!("{prop} got the signal {name}, not its value.");
                    let help = format!("Read it: {prop}={{{name}()}}");
                    self.wrong(id.span, what, Some(help));
                }
            }
            _ => {}
        }
    }

    fn word(&mut self, of: &Value, word: &str, span: Span) {
        let Value { name, prop, .. } = of;
        if of.icon && !TABLE.icons.contains(word) {
            // The apps draw a square in its place: nothing to refuse it for.
            let near = closest(word, TABLE.icons.iter().map(String::as_str)).map(did_you_mean);
            let all =
                "cockpit::widgets::guide { of: ['icons'] } lists the ones there are.".to_string();
            let what = format!("there is no icon \"{word}\".");
            let diag = Diag::at(span, what).help(near.unwrap_or(all));
            return self.warnings.push(diag);
        }
        let words = of.kinds().find_map(|kind| kind.strip_prefix("e:"));
        if let Some(words) = words
            && !of.kinds().any(|kind| kind == "s")
        {
            if words.split('|').any(|one| one == word) {
                return;
            }
            let near = closest(word, words.split('|'));
            let near = near.map(|near| format!("Did you mean \"{near}\"? "));
            let near = near.unwrap_or_default();
            let help = format!("{near}It is one of {}.", words.replace('|', ", "));
            let what = format!("{name}'s {prop} can't be \"{word}\".");
            return self.wrong(span, what, Some(help));
        }
        self.is(of, 's', span);
    }

    fn is(&mut self, of: &Value, what: char, span: Span) {
        let takes = |kind: &str| kind.starts_with(what) || (what == 'l' && kind.starts_with("a:"));
        if of.kind == "*" || of.kinds().any(takes) {
            return;
        }
        let said = |kind: &str| match kind {
            "n" => "a number".to_string(),
            "b" => "true or false".to_string(),
            "s" => "a text".to_string(),
            "f" => "a function".to_string(),
            "o" => "an object".to_string(),
            "l" => "a list".to_string(),
            _ => match kind.strip_prefix("e:") {
                Some(words) => format!("one of {}", words.replace('|', ", ")),
                None => "a list of names".to_string(),
            },
        };
        let wants: Vec<_> = of.kinds().map(said).collect();
        let what = format!(
            "{}'s {} is {}, not {}.",
            of.name,
            of.prop,
            wants.join(" or "),
            said(what.encode_utf8(&mut [0; 4]))
        );
        self.wrong(span, what, None);
    }

    fn reserved(&mut self, name: &str, span: Span) {
        if name.starts_with("_$") || name.starts_with("$sdk") || name == super::MAIN {
            let what = format!("{name} is a name of the compiler's own.");
            self.wrong(span, what, Some("Call it something else.".to_string()));
        }
    }
}

/// A prop, as far as a literal goes.
#[derive(Clone, Copy)]
struct Value<'a> {
    name: &'a str,
    prop: &'a str,
    kind: &'a str,
    icon: bool,
}

impl Value<'_> {
    fn kinds(&self) -> impl Iterator<Item = &str> {
        self.kind.split(',')
    }
}

/// Written out, with nothing in it that is known only when the file runs.
fn literal(expression: &Expression) -> bool {
    match expression.get_inner_expression() {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::UnaryExpression(one) => literal(&one.argument),
        Expression::ArrayExpression(list) => {
            let mut all = list.elements.iter();
            all.all(|one| one.as_expression().is_some_and(literal))
        }
        Expression::ObjectExpression(object) => object.properties.iter().all(|one| {
            one.as_property()
                .is_some_and(|property| literal(&property.value))
        }),
        _ => false,
    }
}

impl<'a> Visit<'a> for Check<'_> {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.reserved(it.name.as_str(), it.span);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(Expression::CallExpression(call)) = &it.init {
            let id = match (self.sdk_name(&call.callee), &it.id) {
                (Some("createSignal"), BindingPattern::ArrayPattern(pair)) => {
                    match pair.elements.first() {
                        Some(Some(BindingPattern::BindingIdentifier(id))) => Some(id),
                        _ => None,
                    }
                }
                (Some("createMemo"), BindingPattern::BindingIdentifier(id)) => Some(id),
                _ => None,
            };
            if let Some(symbol) = id.and_then(|id| id.symbol_id.get()) {
                self.read.insert(symbol);
            }
        }
        if let Some(Expression::ArrayExpression(list)) = &it.init
            && list.elements.len() > LONGEST_TABLE
            && list
                .elements
                .iter()
                .all(|one| one.as_expression().is_some_and(literal))
        {
            let what = format!(
                "{} values are written in the file, and never change there.",
                list.elements.len()
            );
            self.warnings.push(
                Diag::at(list.span, what)
                    .help("Read them with iii.call, so that the widget shows how things are."),
            );
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some(reference) = it.reference_id.get() else {
            return;
        };
        let reference = self.scoping.get_reference(reference);
        // A component by another name than a tag's: nobody follows what it is given there.
        let component = reference.symbol_id().and_then(|id| self.sdk.get(&id));
        if let Some(component) = component.filter(|_| reference.is_value()) {
            self.needs(self.since.any_prop(component));
        }
        let name = it.name.as_str();
        let known = || GLOBALS.split_whitespace().any(|global| global == name);
        if reference.symbol_id().is_some() || !reference.is_value() || known() {
            return;
        }
        let help = if TABLE.values.iter().any(|value| value == name) {
            Some(format!("Add {name} to the import from '{SDK}'."))
        } else if let Some(instead) = TABLE.left_out.get(name) {
            Some(instead.clone())
        } else {
            let near = || closest(name, values()).map(did_you_mean);
            absent(name).map(str::to_string).or_else(near)
        };
        self.wrong(it.span, format!("{name} is not defined."), help);
    }

    fn visit_jsx_element_name(&mut self, it: &JSXElementName<'a>) {
        // `props` has seen what a component of the SDK is given.
        if let JSXElementName::IdentifierReference(id) = it
            && self.symbol(id).is_some_and(|id| self.sdk.contains_key(&id))
        {
            return;
        }
        walk::walk_jsx_element_name(self, it);
    }

    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        self.props(&it.opening_element, &it.children);
        if let JSXElementName::IdentifierReference(id) = &it.opening_element.name
            && self.symbol(id).is_none()
            && BY_ITSELF.contains(&id.name.as_str())
        {
            for attribute in &it.opening_element.attributes {
                self.visit_jsx_attribute_item(attribute);
            }
            for child in &it.children {
                self.visit_jsx_child(child);
            }
            return;
        }
        walk::walk_jsx_element(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        self.reaches(it);
        if let Expression::StaticMemberExpression(member) = &it.callee
            && let name @ ("toLocaleString" | "toLocaleDateString" | "toLocaleTimeString") =
                member.property.name.as_str()
        {
            let what = format!("{name} writes 1240 and not 1,240 here, and no language's dates.");
            let help = "For a number, put the marks in by hand, as the guide's examples do. For a \
                        moment, Timestamp writes it as the person reads it.";
            let span = member.property.span;
            self.warnings.push(Diag::at(span, what).help(help));
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_import_meta(&mut self, it: &ImportMeta) {
        self.wrong(
            it.span,
            "a widget is a script, and has no import.meta.",
            None,
        );
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        self.wrong(it.span, "a widget is one file, and loads no other.", None);
    }

    fn visit_await_expression(&mut self, it: &AwaitExpression<'a>) {
        if self.functions == 0 {
            let help = "Read with useCall in the component, or in an async function.";
            let what = "a file can't wait outside a function.";
            self.wrong(it.span, what, Some(help.to_string()));
        }
        walk::walk_await_expression(self, it);
    }

    fn visit_arrow_function_expression(&mut self, it: &oxc_ast::ast::ArrowFunctionExpression<'a>) {
        self.functions += 1;
        walk::walk_arrow_function_expression(self, it);
        self.functions -= 1;
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &it.id
            && id.name.starts_with(|c: char| c.is_ascii_uppercase())
            && let [only] = it.params.items.as_slice()
            && let BindingPattern::ObjectPattern(pattern) = &only.pattern
        {
            let name = id.name.as_str();
            let what = format!(
                "{name} takes its props apart, so what it shows won't change when they do."
            );
            let help = "Take `props`, and read props.x where it is used.";
            self.warnings.push(Diag::at(pattern.span, what).help(help));
        }
        self.functions += 1;
        walk::walk_function(self, it, flags);
        self.functions -= 1;
    }
}
