use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{ArrowFunctionBody, ArrowFunctionExpression, Function, FunctionBody, ImportExpression, ImportMeta, Super};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::scope::ScopeFlags;

use crate::host::{bind, modules, realm::realm_local};

const SPECIFIER: &str = "acde:dev-live-edit";

realm_local! {
    static SCRIPTS: RefCell<HashMap<String, Script>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Block,
    Expression,
    Generator,
}

struct Site {
    body: Range<usize>,
    insert: usize,
    kind: Kind,
    asynchronous: bool,
    parent: Option<usize>,
    children: Vec<usize>,
    version: u32,
    replacement: Option<String>,
}

#[derive(Default)]
struct Sites {
    sites: Vec<Site>,
    roots: Vec<usize>,
    module_expressions: Vec<(Range<usize>, &'static str)>,
    super_references: Vec<usize>,
}

impl Sites {
    fn push(&mut self, body: Range<usize>, insert: usize, kind: Kind, asynchronous: bool) -> usize {
        let index = self.sites.len();
        self.sites.push(Site { body, insert, kind, asynchronous, parent: None, children: Vec::new(), version: 0, replacement: None });
        index
    }

    fn block(&mut self, body: &FunctionBody, kind: Kind, asynchronous: bool) -> usize {
        let span = body.span;
        let start = span.start as usize + 1;
        let insert = body.directives.last().map_or(start, |directive| directive.span.end as usize);
        self.push(start..span.end as usize - 1, insert, kind, asynchronous)
    }
}

impl<'a> Visit<'a> for Sites {
    fn visit_import_meta(&mut self, expression: &ImportMeta) {
        self.module_expressions.push((expression.span.start as usize..expression.span.end as usize, "Meta()"));
    }

    fn visit_import_expression(&mut self, expression: &ImportExpression<'a>) {
        let start = expression.span.start as usize;
        self.module_expressions.push((start..start + "import".len(), "Import"));
        walk::walk_import_expression(self, expression);
    }

    fn visit_super(&mut self, expression: &Super) {
        self.super_references.push(expression.span.start as usize);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = &function.body {
            self.block(body, if function.generator { Kind::Generator } else { Kind::Block }, function.r#async);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
        match &function.body {
            ArrowFunctionBody::FunctionBody(body) => {
                self.block(body, Kind::Block, function.r#async);
            }
            body => {
                let span = body.span();
                self.push(span.start as usize..span.end as usize, span.start as usize, Kind::Expression, function.r#async);
            }
        }
        walk::walk_arrow_function_expression(self, function);
    }
}

struct Script {
    source: String,
    shape: Sites,
    lookup: String,
    revision: u32,
}

impl Script {
    fn parse(source: &str, lookup: String) -> Result<Self, String> {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
        if let Some(error) = parsed.diagnostics.first() {
            return Err(format!("compile error: {error}"));
        }
        let mut shape = Sites::default();
        shape.visit_program(&parsed.program);
        shape.module_expressions.sort_by_key(|(range, _)| range.start);
        shape.sites.sort_by_key(|site| (site.body.start, std::cmp::Reverse(site.body.end)));
        let mut parents = Vec::<usize>::new();
        for index in 0..shape.sites.len() {
            let body = &shape.sites[index].body;
            while parents.last().is_some_and(|&parent| shape.sites[parent].body.end < body.end || shape.sites[parent].body.end <= body.start) {
                parents.pop();
            }
            if let Some(&parent) = parents.last() {
                shape.sites[index].parent = Some(parent);
                shape.sites[parent].children.push(index);
            } else {
                shape.roots.push(index);
            }
            parents.push(index);
        }
        Ok(Self { source: source.into(), shape, lookup, revision: 0 })
    }

    fn outline(&self, range: Range<usize>, children: &[usize]) -> Vec<&str> {
        let mut offset = range.start;
        let mut parts = Vec::with_capacity(children.len() + 1);
        for &child in children {
            let body = &self.shape.sites[child].body;
            parts.push(&self.source[offset..body.start]);
            offset = body.end;
        }
        parts.push(&self.source[offset..range.end]);
        parts
    }

    fn render_text(&self, range: Range<usize>, replacing: bool, out: &mut String) {
        let mut offset = range.start;
        if replacing {
            let first = self.shape.module_expressions.partition_point(|(range, _)| range.start < offset);
            for (span, helper) in self.shape.module_expressions[first..].iter().take_while(|(span, _)| span.end <= range.end) {
                out.push_str(&self.source[offset..span.start]);
                _ = write!(out, "{}{helper}", self.lookup);
                offset = span.end;
            }
        }
        out.push_str(&self.source[offset..range.end]);
    }

    fn render_scope(&self, url: &str, range: Range<usize>, children: &[usize], replacing: bool, out: &mut String) {
        let mut offset = range.start;
        for &child in children {
            let site = &self.shape.sites[child];
            self.render_text(offset..site.body.start, replacing, out);
            self.render_site(url, child, replacing, out);
            offset = site.body.end;
        }
        self.render_text(offset..range.end, replacing, out);
    }

    fn render_site(&self, url: &str, index: usize, replacing: bool, out: &mut String) {
        let site = &self.shape.sites[index];
        let lookup = &self.lookup;
        let version = site.version;
        let call = format!("{lookup}({url},{index},{version})");
        match site.kind {
            Kind::Block | Kind::Generator => {
                out.push_str(&self.source[site.body.start..site.insert]);
                _ = write!(out, ";const {lookup}Body={call};if({lookup}Body!==void 0)return ");
                if site.kind == Kind::Generator {
                    _ = write!(out, "yield* {lookup}Apply(eval({lookup}Body),this,arguments);");
                } else {
                    _ = write!(out, "eval({lookup}Body);");
                }
                self.render_scope(url, site.insert..site.body.end, &site.children, replacing, out);
            }
            Kind::Expression => {
                _ = write!(out, "({call}===void 0?(");
                self.render_scope(url, site.body.clone(), &site.children, replacing, out);
                _ = write!(out, "):eval({call}))");
            }
        }
    }

    fn render(&self, url: &str) -> String {
        let mut out = String::new();
        let start = if self.source.starts_with("#!") { self.source.find('\n').map_or(self.source.len(), |end| end + 1) } else { 0 };
        out.push_str(&self.source[..start]);
        let lookup = &self.lookup;
        _ = write!(
            out,
            "import{{body as {lookup},apply as {lookup}Apply}}from'{SPECIFIER}';const {lookup}Meta=()=>import.meta,{lookup}Import=(s,o)=>import(s,o);"
        );
        self.render_scope(url, start..self.source.len(), &self.shape.roots, false, &mut out);
        out
    }

    fn update(&self, url: &str, source: &str) -> Result<(Self, Vec<usize>), String> {
        let mut next = Self::parse(source, self.lookup.clone())?;
        next.revision = self.revision.checked_add(1).ok_or("too many source edits")?;
        if source.contains(&self.lookup) {
            return Err("the edit conflicts with a live-edit binding".into());
        }
        if self.outline(0..self.source.len(), &self.shape.roots) != next.outline(0..source.len(), &next.shape.roots) {
            return Err("BlockedByTopLevelEsModuleChange".into());
        }
        if self.shape.sites.len() != next.shape.sites.len() {
            return Err("BlockedByFunctionShapeChange".into());
        }

        let mut changed = Vec::new();
        let mut generators_changed = Vec::new();
        for (index, (before, after)) in self.shape.sites.iter().zip(&next.shape.sites).enumerate() {
            if before.kind != after.kind || before.asynchronous != after.asynchronous || before.parent != after.parent || before.children != after.children {
                return Err("BlockedByFunctionShapeChange".into());
            }
            if self.outline(before.body.clone(), &before.children) == next.outline(after.body.clone(), &after.children) {
                continue;
            }
            if after.kind == Kind::Generator {
                if next.shape.super_references.iter().any(|position| after.body.contains(position)) {
                    return Err("editing a generator with super requires reloading".into());
                }
                generators_changed.push(index);
            }
            changed.push(index);
        }
        for (after, before) in next.shape.sites.iter_mut().zip(&self.shape.sites) {
            after.version = before.version;
            after.replacement = before.replacement.clone();
        }
        for &index in &changed {
            next.shape.sites[index].version = next.revision;
        }
        let encoded_url = serde_json::to_string(url).unwrap();
        for index in changed {
            let site = &next.shape.sites[index];
            let line = source[..site.body.start].bytes().filter(|&byte| byte == b'\n').count();
            let mut replacement = "\n".repeat(line);
            let asynchronous = if site.asynchronous { "async" } else { "" };
            if site.kind == Kind::Generator {
                let keyword = if site.asynchronous { "async function*" } else { "function*" };
                _ = write!(replacement, "({keyword} {}Generator{index}(){{", next.lookup);
            } else {
                _ = write!(replacement, "({asynchronous}()=>{{");
            }
            if site.kind == Kind::Expression {
                replacement.push_str("return (");
            }
            next.render_scope(&encoded_url, site.body.clone(), &site.children, true, &mut replacement);
            if site.kind == Kind::Expression {
                replacement.push_str(");");
            }
            if site.kind == Kind::Generator {
                replacement.push_str("\n})");
            } else {
                replacement.push_str("\n})()");
            }
            if !url.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
                _ = write!(replacement, "\n//# sourceURL={url}");
            }
            next.shape.sites[index].replacement = Some(replacement);
        }
        Ok((next, generators_changed))
    }
}

pub(super) fn prepare(scope: &mut v8::PinScope, url: &str, source: &[u8]) -> Option<String> {
    let source = std::str::from_utf8(source).ok()?;
    let mut lookup = "__acdeModuleLiveEdit".to_owned();
    while source.contains(&lookup) {
        lookup.push('_');
    }
    let script = Script::parse(source, lookup).ok()?;
    if script.shape.sites.is_empty() {
        return None;
    }
    if !modules::has_builtin(SPECIFIER) {
        let exports = v8::Object::new(scope);
        let lookup = v8::Function::new(scope, body)?;
        let name = bind::string(scope, "body");
        exports.set(scope, name.into(), lookup.into())?;
        let apply = v8::Function::new(scope, invoke_generator)?;
        let name = bind::string(scope, "apply");
        exports.set(scope, name.into(), apply.into())?;
        modules::define(scope, SPECIFIER, exports);
    }
    let text = script.render(&serde_json::to_string(url).ok()?);
    SCRIPTS.with(|scripts| scripts.borrow_mut().insert(url.into(), script));
    Some(text)
}

fn body(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    let index = args.get(1).uint32_value(scope).unwrap_or(u32::MAX) as usize;
    let version = args.get(2).uint32_value(scope).unwrap_or(u32::MAX);
    SCRIPTS.with(|scripts| {
        let scripts = scripts.borrow();
        let Some(site) = scripts.get(&url).and_then(|script| script.shape.sites.get(index)) else { return };
        if site.version != version
            && let Some(replacement) = &site.replacement
        {
            rv.set(bind::string(scope, replacement).into());
        }
    });
}

fn invoke_generator(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(0)) else { return };
    let arguments = args.get(2);
    if !arguments.is_arguments_object() {
        return;
    }
    let Some(arguments) = arguments.to_object(scope) else { return };
    let length = bind::string(scope, "length");
    let Some(length) = arguments.get(scope, length.into()).and_then(|value| value.uint32_value(scope)) else { return };
    if length > 65535 {
        return;
    }
    let values: Option<Vec<_>> = (0..length).map(|index| arguments.get_index(scope, index)).collect();
    if let Some(result) = values.and_then(|values| function.call(scope, args.get(1), &values)) {
        rv.set(result);
    }
}

pub(super) fn is_editable(url: &str) -> bool {
    SCRIPTS.with(|scripts| scripts.borrow().contains_key(url))
}

pub(super) fn source(url: &str) -> Option<String> {
    SCRIPTS.with(|scripts| scripts.borrow().get(url).map(|script| script.source.clone()))
}

pub(super) fn edit(scope: &mut v8::PinScope, url: &str, source: &str, dry_run: bool) -> Result<(), String> {
    let (next, generators_changed) =
        SCRIPTS.with(|scripts| scripts.borrow().get(url).ok_or_else(|| format!("no editable module {url}"))?.update(url, source))?;
    {
        v8::tc_scope!(let tc, scope);
        let text = bind::string(tc, source);
        let name = bind::string(tc, "acde:live-edit-validation");
        let origin = v8::ScriptOrigin::new(tc, name.into(), 0, 0, false, -1, None, false, false, true, None);
        let mut candidate = v8::script_compiler::Source::new(text, Some(&origin));
        if v8::script_compiler::compile_module(tc, &mut candidate).is_none() {
            let error = tc.exception().map(|error| error.to_rust_string_lossy(tc)).unwrap_or_default();
            return Err(format!("compile error: {error}"));
        }
    }
    if !generators_changed.is_empty() && super::has_active_generator(url, &next.lookup, &generators_changed)? {
        return Err("BlockedByActiveGenerator".into());
    }
    if !dry_run {
        SCRIPTS.with(|scripts| scripts.borrow_mut().insert(url.into(), next));
    }
    Ok(())
}
