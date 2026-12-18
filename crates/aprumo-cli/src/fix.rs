//! `base fix`: rewrites the `triggers` of each `define_operation!` from
//! the sources alone.
//!
//! The app need not compile: a stale `triggers` is exactly what stops it.
//! So this reads the sources with `syn` and works out, by the same rules as
//! `catalog!`, which handlers each Operation wakes:
//! - the kinds an Operation can generate: its own `<type>.<op>`,
//!   `<Type>.created` (it creates) or `<Type>.updated` (its `self`),
//!   `<Type>.<write>` and `<Type>.updated` for each named write of its
//!   `uses`, `<Link>.created`/`<Link>.removed` for each `link(L)` and
//!   `unlink(L)`, and what the Operations it writes through write;
//! - the handlers: those `catalog! { handlers: [...] }` lists, in its
//!   order (none when it has no `handlers`; every `define_handler!` found
//!   when there is no catalog). With two catalogs, or one it cannot read,
//!   it writes nothing.
//!
//! Only the list after `triggers:` is replaced (or the entry added before
//! `check`/`apply`); comments and code elsewhere stay as they are. It runs
//! from the app's `base` command (`base fix`), or, when the app does not
//! compile, from the `base-fix` binary of this crate.
// Refs: plan 0.3; D8; RV-34.

use std::fmt;

// How deep Operations written through are followed: the same as `catalog!`.
use aprumo::handler::MAX_NESTING_DEPTH;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::parse::{ParseStream, Parser};
use syn::{Ident, Token};

/// A kind of Event: `subject.change`.
type Kind = (String, String);

/// One `define_operation!` found.
struct Operation {
    file: usize,
    /// `order.place`.
    name: String,
    /// `Order`.
    on: String,
    /// `place`.
    short: String,
    creates: bool,
    /// Named writes of `uses`: (`Order`, `close`).
    writes: Vec<(String, String)>,
    /// `<Link>.created` / `<Link>.removed`.
    links: Vec<Kind>,
    /// The handlers it lists, and the byte range of the `[...]`.
    triggers: Option<(Vec<String>, std::ops::Range<usize>)>,
    /// Where to add `triggers` when absent.
    insert_at: (usize, Placement),
}

/// How a new `triggers` entry is laid out.
enum Placement {
    /// Before the first `check`/`apply`, alone on its line: its indent.
    OwnLine(String),
    /// Before the first `check`/`apply`, which shares its line.
    Before,
    /// Right after `<op> on <Type>,` (no `check` nor `apply`).
    AfterHeader,
}

/// One `define_handler!` found: its name and kind.
struct Handler {
    name: String,
    /// `None`: a `Tick`, which no Operation wakes.
    on: Option<Kind>,
}

/// A `triggers` rewritten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fixed {
    /// The file.
    pub file: String,
    /// The Operation.
    pub operation: String,
    /// The list written.
    pub triggers: Vec<String>,
}

impl fmt::Display for Fixed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: `{}`: triggers: [{}]",
            self.file,
            self.operation,
            self.triggers.join(", ")
        )
    }
}

/// A source, or a declaration in it, `base fix` could not read. With any,
/// it changes nothing: the lists it would write may be incomplete.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{file}: {what}; nothing was changed")]
pub struct Unreadable {
    /// The file.
    pub file: String,
    /// What could not be read.
    pub what: String,
}

/// The name of what a macro declares (its first token), for reports.
fn first_name(tokens: &TokenStream) -> String {
    match tokens.clone().into_iter().next() {
        Some(TokenTree::Ident(i)) => format!("`{i}`"),
        _ => "(with no name)".to_owned(),
    }
}

/// Works out every Operation's `triggers` from `sources` (`(file, text)`).
/// Returns the sources it changed (with their new text), what it wrote, and
/// what it could not read (when anything, it changes no source).
pub fn fix_sources(
    sources: &[(String, String)],
) -> (Vec<(String, String)>, Vec<Fixed>, Vec<Unreadable>) {
    let mut operations = Vec::new();
    let mut handlers = Vec::new();
    let mut listed: Option<Vec<String>> = None;
    let mut catalogs = 0_usize;
    let mut unreadable = Vec::new();
    for (index, (file, text)) in sources.iter().enumerate() {
        let Ok(parsed) = syn::parse_file(text) else {
            unreadable.push(Unreadable {
                file: file.clone(),
                what: "not valid Rust".to_owned(),
            });
            continue;
        };
        let mut macros = Vec::new();
        collect_macros(&parsed.items, &mut macros);
        for mac in macros {
            let Some(name) = mac.path.segments.last().map(|s| s.ident.to_string()) else {
                continue;
            };
            match name.as_str() {
                "define_operation" => match read_operation(index, text, &mac.tokens) {
                    Ok(op) => operations.push(op),
                    Err(why) => unreadable.push(Unreadable {
                        file: file.clone(),
                        what: format!("define_operation! {}: {why}", first_name(&mac.tokens)),
                    }),
                },
                "define_handler" => match read_handler(&mac.tokens) {
                    Ok(handler) => handlers.push(handler),
                    Err(why) => unreadable.push(Unreadable {
                        file: file.clone(),
                        what: format!("define_handler! {}: {why}", first_name(&mac.tokens)),
                    }),
                },
                "catalog" => {
                    catalogs += 1;
                    // Which handlers run is the catalog's word: with two, or
                    // one it cannot read, it does not know.
                    if catalogs > 1 {
                        unreadable.push(Unreadable {
                            file: file.clone(),
                            what: "more than one `catalog!`".to_owned(),
                        });
                        continue;
                    }
                    match read_catalog_handlers(&mac.tokens) {
                        Ok(list) => listed = Some(list),
                        Err(why) => unreadable.push(Unreadable {
                            file: file.clone(),
                            what: format!("catalog!: {why}"),
                        }),
                    }
                }
                _ => {}
            }
        }
    }
    // The handlers in the catalog's order; those it does not list never
    // run, so no Operation lists them.
    let handlers: Vec<Handler> = match listed {
        Some(names) => names
            .iter()
            .filter_map(|n| handlers.iter().position(|h| h.name == *n))
            .map(|i| Handler {
                name: handlers[i].name.clone(),
                on: handlers[i].on.clone(),
            })
            .collect(),
        None => handlers,
    };

    let mut edits: Vec<Vec<(std::ops::Range<usize>, String)>> = vec![Vec::new(); sources.len()];
    let mut fixed = Vec::new();
    for op in &operations {
        let kinds = kinds_of(op, &operations, MAX_NESTING_DEPTH, true);
        let expected: Vec<String> = handlers
            .iter()
            .filter(|h| h.on.as_ref().is_some_and(|on| kinds.contains(on)))
            .map(|h| h.name.clone())
            .collect();
        let current: Vec<String> = op
            .triggers
            .as_ref()
            .map(|t| t.0.clone())
            .unwrap_or_default();
        let same = current.len() == expected.len() && expected.iter().all(|e| current.contains(e));
        if same {
            continue;
        }
        let list = format!("[{}]", expected.join(", "));
        let edit = match (&op.triggers, &op.insert_at) {
            (Some((_, range)), _) => (range.clone(), list),
            (None, (at, Placement::OwnLine(indent))) => {
                (*at..*at, format!("triggers: {list},\n{indent}"))
            }
            (None, (at, Placement::Before)) => (*at..*at, format!("triggers: {list}, ")),
            (None, (at, Placement::AfterHeader)) => (*at..*at, format!(" triggers: {list},")),
        };
        edits[op.file].push(edit);
        fixed.push(Fixed {
            file: sources[op.file].0.clone(),
            operation: op.name.clone(),
            triggers: expected,
        });
    }

    let mut changed = Vec::new();
    if !unreadable.is_empty() {
        return (changed, fixed, unreadable);
    }
    for (index, mut file_edits) in edits.into_iter().enumerate() {
        if file_edits.is_empty() {
            continue;
        }
        let (file, text) = &sources[index];
        let mut text = text.clone();
        // From the end, so earlier offsets stay right.
        file_edits.sort_by_key(|edit| std::cmp::Reverse(edit.0.start));
        for (range, replacement) in file_edits {
            text.replace_range(range, &replacement);
        }
        changed.push((file.clone(), text));
    }
    (changed, fixed, unreadable)
}

/// `base fix [--src <dir>]`: the exit code, standard output and standard
/// error. Writes back only the files whose `triggers` changed.
pub fn run(dir: &str) -> (std::process::ExitCode, String, String) {
    let root = std::path::Path::new(dir);
    let sources = match crate::check::read_sources(root) {
        Ok(sources) => sources,
        Err(error) => {
            return (
                std::process::ExitCode::from(2),
                String::new(),
                format!("base fix: {dir}: {error}\n"),
            );
        }
    };
    let (changed, fixed, unreadable) = fix_sources(&sources);
    let mut err: String = unreadable
        .iter()
        .map(|u| format!("base fix: {u}\n"))
        .collect();
    for (file, text) in &changed {
        if let Err(error) = std::fs::write(root.join(file), text) {
            err.push_str(&format!("base fix: {file}: {error}\n"));
            return (std::process::ExitCode::FAILURE, String::new(), err);
        }
    }
    // A file it could not read may hold an Operation or a handler: the
    // lists may be incomplete, so it fails, writes nothing and prints none.
    if !unreadable.is_empty() {
        return (std::process::ExitCode::FAILURE, String::new(), err);
    }
    let mut out: String = fixed.iter().map(|f| format!("{f}\n")).collect();
    if fixed.is_empty() {
        out.push_str("base fix: every `triggers` is up to date\n");
    }
    (std::process::ExitCode::SUCCESS, out, err)
}

/// Every macro at module level (in inline modules too, but not in test
/// modules).
fn collect_macros<'a>(items: &'a [syn::Item], out: &mut Vec<&'a syn::Macro>) {
    for item in items {
        match item {
            syn::Item::Macro(m) => out.push(&m.mac),
            syn::Item::Mod(m) if !is_cfg_test(&m.attrs) => {
                if let Some((_, items)) = &m.content {
                    collect_macros(items, out);
                }
            }
            _ => {}
        }
    }
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg") && a.parse_args::<Ident>().is_ok_and(|ident| ident == "test")
    })
}

/// The kinds Operation `op` can generate; its own Event only when `own`
/// (an Operation written through records none).
fn kinds_of(op: &Operation, all: &[Operation], depth: usize, own: bool) -> Vec<Kind> {
    let mut kinds = Vec::new();
    if own {
        kinds.push((snake(&op.on), op.short.clone()));
    }
    let change = if op.creates { "created" } else { "updated" };
    kinds.push((op.on.clone(), change.to_owned()));
    for (ty, write) in &op.writes {
        kinds.push((ty.clone(), write.clone()));
        kinds.push((ty.clone(), "updated".to_owned()));
        if depth == 0 {
            continue;
        }
        let inner = all.iter().find(|o| o.on == *ty && o.short == *write);
        if let Some(inner) = inner {
            kinds.extend(kinds_of(inner, all, depth - 1, false));
        }
    }
    kinds.extend(op.links.iter().cloned());
    kinds
}

/// The entries of a macro body: `key: value`, where the values of `check`,
/// `apply` and `do` are expressions (closures hold top-level commas).
fn entries(input: ParseStream<'_>) -> syn::Result<Vec<(Ident, TokenStream)>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let key: Ident = syn::ext::IdentExt::parse_any(input)?;
        let _optional: Option<Token![?]> = input.parse()?;
        input.parse::<Token![:]>()?;
        if key == "do" {
            // A handler's `do` may hold `deliver(p, fields: [..], channel:
            // inbox)`, which is not a Rust expression: its arguments are
            // blanked, then the `do` is read as an expression (a comma
            // inside `<...>` or a closure's body is not its end), as
            // `define_handler!` reads it.
            let rest: TokenStream = input.parse()?;
            let (_expr, tail) = (|input: ParseStream<'_>| {
                let expr: syn::Expr = input.parse()?;
                let tail: TokenStream = input.parse()?;
                Ok((expr, tail))
            })
            .parse2(blank_deliver(rest))?;
            out.push((key, TokenStream::new()));
            let more = (|input: ParseStream<'_>| {
                if !input.is_empty() {
                    input.parse::<Token![,]>()?;
                }
                entries(input)
            })
            .parse2(tail)?;
            out.extend(more);
            return Ok(out);
        } else if key == "check" || key == "apply" {
            // Only its position counts (where `triggers` goes before it).
            let _expr: syn::Expr = input.parse()?;
            out.push((key, TokenStream::new()));
        } else {
            let mut value = TokenStream::new();
            while !input.is_empty() && !input.peek(Token![,]) {
                let tt: TokenTree = input.parse()?;
                value.extend([tt]);
            }
            out.push((key, value));
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(out)
}

/// `tokens` with the arguments of every `deliver(...)` left out
/// (`deliver()`), at any depth: what is left is a Rust expression.
fn blank_deliver(tokens: TokenStream) -> TokenStream {
    let mut out = Vec::new();
    let mut after_deliver = false;
    for token in tokens {
        let next = match token {
            TokenTree::Group(group)
                if after_deliver && group.delimiter() == Delimiter::Parenthesis =>
            {
                let mut blank = proc_macro2::Group::new(Delimiter::Parenthesis, TokenStream::new());
                blank.set_span(group.span());
                TokenTree::Group(blank)
            }
            TokenTree::Group(group) => {
                let mut inner =
                    proc_macro2::Group::new(group.delimiter(), blank_deliver(group.stream()));
                inner.set_span(group.span());
                TokenTree::Group(inner)
            }
            other => other,
        };
        after_deliver = matches!(&next, TokenTree::Ident(word) if word == "deliver");
        out.push(next);
    }
    out.into_iter().collect()
}

fn read_operation(file: usize, text: &str, tokens: &TokenStream) -> Result<Operation, String> {
    let parser = |input: ParseStream<'_>| {
        let short: Ident = input.parse()?;
        let _on: Ident = input.parse()?;
        let ty: Ident = input.parse()?;
        let comma: Token![,] = input.parse()?;
        Ok((short, ty, comma.span, entries(input)?))
    };
    let (short, ty, comma, body) = parser
        .parse2(tokens.clone())
        .map_err(|e| format!("expected `<op> on <Type>,` then `key: value` entries ({e})"))?;
    let (on, short) = (ty.to_string(), short.to_string());
    let mut op = Operation {
        file,
        name: format!("{}.{short}", snake(&on)),
        on,
        short,
        creates: false,
        writes: Vec::new(),
        links: Vec::new(),
        triggers: None,
        insert_at: (comma.byte_range().end, Placement::AfterHeader),
    };
    for (key, value) in &body {
        match key.to_string().as_str() {
            "creates" => op.creates = value.to_string() == "true",
            "uses" => read_uses(value, &mut op),
            "triggers" => {
                let list = read_list(value).ok_or("`triggers` is not a list `[...]`")?;
                op.triggers = Some(list);
            }
            "check" | "apply" if matches!(op.insert_at.1, Placement::AfterHeader) => {
                op.insert_at = entry_start(text, key.span());
            }
            _ => {}
        }
    }
    Ok(op)
}

/// Where an entry starts, and how a new entry before it is laid out.
fn entry_start(text: &str, span: Span) -> (usize, Placement) {
    let at = span.byte_range().start;
    let line_start = text
        .get(..at)
        .and_then(|t| t.rfind('\n'))
        .map_or(0, |i| i + 1);
    let before = text.get(line_start..at).unwrap_or("");
    if before.chars().all(char::is_whitespace) {
        return (at, Placement::OwnLine(before.to_owned()));
    }
    (at, Placement::Before)
}

/// The modes of each target: named writes and Links created or removed.
fn read_uses(value: &TokenStream, op: &mut Operation) {
    let Some(TokenTree::Group(group)) = value.clone().into_iter().next() else {
        return;
    };
    let tokens: Vec<TokenTree> = group.stream().into_iter().collect();
    // After each `=>`, up to the next top-level comma: the modes.
    let mut i = 0;
    while i + 1 < tokens.len() {
        let arrow = matches!((&tokens[i], &tokens[i + 1]),
            (TokenTree::Punct(a), TokenTree::Punct(b)) if a.as_char() == '=' && b.as_char() == '>');
        i += 1;
        if !arrow {
            continue;
        }
        i += 1;
        while i < tokens.len() && !matches!(&tokens[i], TokenTree::Punct(p) if p.as_char() == ',') {
            read_mode(&tokens, i, op);
            i += 1;
        }
    }
}

/// The mode starting at `tokens[i]`, if any: `link(L)`, `unlink(L)` or
/// `<type>.<write>`.
fn read_mode(tokens: &[TokenTree], i: usize, op: &mut Operation) {
    let TokenTree::Ident(word) = &tokens[i] else {
        return;
    };
    let starts_mode = i == 0
        || matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '+' || p.as_char() == '>');
    if !starts_mode {
        return;
    }
    match (tokens.get(i + 1), tokens.get(i + 2)) {
        (Some(TokenTree::Group(g)), _) if word == "link" || word == "unlink" => {
            let change = if word == "link" { "created" } else { "removed" };
            op.links.push((g.stream().to_string(), change.to_owned()));
        }
        (Some(TokenTree::Punct(dot)), Some(TokenTree::Ident(write))) if dot.as_char() == '.' => {
            op.writes
                .push((camel(&word.to_string()), write.to_string()));
        }
        _ => {}
    }
}

/// `[a, b]`: the names and the byte range of the brackets.
fn read_list(value: &TokenStream) -> Option<(Vec<String>, std::ops::Range<usize>)> {
    let Some(TokenTree::Group(group)) = value.clone().into_iter().next() else {
        return None;
    };
    if group.delimiter() != Delimiter::Bracket {
        return None;
    }
    let names = group
        .stream()
        .into_iter()
        .filter_map(|t| match t {
            TokenTree::Ident(i) => Some(i.to_string()),
            _ => None,
        })
        .collect();
    Some((names, group.span().byte_range()))
}

fn read_handler(tokens: &TokenStream) -> Result<Handler, String> {
    let parser = |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        input.parse::<Token![,]>()?;
        Ok((name, entries(input)?))
    };
    let (name, body) = parser
        .parse2(tokens.clone())
        .map_err(|e| format!("expected `<name>,` then `key: value` entries ({e})"))?;
    let (_, on) = body.iter().find(|(k, _)| k == "on").ok_or("no `on`")?;
    // `Tick("<cron>"[, tz: <calendar>])`: woken by its schedule only.
    let mut tokens = on.clone().into_iter();
    if let (Some(TokenTree::Ident(word)), Some(TokenTree::Group(_))) =
        (tokens.next(), tokens.next())
        && word == "Tick"
    {
        return Ok(Handler {
            name: name.to_string(),
            on: None,
        });
    }
    let parts: Vec<String> = on
        .clone()
        .into_iter()
        .filter_map(|t| match t {
            TokenTree::Ident(i) => Some(i.to_string()),
            _ => None,
        })
        .collect();
    let [subject, change] = parts.as_slice() else {
        return Err(format!(
            "`on: {on}` is not `<Subject>.<change>` (two parts, not {})",
            parts.len()
        ));
    };
    Ok(Handler {
        name: name.to_string(),
        on: Some((subject.clone(), change.clone())),
    })
}

/// The catalog's `handlers`; none when it has no such key (then no handler
/// runs, as `catalog!` reads it).
fn read_catalog_handlers(tokens: &TokenStream) -> Result<Vec<String>, String> {
    let body = entries
        .parse2(tokens.clone())
        .map_err(|e| format!("expected `key: value` entries ({e})"))?;
    let Some((_, value)) = body.iter().find(|(k, _)| k == "handlers") else {
        return Ok(Vec::new());
    };
    read_list(value)
        .map(|(names, _)| names)
        .ok_or_else(|| "`handlers` is not a list `[...]`".to_owned())
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

fn camel(name: &str) -> String {
    name.split('_')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        })
        .collect()
}
