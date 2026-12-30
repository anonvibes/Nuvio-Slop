//! Port of DomBridge.kt. Ksoup's CSS selectors (jsoup syntax, including `:contains`, `:has`, `:eq`)
//! are matched here over the tree the `scraper` crate parses.
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

use regex::Regex;
use scraper::{ElementRef, Html};

const MAX_CACHED_DOCUMENTS: usize = 8;

#[derive(Debug)]
enum Pseudo {
    Contains(String),
    ContainsOwn(String),
    Matches(Regex),
    MatchesOwn(Regex),
    Has(Vec<Complex>),
    Not(Vec<Complex>),
    Is(Vec<Complex>),
    Eq(i64),
    Lt(i64),
    Gt(i64),
    /// a, b, from the end, same type only
    Nth(i64, i64, bool, bool),
    OnlyChild,
    OnlyOfType,
    Empty,
    Root,
}

#[derive(Debug)]
enum Simple {
    Tag(String),
    Id(String),
    Class(String),
    Attr(String, Option<(char, String)>),
    AttrRegex(String, Regex),
    AttrPrefix(String),
    Pseudo(Pseudo),
}

#[derive(Debug, Default)]
struct Complex {
    /// (combinator to the previous compound, compound); the first combinator is only used by `:has`.
    parts: Vec<(char, Vec<Simple>)>,
}

struct Parser<'a> {
    chars: &'a [char],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> { self.chars.get(self.at).copied() }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        self.at += 1;
        c
    }
    fn skip_space(&mut self) -> bool {
        let start = self.at;
        while self.peek().is_some_and(char::is_whitespace) { self.at += 1; }
        self.at > start
    }
    fn ident(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c == '\\' {
                self.at += 1;
                if let Some(next) = self.bump() { out.push(next); }
            } else if c.is_alphanumeric() || c == '-' || c == '_' || c == '|' {
                out.push(c);
                self.at += 1;
            } else {
                break;
            }
        }
        out
    }
    /// The text up to the matching close character (the opening one already read).
    fn balanced(&mut self, open: char, close: char) -> Option<String> {
        let mut depth = 1;
        let mut quote = None;
        let mut out = String::new();
        while let Some(c) = self.bump() {
            if c == '\\' {
                out.push(c);
                out.push(self.bump()?);
                continue;
            }
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == open => depth += 1,
                None if c == close => {
                    depth -= 1;
                    if depth == 0 { return Some(out); }
                }
                None => {}
            }
            out.push(c);
        }
        None
    }

    fn list(&mut self) -> Option<Vec<Complex>> {
        let mut out = vec![self.complex()?];
        while self.peek() == Some(',') {
            self.at += 1;
            out.push(self.complex()?);
        }
        (self.at >= self.chars.len()).then_some(out)
    }

    fn complex(&mut self) -> Option<Complex> {
        let mut complex = Complex::default();
        self.skip_space();
        let mut combinator = ' ';
        loop {
            if let Some(c @ ('>' | '+' | '~')) = self.peek() {
                self.at += 1;
                combinator = c;
                self.skip_space();
            }
            let compound = self.compound()?;
            if compound.is_empty() { return None; }
            complex.parts.push((combinator, compound));
            let spaced = self.skip_space();
            match self.peek() {
                None | Some(',') => return Some(complex),
                Some('>' | '+' | '~') => combinator = ' ',
                Some(_) if spaced => combinator = ' ',
                Some(_) => return None,
            }
        }
    }

    fn compound(&mut self) -> Option<Vec<Simple>> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Some('*') => {
                    self.at += 1;
                    out.push(Simple::Tag("*".into()));
                }
                Some('#') => {
                    self.at += 1;
                    out.push(Simple::Id(self.ident()));
                }
                Some('.') => {
                    self.at += 1;
                    out.push(Simple::Class(self.ident()));
                }
                Some('[') => {
                    self.at += 1;
                    let body = self.balanced('[', ']')?;
                    out.push(attribute(&body)?);
                }
                Some(':') => {
                    self.at += 1;
                    let name = self.ident().to_lowercase();
                    let arg = if self.peek() == Some('(') {
                        self.at += 1;
                        Some(self.balanced('(', ')')?)
                    } else {
                        None
                    };
                    out.push(Simple::Pseudo(pseudo(&name, arg)?));
                }
                Some(c) if c.is_alphanumeric() || c == '-' || c == '_' || c == '\\' => {
                    out.push(Simple::Tag(self.ident().replace('|', ":").to_lowercase()));
                }
                _ => return Some(out),
            }
        }
    }
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() >= 2 && (bytes[0] == b'"' || bytes[0] == b'\'') && bytes[bytes.len() - 1] == bytes[0] {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

fn attribute(body: &str) -> Option<Simple> {
    let body = body.trim();
    if let Some(prefix) = body.strip_prefix('^') {
        if !prefix.contains('=') { return Some(Simple::AttrPrefix(prefix.to_lowercase())); }
    }
    let Some(eq) = body.find('=') else { return Some(Simple::Attr(body.to_lowercase(), None)) };
    let mut name = &body[..eq];
    let mut op = '=';
    if let Some(last) = name.chars().last() {
        if "^$*~!|".contains(last) {
            op = last;
            name = &name[..name.len() - 1];
        }
    }
    let name = name.trim().to_lowercase();
    let value = unquote(&body[eq + 1..]);
    if op == '~' { return Some(Simple::AttrRegex(name, Regex::new(&value).ok()?)); }
    Some(Simple::Attr(name, Some((op, value))))
}

fn nth(arg: &str) -> Option<(i64, i64)> {
    let arg: String = arg.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    match arg.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    match arg.split_once('n') {
        None => Some((0, arg.parse().ok()?)),
        Some((a, b)) => {
            let a = match a { "" | "+" => 1, "-" => -1, other => other.parse().ok()? };
            let b = if b.is_empty() { 0 } else { b.trim_start_matches('+').parse().ok()? };
            Some((a, b))
        }
    }
}

fn sub_list(arg: &str) -> Option<Vec<Complex>> {
    let chars: Vec<char> = arg.chars().collect();
    Parser { chars: &chars, at: 0 }.list()
}

fn pseudo(name: &str, arg: Option<String>) -> Option<Pseudo> {
    let number = |a: &Option<String>| a.as_deref()?.trim().parse::<i64>().ok();
    Some(match name {
        "contains" => Pseudo::Contains(normalize(&unquote(arg.as_deref()?)).to_lowercase()),
        "containsown" => Pseudo::ContainsOwn(normalize(&unquote(arg.as_deref()?)).to_lowercase()),
        "matches" => Pseudo::Matches(Regex::new(arg.as_deref()?).ok()?),
        "matchesown" => Pseudo::MatchesOwn(Regex::new(arg.as_deref()?).ok()?),
        "has" => Pseudo::Has(sub_list(arg.as_deref()?)?),
        "not" => Pseudo::Not(sub_list(arg.as_deref()?)?),
        "is" => Pseudo::Is(sub_list(arg.as_deref()?)?),
        "eq" => Pseudo::Eq(number(&arg)?),
        "lt" => Pseudo::Lt(number(&arg)?),
        "gt" => Pseudo::Gt(number(&arg)?),
        "first-child" => Pseudo::Nth(0, 1, false, false),
        "last-child" => Pseudo::Nth(0, 1, true, false),
        "first-of-type" => Pseudo::Nth(0, 1, false, true),
        "last-of-type" => Pseudo::Nth(0, 1, true, true),
        "nth-child" => nth(arg.as_deref()?).map(|(a, b)| Pseudo::Nth(a, b, false, false))?,
        "nth-last-child" => nth(arg.as_deref()?).map(|(a, b)| Pseudo::Nth(a, b, true, false))?,
        "nth-of-type" => nth(arg.as_deref()?).map(|(a, b)| Pseudo::Nth(a, b, false, true))?,
        "nth-last-of-type" => nth(arg.as_deref()?).map(|(a, b)| Pseudo::Nth(a, b, true, true))?,
        "only-child" => Pseudo::OnlyChild,
        "only-of-type" => Pseudo::OnlyOfType,
        "empty" => Pseudo::Empty,
        "root" => Pseudo::Root,
        _ => return None,
    })
}

fn normalize(text: &str) -> String { text.split_whitespace().collect::<Vec<_>>().join(" ") }

fn parent(el: ElementRef<'_>) -> Option<ElementRef<'_>> { el.parent().and_then(ElementRef::wrap) }
fn element_children(el: ElementRef<'_>) -> Vec<ElementRef<'_>> { el.children().filter_map(ElementRef::wrap).collect() }
fn next_sibling(el: ElementRef<'_>) -> Option<ElementRef<'_>> { el.next_siblings().find_map(ElementRef::wrap) }
fn prev_sibling(el: ElementRef<'_>) -> Option<ElementRef<'_>> { el.prev_siblings().find_map(ElementRef::wrap) }

const BLOCK_TAGS: &[&str] = &["address", "article", "aside", "blockquote", "body", "br", "caption", "center", "dd", "div",
    "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header",
    "hr", "html", "li", "main", "nav", "ol", "p", "pre", "section", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul"];

fn collect_text(el: ElementRef<'_>, out: &mut String) {
    if matches!(el.value().name(), "script" | "style") { return; }
    for child in el.children() {
        if let Some(text) = child.value().as_text() {
            out.push_str(text);
        } else if let Some(child) = ElementRef::wrap(child) {
            let block = BLOCK_TAGS.contains(&child.value().name());
            if block { out.push(' '); }
            collect_text(child, out);
            if block { out.push(' '); }
        }
    }
}

fn element_text(el: ElementRef<'_>) -> String {
    let mut out = String::new();
    collect_text(el, &mut out);
    normalize(&out)
}

fn own_text(el: ElementRef<'_>) -> String {
    let joined: String = el.children().filter_map(|c| c.value().as_text().map(|t| t.to_string())).collect();
    normalize(&joined)
}

fn attr_matches(el: ElementRef<'_>, name: &str, test: &Option<(char, String)>) -> bool {
    let actual = el.value().attrs().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v);
    let Some((op, expected)) = test else { return actual.is_some() };
    let expected = expected.trim().to_lowercase();
    match op {
        '!' => actual.map(|a| a.trim().to_lowercase()).unwrap_or_default() != expected,
        _ => actual.is_some_and(|actual| {
            let actual = actual.to_lowercase();
            match op {
                '=' => actual.trim() == expected,
                '^' => actual.starts_with(&expected),
                '$' => actual.ends_with(&expected),
                '*' => actual.contains(&expected),
                '|' => actual == expected || actual.starts_with(&format!("{expected}-")),
                _ => false,
            }
        }),
    }
}

fn sibling_index(el: ElementRef<'_>, from_end: bool, of_type: bool) -> i64 {
    let name = el.value().name();
    let counts = |e: &ElementRef<'_>| !of_type || e.value().name() == name;
    let n = if from_end {
        el.next_siblings().filter_map(ElementRef::wrap).filter(counts).count()
    } else {
        el.prev_siblings().filter_map(ElementRef::wrap).filter(counts).count()
    };
    n as i64 + 1
}

fn matches_simple(el: ElementRef<'_>, simple: &Simple, root: ElementRef<'_>) -> bool {
    match simple {
        Simple::Tag(tag) => tag == "*" || el.value().name().eq_ignore_ascii_case(tag),
        Simple::Id(id) => el.value().attr("id") == Some(id.as_str()),
        Simple::Class(class) => el.value().attr("class")
            .is_some_and(|c| c.split_whitespace().any(|c| c.eq_ignore_ascii_case(class))),
        Simple::Attr(name, test) => attr_matches(el, name, test),
        Simple::AttrRegex(name, regex) => el.value().attrs().any(|(k, v)| k.eq_ignore_ascii_case(name) && regex.is_match(v)),
        Simple::AttrPrefix(prefix) => el.value().attrs().any(|(k, _)| k.to_lowercase().starts_with(prefix)),
        Simple::Pseudo(pseudo) => match pseudo {
            Pseudo::Contains(text) => element_text(el).to_lowercase().contains(text),
            Pseudo::ContainsOwn(text) => own_text(el).to_lowercase().contains(text),
            Pseudo::Matches(regex) => regex.is_match(&element_text(el)),
            Pseudo::MatchesOwn(regex) => regex.is_match(&own_text(el)),
            Pseudo::Not(list) => !list.iter().any(|c| matches_complex(el, c, root)),
            Pseudo::Is(list) => list.iter().any(|c| matches_complex(el, c, root)),
            Pseudo::Has(list) => list.iter().any(|c| has_relative(el, c)),
            Pseudo::Eq(n) => sibling_index(el, false, false) - 1 == *n,
            Pseudo::Lt(n) => el.id() != root.id() && sibling_index(el, false, false) - 1 < *n,
            Pseudo::Gt(n) => sibling_index(el, false, false) - 1 > *n,
            Pseudo::Nth(a, b, from_end, of_type) => {
                let index = sibling_index(el, *from_end, *of_type);
                if *a == 0 { index == *b } else { (index - b) % a == 0 && (index - b) / a >= 0 }
            }
            Pseudo::OnlyChild => prev_sibling(el).is_none() && next_sibling(el).is_none() && parent(el).is_some(),
            Pseudo::OnlyOfType => sibling_index(el, false, true) == 1 && sibling_index(el, true, true) == 1,
            Pseudo::Empty => el.children().all(|c| {
                ElementRef::wrap(c).is_none() && c.value().as_text().map_or(true, |t| t.trim().is_empty())
            }),
            Pseudo::Root => el.id() == root.id(),
        },
    }
}

fn matches_compound(el: ElementRef<'_>, compound: &[Simple], root: ElementRef<'_>) -> bool {
    compound.iter().all(|s| matches_simple(el, s, root))
}

/// Matches `parts[..=last]` ending at `el`; `anchor` is the `:has` element a leading combinator refers to.
fn matches_from(el: ElementRef<'_>, parts: &[(char, Vec<Simple>)], root: ElementRef<'_>, anchor: Option<ElementRef<'_>>) -> bool {
    let Some(((combinator, compound), rest)) = parts.split_last() else { return true };
    if !matches_compound(el, compound, root) { return false; }
    if rest.is_empty() {
        let Some(anchor) = anchor else { return true };
        return match combinator {
            '>' => parent(el).is_some_and(|p| p.id() == anchor.id()),
            '+' => prev_sibling(el).is_some_and(|p| p.id() == anchor.id()),
            '~' => el.prev_siblings().any(|s| s.id() == anchor.id()),
            _ => el.ancestors().any(|a| a.id() == anchor.id()),
        };
    }
    let up = || (el.id() != root.id()).then(|| parent(el)).flatten();
    match combinator {
        '>' => up().is_some_and(|p| matches_from(p, rest, root, anchor)),
        '+' => prev_sibling(el).is_some_and(|p| matches_from(p, rest, root, anchor)),
        '~' => el.prev_siblings().filter_map(ElementRef::wrap).any(|p| matches_from(p, rest, root, anchor)),
        _ => {
            let mut current = up();
            while let Some(p) = current {
                if matches_from(p, rest, root, anchor) { return true; }
                current = (p.id() != root.id()).then(|| parent(p)).flatten();
            }
            false
        }
    }
}

fn matches_complex(el: ElementRef<'_>, complex: &Complex, root: ElementRef<'_>) -> bool {
    matches_from(el, &complex.parts, root, None)
}

fn has_relative(anchor: ElementRef<'_>, complex: &Complex) -> bool {
    let sibling = matches!(complex.parts.first(), Some(('+' | '~', _)));
    let scope = if sibling { parent(anchor).unwrap_or(anchor) } else { anchor };
    scope.descendants().filter_map(ElementRef::wrap)
        .filter(|e| e.id() != anchor.id())
        .any(|e| matches_from(e, &complex.parts, scope, Some(anchor)))
}

/// `root.select(selector)`: the root and its descendants in document order. None for a bad selector.
fn select<'a>(root: ElementRef<'a>, selector: &str) -> Option<Vec<ElementRef<'a>>> {
    let list = sub_list(selector)?;
    Some(root.descendants().filter_map(ElementRef::wrap)
        .filter(|e| list.iter().any(|c| matches_complex(*e, c, root)))
        .collect())
}

/// (document id, node id). The node id type belongs to a crate that is not a direct dependency,
/// so it is kept type-erased and recovered with a witness value of the same type.
type NodeKey = (String, Rc<dyn Any>);

fn same_type<T: Any + Copy>(any: &dyn Any, _witness: T) -> Option<T> { any.downcast_ref::<T>().copied() }

fn node_of<'a>(doc: &'a Html, node: &dyn Any) -> Option<ElementRef<'a>> {
    let id = same_type(node, doc.tree.root().id())?;
    doc.tree.get(id).and_then(ElementRef::wrap)
}

/// Kotlin `class DomBridge`: parsed documents and the element ids handed to the plugin.
#[derive(Default)]
pub struct DomBridge {
    documents: HashMap<String, Html>,
    elements: HashMap<String, NodeKey>,
    loaded: Vec<String>,
    counter: u64,
}

fn id_array(ids: &[String]) -> String {
    let quoted: Vec<String> = ids.iter().map(|i| format!("\"{}\"", i.replace('"', "\\\""))).collect();
    format!("[{}]", quoted.join(","))
}

fn lookup<'a>(documents: &'a HashMap<String, Html>, elements: &HashMap<String, NodeKey>, id: &str) -> Option<ElementRef<'a>> {
    let (doc, node) = elements.get(id)?;
    node_of(documents.get(doc)?, node.as_ref())
}

impl DomBridge {
    pub fn load(&mut self, html: &str) -> String {
        let id = format!("doc_{}_{}", self.counter, rand::random::<u32>() >> 1);
        self.counter += 1;
        self.documents.insert(id.clone(), Html::parse_document(html));
        self.loaded.push(id.clone());
        while self.loaded.len() > MAX_CACHED_DOCUMENTS {
            let evicted = self.loaded.remove(0);
            self.documents.remove(&evicted);
            self.elements.retain(|_, (doc, _)| doc != &evicted);
        }
        id
    }

    fn remember<I: Any + Copy + std::fmt::Debug>(&mut self, prefix: &str, doc: &str, nodes: &[I]) -> String {
        let ids: Vec<String> = nodes.iter().enumerate().map(|(index, node)| {
            let id = format!("{prefix}:{index}:{node:?}");
            self.elements.insert(id.clone(), (doc.to_string(), Rc::new(*node) as Rc<dyn Any>));
            id
        }).collect();
        id_array(&ids)
    }

    fn cache<I: Any + Copy>(&mut self, doc_id: &str, doc: &str, nodes: &[I]) -> String {
        let ids: Vec<String> = nodes.iter().map(|node| {
            let id = format!("{doc_id}:node:{}", self.counter);
            self.counter += 1;
            self.elements.insert(id.clone(), (doc.to_string(), Rc::new(*node) as Rc<dyn Any>));
            id
        }).collect();
        id_array(&ids)
    }

    pub fn select_in_document(&mut self, doc_id: &str, selector: &str) -> String {
        let Some(doc) = self.documents.get(doc_id) else { return "[]".into() };
        if selector.is_empty() { return "[]".into(); }
        let Some(found) = select(doc.root_element(), selector) else { return "[]".into() };
        let nodes: Vec<_> = found.iter().map(|e| e.id()).collect();
        self.remember(doc_id, doc_id, &nodes)
    }

    pub fn find(&mut self, doc_id: &str, element_id: &str, selector: &str) -> String {
        let Some((doc, _)) = self.elements.get(element_id).cloned() else { return "[]".into() };
        let Some(element) = lookup(&self.documents, &self.elements, element_id) else { return "[]".into() };
        let Some(found) = select(element, selector) else { return "[]".into() };
        let nodes: Vec<_> = found.iter().map(|e| e.id()).collect();
        self.remember(&format!("{doc_id}:find"), &doc, &nodes)
    }

    pub fn text(&self, element_ids: &str) -> String {
        element_ids.split(',').filter(|i| !i.is_empty())
            .filter_map(|i| lookup(&self.documents, &self.elements, i))
            .map(element_text)
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn document_html(&self, doc_id: &str) -> String {
        self.documents.get(doc_id).map(|d| d.root_element().html()).unwrap_or_default()
    }
    pub fn outer_html(&self, element_id: &str) -> String {
        lookup(&self.documents, &self.elements, element_id).map(|e| e.html()).unwrap_or_default()
    }
    pub fn inner_html(&self, element_id: &str) -> String {
        lookup(&self.documents, &self.elements, element_id).map(|e| e.inner_html()).unwrap_or_default()
    }

    pub fn matches(&self, doc_id: &str, element_id: &str, selector: &str) -> bool {
        let Some(doc) = self.documents.get(doc_id) else { return false };
        let Some((element_doc, node)) = self.elements.get(element_id) else { return false };
        if element_doc != doc_id { return false; }
        let Some(element) = node_of(doc, node.as_ref()) else { return false };
        select(doc.root_element(), selector).is_some_and(|found| found.iter().any(|e| e.id() == element.id()))
    }

    pub fn children(&mut self, doc_id: &str, element_id: &str) -> String {
        let Some((doc, _)) = self.elements.get(element_id).cloned() else { return "[]".into() };
        let Some(element) = lookup(&self.documents, &self.elements, element_id) else { return "[]".into() };
        let nodes: Vec<_> = element_children(element).iter().map(|e| e.id()).collect();
        self.cache(doc_id, &doc, &nodes)
    }

    pub fn parents(&mut self, doc_id: &str, element_ids: &str) -> String {
        let mut doc = doc_id.to_string();
        let mut nodes = Vec::new();
        for id in element_ids.split(',') {
            let Some(element) = lookup(&self.documents, &self.elements, id) else { continue };
            if let Some(p) = parent(element) {
                if !nodes.contains(&p.id()) {
                    nodes.push(p.id());
                    if let Some((d, _)) = self.elements.get(id) { doc = d.clone(); }
                }
            }
        }
        self.cache(doc_id, &doc, &nodes)
    }

    pub fn attr(&self, element_id: &str, name: &str) -> String {
        lookup(&self.documents, &self.elements, element_id)
            .and_then(|e| e.value().attrs().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string()))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "__UNDEFINED__".into())
    }

    /// `next` / `prev` element sibling.
    pub fn sibling(&mut self, doc_id: &str, element_id: &str, forward: bool) -> String {
        let none = || "__NONE__".to_string();
        let Some((doc, _)) = self.elements.get(element_id).cloned() else { return none() };
        let Some(element) = lookup(&self.documents, &self.elements, element_id) else { return none() };
        let Some(found) = (if forward { next_sibling(element) } else { prev_sibling(element) }) else { return none() };
        let node = found.id();
        let id = format!("{doc_id}:{}:{node:?}", if forward { "next" } else { "prev" });
        self.elements.insert(id.clone(), (doc, Rc::new(node) as Rc<dyn Any>));
        id
    }
}
