//! `define_operation!` (design §4).
//!
//! ```text
//! define_operation! { make on Transfer, group: payments,
//!   uses: { src: input.src => read + account.debit,
//!           dst: root.Account[number == input.dst] => account.credit },
//!   apply: |t, src, dst| { src.debit(t.amount); dst.credit(t.amount) },
//! }
//! ```
//!
//! Checked here, at compile time:
//! - every mode is `read`, `reference`, `create`, `link(L)`, `unlink(L)` or
//!   a named write `<type>.<action_or_operation>`;
//! - a write to another Object either runs in an interaction type or follows
//!   a Link (existing or created here);
//! - writing through an Operation needs `read`; an action that may violate
//!   an invariant needs `read` or `reveals`;
//! - paths take at most 3 steps, lists name a `max`;
//! - `apply` creates and removes only the Links declared with `link(L)` and
//!   `unlink(L)`.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::quote;
use syn::parse::ParseStream;
use syn::{Ident, LitBool, Token};

use crate::common::{
    Origin, PRINCIPALS, Step, camel, entries, group, ident_list, parse_path, parse_with,
    principal_kind, snake, split_top,
};

/// Context attribute types an Operation may declare.
const CONTEXT_TYPES: [(&str, &str); 3] = [("Bool", "Bool"), ("Int", "Long"), ("Text", "Text")];

enum Mode {
    Read,
    Reference,
    Create,
    Link(Ident),
    Unlink(Ident),
    /// `<module>.<short>`: an action or Operation of type `camel(module)`.
    Write {
        module: Ident,
        short: Ident,
    },
}

struct Use {
    name: Ident,
    path: crate::common::UsePath,
    modes: Vec<Mode>,
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let (short, on, body) = parse_with(input, |input: ParseStream<'_>| {
        let short: Ident = input.parse()?;
        let on_word: Ident = input.parse()?;
        if on_word != "on" {
            return Err(syn::Error::new(
                on_word.span(),
                "write `<name> on <Type>, ...`",
            ));
        }
        let on: Ident = input.parse()?;
        input.parse::<Token![,]>()?;
        Ok((short, on, entries(input)?))
    })?;

    let full = format!("{}.{short}", snake(&on.to_string()));
    let mut group_name: Option<Ident> = None;
    let mut callers = vec![Ident::new("Person", on.span())];
    let mut agents = false;
    let mut sensitive = false;
    let mut context = Vec::new();
    let mut uses = Vec::new();
    let mut apply = TokenStream::new();
    for (key, value) in body {
        match key.to_string().as_str() {
            "group" => {
                if group_name.is_some() {
                    return Err(syn::Error::new(
                        key.span(),
                        "an Operation is in exactly one group",
                    ));
                }
                group_name = Some(syn::parse2(value)?);
            }
            "callers" => callers = ident_list(&value, "`callers: [Person, ...]`")?,
            "agents" => {
                let word: Ident = syn::parse2(value)?;
                if word != "allow" {
                    return Err(syn::Error::new(word.span(), "write `agents: allow`"));
                }
                agents = true;
            }
            "sensitive" => sensitive = syn::parse2::<LitBool>(value)?.value,
            "context" => context = parse_context(&value)?,
            "uses" => uses = parse_uses(&value)?,
            "check" => {}
            "apply" => apply = value,
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not supported in define_operation! yet (group, callers, agents, sensitive, context, uses, check, apply)"
                    ),
                ));
            }
        }
    }
    let Some(group_name) = group_name else {
        return Err(syn::Error::new(
            short.span(),
            format!(
                "operation `{full}` needs `group: <name>`: its permission group is its only rule"
            ),
        ));
    };
    for caller in &callers {
        if !PRINCIPALS.contains(&caller.to_string().as_str()) || caller == "Agent" {
            return Err(syn::Error::new(
                caller.span(),
                "callers are Person, Integration, Contact or System (agents: allow governs agents)",
            ));
        }
    }

    // apply creates and removes only declared Links.
    let declared_links: Vec<String> = links_of(&uses, |m| matches!(m, Mode::Link(_)));
    let declared_unlinks: Vec<String> = links_of(&uses, |m| matches!(m, Mode::Unlink(_)));
    check_apply_links(&apply, &declared_links, &declared_unlinks, &full)?;

    // Compile-time checks per target. Types and Links are compared by
    // identity (module path), never by name.
    let mut checks = Vec::new();
    let on_text = on.to_string();
    let on_path = quote!(<#on as ::aprumo::decl::Type>::PATH);
    let alias = format!(
        "operation `{full}`: write the type by its declared name, not an alias (`{on_text}`)"
    );
    checks.push(quote! {
        const _: () = assert!(::aprumo::decl::same_name(<#on as ::aprumo::decl::Type>::META.name, #on_text), #alias);
    });
    let mut cites: Vec<Ident> = Vec::new();
    let mut cited_types: Vec<Ident> = Vec::new();
    let mut nested = Vec::new();
    for target in &uses {
        let target_name = &target.name;
        let (types, followed) = target.path.named();
        for ty in types
            .into_iter()
            .filter(|t| !PRINCIPALS.contains(&t.to_string().as_str()))
        {
            cited_types.push(ty.clone());
        }
        cites.extend(followed.into_iter().cloned());

        // A Link created or removed here starts from this Operation's type,
        // and creating or removing a `member_of` is sensitive (until M4b
        // defines what a membership gives).
        let mut created: Vec<&Ident> = Vec::new();
        for mode in &target.modes {
            let (Mode::Link(link) | Mode::Unlink(link)) = mode else {
                continue;
            };
            if matches!(mode, Mode::Link(_)) {
                created.push(link);
            }
            cites.push(link.clone());
            let from = format!(
                "operation `{full}`, target `{target_name}`: Link `{link}` must start from `{on_text}`"
            );
            let member = format!(
                "operation `{full}` creates or removes `member_of` Link `{link}`: it must be `sensitive: true`"
            );
            checks.push(quote! {
                const _: () = {
                    let link = <#link as ::aprumo::decl::Link>::META;
                    assert!(::aprumo::decl::same_name(link.from, #on_path), #from);
                    assert!(!matches!(link.kind, ::aprumo::catalog::LinkKind::MemberOf) || #sensitive, #member);
                };
            });
        }
        // Following an existing Link counts only along this type's own
        // Link: `self.links(L)` or `self.links(L).to`.
        let own_link = match (&target.path.origin, target.path.steps.as_slice()) {
            (Origin::SelfObject, [Step::Links(link)] | [Step::Links(link), Step::To]) => Some(link),
            _ => None,
        };
        // The type the path ends on, when the path names it.
        let path_type = match (&target.path.origin, target.path.steps.last()) {
            (_, Some(Step::Children(ty))) => Some(ty),
            (Origin::Lookup { ty } | Origin::List { ty }, None) => Some(ty),
            _ => None,
        };

        let has_read = target.modes.iter().any(|m| matches!(m, Mode::Read));
        let along_links: Vec<&Ident> = created.iter().copied().chain(own_link).collect();
        for mode in &target.modes {
            let Mode::Write {
                module,
                short: write,
            } = mode
            else {
                continue;
            };
            let ty_text = camel(&module.to_string());
            let ty = Ident::new(&ty_text, module.span());
            let ty_path = quote!(<#ty as ::aprumo::decl::Type>::PATH);
            let write_text = format!("{module}.{write}");
            let write_short = write.to_string();
            if target.path.is_self() && ty_text != on_text {
                return Err(syn::Error::new(
                    module.span(),
                    format!(
                        "operation `{full}`, target `{target_name}` is `self`, a `{on_text}`: it cannot be written as `{ty_text}`"
                    ),
                ));
            }
            cited_types.push(ty.clone());
            nested.push(quote! {
                if <#ty as ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#write_short) }>>::WRITE.is_action {
                    ("", "")
                } else {
                    (#ty_path, #write_short)
                }
            });
            let collision =
                format!("`{write_text}` resolved to another declaration (name collision)");
            let inherits = format!(
                "operation `{full}` writes through sensitive Operation `{write_text}`: it must be `sensitive: true`"
            );
            let through_op = format!(
                "operation `{full}`, target `{target_name}`: writing through Operation `{write_text}` needs `read` on the target"
            );
            let may_violate = format!(
                "operation `{full}`, target `{target_name}`: action `{write_text}` may violate an invariant; the target needs `read`, or the action must declare `reveals availability(max: N)`"
            );
            checks.push(quote! {
                const _: () = {
                    let w = <#ty as ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#write_short) }>>::WRITE;
                    assert!(::aprumo::decl::same_name(w.name, #write_text), #collision);
                    assert!(w.is_action || #has_read, #through_op);
                    assert!(!w.sensitive || #sensitive, #inherits);
                    assert!(!w.can_violate || #has_read || w.reveals, #may_violate);
                };
            });
            if let Some(end) = path_type {
                let message = format!(
                    "operation `{full}`, target `{target_name}`: the path reaches `{end}`, but `{write_text}` writes a `{ty_text}`"
                );
                checks.push(quote! {
                    const _: () = assert!(
                        ::aprumo::decl::same_name(<#end as ::aprumo::decl::Type>::PATH, #ty_path),
                        #message
                    );
                });
            }
            if target.path.is_self() {
                continue;
            }
            // Another Object: along a Link of this type to the written type,
            // or as an end of this interaction type.
            for link in &along_links {
                let message = format!(
                    "operation `{full}`, target `{target_name}`: Link `{link}` does not lead from `{on_text}` to `{ty_text}`, the type `{write_text}` writes"
                );
                checks.push(quote! {
                    const _: () = {
                        let link = <#link as ::aprumo::decl::Link>::META;
                        assert!(
                            ::aprumo::decl::same_name(link.from, #on_path)
                                && link.to_type
                                && ::aprumo::decl::same_name(link.to, #ty_path),
                            #message
                        );
                    };
                });
            }
            if along_links.is_empty() {
                let not_an_end = format!(
                    "operation `{full}`, target `{target_name}`: `{on_text}` cannot write a `{ty_text}`; another Object is written only as an end of an interaction type, or along a Link of `{on_text}` (self.links(L).to, or link(L) on the target)"
                );
                checks.push(quote! {
                    const _: () = assert!(
                        ::aprumo::decl::contains(<#on as ::aprumo::decl::Type>::META.ends, #ty_path),
                        #not_an_end
                    );
                });
            }
        }
    }
    let unique = |list: Vec<Ident>| {
        let mut out: Vec<Ident> = Vec::new();
        for item in list {
            if !out.contains(&item) {
                out.push(item);
            }
        }
        out
    };
    let cites = unique(cites);
    let cited_types = unique(cited_types);
    let cite_paths = cites
        .iter()
        .map(|l| quote!(<#l as ::aprumo::decl::Link>::PATH));
    let type_paths = cited_types
        .iter()
        .map(|t| quote!(<#t as ::aprumo::decl::Type>::PATH));

    let group_text = group_name.to_string();
    let short_text = short.to_string();
    let caller_kinds = callers.iter().map(|c| principal_kind(&c.to_string()));
    let mut all_links: Vec<Ident> = Vec::new();
    for name in declared_links.iter().chain(&declared_unlinks) {
        let ident = Ident::new(name, on.span());
        if !all_links.contains(&ident) {
            all_links.push(ident);
        }
    }
    let link_paths = all_links
        .iter()
        .map(|l| quote!(<#l as ::aprumo::decl::Link>::PATH));
    let context_attrs = context.iter().map(|(name, ty)| {
        let (name, ty) = (name.to_string(), Ident::new(ty, on.span()));
        quote!(::aprumo::catalog::Attr { name: #name, ty: ::aprumo::catalog::AttrType::#ty })
    });

    Ok(quote! {
        impl ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#short_text) }> for #on {
            const WRITE: ::aprumo::decl::WriteMeta = ::aprumo::decl::WriteMeta {
                name: #full, is_action: false, can_violate: false, reveals: false, sensitive: #sensitive,
            };
            const OPERATION: ::core::option::Option<::aprumo::decl::OperationMeta> =
                Some(::aprumo::decl::OperationMeta {
                    name: #full,
                    short: #short_text,
                    on: #on_path,
                    group: #group_text,
                    sensitive: #sensitive,
                    links: &[#(#link_paths),*],
                    cites: &[#(#cite_paths),*],
                    types: &[#(#type_paths),*],
                    nested: &[#(#nested),*],
                    link_views: &[#(<#cites as ::aprumo::decl::Link>::META),*],
                });
            fn operation_decl() -> ::core::option::Option<::aprumo::catalog::OperationDecl> {
                Some(::aprumo::catalog::OperationDecl {
                    name: #full,
                    on: #on_text,
                    callers: vec![#(#caller_kinds),*],
                    agents: #agents,
                    sensitive: #sensitive,
                    context: vec![#(#context_attrs),*],
                })
            }
        }

        #(#checks)*
    })
}

fn parse_context(value: &TokenStream) -> syn::Result<Vec<(Ident, &'static str)>> {
    let inner = group(value, Delimiter::Brace, "`context: { name: Type, ... }`")?;
    let mut out = Vec::new();
    for (name, ty) in parse_with(inner, entries)? {
        let ty: Ident = syn::parse2(ty)?;
        let Some((_, cedar)) = CONTEXT_TYPES.iter().find(|(dsl, _)| ty == dsl) else {
            return Err(syn::Error::new(
                ty.span(),
                "context attributes are Bool, Int or Text",
            ));
        };
        out.push((name, *cedar));
    }
    Ok(out)
}

fn parse_uses(value: &TokenStream) -> syn::Result<Vec<Use>> {
    let inner = group(
        value,
        Delimiter::Brace,
        "`uses: { name: path => modes, ... }`",
    )?;
    let mut out = Vec::new();
    for (name, spec) in parse_with(inner, entries)? {
        let (path, modes) = split_arrow(spec, &name)?;
        let path = parse_path(path)?;
        let modes = split_top(modes, '+')
            .into_iter()
            .map(|mode| parse_mode(mode, &name))
            .collect::<syn::Result<Vec<_>>>()?;
        out.push(Use { name, path, modes });
    }
    Ok(out)
}

/// Splits `path => modes` at the top-level `=>`.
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
    parse_with(tokens, |input| {
        let word: Ident = syn::ext::IdentExt::parse_any(input)?;
        let mode = match word.to_string().as_str() {
            "read" => Mode::Read,
            "reference" => Mode::Reference,
            "create" => Mode::Create,
            "link" | "unlink" => {
                let args;
                syn::parenthesized!(args in input);
                let link: Ident = args.parse()?;
                if word == "link" {
                    Mode::Link(link)
                } else {
                    Mode::Unlink(link)
                }
            }
            _ if input.peek(Token![.]) => {
                input.parse::<Token![.]>()?;
                let short: Ident = input.parse()?;
                Mode::Write {
                    module: word,
                    short,
                }
            }
            _ => {
                return Err(syn::Error::new(
                    word.span(),
                    format!(
                        "mode `{text}` on target `{target}`: a write to another target names an action or Operation (`<type>.<action>`); modes are read, reference, create, link(L), unlink(L) and named writes"
                    ),
                ));
            }
        };
        if !input.is_empty() {
            return Err(input.error(format!("unexpected tokens in mode `{text}`")));
        }
        Ok(mode)
    })
}

fn links_of(uses: &[Use], pick: impl Fn(&Mode) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    for mode in uses.iter().flat_map(|u| &u.modes).filter(|m| pick(m)) {
        if let Mode::Link(link) | Mode::Unlink(link) = mode {
            let name = link.to_string();
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Finds `link(L ..)`, `link_all(L ..)` and `unlink(L ..)` calls in
/// `apply` (as methods, `Type::link(..)`, `link::<L>(..)`, with `&L` or a
/// path like `crate::L { .. }`) and refuses Links not declared on a target.
/// M4b enforces the same through the types `apply` receives.
fn check_apply_links(
    apply: &TokenStream,
    links: &[String],
    unlinks: &[String],
    full: &str,
) -> syn::Result<()> {
    let tokens: Vec<TokenTree> = apply.clone().into_iter().collect();
    for (i, tt) in tokens.iter().enumerate() {
        if let TokenTree::Group(g) = tt {
            check_apply_links(&g.stream(), links, unlinks, full)?;
        }
        let TokenTree::Ident(method) = tt else {
            continue;
        };
        // Macro calls could expand to anything, Link calls included.
        if matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!')
            && matches!(tokens.get(i + 2), Some(TokenTree::Group(_)))
        {
            return Err(syn::Error::new(
                method.span(),
                format!("operation `{full}`: `apply` cannot call macros (`{method}!`)"),
            ));
        }
        let method_name = method.to_string();
        // Ways to hide which Link is meant: `use ... as` renames, raw identifiers.
        if method_name == "use" || method_name.starts_with("r#") {
            return Err(syn::Error::new(
                method.span(),
                format!(
                    "operation `{full}`: `apply` cannot hold `use` items or raw identifiers; name Links directly"
                ),
            ));
        }
        let is_link = method_name == "link" || method_name == "link_all";
        if !is_link && method_name != "unlink" {
            continue;
        }
        // `link::<L>(..)`: the Link is the turbofish argument.
        let mut rest = tokens[i + 1..].iter();
        let mut turbofish = Vec::new();
        let mut next = rest.next();
        if matches!(next, Some(TokenTree::Punct(p)) if p.as_char() == ':') {
            for tt in rest.by_ref() {
                if let TokenTree::Group(_) = tt {
                    next = Some(tt);
                    break;
                }
                turbofish.push(tt.clone());
            }
        }
        let Some(TokenTree::Group(args)) = next else {
            return Err(syn::Error::new(
                method.span(),
                format!(
                    "operation `{full}`: `apply` must call `{method_name}(..)` directly, naming the Link"
                ),
            ));
        };
        if args.delimiter() != Delimiter::Parenthesis {
            continue;
        }
        let turbofish_links = turbofish
            .iter()
            .filter(|tt| matches!(tt, TokenTree::Ident(_)))
            .count();
        if turbofish_links > 1 {
            return Err(syn::Error::new(
                method.span(),
                format!("operation `{full}`: `apply` names one Link per `{method_name}` call"),
            ));
        }
        let named = link_name(&turbofish).or_else(|| first_argument_link(args.stream()));
        let Some(link) = named else {
            return Err(syn::Error::new(
                method.span(),
                format!(
                    "operation `{full}`: `apply` calls `{method_name}` without naming a declared Link"
                ),
            ));
        };
        let link_text = link.to_string();
        let declared = if is_link { links } else { unlinks };
        if !declared.contains(&link_text) {
            let mode = if is_link { "link" } else { "unlink" };
            return Err(syn::Error::new(
                link.span(),
                format!(
                    "operation `{full}`: `apply` uses `{method_name}({link_text}, ..)` but no `uses` target declares `{mode}({link_text})`"
                ),
            ));
        }
    }
    Ok(())
}

/// The last identifier of the tokens before the first `,`, `{` or `(`,
/// skipping `&`: `&L`, `crate::L { .. }`, `L`.
fn first_argument_link(args: TokenStream) -> Option<Ident> {
    let mut last = None;
    for tt in args {
        match tt {
            TokenTree::Ident(ident) => last = Some(ident),
            TokenTree::Punct(p) if p.as_char() == ',' => break,
            TokenTree::Punct(_) => {}
            TokenTree::Group(_) | TokenTree::Literal(_) => break,
        }
    }
    last
}

/// The Link named in a turbofish `::<L>`.
fn link_name(turbofish: &[TokenTree]) -> Option<Ident> {
    turbofish.iter().rev().find_map(|tt| match tt {
        TokenTree::Ident(ident) => Some(ident.clone()),
        _ => None,
    })
}
