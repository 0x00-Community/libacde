use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;
use std::rc::Rc;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionBody, ArrowFunctionExpression, Expression, Function, FunctionBody, ImportExpression, ImportMeta, MethodDefinition, ObjectProperty,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::scope::ScopeFlags;

use crate::host::realm::realm_local;

use super::live_map::{self, Positions, Rendered};

pub(super) const SPECIFIER: &str = "acde:dev-live-edit";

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
    id: usize,
    header: usize,
    body: Range<usize>,
    insert: usize,
    kind: Kind,
    asynchronous: bool,
    method: bool,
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
    methods: Vec<usize>,
}

impl Sites {
    fn push(&mut self, header: usize, body: Range<usize>, insert: usize, kind: Kind, asynchronous: bool) -> usize {
        let index = self.sites.len();
        self.sites.push(Site {
            id: index,
            header,
            body,
            insert,
            kind,
            asynchronous,
            method: false,
            parent: None,
            children: Vec::new(),
            version: 0,
            replacement: None,
        });
        index
    }

    fn block(&mut self, header: usize, body: &FunctionBody, kind: Kind, asynchronous: bool) -> usize {
        let span = body.span;
        let start = span.start as usize + 1;
        let insert = body.directives.last().map_or(start, |directive| directive.span.end as usize);
        self.push(header, start..span.end as usize - 1, insert, kind, asynchronous)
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

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        self.methods.push(method.value.span.start as usize);
        walk::walk_method_definition(self, method);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if property.method
            && let Expression::FunctionExpression(function) = &property.value
        {
            self.methods.push(function.span.start as usize);
        }
        walk::walk_object_property(self, property);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = &function.body {
            self.block(function.span.start as usize, body, if function.generator { Kind::Generator } else { Kind::Block }, function.r#async);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
        match &function.body {
            ArrowFunctionBody::FunctionBody(body) => {
                self.block(function.span.start as usize, body, Kind::Block, function.r#async);
            }
            body => {
                let span = body.span();
                self.push(function.span.start as usize, span.start as usize..span.end as usize, span.start as usize, Kind::Expression, function.r#async);
            }
        }
        walk::walk_arrow_function_expression(self, function);
    }
}

struct Script {
    source: String,
    shape: Sites,
    by_id: Vec<usize>,
    positions: Option<Rc<Positions>>,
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
        shape.methods.sort_unstable();
        for (id, site) in shape.sites.iter_mut().enumerate() {
            site.id = id;
            site.method = shape.methods.binary_search(&site.header).is_ok();
        }
        let by_id = (0..shape.sites.len()).collect();
        Ok(Self { source: source.into(), shape, by_id, positions: None, lookup, revision: 0 })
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

    fn render_text(&self, range: Range<usize>, replacing: bool, out: &mut Rendered) {
        let mut offset = range.start;
        if replacing {
            let first = self.shape.module_expressions.partition_point(|(range, _)| range.start < offset);
            for (span, helper) in self.shape.module_expressions[first..].iter().take_while(|(span, _)| span.end <= range.end) {
                out.copy(&self.source, offset..span.start);
                _ = write!(out, "{}{helper}", self.lookup);
                offset = span.end;
            }
        }
        out.copy(&self.source, offset..range.end);
    }

    fn render_scope(&self, url: &str, range: Range<usize>, children: &[usize], replacing: bool, out: &mut Rendered) {
        let mut offset = range.start;
        for &child in children {
            let site = &self.shape.sites[child];
            self.render_text(offset..site.body.start, replacing, out);
            self.render_site(url, child, replacing, out);
            offset = site.body.end;
        }
        self.render_text(offset..range.end, replacing, out);
    }

    fn render_site(&self, url: &str, index: usize, replacing: bool, out: &mut Rendered) {
        let site = &self.shape.sites[index];
        let lookup = &self.lookup;
        let id = site.id;
        let version = site.version;
        let call = format!("{lookup}({url},{id},{version})");
        match site.kind {
            Kind::Block | Kind::Generator => {
                out.copy(&self.source, site.body.start..site.insert);
                _ = write!(out, ";const {lookup}Body={call};if({lookup}Body!==void 0)return ");
                if site.kind == Kind::Generator {
                    _ = write!(out, "yield* {lookup}Apply(eval({lookup}Body),this,arguments");
                    if site.method {
                        out.raw(",k=>super[k],(k,v)=>super[k]=v");
                    }
                    out.raw(");");
                } else {
                    _ = write!(out, "eval({lookup}Body);");
                }
                out.raw(";");
                self.render_scope(url, site.insert..site.body.end, &site.children, replacing, out);
            }
            Kind::Expression => {
                _ = write!(out, "({call}===void 0?(");
                self.render_scope(url, site.body.clone(), &site.children, replacing, out);
                _ = write!(out, "):eval({call}))");
            }
        }
    }

    fn render(&mut self, url: &str) -> String {
        let mut out = Rendered::default();
        let start = if self.source.starts_with("#!") { self.source.find('\n').map_or(self.source.len(), |end| end + 1) } else { 0 };
        out.copy(&self.source, 0..start);
        let lookup = &self.lookup;
        _ = write!(
            out,
            "import{{body as {lookup},apply as {lookup}Apply}}from'{SPECIFIER}';const {lookup}Meta=()=>import.meta,{lookup}Import=(s,o)=>import(s,o);"
        );
        let encoded_url = serde_json::to_string(url).unwrap();
        self.render_scope(&encoded_url, start..self.source.len(), &self.shape.roots, false, &mut out);
        self.positions = Some(Rc::new(out.positions(&self.source)));
        out.finish(url, &self.source, live_map::original(url, &self.source).as_ref())
    }

    fn same_header(&self, before: usize, updated: &Self, after: usize) -> bool {
        let before = &self.shape.sites[before];
        let after = &updated.shape.sites[after];
        before.kind == after.kind
            && before.asynchronous == after.asynchronous
            && before.method == after.method
            && self.source[before.header..before.body.start] == updated.source[after.header..after.body.start]
    }

    fn match_sites(&self, updated: &Self, before: &[usize], after: &[usize], matched: &mut [Option<usize>]) -> Option<()> {
        if before.len() > after.len() {
            return None;
        }
        let mut remaining = after;
        for &old in before {
            let index = if before.len() == after.len() {
                self.same_header(old, updated, *remaining.first()?).then_some(0)?
            } else {
                let mut choices = remaining.iter().enumerate().filter(|&(_, &new)| self.same_header(old, updated, new));
                let (index, _) = choices.next()?;
                if choices.next().is_some() {
                    return None;
                }
                index
            };
            let new = remaining[index];
            remaining = &remaining[index + 1..];
            matched[new] = Some(old);
            self.match_sites(updated, &self.shape.sites[old].children, &updated.shape.sites[new].children, matched)?;
        }
        Some(())
    }

    fn update(&self, url: &str, source: &str) -> Result<(Self, Vec<usize>), String> {
        let mut next = Self::parse(source, self.lookup.clone())?;
        next.positions = self.positions.clone();
        next.revision = self.revision.checked_add(1).ok_or("too many source edits")?;
        if source.contains(&self.lookup) {
            return Err("the edit conflicts with a live-edit binding".into());
        }
        if self.outline(0..self.source.len(), &self.shape.roots) != next.outline(0..source.len(), &next.shape.roots) {
            return Err("BlockedByTopLevelEsModuleChange".into());
        }
        let mut matched = vec![None; next.shape.sites.len()];
        self.match_sites(&next, &self.shape.roots, &next.shape.roots, &mut matched).ok_or("BlockedByFunctionShapeChange")?;

        let mut changed = Vec::new();
        let mut generators_changed = Vec::new();
        let mut new_id = self.by_id.len();
        next.by_id.resize(next.shape.sites.len(), 0);
        for (index, before) in matched.into_iter().enumerate() {
            let Some(before) = before.map(|before| &self.shape.sites[before]) else {
                next.shape.sites[index].id = new_id;
                next.by_id[new_id] = index;
                new_id += 1;
                continue;
            };
            let after = &next.shape.sites[index];
            if self.outline(before.body.clone(), &before.children) != next.outline(after.body.clone(), &after.children) {
                if after.kind == Kind::Generator {
                    generators_changed.push(before.id);
                }
                changed.push(index);
            }
            let after = &mut next.shape.sites[index];
            after.id = before.id;
            next.by_id[after.id] = index;
            after.version = before.version;
            after.replacement.clone_from(&before.replacement);
        }
        for &index in &changed {
            next.shape.sites[index].version = next.revision;
        }
        let encoded_url = serde_json::to_string(url).unwrap();
        let original_map = live_map::original(url, source);
        for index in changed {
            let site = &next.shape.sites[index];
            let line = source[..site.body.start].bytes().filter(|&byte| byte == b'\n').count();
            let mut replacement = Rendered::default();
            replacement.raw(&"\n".repeat(line));
            let asynchronous = if site.asynchronous { "async" } else { "" };
            if site.kind == Kind::Generator {
                let prefix = match (site.asynchronous, site.method) {
                    (false, false) => "(function*",
                    (true, false) => "(async function*",
                    (false, true) => "({*",
                    (true, true) => "({async *",
                };
                _ = write!(replacement, "{prefix} {}Generator{}(){{", next.lookup, site.id);
            } else {
                _ = write!(replacement, "({asynchronous}()=>{{");
            }
            if site.kind == Kind::Expression {
                replacement.raw("return (");
            }
            next.render_scope(&encoded_url, site.body.clone(), &site.children, true, &mut replacement);
            if site.kind == Kind::Expression {
                replacement.raw(");");
            }
            if site.kind == Kind::Generator {
                replacement.raw(if site.method { "\n}})" } else { "\n})" });
            } else {
                replacement.raw("\n})()");
            }
            if !url.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
                _ = write!(replacement, "\n//# sourceURL={url}");
            }
            next.shape.sites[index].replacement = Some(replacement.finish(url, source, original_map.as_ref()));
        }
        Ok((next, generators_changed))
    }
}

fn parsed_module(source: &[u8]) -> Option<Script> {
    let source = std::str::from_utf8(source).ok()?;
    let mut lookup = "__acdeModuleLiveEdit".to_owned();
    while source.contains(&lookup) {
        lookup.push('_');
    }
    let script = Script::parse(source, lookup).ok()?;
    (!script.shape.sites.is_empty()).then_some(script)
}

fn remember(url: &str, mut script: Script) -> String {
    let text = script.render(url);
    SCRIPTS.with(|scripts| scripts.borrow_mut().insert(url.into(), script));
    text
}

pub(super) fn prepare_j8(url: &str, source: &[u8]) -> Option<String> {
    let mut script = parsed_module(source)?;
    let text = script.render(url);
    j8::executor::CodeCache::default().module(&j8::frame::Source { text: &text, file: url }, Default::default()).ok()?;
    SCRIPTS.with(|scripts| scripts.borrow_mut().insert(url.to_owned(), script));
    Some(text)
}

fn replacement(url: &str, index: usize, version: u32) -> Option<String> {
    SCRIPTS.with(|scripts| {
        let scripts = scripts.borrow();
        let script = scripts.get(url)?;
        let site = script.shape.sites.get(*script.by_id.get(index)?)?;
        (site.version != version).then(|| site.replacement.clone()).flatten()
    })
}

pub(super) fn body_j8<'s>(a: &mut j8::frame::Scope<'s, '_>, _: j8::frame::Value<'s>, args: &[j8::frame::Value<'s>]) -> Result<j8::frame::Value<'s>, j8::frame::Error> {
    let [url, index, version] = args else { return Ok(j8::frame::Value::Undefined) };
    let url = a.to_string(*url)?;
    let index = a.to_number(*index)?;
    let version = a.to_number(*version)?;
    Ok(replacement(&url, index as usize, version as u32).map_or(j8::frame::Value::Undefined, |text| a.string(&text).into()))
}

pub(super) fn source_position(url: &str, line: u32, column: u32) -> Option<(u32, u32)> {
    SCRIPTS.with(|scripts| scripts.borrow().get(url)?.positions.as_ref()?.source_position(line, column))
}

pub(super) fn is_editable(url: &str) -> bool {
    SCRIPTS.with(|scripts| scripts.borrow().contains_key(url))
}

pub(super) fn source(url: &str) -> Option<String> {
    SCRIPTS.with(|scripts| scripts.borrow().get(url).map(|script| script.source.clone()))
}

pub(super) fn edit_j8(url: &str, source: &str, dry_run: bool) -> Result<(), String> {
    let (next, generators_changed) =
        SCRIPTS.with(|scripts| scripts.borrow().get(url).ok_or_else(|| format!("no editable module {url}"))?.update(url, source))?;
    j8::executor::CodeCache::default().module(&j8::frame::Source { text: source, file: url }, Default::default())
        .map_err(|error| format!("compile error: {error}"))?;
    if !generators_changed.is_empty() {
        return Err("j8 cannot determine whether edited generator instances are suspended".into());
    }
    if !dry_run {
        SCRIPTS.with(|scripts| scripts.borrow_mut().insert(url.into(), next));
    }
    Ok(())
}

pub(super) fn clear() {
    SCRIPTS.with(|scripts| scripts.borrow_mut().clear());
}
