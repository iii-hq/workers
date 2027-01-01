//! Solid's JSX for components only (`generate: "universal"` of
//! babel-plugin-jsx-dom-expressions 0.40, the parts a file without host elements
//! reaches), written as text over OXC's tree: what isn't JSX is copied as it was,
//! on the line it was on, so an error's line is the agent's own.

use oxc_ast::AstKind;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeSet, HashSet};

use super::Diag;

const BUILT_INS: [&str; 10] = [
    "For",
    "Show",
    "Switch",
    "Match",
    "Suspense",
    "SuspenseList",
    "Portal",
    "Index",
    "Dynamic",
    "ErrorBoundary",
];

pub struct Jsx<'s, 'a> {
    pub src: &'s str,
    pub scoping: &'s Scoping,
    /// Where an expression with a `/* @once */` before it starts.
    pub once: HashSet<u32>,
    /// Lines of the source up to each offset.
    pub starts: &'s [u32],
    pub out: String,
    line: usize,
    pub helpers: BTreeSet<&'static str>,
    pub diags: Vec<Diag>,
    refs: u32,
    _p: std::marker::PhantomData<&'a ()>,
}

fn is_ws(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `trimWhitespace` of the plugin's shared utilities.
fn trim(text: &str) -> String {
    let text = text.replace('\r', "");
    let joined = if text.contains('\n') {
        text.split('\n')
            .enumerate()
            .map(|(i, t)| {
                if i > 0 {
                    t.trim_start_matches(is_ws)
                } else {
                    t
                }
            })
            .filter(|s| !s.chars().all(is_ws))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        text
    };
    let mut out = String::with_capacity(joined.len());
    let mut ws = false;
    for c in joined.chars() {
        if is_ws(c) {
            if !ws {
                out.push(' ');
            }
            ws = true;
        } else {
            out.push(c);
            ws = false;
        }
    }
    out
}

pub fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|e| *e < 12);
        let c = end.and_then(|e| {
            let name = &rest[1..e];
            if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(n) = name.strip_prefix('#') {
                n.parse().ok().and_then(char::from_u32)
            } else {
                oxc_syntax::xml_entities::XML_ENTITIES.get(name).copied()
            }
        });
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end.unwrap() + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn quote(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && c.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// The parts of a file that are JSX, outermost first and in order.
#[derive(Default)]
struct Outer<'b> {
    found: Vec<Node<'b>>,
    depth: u32,
}
#[derive(Clone, Copy)]
enum Node<'b> {
    Element(&'b JSXElement<'b>),
    Fragment(&'b JSXFragment<'b>),
}
impl<'b> Visit<'b> for Outer<'b> {
    fn enter_node(&mut self, kind: AstKind<'b>) {
        let node = match kind {
            AstKind::JSXElement(e) => Node::Element(e),
            AstKind::JSXFragment(f) => Node::Fragment(f),
            _ => return,
        };
        if self.depth == 0 {
            self.found.push(node);
        }
        self.depth += 1;
    }
    fn leave_node(&mut self, kind: AstKind<'b>) {
        if matches!(kind, AstKind::JSXElement(_) | AstKind::JSXFragment(_)) {
            self.depth -= 1;
        }
    }
}

/// `isDynamic`'s walk below the expression itself.
struct Dynamic {
    member: bool,
    tags: bool,
    yes: bool,
}
impl<'b> Visit<'b> for Dynamic {
    fn visit_function(&mut self, _: &Function<'b>, _: ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'b>) {}
    fn visit_call_expression(&mut self, _: &CallExpression<'b>) {
        self.yes = true;
    }
    fn visit_import_expression(&mut self, _: &ImportExpression<'b>) {
        self.yes = true;
    }
    fn visit_member_expression(&mut self, it: &MemberExpression<'b>) {
        if self.member {
            self.yes = true;
        } else {
            walk::walk_member_expression(self, it);
        }
    }
    fn visit_spread_element(&mut self, it: &SpreadElement<'b>) {
        if self.member {
            self.yes = true;
        } else {
            walk::walk_spread_element(self, it);
        }
    }
    fn visit_binary_expression(&mut self, it: &BinaryExpression<'b>) {
        if self.member && it.operator == BinaryOperator::In {
            self.yes = true;
        } else {
            walk::walk_binary_expression(self, it);
        }
    }
    fn visit_jsx_element(&mut self, _: &JSXElement<'b>) {
        self.yes |= self.tags;
    }
    fn visit_jsx_fragment(&mut self, it: &JSXFragment<'b>) {
        self.yes |= self.tags && !it.children.is_empty();
    }
}

/// `this` that JSX would take into a getter.
#[derive(Default)]
struct This(Option<Span>);
impl<'b> Visit<'b> for This {
    fn visit_function(&mut self, _: &Function<'b>, _: ScopeFlags) {}
    fn visit_this_expression(&mut self, it: &ThisExpression) {
        self.0.get_or_insert(it.span);
    }
}

fn is_function(e: &Expression) -> bool {
    matches!(
        e,
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
    )
}

impl<'s, 'a> Jsx<'s, 'a> {
    pub fn new(src: &'s str, scoping: &'s Scoping, once: HashSet<u32>, starts: &'s [u32]) -> Self {
        Self {
            src,
            scoping,
            once,
            starts,
            out: String::with_capacity(src.len() * 3 / 2),
            line: 0,
            helpers: BTreeSet::new(),
            diags: Vec::new(),
            refs: 0,
            _p: std::marker::PhantomData,
        }
    }

    fn put(&mut self, s: &str) {
        self.line += s.bytes().filter(|b| *b == b'\n').count();
        self.out.push_str(s);
    }

    /// New lines until the output is on the line of `at` in the source. Only inside brackets.
    fn on_line_of(&mut self, at: u32) {
        let want = self.starts.partition_point(|s| *s <= at) - 1;
        while self.line < want {
            self.out.push('\n');
            self.line += 1;
        }
    }

    pub fn copy(&mut self, from: u32, to: u32) {
        if from < to {
            let s = &self.src[from as usize..to as usize];
            self.put(s);
        }
    }

    fn helper(&mut self, name: &'static str) {
        self.helpers.insert(name);
        self.out.push_str("_$");
        self.out.push_str(name);
    }

    /// `span` of the source with the JSX in it compiled; `found` is what a visitor saw in there.
    fn copy_with(&mut self, span: Span, found: &[Node<'a>]) {
        let mut at = span.start;
        for node in found {
            let s = match node {
                Node::Element(e) => e.span,
                Node::Fragment(f) => f.span,
            };
            self.copy(at, s.start);
            self.node(*node);
            at = s.end;
        }
        self.copy(at, span.end);
    }

    pub fn program(&mut self, program: &Program<'a>, upto: &[(Span, String)]) {
        let mut outer = Outer::default();
        outer.visit_program(program);
        // The imports, each written again by the caller, come before what follows them.
        let mut at = 0;
        let mut nodes = outer.found.into_iter().peekable();
        for (span, text) in upto {
            let mut here = Vec::new();
            while let Some(n) = nodes.next_if(|n| node_span(n).start < span.start) {
                here.push(n);
            }
            self.copy_with(Span::new(at, span.start), &here);
            self.put(text);
            // As many lines as the import had.
            let lines = self.src[span.start as usize..span.end as usize]
                .matches('\n')
                .count();
            self.put(&"\n".repeat(lines));
            at = span.end;
        }
        let rest: Vec<_> = nodes.collect();
        self.copy_with(Span::new(at, self.src.len() as u32), &rest);
    }

    fn expr(&mut self, e: &Expression<'a>) {
        let mut outer = Outer::default();
        outer.visit_expression(e);
        self.on_line_of(e.span().start);
        self.copy_with(e.span(), &outer.found);
    }

    fn node(&mut self, node: Node<'a>) {
        match node {
            Node::Element(e) => self.element(e),
            Node::Fragment(f) => self.fragment(f),
        }
    }

    fn dynamic(&self, e: &Expression<'a>, member: bool, tags: bool) -> bool {
        let outer = e.span().start;
        let e = e.without_parentheses();
        if is_function(e) || self.once.contains(&e.span().start) || self.once.contains(&outer) {
            return false;
        }
        match e {
            Expression::CallExpression(_)
            | Expression::TaggedTemplateExpression(_)
            | Expression::ImportExpression(_) => {
                return true;
            }
            Expression::ChainExpression(c) => {
                if member || matches!(c.expression, ChainElement::CallExpression(_)) {
                    return true;
                }
            }
            Expression::StaticMemberExpression(m) if member => {
                return !self.is_namespace(&m.object);
            }
            Expression::ComputedMemberExpression(m) if member => {
                return !(self.is_namespace(&m.object)
                    && !self.dynamic(&m.expression, member, tags));
            }
            Expression::PrivateFieldExpression(_) if member => return true,
            Expression::JSXElement(_) if tags => return true,
            Expression::JSXFragment(f) if tags && !f.children.is_empty() => return true,
            Expression::JSXElement(_) | Expression::JSXFragment(_) => {}
            _ => {}
        }
        let mut v = Dynamic {
            member,
            tags,
            yes: false,
        };
        v.visit_expression(e);
        v.yes
    }

    /// Whether it names an `import * as x`, whose members never change.
    fn is_namespace(&self, e: &Expression<'a>) -> bool {
        let Expression::Identifier(id) = e.without_parentheses() else {
            return false;
        };
        self.symbol_of(id).is_some_and(|s| {
            let flags = self.scoping.symbol_flags(s);
            flags.is_import()
                && self.src[..self.scoping.symbol_span(s).start as usize]
                    .trim_end()
                    .ends_with("* as")
        })
    }

    fn symbol_of(&self, id: &IdentifierReference<'a>) -> Option<oxc_syntax::symbol::SymbolId> {
        id.reference_id
            .get()
            .and_then(|r| self.scoping.get_reference(r).symbol_id())
    }

    /// `transformCondition`, inline: a test that may change is read through a memo, so that a branch isn't made
    /// again while the answer stays the same.
    fn condition(&mut self, e: &Expression<'a>) {
        match e.without_parentheses() {
            Expression::ConditionalExpression(c)
                if (self.dynamic(&c.consequent, true, true)
                    || self.dynamic(&c.alternate, true, true))
                    && self.dynamic(&c.test, true, false) =>
            {
                self.memo_test(&c.test);
                self.put(" ? (");
                self.branch(&c.consequent);
                self.put(") : (");
                self.branch(&c.alternate);
                self.put(")");
            }
            Expression::LogicalExpression(l) => {
                // cond && <A/> || <B/>
                let mut next = l;
                while next.operator != LogicalOperator::And {
                    let Expression::LogicalExpression(left) = next.left.without_parentheses()
                    else {
                        break;
                    };
                    next = left;
                }
                if next.operator == LogicalOperator::And
                    && self.dynamic(&next.right, true, true)
                    && self.dynamic(&next.left, true, false)
                {
                    self.logical(l, next.span);
                } else {
                    self.expr(e);
                }
            }
            _ => self.expr(e),
        }
    }

    fn logical(&mut self, l: &LogicalExpression<'a>, target: Span) {
        self.put("(");
        if l.span == target {
            self.memo_test(&l.left);
        } else if let Expression::LogicalExpression(left) = l.left.without_parentheses() {
            self.logical(left, target);
        }
        self.put(") ");
        self.put(l.operator.as_str());
        self.put(" (");
        self.expr(&l.right);
        self.put(")");
    }

    fn branch(&mut self, e: &Expression<'a>) {
        match e.without_parentheses() {
            Expression::ConditionalExpression(_) | Expression::LogicalExpression(_) => {
                self.condition(e)
            }
            _ => self.expr(e),
        }
    }

    fn memo_test(&mut self, test: &Expression<'a>) {
        self.helper("memo");
        let binary = matches!(
            test.without_parentheses(),
            Expression::BinaryExpression(_) | Expression::PrivateInExpression(_)
        );
        self.put(if binary { "(() => (" } else { "(() => !!(" });
        self.expr(test);
        self.put("))()");
    }

    fn conditional(e: &Expression<'a>) -> bool {
        matches!(
            e.without_parentheses(),
            Expression::ConditionalExpression(_) | Expression::LogicalExpression(_)
        )
    }

    fn tag(&mut self, name: &JSXElementName<'a>) {
        match name {
            JSXElementName::IdentifierReference(id) => {
                let n = id.name.as_str();
                match BUILT_INS.iter().find(|b| **b == n) {
                    Some(b) if self.symbol_of(id).is_none() => self.helper(b),
                    _ => self.copy(id.span.start, id.span.end),
                }
            }
            JSXElementName::MemberExpression(m) => self.copy(m.span.start, m.span.end),
            JSXElementName::Identifier(id) => {
                let n = id.name.as_str();
                self.diags.push(Diag::at(
                    id.span,
                    format!("<{n}> is not a component. There is no HTML here: lay out with Column, Row and Box, and write with Text."),
                ));
            }
            JSXElementName::NamespacedName(n) => {
                self.diags
                    .push(Diag::at(n.span, "a name with a colon is not a component."));
            }
            JSXElementName::ThisExpression(t) => self.no_this(t.span),
        }
    }

    fn no_this(&mut self, span: Span) {
        self.diags.push(Diag::at(
            span,
            "`this` can't be read in JSX: put it in a const before the return.",
        ));
    }

    fn element(&mut self, el: &'a JSXElement<'a>) {
        let open = &el.opening_element;
        self.helper("createComponent");
        self.put("(");
        self.tag(&open.name);
        self.put(", ");

        // What the props are made of: runs of plain ones, and spreads between them.
        let spread = |a: &&JSXAttributeItem| matches!(a, JSXAttributeItem::SpreadAttribute(_));
        let spreads = open.attributes.iter().filter(spread).count();
        let dynamic_spread = open.attributes.iter().any(|a| match a {
            JSXAttributeItem::SpreadAttribute(s) => self.dynamic(&s.argument, true, false),
            JSXAttributeItem::Attribute(_) => false,
        });
        let children = self.children_of(&el.children);
        let has_children = !el.children.is_empty();
        // How many arguments mergeProps would take.
        let mut parts = 0;
        let mut run = false;
        for a in &open.attributes {
            match a {
                JSXAttributeItem::SpreadAttribute(_) => {
                    parts += 1 + usize::from(run);
                    run = false;
                }
                JSXAttributeItem::Attribute(a) => {
                    run |= !(has_children && attr_name(a) == "children")
                }
            }
        }
        run |= !children.is_empty();
        if run || parts == 0 {
            parts += 1;
        }
        let merge = spreads > 0 && (parts > 1 || dynamic_spread);
        if merge {
            self.helper("mergeProps");
            self.put("(");
        }
        let mut in_object = false;
        let mut first = true;
        for a in &open.attributes {
            match a {
                JSXAttributeItem::SpreadAttribute(s) => {
                    if in_object {
                        self.put("}");
                        in_object = false;
                    }
                    if !first {
                        self.put(", ");
                    }
                    first = false;
                    self.spread(&s.argument);
                }
                JSXAttributeItem::Attribute(a) => {
                    if has_children && attr_name(a) == "children" {
                        continue;
                    }
                    if in_object {
                        self.put(", ");
                    } else {
                        self.put(if first { "{" } else { ", {" });
                        in_object = true;
                        first = false;
                    }
                    self.attribute(a);
                }
            }
        }
        if !children.is_empty() {
            if in_object {
                self.put(", ");
            } else {
                self.put(if first { "{" } else { ", {" });
                in_object = true;
                first = false;
            }
            self.children(&children);
        }
        if first {
            self.put("{");
            in_object = true;
        }
        if in_object {
            self.put("}");
        }
        if merge {
            self.put(")");
        }
        self.on_line_of(el.span.end - 1);
        self.put(")");
    }

    fn spread(&mut self, e: &Expression<'a>) {
        if !self.dynamic(e, true, false) {
            return self.expr(e);
        }
        if let Expression::CallExpression(c) = e.without_parentheses()
            && c.arguments.is_empty()
            && !matches!(
                c.callee.without_parentheses(),
                Expression::CallExpression(_) | Expression::ChainExpression(_)
            )
            && !c.callee.without_parentheses().is_member_expression()
        {
            return self.expr(&c.callee);
        }
        self.put("() => (");
        self.expr(e);
        self.put(")");
    }

    fn attribute(&mut self, a: &'a JSXAttribute<'a>) {
        let name = attr_name(a);
        let key = if is_ident(&name) {
            name.clone()
        } else {
            quote(&name)
        };
        self.on_line_of(a.span.start);
        let Some(value) = &a.value else {
            self.put(&key);
            return self.put(": true");
        };
        match value {
            JSXAttributeValue::StringLiteral(s) => {
                let raw = &self.src[s.span.start as usize + 1..s.span.end as usize - 1];
                let text = quote(&decode(raw));
                self.put(&key);
                self.put(": ");
                self.put(&text);
            }
            JSXAttributeValue::Element(e) => {
                self.put(&key);
                self.put(": ");
                self.element(e);
            }
            JSXAttributeValue::Fragment(f) => {
                self.put(&key);
                self.put(": ");
                self.fragment(f);
            }
            JSXAttributeValue::ExpressionContainer(c) => {
                let Some(e) = c.expression.as_expression() else {
                    self.diags
                        .push(Diag::at(c.span, format!("{name}={{}} has no value")));
                    return;
                };
                if name == "ref" {
                    return self.reference(e);
                }
                if !self.dynamic(e, true, true) {
                    self.put(&key);
                    self.put(": (");
                    self.expr(e);
                    return self.put(")");
                }
                self.getter(&key, e, true);
            }
        }
    }

    fn getter(&mut self, key: &str, e: &Expression<'a>, inline: bool) {
        let mut this = This::default();
        this.visit_expression(e);
        if let Some(span) = this.0 {
            self.no_this(span);
        }
        self.put("get ");
        self.put(key);
        // a={(() => { … })()}: its body is the getter's.
        if inline
            && let Expression::CallExpression(c) = e.without_parentheses()
            && let Expression::ArrowFunctionExpression(f) = c.callee.without_parentheses()
            && f.params.items.is_empty()
            && f.params.rest.is_none()
            && let ArrowFunctionBody::FunctionBody(body) = &f.body
        {
            let mut outer = Outer::default();
            outer.visit_function_body(body);
            self.put("() ");
            self.on_line_of(body.span.start);
            return self.copy_with(body.span, &outer.found);
        }
        self.put("() { return (");
        if Self::conditional(e) {
            self.condition(e)
        } else {
            self.expr(e)
        }
        self.put("); }");
    }

    /// `ref={x}`: a function is called with the node, a variable is set to it.
    fn reference(&mut self, e: &Expression<'a>) {
        let inner = e.get_inner_expression();
        let constant = if let Expression::Identifier(id) = inner {
            self.symbol_of(id).is_some_and(|s| {
                let f = self.scoping.symbol_flags(s);
                f.is_const_variable() || f.is_import()
            })
        } else {
            false
        };
        if constant || is_function(inner) {
            self.put("ref: ");
            return self.expr(inner);
        }
        self.refs += 1;
        let id = format!(
            "_ref${}",
            if self.refs == 1 {
                String::new()
            } else {
                self.refs.to_string()
            }
        );
        let settable = matches!(inner, Expression::Identifier(_)) || inner.is_member_expression();
        if !settable && !matches!(inner, Expression::CallExpression(_)) {
            self.diags
                .push(Diag::at(e.span(), "ref takes a variable or a function."));
            return;
        }
        self.put("ref(r$) { var ");
        self.put(&id);
        self.put(" = ");
        self.expr(inner);
        if settable {
            self.put(&format!("; typeof {id} === \"function\" ? {id}(r$) : "));
            let span = inner.span();
            let text = self.src[span.start as usize..span.end as usize].to_string();
            self.put(&text);
            self.put(" = r$; }");
        } else {
            self.put(&format!("; typeof {id} === \"function\" && {id}(r$); }}"));
        }
    }

    /// The children that make something: no empty `{}`, no blank between two lines.
    fn children_of(&self, all: &'a [JSXChild<'a>]) -> Vec<&'a JSXChild<'a>> {
        all.iter()
            .filter(|c| match c {
                JSXChild::ExpressionContainer(e) => {
                    !matches!(e.expression, JSXExpression::EmptyExpression(_))
                }
                JSXChild::Text(t) => {
                    let raw = t.span.source_text(self.src);
                    let blank = raw.starts_with(['\r', '\n']) && raw.chars().all(is_ws);
                    !blank && !trim(raw).is_empty()
                }
                _ => true,
            })
            .collect()
    }

    fn text(&mut self, t: &JSXText<'a>) {
        let text = quote(&decode(&trim(t.span.source_text(self.src))));
        self.on_line_of(t.span.start);
        self.put(&text);
    }

    fn children(&mut self, children: &[&'a JSXChild<'a>]) {
        if let [only] = children {
            match only {
                JSXChild::Text(t) => {
                    self.put("children: ");
                    return self.text(t);
                }
                JSXChild::ExpressionContainer(c) => {
                    let e = c.expression.as_expression().unwrap();
                    if self.dynamic(e, true, true) {
                        return self.getter("children", e, false);
                    }
                    self.put("children: (");
                    self.expr(e);
                    return self.put(")");
                }
                JSXChild::Spread(s) => {
                    if self.dynamic(&s.expression, true, false) {
                        return self.getter("children", &s.expression, false);
                    }
                    self.put("children: (");
                    self.expr(&s.expression);
                    return self.put(")");
                }
                JSXChild::Element(_) | JSXChild::Fragment(_) => {}
            }
        }
        self.put("get children() { return ");
        self.many(children, true);
        self.put("; }");
    }

    /// One child as it is, or a list of them, each that may change behind a memo.
    fn many(&mut self, children: &[&'a JSXChild<'a>], component: bool) {
        let list = children.len() != 1;
        if list {
            self.put("[");
        }
        for (i, c) in children.iter().enumerate() {
            if i > 0 {
                self.put(", ");
            }
            match c {
                JSXChild::Text(t) => self.text(t),
                JSXChild::Element(e) => self.element(e),
                JSXChild::Fragment(f) => self.fragment(f),
                JSXChild::ExpressionContainer(c) => {
                    self.child(c.expression.as_expression().unwrap(), component);
                }
                JSXChild::Spread(s) => self.child(&s.expression, component),
            }
        }
        if list {
            self.put("]");
        }
    }

    fn child(&mut self, e: &Expression<'a>, component: bool) {
        if !self.dynamic(e, true, component) {
            self.put("(");
            self.expr(e);
            return self.put(")");
        }
        let mut this = This::default();
        this.visit_expression(e);
        if let Some(span) = this.0 {
            self.no_this(span);
        }
        self.helper("memo");
        self.put("(");
        if !component
            && let Expression::CallExpression(c) = e.without_parentheses()
            && c.arguments.is_empty()
            && !matches!(
                c.callee.without_parentheses(),
                Expression::CallExpression(_) | Expression::ChainExpression(_)
            )
            && !c.callee.without_parentheses().is_member_expression()
        {
            self.expr(&c.callee);
            return self.put(")");
        }
        self.put("() => (");
        if Self::conditional(e) {
            self.condition(e)
        } else {
            self.expr(e)
        }
        self.put("))");
    }

    fn fragment(&mut self, f: &'a JSXFragment<'a>) {
        let children = self.children_of(&f.children);
        self.put("(");
        self.many(&children, false);
        self.on_line_of(f.span.end - 1);
        self.put(")");
    }
}

fn node_span(n: &Node) -> Span {
    match n {
        Node::Element(e) => e.span,
        Node::Fragment(f) => f.span,
    }
}

pub fn attr_name(a: &JSXAttribute) -> String {
    match &a.name {
        JSXAttributeName::Identifier(i) => i.name.to_string(),
        JSXAttributeName::NamespacedName(n) => format!("{}:{}", n.namespace.name, n.name.name),
    }
}
