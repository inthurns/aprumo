//! `define_handler!` (design §5).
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
//!   for `catalog!`. Or `Tick("<cron>"[, tz: <calendar>])`: five fields,
//!   checked by `Cron::parse` when the app compiles; a `Tick` acts as
//!   `system`, has no `self` (`uses` is empty) and no `after`;
//! - `after` is a duration (1s to `MAX_AFTER`) or `N business_days(<cal>)`
//!   (1 to `MAX_BUSINESS_DAYS`);
//! - `as: causer` calls no sensitive Operation; `as: system(owner, ops)`
//!   calls only what `ops` lists, every entry of `ops` is called, and none
//!   is sensitive, structural, or without `System` among its callers;
//! - targets are `self` and `self.links(L).to` along a Link from `self`'s
//!   type, read or referenced; along a Link that is not structural, the
//!   Objects arrive `Tainted`: never an `op!`
//!   target nor an `Id` until cleared (`if_authored_by_causer()?`,
//!   `if_trusted()?`, or `.trust("reason")` as a whole `op!` argument);
//! - an `op!` input field the called Operation finds Objects by takes only
//!   a clean `Id` or a `.trust`ed value;
//! - `deliver(to, fields: [...], channel: inbox)`
//!   goes to a person (a target along a Link `-> Person`, cleared like an
//!   `op!` target), names attributes of `self` (read by the handler) and
//!   only the `inbox` channel; a `Tick` delivers nothing;
//! - the `do` calls no macro but `guard!` and `op!` (and `deliver`, which
//!   is written as a call), so every `op!` and `deliver` is seen here.
//!
//! [`Handler`]: ::aprumo::handler::Handler
//! [`Calls`]: ::aprumo::handler::Calls
// Refs: plan 0.3 RV-1; plan 0.3; D12; RV-29; D9; RV-33.

use proc_macro2::{Delimiter, Group, Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::parse::{Parse, ParseStream};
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

/// Whether `ident` (raw or not: `r#__aprumo_x` too) is a name of the
/// generated code.
fn reserved(ident: &Ident) -> bool {
    syn::ext::IdentExt::unraw(ident)
        .to_string()
        .to_ascii_lowercase()
        .starts_with("__aprumo")
}

/// A local of the generated code. Its span is `mixed_site`: names the app
/// writes in the `do` never resolve to it, even if spelled the same.
fn hidden_local(name: &str) -> Ident {
    Ident::new(name, Span::mixed_site())
}

/// What `on:` names.
enum OnSpec {
    /// `<Subject>.<change>`; whether it is an Operation's own (`order.place`).
    Event {
        subject: Ident,
        change: Ident,
        operation: bool,
    },
    /// `Tick("<cron>"[, tz: <calendar>])`.
    Tick {
        word: Ident,
        cron: syn::LitStr,
        zone: Option<Ident>,
    },
}

/// What `after:` says.
enum AfterSpec {
    /// Seconds.
    Duration { secs: u64, lit: syn::LitInt },
    /// `N business_days(<calendar>)`.
    BusinessDays {
        days: u32,
        lit: syn::LitInt,
        calendar: Ident,
    },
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
    if reserved(&name) {
        return Err(syn::Error::new(
            name.span(),
            "names starting with `__aprumo` are reserved",
        ));
    }
    let (mut on, mut authority, mut uses, mut body_fn) = (None, None, Vec::new(), None);
    let mut after = None;
    let mut uses_key = None;
    for (key, value) in body {
        match key.to_string().as_str() {
            "on" => on = Some(parse_on(value)?),
            "as" => authority = Some(parse_as(value)?),
            "after" => after = Some((key.clone(), parse_after(value, &name)?)),
            "uses" => {
                uses = parse_uses(&value, &name)?;
                uses_key = Some(key.clone());
            }
            "do" => body_fn = Some(value),
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not supported in define_handler! (on, as, after, uses, do); `deliver(...)` goes inside `do`, and `call` arrives in 0.8"
                    ),
                ));
            }
        }
    }
    let missing =
        |what: &str| syn::Error::new(name.span(), format!("handler `{name}` needs `{what}`"));
    let Some(on) = on else {
        return Err(missing(
            "on: <Type>.<change> | <type>.<op> | Tick(\"<cron>\")",
        ));
    };
    let Some(authority) = authority else {
        return Err(missing("as: causer | system(owner: <role>, ops: [...])"));
    };
    let Some(body_fn) = body_fn else {
        return Err(missing("do: |ev, targets...| { ... }"));
    };

    // The `do`: `guard!` and `op!` rewritten, every `op!` collected.
    let mut walk = Walk {
        handler: &name,
        calls: Vec::new(),
        inside: None,
        trusts: Vec::new(),
        system: matches!(authority, As::System { .. }),
        delivers: Vec::new(),
    };
    if let OnSpec::Tick { word, .. } = &on {
        check_tick(&name, word, &authority, uses_key.as_ref(), after.as_ref())?;
    }
    let body_fn = rewrite(body_fn, true, &mut walk)?;
    let trusts_meta = walk.trusts;
    let calls = walk.calls;
    let delivers = walk.delivers;
    if let As::System { ops, .. } = &authority {
        check_ceiling(&name, ops, &calls)?;
    }

    let mut checks = Vec::new();
    // `self`: the Object of the Event (for a Link, its `from`). A `Tick`
    // has none (`uses` is empty, checked above).
    let (self_ty, source, on_meta) = match &on {
        OnSpec::Event {
            subject,
            change,
            operation,
        } => {
            let subject_ty = if *operation {
                Ident::new(&camel(&subject.to_string()), subject.span())
            } else {
                subject.clone()
            };
            let source = if *operation {
                quote!(::aprumo::handler::KindSource::Operation)
            } else {
                quote!(<#subject_ty as ::aprumo::handler::Subject>::SOURCE)
            };
            let (subject_text, change_text) = (subject.to_string(), change.to_string());
            (
                quote!(<#subject_ty as ::aprumo::handler::Subject>::Object),
                source,
                quote!(::aprumo::handler::On::Event(::aprumo::decl::EventKind {
                    subject: #subject_text,
                    change: #change_text,
                })),
            )
        }
        OnSpec::Tick { cron, zone, .. } => {
            let zone = match zone {
                Some(calendar) => quote!(Some(&<#calendar as ::aprumo::schedule::Calendar>::META)),
                None => quote!(None),
            };
            // Read when the app compiles: a cron that does not parse stops
            // the build here, naming the handler, the cron and the field.
            let parsed = quote_spanned! {cron.span()=>
                match ::aprumo::schedule::Cron::parse(#cron) {
                    Ok(cron) => cron,
                    Err(error) => panic!("{}", error.message(#name_text, #cron).as_str()),
                }
            };
            (
                quote!(()),
                quote!(::aprumo::handler::KindSource::Tick),
                quote!(::aprumo::handler::On::Tick(::aprumo::schedule::TickMeta {
                    text: #cron,
                    cron: #parsed,
                    zone: #zone,
                })),
            )
        }
    };
    let after_meta = match &after {
        None => quote!(None),
        Some((_, spec)) => {
            let (meta, check) = after_tokens(&name_text, spec);
            checks.push(check);
            meta
        }
    };
    // Each `deliver` (plan 0.3, D9, RV-33): about `self`, which a `Tick`
    // has not; what it shows, the handler reads; each field is one of
    // `self`'s attributes.
    let self_read = uses
        .iter()
        .any(|u| u.link.is_none() && u.modes.iter().any(|m| matches!(m, Mode::Read)));
    let mut delivers_meta = Vec::with_capacity(delivers.len());
    for deliver in &delivers {
        if matches!(on, OnSpec::Tick { .. }) {
            return Err(syn::Error::new(
                deliver.span,
                format!(
                    "handler `{name}` runs on a `Tick`, which has no `self`: a `deliver` is about the Object of an Event"
                ),
            ));
        }
        if !deliver.fields.is_empty() && !self_read {
            return Err(syn::Error::new(
                deliver.span,
                format!(
                    "handler `{name}`: `deliver` shows attributes of `self`, which `uses` does not read; declare `self => read` (the recipient must read what the handler read, RV-33)"
                ),
            ));
        }
        let field_texts: Vec<String> = deliver.fields.iter().map(ToString::to_string).collect();
        for field in &deliver.fields {
            let text = field.to_string();
            let head = format!("handler `{name}`: `deliver` shows `{text}`, which type `");
            checks.push(quote_spanned! {field.span()=>
                const _: () = {
                    let meta = <#self_ty as ::aprumo::decl::Type>::META;
                    if !::aprumo::decl::type_has_attr(&meta, #text) {
                        panic!("{}", ::aprumo::decl::Message::new().push(#head).push(meta.name).push("` (of `self`) does not have").as_str());
                    }
                };
            });
        }
        let count = field_texts.len();
        let head = format!(
            "handler `{name}`: a `deliver` names {count} fields, past `MAX_DELIVER_FIELDS` ("
        );
        checks.push(quote_spanned! {deliver.fields_span=>
            const _: () = {
                if #count > ::aprumo::handler::MAX_DELIVER_FIELDS {
                    panic!("{}", ::aprumo::decl::Message::new()
                        .push(#head)
                        .push_number(::aprumo::handler::MAX_DELIVER_FIELDS as u64)
                        .push(")")
                        .as_str());
                }
            };
        });
        delivers_meta.push(quote! {
            ::aprumo::handler::DeliverMeta {
                fields: &[#(#field_texts),*],
                channel: ::aprumo::handler::Channel::Inbox,
            }
        });
    }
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

    // Targets: each a `Handle` (or `Handles`, for a Link followed) made
    // by the run's `Scope`, so branded with it.
    let scope = hidden_local("__aprumo_scope");
    let cx = hidden_local("__aprumo_cx");
    let calls_param = hidden_local("__aprumo_calls");
    let brand = syn::Lifetime::new("'__aprumo_b", Span::mixed_site());
    let mut target_specs = Vec::new();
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
        let mode_ty = if has_read {
            quote!(::aprumo::handler::Read)
        } else {
            quote!(::aprumo::handler::Reference)
        };
        let (object_ty, steps, type_name) = match &target.link {
            None => (
                self_ty.clone(),
                quote!(&[]),
                quote!(Some(<#self_ty as ::aprumo::decl::Type>::META.name)),
            ),
            Some(link) => {
                let not_from = format!(
                    "handler `{name}`, target `{target_name}`: Link `{link}` does not start from the type of `self`"
                );
                let read_principal = format!(
                    "handler `{name}`, target `{target_name}`: Link `{link}` points to a principal, which has no attributes to read; use `reference`"
                );
                checks.push(quote! {
                    const _: () = {
                        let link = <#link as ::aprumo::decl::Link>::META;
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
        let local = hidden_local(&format!("__aprumo_target_{index}"));
        if target.link.is_none() {
            bindings.push(quote! {
                let #local = #scope.one::<#object_ty, #mode_ty>(#index, #target_text)?;
            });
            params.push(quote!(&::aprumo::handler::Handle<#brand, #object_ty, #mode_ty>));
        } else {
            // Along a structural Link, clean; along any other, `Tainted`.
            let link = &target.link;
            let structural = quote!({ <#link as ::aprumo::decl::Link>::META.structural });
            bindings.push(quote! {
                let #local = #scope.all_along::<#object_ty, #mode_ty, #structural>(#index, #target_text)?;
            });
            params.push(quote!(
                &<::aprumo::handler::ByStructural<#structural> as ::aprumo::handler::Taint<
                    #brand,
                    ::aprumo::handler::Handles<#brand, #object_ty, #mode_ty>,
                >>::Out
            ));
        }
        args.push(quote!(&#local));
    }

    let calls_const = format_ident!("__aprumo_calls_{}", name_text);
    let calls_meta_again: Vec<TokenStream> = calls
        .iter()
        .map(|op| {
            let (ty, short) = (op.ty(), op.short.to_string());
            quote!((<#ty as ::aprumo::decl::Type>::PATH, #short))
        })
        .collect();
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

        impl #name {
            fn __run(
                #cx: &::aprumo::handler::HandlerContext<'_>,
                #calls_param: &::aprumo::handler::Calls,
            ) -> ::core::result::Result<(), ::aprumo::handler::HandlerStop> {
                fn __aprumo_call<#brand, F>(f: F) -> F
                where
                    F: FnOnce(&::aprumo::handler::HandlerEvent, #(#params),*)
                        -> ::core::result::Result<(), ::aprumo::handler::HandlerStop>,
                {
                    f
                }
                #cx.enter(#calls_param, <#name as ::aprumo::handler::Handler>::RUN.targets, |#scope| {
                    #(#bindings)*
                    (__aprumo_call(#body_fn))(#scope.event(), #(#args),*)
                })
            }
        }

        // What each `op!` calls, resolved here, at module level: the type
        // an `op!` names inside the `do` must resolve to the same one.
        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        const #calls_const: &[(&str, &str)] = &[#(#calls_meta_again),*];

        impl ::aprumo::handler::Handler for #name {
            const META: ::aprumo::handler::HandlerMeta = ::aprumo::handler::HandlerMeta {
                name: #name_text,
                path: concat!(module_path!(), "::", #name_text),
                on: #on_meta,
                source: #source,
                after: #after_meta,
                authority: #authority_meta,
                calls: &[#(#calls_meta),*],
                trusts: &[#(#trusts_meta),*],
                delivers: &[#(#delivers_meta),*],
            };
            const RUN: ::aprumo::handler::HandlerRun = ::aprumo::handler::HandlerRun {
                meta: <Self as ::aprumo::handler::Handler>::META,
                targets: &[#(#target_specs),*],
                run: #name::__run,
            };
        }

        // Evaluated here, so a cron or an `after` that does not hold stops
        // the build even if the handler is never listed.
        const _: ::aprumo::handler::HandlerMeta = <#name as ::aprumo::handler::Handler>::META;

        #(#checks)*
    })
}

/// A `Tick` has no causer, no `self` and no `after`.
// Refs: plan 0.3; RV-25.
fn check_tick(
    name: &Ident,
    word: &Ident,
    authority: &As,
    uses: Option<&Ident>,
    after: Option<&(Ident, AfterSpec)>,
) -> syn::Result<()> {
    if matches!(authority, As::Causer) {
        return Err(syn::Error::new(
            word.span(),
            format!(
                "handler `{name}`: a `Tick` has no causer (no one caused it); write `as: system(owner: <role>, ops: [...])`"
            ),
        ));
    }
    if let Some(key) = uses {
        return Err(syn::Error::new(
            key.span(),
            format!(
                "handler `{name}`: a `Tick` has no `self` (no Event, no Object); it reads nothing in 0.3, so it takes no `uses`"
            ),
        ));
    }
    if let Some((key, _)) = after {
        return Err(syn::Error::new(
            key.span(),
            format!(
                "handler `{name}`: a `Tick` runs when its cron says; `after` delays an Event's handler, so write the delay into the cron"
            ),
        ));
    }
    Ok(())
}

/// `after`'s metadata, and the compile-time check of its ceiling (which
/// names the value written and the ceiling).
fn after_tokens(handler: &str, spec: &AfterSpec) -> (TokenStream, TokenStream) {
    match spec {
        AfterSpec::Duration { secs, lit } => {
            let head = format!("handler `{handler}`: `after: {lit}` is ");
            let check = quote_spanned! {lit.span()=>
                const _: () = if #secs > ::aprumo::schedule::MAX_AFTER.as_secs() {
                    panic!("{}", ::aprumo::decl::Message::new()
                        .push(#head)
                        .push_number(#secs)
                        .push(" seconds, more than MAX_AFTER (")
                        .push_number(::aprumo::schedule::MAX_AFTER.as_secs())
                        .push(" seconds); a longer wait is a `Tick` or a date on the Object")
                        .as_str());
                };
            };
            (
                quote!(Some(::aprumo::schedule::After::Duration { secs: #secs })),
                check,
            )
        }
        AfterSpec::BusinessDays {
            days,
            lit,
            calendar,
        } => {
            let head = format!("handler `{handler}`: `after: {lit} business_days(...)` counts ");
            let check = quote_spanned! {lit.span()=>
                const _: () = if #days > ::aprumo::schedule::MAX_BUSINESS_DAYS {
                    panic!("{}", ::aprumo::decl::Message::new()
                        .push(#head)
                        .push_number(#days as u64)
                        .push(" business days, more than MAX_BUSINESS_DAYS (")
                        .push_number(::aprumo::schedule::MAX_BUSINESS_DAYS as u64)
                        .push(")")
                        .as_str());
                };
            };
            (
                quote!(Some(::aprumo::schedule::After::BusinessDays {
                    days: #days,
                    calendar: &<#calendar as ::aprumo::schedule::Calendar>::META,
                })),
                check,
            )
        }
    }
}

/// `30m` (a duration) or `2 business_days(br)`.
fn parse_after(value: TokenStream, handler: &Ident) -> syn::Result<AfterSpec> {
    let mut tokens = value.clone().into_iter();
    let first = tokens.next();
    let second = tokens.next();
    let Some(TokenTree::Ident(unit)) = second else {
        let secs = crate::common::duration_secs(&value)?;
        let lit: syn::LitInt = syn::parse2(value)?;
        if secs == 0 {
            return Err(syn::Error::new(
                lit.span(),
                format!(
                    "handler `{handler}`: `after: {lit}` waits nothing; leave `after` out to run as soon as the worker gets to it"
                ),
            ));
        }
        return Ok(AfterSpec::Duration { secs, lit });
    };
    if unit != "business_days" {
        return Err(syn::Error::new(
            unit.span(),
            format!(
                "handler `{handler}`: write `after: 30m` (s, m, h or d) or `after: N business_days(<calendar>)`, not `{unit}`"
            ),
        ));
    }
    let Some(TokenTree::Literal(literal)) = first else {
        return Err(syn::Error::new(
            unit.span(),
            "write `after: N business_days(<calendar>)` with a number N",
        ));
    };
    let lit: syn::LitInt = syn::parse2(TokenTree::Literal(literal).into())?;
    if !lit.suffix().is_empty() {
        return Err(syn::Error::new(
            lit.span(),
            format!("handler `{handler}`: business days are a plain number, not `{lit}`"),
        ));
    }
    let days: u32 = lit.base10_parse()?;
    if days == 0 {
        return Err(syn::Error::new(
            lit.span(),
            format!(
                "handler `{handler}`: `after: 0 business_days(...)` waits nothing; leave `after` out"
            ),
        ));
    }
    let Some(TokenTree::Group(args)) = tokens.next() else {
        return Err(syn::Error::new(
            unit.span(),
            "write `business_days(<calendar>)`: the calendar is required",
        ));
    };
    if args.delimiter() != Delimiter::Parenthesis {
        return Err(syn::Error::new(
            args.span(),
            "write `business_days(<calendar>)`",
        ));
    }
    let calendar: Ident = syn::parse2(args.stream())?;
    if let Some(extra) = tokens.next() {
        return Err(syn::Error::new(
            extra.span(),
            "nothing follows `business_days(<calendar>)`",
        ));
    }
    Ok(AfterSpec::BusinessDays {
        days,
        lit,
        calendar,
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
            // `deliver(to, fields: [...], channel: ...)` is not a Rust
            // call: marked first, so the `do` parses as an expression.
            let rest: TokenStream = input.parse()?;
            let rest = mark_deliver(rest)?;
            let (expr, tail) = parse_with(rest, |input: ParseStream<'_>| {
                let expr: syn::Expr = input.parse()?;
                let tail: TokenStream = input.parse()?;
                Ok((expr, tail))
            })?;
            out.push((key, quote!(#expr)));
            let more = parse_with(tail, |input: ParseStream<'_>| {
                if !input.is_empty() {
                    input.parse::<Token![,]>()?;
                }
                handler_entries(input)
            })?;
            for (key, value) in more {
                if out.iter().any(|(k, _)| *k == key) {
                    return Err(syn::Error::new(
                        key.span(),
                        format!("`{key}` is written twice"),
                    ));
                }
                out.push((key, value));
            }
            return Ok(out);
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

/// The name `deliver(...)` is marked with in the `do`: an invocation only
/// `define_handler!` writes (a name of its own, reserved).
const DELIVER_MARK: &str = "__aprumo_deliver";

/// Marks each `deliver(...)` of the `do` as `__aprumo_deliver!(...)` (what
/// `rewrite` expands). A name starting with `__aprumo` or a `deliver!`
/// written by hand is refused: only `define_handler!` marks a delivery.
fn mark_deliver(tokens: TokenStream) -> syn::Result<TokenStream> {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out = TokenStream::new();
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            TokenTree::Ident(ident) if reserved(ident) => {
                return Err(syn::Error::new(
                    ident.span(),
                    "names starting with `__aprumo` are reserved",
                ));
            }
            TokenTree::Ident(ident) if ident == "deliver" => {
                let after_dot = i > 0
                    && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '.' || p.as_char() == ':');
                let bang =
                    matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
                if bang {
                    return Err(syn::Error::new(
                        ident.span(),
                        "write `deliver(to, fields: [...], channel: inbox)`, as a call: `deliver!` is the base's own",
                    ));
                }
                let call = matches!(tokens.get(i + 1), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis);
                if call && !after_dot {
                    out.extend([
                        TokenTree::Ident(Ident::new(DELIVER_MARK, ident.span())),
                        TokenTree::Punct(proc_macro2::Punct::new('!', proc_macro2::Spacing::Alone)),
                    ]);
                } else {
                    out.extend([tokens[i].clone()]);
                }
            }
            TokenTree::Group(inner) => {
                let mut marked = Group::new(inner.delimiter(), mark_deliver(inner.stream())?);
                marked.set_span(inner.span());
                out.extend([TokenTree::Group(marked)]);
            }
            other => out.extend([other.clone()]),
        }
        i += 1;
    }
    Ok(out)
}

/// One `deliver` of the `do`, as written.
struct DeliverSpec {
    fields: Vec<Ident>,
    /// The `[...]` of `fields`, where its ceiling is reported.
    fields_span: Span,
    span: Span,
}

/// `Order.created`, `Seller.removed`, `order.place`, or
/// `Tick("<cron>"[, tz: <calendar>])`.
fn parse_on(value: TokenStream) -> syn::Result<OnSpec> {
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
            return parse_tick(input, subject);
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
        Ok(OnSpec::Event {
            subject,
            change,
            operation,
        })
    })
}

/// After `Tick`: `("<cron>")` or `("<cron>", tz: <calendar>)`.
fn parse_tick(input: ParseStream<'_>, word: Ident) -> syn::Result<OnSpec> {
    if !input.peek(syn::token::Paren) {
        return Err(syn::Error::new(
            word.span(),
            "`Tick` names a schedule: write `on: Tick(\"<cron>\")`; a type named `Tick` cannot be listened to, rename it",
        ));
    }
    let args;
    syn::parenthesized!(args in input);
    let cron: syn::LitStr = args.parse()?;
    let mut zone = None;
    if !args.is_empty() {
        args.parse::<Token![,]>()?;
        let key: Ident = args.parse()?;
        if key != "tz" {
            return Err(syn::Error::new(
                key.span(),
                "`Tick(\"<cron>\", tz: <calendar>)` takes only `tz`",
            ));
        }
        args.parse::<Token![:]>()?;
        zone = Some(args.parse::<Ident>()?);
        if !args.is_empty() {
            return Err(args.error("nothing follows `tz: <calendar>`"));
        }
    }
    if !input.is_empty() {
        return Err(input.error("nothing follows `Tick(...)`"));
    }
    Ok(OnSpec::Tick { word, cron, zone })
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
    // The base's Operations (`aprumo.confirmation.confirm`, ...) are no
    // app's: a handler never calls them (plan 0.4, RV2-29).
    if module
        .to_string()
        .to_ascii_lowercase()
        .starts_with("aprumo")
    {
        return Err(syn::Error::new(
            module.span(),
            format!(
                "`{module}.*` are the base's Operations; a handler calls only the app's own (`<type>.<op>`, listed in `catalog!`)"
            ),
        ));
    }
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
        if reserved(&name) {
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
                        "handler `{handler}`, target `{name}`: `{path_text}` is not `self` nor `self.links(L).to`; in 0.3 a handler reads `self` and the Links from it"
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

/// The walk over a `do`: the handler and each `op!` met, in order.
struct Walk<'a> {
    handler: &'a Ident,
    calls: Vec<OpName>,
    /// The `guard!` or `op!` whose arguments are being rewritten, if any:
    /// no `guard!` nor `op!` goes inside one.
    inside: Option<&'static str>,
    /// Each `.trust`, in order: a `TrustSite` of `HandlerMeta::trusts`.
    trusts: Vec<TokenStream>,
    /// `as: system`: what the causer alone wrote is no reason to act.
    system: bool,
    /// Each `deliver`, in order.
    delivers: Vec<DeliverSpec>,
}

/// What clears a target by its causer: meaningless for `as: system`.
const BY_CAUSER: [&str; 2] = ["if_authored_by_causer", "authored_by_causer"];

/// The method that clears a tainted value: only as a whole `op!` argument.
const TRUST: &str = "trust";

/// Rewrites `guard!(cond)` and `op!(type.op, target[, input])` in the `do`,
/// collecting each `op!` in order. Any other macro, an attribute (which
/// could run an attribute macro), or a name starting with `__aprumo`, is
/// refused: nothing may hide a call. `tail` says whether these tokens are a
/// block whose value is the `do`'s own (the closure body, or a `{}` not
/// used as a value): only there may an `op!` end without `?`.
fn rewrite(tokens: TokenStream, tail: bool, walk: &mut Walk<'_>) -> syn::Result<TokenStream> {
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
            nested(name, walk)?;
            followed(name, tokens.get(i + 3), tail)?;
            out.extend(expand_call(name, args, walk)?);
            i += 3;
            continue;
        }
        let trust_call = i > 0
            && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '.')
            && matches!(tokens.get(i + 1), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis);
        match &tokens[i] {
            TokenTree::Ident(ident) if ident == TRUST && trust_call => {
                return Err(syn::Error::new(
                    ident.span(),
                    "`.trust(\"reason\")` goes only on a whole `op!` argument (its target, or the value of one input field), so that `base check` lists it",
                ));
            }
            TokenTree::Ident(ident)
                if walk.system
                    && BY_CAUSER.iter().any(|m| ident == m)
                    && i > 0
                    && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '.') =>
            {
                return Err(syn::Error::new(
                    ident.span(),
                    format!(
                        "handler `{}` acts as `system`, with its owner's authority: that the causer alone wrote a Link is no reason for it to act (RV-7). Use `x.if_trusted()?` or `x.trusted()` (written by the owner's members or base), or `x.trust(\"reason\")` as a whole `op!` argument",
                        walk.handler
                    ),
                ));
            }
            TokenTree::Ident(ident) if reserved(ident) => {
                return Err(syn::Error::new(
                    ident.span(),
                    "names starting with `__aprumo` are reserved",
                ));
            }
            TokenTree::Ident(ident) if ident == "async" => {
                return Err(syn::Error::new(
                    ident.span(),
                    "no `async` in a handler's `do`: it runs once, to the end, and an `op!` in a future that never runs would be counted all the same",
                ));
            }
            TokenTree::Punct(hash)
                if hash.as_char() == '#'
                    && matches!(
                        tokens.get(i + 1),
                        Some(TokenTree::Group(_)) | Some(TokenTree::Punct(_))
                    ) =>
            {
                return Err(syn::Error::new(
                    hash.span(),
                    "no attribute in a handler's `do`: an attribute macro could write code `define_handler!` never sees",
                ));
            }
            TokenTree::Group(inner) => {
                // A `{}` is a block of the `do` unless it is a value: after
                // `=`, or inside `()`/`[]`.
                let after_eq =
                    i > 0 && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '=');
                let inner_tail = tail && inner.delimiter() == Delimiter::Brace && !after_eq;
                let mut rewritten = Group::new(
                    inner.delimiter(),
                    rewrite(inner.stream(), inner_tail, walk)?,
                );
                rewritten.set_span(inner.span());
                out.extend([TokenTree::Group(rewritten)]);
            }
            other => out.extend([other.clone()]),
        }
        i += 1;
    }
    Ok(out)
}

/// No `guard!` nor `op!` inside the arguments of another: each `op!` is
/// one call, numbered in the order it is written.
fn nested(name: &Ident, walk: &Walk<'_>) -> syn::Result<()> {
    let Some(outer) = walk.inside else {
        return Ok(());
    };
    if name != "guard" && name != "op" && name != DELIVER_MARK {
        // Refused, with its own message, by `expand_call`.
        return Ok(());
    }
    let inner = match name.to_string().as_str() {
        DELIVER_MARK => "deliver(...)".to_owned(),
        other => format!("{other}!"),
    };
    let outer = match outer {
        DELIVER_MARK => "deliver(...)".to_owned(),
        other => format!("{other}!(...)"),
    };
    Err(syn::Error::new(
        name.span(),
        format!(
            "no `{inner}` inside `{outer}`: write it before, as its own statement, and pass what it needs as a value"
        ),
    ))
}

/// What follows `guard!(...)` or `op!(...)`: `?` (both), or the end of a
/// block of the `do` (`op!` as its value). Anything else would drop the
/// `Result`, and with it a guard that does not hold or a call that failed.
fn followed(name: &Ident, next: Option<&TokenTree>, tail: bool) -> syn::Result<()> {
    let question = matches!(next, Some(TokenTree::Punct(p)) if p.as_char() == '?');
    let last = name == "op" || name == DELIVER_MARK;
    if question || (last && next.is_none() && tail) {
        return Ok(());
    }
    if name != "guard" && !last {
        // Refused, with its own message, by `expand_call`.
        return Ok(());
    }
    let what = if name == "guard" {
        "write `guard!(cond)?`: without `?`, a guard that does not hold does nothing"
    } else if name == DELIVER_MARK {
        "write `deliver(...)?`, or end a block of the `do` with it (not inside `()`, `[]` or a block used as a value): otherwise its `Result` can be dropped"
    } else {
        "write `op!(...)?`, or end a block of the `do` with it (not inside `()`, `[]` or a block used as a value): otherwise its `Result` can be dropped"
    };
    Err(syn::Error::new(name.span(), what))
}

/// `guard!(cond)` or `op!(...)`, expanded; any other macro refused.
fn expand_call(name: &Ident, args: &Group, walk: &mut Walk<'_>) -> syn::Result<TokenStream> {
    let span = name.span();
    let scope = hidden_local("__aprumo_scope");
    if name == "guard" {
        walk.inside = Some("guard");
        let cond = rewrite(args.stream(), false, walk);
        walk.inside = None;
        let cond = cond?;
        // Through the scope: a guard that does not hold fails the run even
        // if its `Result` is dropped.
        return Ok(quote_spanned! {span=> #scope.guard(#cond) });
    }
    if name == DELIVER_MARK {
        return expand_deliver(span, args, walk);
    }
    if name != "op" {
        return Err(syn::Error::new(
            span,
            format!(
                "`{name}!` in a handler's `do`: only `guard!(cond)?` and `op!(<type>.<op>, target[, input])` are allowed, so that every call is seen when the app compiles"
            ),
        ));
    }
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
    let ty = op.ty();
    let short = op.short.to_string();
    let input_struct = format_ident!("{}{}Input", ty, camel(&short), span = op.short.span());
    // The input is the Operation's input struct, written out: each field
    // goes through `Scope::field`, which takes an `Id` only from a handle
    // of this run (checked by the compiler, not by the text).
    walk.inside = Some("op");
    let args = argument(&target, "target", At::Op, &scope, walk).and_then(|target| {
        let input = match input {
            Some(expr) => input_fields(&expr, &input_struct, &scope, walk)?,
            None => quote!(#input_struct {}),
        };
        Ok((target, input))
    });
    walk.inside = None;
    let (target, input) = args?;
    // The type named here resolves where the `do` is written; the checks
    // looked at the one of the handler's module. They must be the same (a
    // `use` in the `do` could rename another type).
    let calls_const = format_ident!("__aprumo_calls_{}", walk.handler);
    let shadowed = format!(
        "handler `{}`: `op!({}, ..)` names `{}`, which the `do` resolves to another type than the handler's module does (a `use` inside the `do`?); a handler calls the Operations it declares",
        walk.handler,
        op.text(),
        ty
    );
    // Its number is where it is pushed: the list and the checks agree.
    let index = walk.calls.len();
    walk.calls.push(op);
    Ok(quote_spanned! {span=>
        #scope.call::<#ty, { ::aprumo::decl::name_key(#short) }, _>(
            {
                const _: () = assert!(
                    ::aprumo::decl::same_name(<#ty as ::aprumo::decl::Type>::PATH, #calls_const[#index].0),
                    #shadowed
                );
                #index
            },
            &(#target),
            #input,
        )
    })
}

/// `<Type><Op>Input { field: value, ... }`, each value wrapped in
/// `Scope::field`; any other expression is refused.
fn input_fields(
    expr: &syn::Expr,
    input_struct: &Ident,
    scope: &Ident,
    walk: &mut Walk<'_>,
) -> syn::Result<TokenStream> {
    let refuse = |span: Span| {
        syn::Error::new(
            span,
            format!(
                "write the input as `{input_struct} {{ field: value, ... }}`: each field is checked (an `Id` comes only from `.id()` of a target of this handler)"
            ),
        )
    };
    let syn::Expr::Struct(literal) = expr else {
        return Err(refuse(syn::spanned::Spanned::span(expr)));
    };
    let named = literal.path.get_ident().is_some_and(|i| i == input_struct);
    if !named || literal.rest.is_some() || literal.qself.is_some() {
        return Err(refuse(syn::spanned::Spanned::span(&literal.path)));
    }
    let mut fields = Vec::new();
    for field in &literal.fields {
        let member = &field.member;
        let key = match member {
            syn::Member::Named(name) => name.to_string(),
            syn::Member::Unnamed(_) => return Err(refuse(syn::spanned::Spanned::span(member))),
        };
        let value = argument(&field.expr, &key, At::Op, scope, walk)?;
        // A field the Operation finds Objects by takes only a clean `Id`
        // or a `.trust`ed value (RV-29). The error, if any, points at the
        // value.
        let span = syn::spanned::Spanned::span(&field.expr);
        fields.push(quote_spanned! {span=>
            #member: #scope.field::<_, _, { ::aprumo::decl::contains(#input_struct::__APRUMO_KEYS, #key) }>(#value)
        });
    }
    Ok(quote!(#input_struct { #(#fields),* }))
}

/// One `op!` argument (`target`, or an input field): `x.trust("reason")`
/// (a non-empty literal, as it reads) becomes `Scope::trust` and a
/// `TrustSite` of the handler; any other expression is rewritten as the
/// rest of the `do` (where `.trust` is refused).
fn argument(
    expr: &syn::Expr,
    at: &str,
    place_of: At,
    scope: &Ident,
    walk: &mut Walk<'_>,
) -> syn::Result<TokenStream> {
    let syn::Expr::MethodCall(call) = expr else {
        return rewrite(quote!(#expr), false, walk);
    };
    if call.method != TRUST {
        return rewrite(quote!(#expr), false, walk);
    }
    let reason = match (call.args.len(), call.args.first(), &call.turbofish) {
        (
            1,
            Some(syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(reason),
                ..
            })),
            None,
        ) if plain_reason(&reason.value()) => reason.clone(),
        _ => {
            return Err(syn::Error::new(
                call.method.span(),
                "write `.trust(\"reason\")` with the reason as a non-empty string literal on one line, with no space at either end: `base check` lists it and `trust.lock` must hold it as written",
            ));
        }
    };
    let receiver = &call.receiver;
    let expr = joined(&quote!(#receiver));
    let receiver = rewrite(quote!(#receiver), false, walk)?;
    // Its place: this `op!` or `deliver` (pushed once its arguments are
    // done), the argument, and its order among the handler's `.trust`.
    let occurrence = walk.trusts.len();
    let (place, trusted) = match place_of {
        At::Op => {
            let op = walk.calls.len();
            (
                quote!(::aprumo::handler::TrustCall::Op(#op)),
                quote!(#scope.trust(#receiver, #op, #at, #occurrence)),
            )
        }
        At::Deliver => {
            let index = walk.delivers.len();
            (
                quote!(::aprumo::handler::TrustCall::Deliver(#index)),
                quote!(#scope.trust_recipient(#receiver, #index, #occurrence)),
            )
        }
    };
    walk.trusts.push(quote! {
        ::aprumo::handler::TrustSite {
            at: ::aprumo::handler::TrustAt { call: #place, argument: #at, occurrence: #occurrence },
            expr: #expr,
            reason: #reason,
        }
    });
    Ok(trusted)
}

/// What an argument with `.trust` belongs to.
#[derive(Clone, Copy)]
enum At {
    Op,
    Deliver,
}

/// `deliver(to, fields: [a, b], channel: inbox)`, marked by
/// [`mark_deliver`]: records the `deliver` (its fields are checked against
/// `self` by `expand`) and expands to `Scope::deliver`.
fn expand_deliver(span: Span, args: &Group, walk: &mut Walk<'_>) -> syn::Result<TokenStream> {
    let scope = hidden_local("__aprumo_scope");
    let usage = "write `deliver(to, fields: [attr, ...], channel: inbox)`";
    let (to, fields, fields_span) = parse_with(args.stream(), |input: ParseStream<'_>| {
        let to: syn::Expr = input.parse()?;
        input.parse::<Token![,]>()?;
        let key: Ident = input.parse()?;
        if key != "fields" {
            return Err(syn::Error::new(key.span(), usage));
        }
        input.parse::<Token![:]>()?;
        let list;
        let bracket = syn::bracketed!(list in input);
        let fields = list.parse_terminated(Ident::parse, Token![,])?;
        input.parse::<Token![,]>()?;
        let key: Ident = input.parse()?;
        if key != "channel" {
            return Err(syn::Error::new(key.span(), usage));
        }
        input.parse::<Token![:]>()?;
        let channel: Ident = input.parse()?;
        if channel == "email" {
            return Err(syn::Error::new(
                channel.span(),
                "`channel: email` comes in 0.8 (with Contacts); in 0.3 a handler delivers to the `inbox` of a person",
            ));
        }
        if channel != "inbox" {
            return Err(syn::Error::new(
                channel.span(),
                format!("`channel: {channel}` is not a channel: in 0.3 only `inbox`"),
            ));
        }
        if input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
        }
        if !input.is_empty() {
            return Err(input.error(usage));
        }
        Ok((
            to,
            fields.into_iter().collect::<Vec<Ident>>(),
            bracket.span.join(),
        ))
    })?;
    for (i, field) in fields.iter().enumerate() {
        if fields[..i].contains(field) {
            return Err(syn::Error::new(
                field.span(),
                format!("`{field}` is named twice in `fields`"),
            ));
        }
    }
    // An error about the recipient points at it, not at `deliver`.
    let to_span = syn::spanned::Spanned::span(&to);
    walk.inside = Some(DELIVER_MARK);
    let to = argument(&to, "to", At::Deliver, &scope, walk);
    walk.inside = None;
    let to = to?;
    let index = walk.delivers.len();
    walk.delivers.push(DeliverSpec {
        fields,
        fields_span,
        span,
    });
    let to = quote_spanned! {to_span=> ::aprumo::handler::recipient(&(#to)) };
    Ok(quote_spanned! {span=> #scope.deliver(#index, #to) })
}

/// A reason as `trust.lock` holds it: not empty, one line, no space at
/// either end.
fn plain_reason(reason: &str) -> bool {
    !reason.is_empty() && reason.trim() == reason && !reason.chars().any(char::is_control)
}

/// The tokens as text, one space between each: the same for the same
/// expression however it is laid out (what `base check` hashes; the same
/// as `aprumo_cli::trust` reads from the source).
fn joined(tokens: &TokenStream) -> String {
    let mut out = Vec::new();
    flatten(tokens, &mut out);
    out.join(" ")
}

fn flatten(tokens: &TokenStream, out: &mut Vec<String>) {
    for token in tokens.clone() {
        match token {
            TokenTree::Group(group) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("", ""),
                };
                out.push(open.to_owned());
                flatten(&group.stream(), out);
                out.push(close.to_owned());
            }
            other => out.push(other.to_string()),
        }
    }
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
    let handler_text = handler.to_string();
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
            let caller = format!(
                "handler `{handler}` acts as `System`: `{text}` in its `ops` needs `System` in its `callers`"
            );
            quote! {
                assert!(!op.sensitive, #sensitive);
                if let Some(cause) = op.structural {
                    panic!("{}", ::aprumo::handler::structural_in_ops(#handler_text, #text, cause).as_str());
                }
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
