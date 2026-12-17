//! `define_handler!` (design §5, plan 0.3 RV-1).
//!
//! ```text
//! define_handler! { flag_large, on: Order.created, as: causer,
//!     uses: { o: self => read, stores: o.links(Desk).to => reference },
//!     do: |ev, o, stores| { guard!(o.view().total().is_some_and(|t| t > 1_000))?; op!(order.flag, o) },
//! }
//! ```
//!
//! Generates the handler marker (`flag_large`, a [`Handler`]), one handle
//! per target and the `do` as a function that records each `op!` in
//! [`Calls`]. Checked here, at compile time:
//! - `on` is `<Type>.<change>`, `<Link>.<change>` or `<type>.<op>`, never
//!   the base's (`aprumo.*`); whether a listed Operation generates it is
//!   for `catalog!`;
//! - `as: causer` calls no sensitive Operation; `as: system(owner, ops)`
//!   calls only what `ops` lists, every entry of `ops` is called, and none
//!   is sensitive, structural, or without `System` among its callers;
//! - targets are `self` and `self.links(L).to` along a structural Link
//!   from `self`'s type, read or referenced;
//! - the `do` calls no macro but `guard!` and `op!`, so every `op!` is
//!   seen here.
//!
//! [`Handler`]: ::aprumo::handler::Handler
//! [`Calls`]: ::aprumo::handler::Calls

use proc_macro2::{Delimiter, Group, Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::parse::ParseStream;
use syn::{Ident, Token};

use crate::common::{Origin, Step, camel, entries, group, parse_path, parse_with};

/// What a target of a handler may be asked for: it never writes.
enum Mode {
    Read,
    Reference,
}

struct Use {
    name: Ident,
    /// `None` for `self`; the Link for `self.links(L).to`.
    link: Option<Ident>,
    modes: Vec<Mode>,
}

/// `<module>.<short>` as written (an Operation of type `camel(module)`).
#[derive(Clone)]
struct OpName {
    module: Ident,
    short: Ident,
}

impl OpName {
    fn text(&self) -> String {
        format!("{}.{}", self.module, self.short)
    }

    fn ty(&self) -> Ident {
        Ident::new(&camel(&self.module.to_string()), self.module.span())
    }
}

enum As {
    Causer,
    System { owner: Ident, ops: Vec<OpName> },
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let (name, body) = parse_with(input, |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        input.parse::<Token![,]>()?;
        Ok((name, handler_entries(input)?))
    })?;
    let name_text = name.to_string();
    if name_text.starts_with("__aprumo") {
        return Err(syn::Error::new(
            name.span(),
            "names starting with `__aprumo` are reserved",
        ));
    }
    let (mut on, mut authority, mut uses, mut body_fn) = (None, None, Vec::new(), None);
    for (key, value) in body {
        match key.to_string().as_str() {
            "on" => on = Some(parse_on(value)?),
            "as" => authority = Some(parse_as(value)?),
            "uses" => uses = parse_uses(&value, &name)?,
            "do" => body_fn = Some(value),
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not supported in define_handler! yet (on, as, uses, do); `after`, `deliver` and `call` arrive later"
                    ),
                ));
            }
        }
    }
    let missing =
        |what: &str| syn::Error::new(name.span(), format!("handler `{name}` needs `{what}`"));
    let Some((subject, change, operation_kind)) = on else {
        return Err(missing("on: <Type>.<change> | <type>.<op>"));
    };
    let Some(authority) = authority else {
        return Err(missing("as: causer | system(owner: <role>, ops: [...])"));
    };
    let Some(body_fn) = body_fn else {
        return Err(missing("do: |ev, targets...| { ... }"));
    };

    // The `do`: `guard!` and `op!` rewritten, every `op!` collected.
    let mut calls: Vec<OpName> = Vec::new();
    let body_fn = rewrite(body_fn, &mut calls)?;
    if let As::System { ops, .. } = &authority {
        check_ceiling(&name, ops, &calls)?;
    }

    // `self`: the Object of the Event (for a Link, its `from`).
    let subject_ty = if operation_kind {
        Ident::new(&camel(&subject.to_string()), subject.span())
    } else {
        subject.clone()
    };
    let self_ty = quote!(<#subject_ty as ::aprumo::handler::Subject>::Object);
    let source = if operation_kind {
        quote!(::aprumo::handler::KindSource::Operation)
    } else {
        quote!(<#subject_ty as ::aprumo::handler::Subject>::SOURCE)
    };
    let (subject_text, change_text) = (subject.to_string(), change.to_string());

    let mut checks = Vec::new();
    // Each Operation it calls, once.
    let mut called: Vec<OpName> = Vec::new();
    for call in &calls {
        if !called.iter().any(|c| c.text() == call.text()) {
            called.push(call.clone());
        }
    }
    for op in &called {
        checks.push(operation_checks(&name, op, &authority));
    }

    // Targets and their handles.
    let hidden = format_ident!("__aprumo_handler_{}", name_text);
    let marker_camel = camel(&name_text);
    let mut target_specs = Vec::new();
    let mut handle_items = Vec::new();
    let mut handle_names = Vec::new();
    let mut bindings = Vec::new();
    let mut params = Vec::new();
    let mut args = Vec::new();
    for (index, target) in uses.iter().enumerate() {
        let target_name = &target.name;
        let target_text = target_name.to_string();
        let has_read = target.modes.iter().any(|m| matches!(m, Mode::Read));
        let modes = target.modes.iter().map(|m| match m {
            Mode::Read => quote!(::aprumo::run::Mode::Read),
            Mode::Reference => quote!(::aprumo::run::Mode::Reference),
        });
        let handle = format_ident!("{}{}", marker_camel, camel(&target_text));
        let (object_ty, steps, type_name) = match &target.link {
            None => (
                self_ty.clone(),
                quote!(&[]),
                quote!(Some(<#self_ty as ::aprumo::decl::Type>::META.name)),
            ),
            Some(link) => {
                let not_structural = format!(
                    "handler `{name}`, target `{target_name}`: Link `{link}` is not structural (parent, member_of, grant or cedar_attr); in 0.3 a handler follows only structural Links from `self` (other targets need `Tainted` values, which arrive later)"
                );
                let not_from = format!(
                    "handler `{name}`, target `{target_name}`: Link `{link}` does not start from the type of `self`"
                );
                let read_principal = format!(
                    "handler `{name}`, target `{target_name}`: Link `{link}` points to a principal, which has no attributes to read; use `reference`"
                );
                checks.push(quote! {
                    const _: () = {
                        let link = <#link as ::aprumo::decl::Link>::META;
                        assert!(link.structural, #not_structural);
                        assert!(::aprumo::decl::same_name(link.from, <#self_ty as ::aprumo::decl::Type>::PATH), #not_from);
                        assert!(link.to_type || !#has_read, #read_principal);
                    };
                });
                (
                    quote!(<#link as ::aprumo::handler::LinkTo>::To),
                    quote!(&[
                        ::aprumo::run::PathStep::Links(&<#link as ::aprumo::decl::Link>::META),
                        ::aprumo::run::PathStep::To,
                    ]),
                    quote!(None),
                )
            }
        };
        target_specs.push(quote! {
            ::aprumo::run::Target {
                name: #target_text,
                type_name: #type_name,
                origin: ::aprumo::run::Origin::SelfObject,
                steps: #steps,
                modes: &[#(#modes),*],
            }
        });
        let view = if has_read {
            quote! {
                /// The target's attributes (needs `read`).
                pub fn view(&self) -> <#object_ty as ::aprumo::run::Viewable>::View<'a> {
                    <#object_ty as ::aprumo::run::Viewable>::view(self.object)
                }
            }
        } else {
            TokenStream::new()
        };
        let item_doc = format!("Target `{target_text}` of handler `{name_text}`.");
        handle_names.push(handle.clone());
        handle_items.push(quote! {
            #[doc = #item_doc]
            pub struct #handle<'a> {
                object: &'a ::aprumo::run::Loaded,
            }

            impl<'a> #handle<'a> {
                #[doc(hidden)]
                pub(super) fn __new(object: &'a ::aprumo::run::Loaded) -> Self {
                    Self { object }
                }
                /// Id of the Object.
                pub fn id(&self) -> ::aprumo::run::Id {
                    ::aprumo::run::Id(self.object.id)
                }
                #view
            }

            impl ::aprumo::handler::HandlerTarget for #handle<'_> {
                type Object = #object_ty;
                fn object_id(&self) -> u128 {
                    self.object.id
                }
            }
        });
        let missing =
            quote!(::aprumo::handler::HandlerStop::MissingTarget { target: #target_text });
        if target.link.is_none() {
            bindings.push(quote! {
                let Some(__aprumo_object) = __aprumo_cx.targets.get(#index).and_then(|objects| objects.first()) else {
                    return Err(#missing);
                };
                let #target_name = #hidden::#handle::__new(__aprumo_object);
            });
            params.push(quote!(&#hidden::#handle<'_>));
        } else {
            let all = format_ident!("{}All", handle);
            let all_doc =
                format!("The Objects of target `{target_text}` of handler `{name_text}`.");
            handle_names.push(all.clone());
            handle_items.push(quote! {
                #[doc = #all_doc]
                pub struct #all<'a> {
                    objects: &'a [::aprumo::run::Loaded],
                }

                impl<'a> #all<'a> {
                    #[doc(hidden)]
                    pub(super) fn __new(objects: &'a [::aprumo::run::Loaded]) -> Self {
                        Self { objects }
                    }
                    /// Number of Objects.
                    pub fn len(&self) -> usize {
                        self.objects.len()
                    }
                    /// Whether there are none.
                    pub fn is_empty(&self) -> bool {
                        self.objects.is_empty()
                    }
                    /// Each Object, as a handle.
                    pub fn iter(&self) -> impl Iterator<Item = #handle<'a>> + 'a {
                        self.objects.iter().map(|object| #handle { object })
                    }
                }
            });
            bindings.push(quote! {
                let Some(__aprumo_objects) = __aprumo_cx.targets.get(#index) else {
                    return Err(#missing);
                };
                let #target_name = #hidden::#all::__new(__aprumo_objects);
            });
            params.push(quote!(&#hidden::#all<'_>));
        }
        args.push(quote!(&#target_name));
    }

    let calls_meta = calls.iter().map(|op| {
        let (ty, short) = (op.ty(), op.short.to_string());
        quote!((<#ty as ::aprumo::decl::Type>::PATH, #short))
    });
    let authority_meta = match &authority {
        As::Causer => quote!(::aprumo::handler::Authority::Causer),
        As::System { owner, ops } => {
            let ops = ops.iter().map(|op| {
                let (ty, short) = (op.ty(), op.short.to_string());
                quote!((<#ty as ::aprumo::decl::Type>::PATH, #short))
            });
            quote!(::aprumo::handler::Authority::System {
                owner: <#owner as ::aprumo::decl::Role>::META.name,
                ops: &[#(#ops),*],
            })
        }
    };
    let doc = format!("Handler `{name_text}`, declared with `define_handler!`.");

    Ok(quote! {
        #[doc = #doc]
        #[allow(non_camel_case_types)]
        pub struct #name;

        // The handles live in a module of their own: the `do`, written in
        // the app's module, cannot reach their fields.
        #[doc(hidden)]
        #[allow(non_snake_case, unused_imports)]
        mod #hidden {
            use super::*;
            #(#handle_items)*
        }

        impl #name {
            fn __run(
                __aprumo_cx: &::aprumo::handler::HandlerContext<'_>,
                __aprumo_calls: &::aprumo::handler::Calls,
            ) -> ::core::result::Result<(), ::aprumo::handler::HandlerStop> {
                #(#bindings)*
                fn __aprumo_call<F>(f: F) -> F
                where
                    F: FnOnce(&::aprumo::handler::HandlerEvent, #(#params),*)
                        -> ::core::result::Result<(), ::aprumo::handler::HandlerStop>,
                {
                    f
                }
                (__aprumo_call(#body_fn))(&__aprumo_cx.event, #(#args),*)
            }
        }

        impl ::aprumo::handler::Handler for #name {
            const META: ::aprumo::handler::HandlerMeta = ::aprumo::handler::HandlerMeta {
                name: #name_text,
                path: concat!(module_path!(), "::", #name_text),
                on: ::aprumo::decl::EventKind { subject: #subject_text, change: #change_text },
                source: #source,
                authority: #authority_meta,
                calls: &[#(#calls_meta),*],
            };
            const RUN: ::aprumo::handler::HandlerRun = ::aprumo::handler::HandlerRun {
                meta: <Self as ::aprumo::handler::Handler>::META,
                targets: &[#(#target_specs),*],
                run: #name::__run,
            };
        }

        #(#checks)*
    })
}

/// The entries of the body: like `define_operation!`, but `as` and `do` are
/// keywords, and `do` is a closure (with top-level commas).
fn handler_entries(input: ParseStream<'_>) -> syn::Result<Vec<(Ident, TokenStream)>> {
    let mut out: Vec<(Ident, TokenStream)> = Vec::new();
    while !input.is_empty() {
        let key: Ident = syn::ext::IdentExt::parse_any(input)?;
        if out.iter().any(|(k, _)| *k == key) {
            return Err(syn::Error::new(
                key.span(),
                format!("`{key}` is written twice"),
            ));
        }
        input.parse::<Token![:]>()?;
        if key == "do" {
            let expr: syn::Expr = input.parse()?;
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
            out.push((key, quote!(#expr)));
            continue;
        }
        let mut value = TokenStream::new();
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

/// `Order.created`, `Seller.removed`, `order.place`: (subject, change,
/// whether it is an Operation's own Event).
fn parse_on(value: TokenStream) -> syn::Result<(Ident, Ident, bool)> {
    parse_with(value, |input| {
        let subject: Ident = input.parse()?;
        if subject
            .to_string()
            .to_ascii_lowercase()
            .starts_with("aprumo")
        {
            return Err(syn::Error::new(
                subject.span(),
                format!(
                    "`{subject}.*` are the base's Events; a handler listens to the app's own kinds (`<Type>.created`, `<Type>.<write>`, `<Type>.updated`, `<Link>.created`, `<Link>.removed`, `<type>.<op>`)"
                ),
            ));
        }
        if subject == "Tick" {
            return Err(syn::Error::new(
                subject.span(),
                "`Tick(<cron>)` arrives later in 0.3 (milestone R2)",
            ));
        }
        input.parse::<Token![.]>()?;
        let change: Ident = syn::ext::IdentExt::parse_any(input)?;
        if !input.is_empty() {
            return Err(input.error("write `on: <Type>.<change>` or `on: <type>.<op>`"));
        }
        let operation = subject
            .to_string()
            .chars()
            .next()
            .is_some_and(char::is_lowercase);
        Ok((subject, change, operation))
    })
}

/// `causer` or `system(owner: <role>, ops: [type.op, ...])`.
fn parse_as(value: TokenStream) -> syn::Result<As> {
    parse_with(value, |input| {
        let word: Ident = input.parse()?;
        if word == "causer" && input.is_empty() {
            return Ok(As::Causer);
        }
        if word != "system" {
            return Err(syn::Error::new(
                word.span(),
                "write `as: causer` or `as: system(owner: <role>, ops: [<type>.<op>, ...])`",
            ));
        }
        let args;
        syn::parenthesized!(args in input);
        let fields = entries(&args)?;
        let (mut owner, mut ops) = (None, None);
        for (key, value) in fields {
            match key.to_string().as_str() {
                "owner" => owner = Some(syn::parse2::<Ident>(value)?),
                "ops" => ops = Some(parse_op_list(&value)?),
                _ => {
                    return Err(syn::Error::new(
                        key.span(),
                        "`system(...)` takes `owner: <role>` and `ops: [<type>.<op>, ...]`",
                    ));
                }
            }
        }
        let (Some(owner), Some(ops)) = (owner, ops) else {
            return Err(syn::Error::new(
                word.span(),
                "`system(...)` needs `owner: <role>` (who answers for it) and `ops: [...]` (the exact ceiling of what it calls)",
            ));
        };
        Ok(As::System { owner, ops })
    })
}

fn parse_op_list(value: &TokenStream) -> syn::Result<Vec<OpName>> {
    let inner = group(value, Delimiter::Bracket, "`ops: [<type>.<op>, ...]`")?;
    parse_with(inner, |input| {
        let mut out = Vec::new();
        while !input.is_empty() {
            out.push(parse_op_name(input)?);
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(out)
    })
}

fn parse_op_name(input: ParseStream<'_>) -> syn::Result<OpName> {
    let module: Ident = input.parse()?;
    input.parse::<Token![.]>()?;
    let short: Ident = syn::ext::IdentExt::parse_any(input)?;
    Ok(OpName { module, short })
}

/// `{ name: path => modes, ... }`: `self`, or `self.links(L).to` (also
/// written from a target that is `self`: `o.links(L).to`).
fn parse_uses(value: &TokenStream, handler: &Ident) -> syn::Result<Vec<Use>> {
    let inner = group(
        value,
        Delimiter::Brace,
        "`uses: { name: path => modes, ... }`",
    )?;
    let mut out: Vec<Use> = Vec::new();
    for (name, spec) in parse_with(inner, entries)? {
        if name.to_string().starts_with("__aprumo") {
            return Err(syn::Error::new(
                name.span(),
                "names starting with `__aprumo` are reserved",
            ));
        }
        let (path, modes) = split_arrow(spec, &name)?;
        // A path from a target that is `self` starts at `self`.
        let mut tokens: Vec<TokenTree> = path.into_iter().collect();
        if let Some(TokenTree::Ident(first)) = tokens.first()
            && out.iter().any(|u| u.link.is_none() && u.name == *first)
        {
            tokens[0] = TokenTree::Ident(Ident::new("self", first.span()));
        }
        let path_text = tokens.iter().map(ToString::to_string).collect::<String>();
        let path = parse_path(tokens.into_iter().collect())?;
        let link = match (&path.origin, path.steps.as_slice()) {
            (Origin::SelfObject, []) => None,
            (Origin::SelfObject, [Step::Links(link), Step::To]) => Some(link.clone()),
            _ => {
                return Err(syn::Error::new(
                    name.span(),
                    format!(
                        "handler `{handler}`, target `{name}`: `{path_text}` is not `self` nor `self.links(L).to`; in 0.3 a handler reads `self` and structural Links from it (other paths need `Tainted` values, which arrive later)"
                    ),
                ));
            }
        };
        let modes = crate::common::split_top(modes, '+')
            .into_iter()
            .map(|mode| parse_mode(mode, &name))
            .collect::<syn::Result<Vec<_>>>()?;
        out.push(Use { name, link, modes });
    }
    Ok(out)
}

fn split_arrow(spec: TokenStream, name: &Ident) -> syn::Result<(TokenStream, TokenStream)> {
    let tokens: Vec<TokenTree> = spec.into_iter().collect();
    for i in 0..tokens.len().saturating_sub(1) {
        let (TokenTree::Punct(a), TokenTree::Punct(b)) = (&tokens[i], &tokens[i + 1]) else {
            continue;
        };
        if a.as_char() == '=' && b.as_char() == '>' {
            let path = tokens[..i].iter().cloned().collect();
            let modes = tokens[i + 2..].iter().cloned().collect();
            return Ok((path, modes));
        }
    }
    Err(syn::Error::new(
        name.span(),
        format!("write `{name}: <path> => <modes>`"),
    ))
}

fn parse_mode(tokens: TokenStream, target: &Ident) -> syn::Result<Mode> {
    let text = tokens.to_string();
    let word: Ident = syn::parse2(tokens).map_err(|_| {
        syn::Error::new(
            target.span(),
            format!("target `{target}`: mode `{text}`; a handler's targets are `read` or `reference` (it writes only through `op!`)"),
        )
    })?;
    match word.to_string().as_str() {
        "read" => Ok(Mode::Read),
        "reference" => Ok(Mode::Reference),
        _ => Err(syn::Error::new(
            word.span(),
            format!(
                "target `{target}`: mode `{word}`; a handler's targets are `read` or `reference` (it writes only through `op!`)"
            ),
        )),
    }
}

/// Rewrites `guard!(cond)` and `op!(type.op, target[, input])` in the `do`,
/// collecting each `op!` in order. Any other macro, or a name starting with
/// `__aprumo`, is refused: nothing may hide a call.
fn rewrite(tokens: TokenStream, calls: &mut Vec<OpName>) -> syn::Result<TokenStream> {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out = TokenStream::new();
    let mut i = 0;
    while i < tokens.len() {
        let invocation = match (&tokens[i], tokens.get(i + 1), tokens.get(i + 2)) {
            (
                TokenTree::Ident(name),
                Some(TokenTree::Punct(bang)),
                Some(TokenTree::Group(args)),
            ) if bang.as_char() == '!' => Some((name, args)),
            _ => None,
        };
        if let Some((name, args)) = invocation {
            out.extend(expand_call(name, args, calls)?);
            i += 3;
            continue;
        }
        match &tokens[i] {
            TokenTree::Ident(ident) if ident.to_string().starts_with("__aprumo") => {
                return Err(syn::Error::new(
                    ident.span(),
                    "names starting with `__aprumo` are reserved",
                ));
            }
            TokenTree::Group(inner) => {
                let mut rewritten = Group::new(inner.delimiter(), rewrite(inner.stream(), calls)?);
                rewritten.set_span(inner.span());
                out.extend([TokenTree::Group(rewritten)]);
            }
            other => out.extend([other.clone()]),
        }
        i += 1;
    }
    Ok(out)
}

/// `guard!(cond)` or `op!(...)`, expanded; any other macro refused.
fn expand_call(name: &Ident, args: &Group, calls: &mut Vec<OpName>) -> syn::Result<TokenStream> {
    let span = name.span();
    if name == "guard" {
        let cond = rewrite(args.stream(), calls)?;
        return Ok(quote_spanned! {span=> (::aprumo::handler::guard({ #cond })) });
    }
    if name != "op" {
        return Err(syn::Error::new(
            span,
            format!(
                "`{name}!` in a handler's `do`: only `guard!(cond)?` and `op!(<type>.<op>, target[, input])` are allowed, so that every call is seen when the app compiles"
            ),
        ));
    }
    let index = calls.len();
    let (op, target, input) = parse_with(args.stream(), |input: ParseStream<'_>| {
        let op = parse_op_name(input)?;
        input.parse::<Token![,]>()?;
        let target: syn::Expr = input.parse()?;
        let mut arg = None;
        if input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
            if !input.is_empty() {
                arg = Some(input.parse::<syn::Expr>()?);
            }
        }
        if input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
        }
        if !input.is_empty() {
            return Err(input
                .error("write `op!(<type>.<op>, target)` or `op!(<type>.<op>, target, input)`"));
        }
        Ok((op, target, arg))
    })?;
    let target = rewrite(quote!(#target), calls)?;
    let ty = op.ty();
    let short = op.short.to_string();
    // Without an input: the Operation's empty input struct.
    let input = match input {
        Some(expr) => rewrite(quote!(#expr), calls)?,
        None => {
            let input_struct =
                format_ident!("{}{}Input", ty, camel(&short), span = op.short.span());
            quote!(#input_struct {})
        }
    };
    calls.push(op);
    let calls_ident = Ident::new("__aprumo_calls", Span::call_site());
    Ok(quote_spanned! {span=>
        (::aprumo::handler::Calls::call::<#ty, { ::aprumo::decl::name_key(#short) }, _>(
            #calls_ident, #index, &(#target), #input,
        ))
    })
}

/// `as: system(..., ops: [...])` is the exact ceiling: every `op!` names an
/// Operation of `ops`, and every entry of `ops` is called.
fn check_ceiling(handler: &Ident, ops: &[OpName], calls: &[OpName]) -> syn::Result<()> {
    for call in calls {
        if !ops.iter().any(|o| o.text() == call.text()) {
            return Err(syn::Error::new(
                call.module.span(),
                format!(
                    "handler `{handler}` calls `{}`, which its `ops` does not list; `ops` is the exact ceiling of what a `system` handler calls: add it there, or call another Operation",
                    call.text()
                ),
            ));
        }
    }
    for op in ops {
        if !calls.iter().any(|c| c.text() == op.text()) {
            return Err(syn::Error::new(
                op.module.span(),
                format!(
                    "handler `{handler}` lists `{}` in `ops`, but never calls it with `op!`; `ops` is exact: remove it",
                    op.text()
                ),
            ));
        }
    }
    Ok(())
}

/// The checks of one Operation a handler calls: an Operation (not an
/// action), by its own name; with `causer`, not sensitive; with `system`,
/// not sensitive, not structural, and callable by `System`.
fn operation_checks(handler: &Ident, op: &OpName, authority: &As) -> TokenStream {
    let (ty, short, text) = (op.ty(), op.short.to_string(), op.text());
    let write = quote!(<#ty as ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#short) }>>);
    let action = format!(
        "handler `{handler}` calls `{text}`, an action: a handler calls Operations (`op!`)"
    );
    let collision = format!("`{text}` resolved to another declaration (name collision)");
    let specific = match authority {
        As::Causer => {
            let sensitive = format!(
                "handler `{handler}` acts as its causer, who never steps up in a handler: it cannot call sensitive Operation `{text}` (design §5)"
            );
            quote!(assert!(!op.sensitive, #sensitive);)
        }
        As::System { .. } => {
            let sensitive = format!(
                "handler `{handler}` acts as `system`: `{text}` in its `ops` is sensitive, which needs a person's step-up (design §5); remove it"
            );
            let structural = format!(
                "handler `{handler}` acts as `system`: `{text}` in its `ops` is structural (it creates or removes a structural Link, or may write an `access` attribute); in 0.3 a `system` handler never changes who may do what; remove it"
            );
            let caller = format!(
                "handler `{handler}` acts as `System`: `{text}` in its `ops` needs `System` in its `callers`"
            );
            quote! {
                assert!(!op.sensitive, #sensitive);
                assert!(!op.structural, #structural);
                assert!(op.system, #caller);
            }
        }
    };
    quote! {
        const _: () = {
            assert!(#write::OPERATION.is_some(), #action);
            let op = ::aprumo::decl::operation_or_placeholder(#write::OPERATION);
            assert!(::aprumo::decl::same_name(op.name, #text), #collision);
            #specific
        };
    }
}
