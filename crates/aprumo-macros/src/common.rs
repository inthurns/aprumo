//! Syntax shared by the macros: names, keys of a `{ key: value, ... }` body,
//! paths of `uses`, durations.

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use quote::quote;
use syn::parse::{ParseStream, Parser};
use syn::{Ident, Token};

/// `OrderItem` → `order_item`.
pub fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// `order_item` → `OrderItem`.
pub fn camel(name: &str) -> String {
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

/// Principal kinds a Link can point to.
pub const PRINCIPALS: [&str; 5] = ["Person", "Agent", "Integration", "Contact", "System"];

/// The `aprumo` path of a principal kind.
pub fn principal_kind(name: &str) -> TokenStream {
    let kind = Ident::new(name, Span::call_site());
    quote!(::aprumo::principal::PrincipalKind::#kind)
}

/// Splits the content of a `{ key: value, ... }` body into its entries. A
/// value runs until the next top-level comma.
pub fn entries(input: ParseStream<'_>) -> syn::Result<Vec<(Ident, TokenStream)>> {
    let mut out: Vec<(Ident, TokenStream)> = Vec::new();
    while !input.is_empty() {
        let key: Ident = input.parse()?;
        if out.iter().any(|(k, _)| *k == key) {
            return Err(syn::Error::new(
                key.span(),
                format!("`{key}` is written twice"),
            ));
        }
        // `name?: ...` (an optional input field): the `?` leads the value.
        let optional: Option<Token![?]> = input.parse()?;
        input.parse::<Token![:]>()?;
        // Expressions (`check`, `apply`) may hold top-level commas, as in
        // closure parameters: parse them whole.
        if key == "check" || key == "apply" {
            let expr: syn::Expr = input.parse()?;
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
            out.push((key, quote!(#expr)));
            continue;
        }
        let mut value = TokenStream::new();
        if let Some(question) = optional {
            value.extend(quote!(#question));
        }
        while !input.is_empty() && !input.peek(Token![,]) {
            let tt: TokenTree = input.parse()?;
            value.extend([tt]);
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
        out.push((key, value));
    }
    Ok(out)
}

/// Parses `value` with a parser, keeping errors at their spans.
pub fn parse_with<T>(
    value: TokenStream,
    parser: impl FnOnce(ParseStream<'_>) -> syn::Result<T>,
) -> syn::Result<T> {
    Parser::parse2(parser, value)
}

/// Contents of a `[ ... ]` or `{ ... }` group.
pub fn group(value: &TokenStream, delimiter: Delimiter, what: &str) -> syn::Result<TokenStream> {
    let mut iter = value.clone().into_iter();
    match (iter.next(), iter.next()) {
        (Some(TokenTree::Group(g)), None) if g.delimiter() == delimiter => Ok(g.stream()),
        (Some(tt), _) => Err(syn::Error::new(tt.span(), format!("expected {what}"))),
        (None, _) => Err(syn::Error::new(
            Span::call_site(),
            format!("expected {what}"),
        )),
    }
}

/// Comma-separated identifiers of a `[ ... ]`.
pub fn ident_list(value: &TokenStream, what: &str) -> syn::Result<Vec<Ident>> {
    let inner = group(value, Delimiter::Bracket, what)?;
    parse_with(inner, |input| {
        let list = input.parse_terminated(Ident::parse_any_ident, Token![,])?;
        Ok(list.into_iter().collect())
    })
}

/// `30m`, `24h`, `2d`, `45s` → seconds.
pub fn duration_secs(value: &TokenStream) -> syn::Result<u64> {
    let lit: syn::LitInt = syn::parse2(value.clone())?;
    let digits: u64 = lit.base10_parse()?;
    let unit = match lit.suffix() {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => {
            return Err(syn::Error::new(
                lit.span(),
                "a duration is a number with s, m, h or d (e.g. 30m)",
            ));
        }
    };
    digits.checked_mul(unit).ok_or_else(|| {
        syn::Error::new(
            lit.span(),
            format!("the duration `{lit}` does not fit in 64 bits of seconds"),
        )
    })
}

trait ParseAnyIdent {
    fn parse_any_ident(input: ParseStream<'_>) -> syn::Result<Ident>;
}

impl ParseAnyIdent for Ident {
    fn parse_any_ident(input: ParseStream<'_>) -> syn::Result<Ident> {
        syn::ext::IdentExt::parse_any(input)
    }
}

/// One step of a `uses` path after its origin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// `.parent`
    Parent,
    /// `.children(T)`
    Children(Ident),
    /// `.links(L)`
    Links(Ident),
    /// `.to`
    To,
}

/// Where a `uses` path starts.
#[derive(Clone, Debug)]
pub enum Origin {
    /// `self`
    SelfObject,
    /// `parent`
    Parent,
    /// `actor`
    Actor,
    /// `input.x`
    Input(Ident),
    /// `root.T[attr == input.x]`
    Lookup {
        /// Type.
        ty: Ident,
        /// Attribute compared.
        attr: Ident,
        /// Input field compared with it.
        input: Ident,
    },
    /// `input.xs[] in root.T max N`
    List {
        /// Type.
        ty: Ident,
        /// Input field.
        input: Ident,
        /// Written maximum.
        max: u32,
    },
}

/// Most steps a path may take after its origin (design §4).
pub const MAX_STEPS: usize = 3;

/// A parsed `uses` path.
#[derive(Clone, Debug)]
pub struct UsePath {
    /// Origin.
    pub origin: Origin,
    /// Steps.
    pub steps: Vec<Step>,
}

impl UsePath {
    /// Object types and Links the path names, for compile-time checks.
    pub fn named(&self) -> (Vec<&Ident>, Vec<&Ident>) {
        let mut types = Vec::new();
        let mut links = Vec::new();
        if let Origin::Lookup { ty, .. } | Origin::List { ty, .. } = &self.origin {
            types.push(ty);
        }
        for step in &self.steps {
            match step {
                Step::Children(ty) => types.push(ty),
                Step::Links(link) => links.push(link),
                Step::Parent | Step::To => {}
            }
        }
        (types, links)
    }

    /// The path is `self`, without steps.
    pub fn is_self(&self) -> bool {
        matches!(self.origin, Origin::SelfObject) && self.steps.is_empty()
    }
}

/// Parses a `uses` path.
pub fn parse_path(tokens: TokenStream) -> syn::Result<UsePath> {
    let text = tokens.to_string();
    let span = tokens
        .clone()
        .into_iter()
        .next()
        .map_or_else(Span::call_site, |t| t.span());
    parse_with(tokens, |input| {
        let origin = parse_origin(input, &text, span)?;
        let mut steps = Vec::new();
        while input.peek(Token![.]) {
            input.parse::<Token![.]>()?;
            let name: Ident = syn::ext::IdentExt::parse_any(input)?;
            let step = match name.to_string().as_str() {
                "parent" => Step::Parent,
                "to" => Step::To,
                "from" => {
                    return Err(syn::Error::new(
                        name.span(),
                        "path step `.from` is not supported yet (it belongs to Operations on a Link)",
                    ));
                }
                "children" | "links" => {
                    let content;
                    syn::parenthesized!(content in input);
                    let target: Ident = content.parse()?;
                    if name == "children" {
                        Step::Children(target)
                    } else {
                        Step::Links(target)
                    }
                }
                other => {
                    return Err(syn::Error::new(
                        name.span(),
                        format!(
                            "unknown path step `.{other}`: use .parent, .children(T), .links(L) or .to"
                        ),
                    ));
                }
            };
            steps.push(step);
        }
        if steps.len() > MAX_STEPS {
            return Err(syn::Error::new(
                span,
                format!(
                    "path `{text}` takes {} steps; at most {MAX_STEPS} are allowed",
                    steps.len()
                ),
            ));
        }
        if !input.is_empty() {
            return Err(input.error(format!("unexpected tokens in path `{text}`")));
        }
        Ok(UsePath { origin, steps })
    })
}

fn parse_origin(input: ParseStream<'_>, text: &str, span: Span) -> syn::Result<Origin> {
    if input.peek(Token![self]) {
        input.parse::<Token![self]>()?;
        return Ok(Origin::SelfObject);
    }
    let head: Ident = syn::ext::IdentExt::parse_any(input)?;
    match head.to_string().as_str() {
        "parent" => Ok(Origin::Parent),
        "actor" => Ok(Origin::Actor),
        "link" | "from" | "to" => Err(syn::Error::new(
            head.span(),
            format!(
                "path origin `{head}` belongs to Operations on a Link, which are not supported yet"
            ),
        )),
        "input" => parse_input_origin(input, text, span),
        "root" => {
            input.parse::<Token![.]>()?;
            let ty: Ident = input.parse()?;
            let lookup;
            syn::bracketed!(lookup in input);
            let attr: Ident = lookup.parse()?;
            lookup.parse::<Token![==]>()?;
            let source: Ident = lookup.parse()?;
            if source != "input" {
                return Err(syn::Error::new(
                    source.span(),
                    "a lookup compares a `unique(lookup)` attribute with `input.x`",
                ));
            }
            lookup.parse::<Token![.]>()?;
            let input: Ident = lookup.parse()?;
            Ok(Origin::Lookup { ty, attr, input })
        }
        other => Err(syn::Error::new(
            head.span(),
            format!(
                "unknown path origin `{other}`: use self, parent, actor, link, from, to, input.x or root.T[...]"
            ),
        )),
    }
}

fn parse_input_origin(input: ParseStream<'_>, text: &str, span: Span) -> syn::Result<Origin> {
    input.parse::<Token![.]>()?;
    let field: Ident = input.parse()?;
    if !input.peek(syn::token::Bracket) {
        return Ok(Origin::Input(field));
    }
    // A list: input.xs[] or input.items[].field, then `in root.T max N`.
    let empty;
    syn::bracketed!(empty in input);
    if !empty.is_empty() {
        return Err(empty.error("a list path is written `input.xs[]`"));
    }
    if input.peek(Token![.]) {
        return Err(syn::Error::new(
            span,
            format!(
                "list path `{text}`: lists of records (`input.items[].field`) are not supported yet; use `input.xs[]` with an `[Id] max N` input"
            ),
        ));
    }
    input.parse::<Token![in]>()?;
    let root: Ident = input.parse()?;
    if root != "root" {
        return Err(syn::Error::new(
            root.span(),
            "a list path ends `in root.T max N`",
        ));
    }
    input.parse::<Token![.]>()?;
    let ty: Ident = input.parse()?;
    let max: Option<Ident> = if input.peek(Ident) {
        Some(input.parse()?)
    } else {
        None
    };
    let Some(word) = max.filter(|w| w == "max") else {
        return Err(syn::Error::new(
            span,
            format!("list path `{text}` needs `max N`: the most ids one call may name"),
        ));
    };
    let _ = word;
    let limit: syn::LitInt = input.parse()?;
    let max = limit.base10_parse::<u32>()?;
    Ok(Origin::List {
        ty,
        input: field,
        max,
    })
}

/// Splits `tokens` at top-level occurrences of the punctuation `sep`.
pub fn split_top(tokens: TokenStream, sep: char) -> Vec<TokenStream> {
    let mut parts = vec![TokenStream::new()];
    for tt in tokens {
        if let TokenTree::Punct(p) = &tt
            && p.as_char() == sep
        {
            parts.push(TokenStream::new());
            continue;
        }
        if let Some(last) = parts.last_mut() {
            last.extend([tt]);
        }
    }
    parts
}
