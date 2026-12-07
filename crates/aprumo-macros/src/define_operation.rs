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
    PRINCIPALS, camel, entries, group, ident_list, parse_path, parse_with, principal_kind, snake,
    split_top,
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

    // Compile-time checks per target.
    let mut checks = Vec::new();
    for target in &uses {
        let (types, links) = target.path.named();
        for ty in types
            .into_iter()
            .filter(|t| !PRINCIPALS.contains(&t.to_string().as_str()))
        {
            checks.push(
                quote!(const _: ::aprumo::decl::TypeMeta = <#ty as ::aprumo::decl::Type>::META;),
            );
        }
        for link in links {
            checks.push(
                quote!(const _: ::aprumo::decl::LinkMeta = <#link as ::aprumo::decl::Link>::META;),
            );
        }
        let has_read = target.modes.iter().any(|m| matches!(m, Mode::Read));
        let follows_link =
            target.path.follows_link() || target.modes.iter().any(|m| matches!(m, Mode::Link(_)));
        for mode in &target.modes {
            match mode {
                Mode::Link(link) | Mode::Unlink(link) => {
                    checks.push(quote!(const _: ::aprumo::decl::LinkMeta = <#link as ::aprumo::decl::Link>::META;));
                }
                Mode::Write {
                    module,
                    short: write,
                } => {
                    let ty = Ident::new(&camel(&module.to_string()), module.span());
                    let write_text = format!("{module}.{write}");
                    let write_short = write.to_string();
                    let target_name = &target.name;
                    let through_op = format!(
                        "operation `{full}`, target `{target_name}`: writing through Operation `{write_text}` needs `read` on the target"
                    );
                    let may_violate = format!(
                        "operation `{full}`, target `{target_name}`: action `{write_text}` may violate an invariant; the target needs `read`, or the action must declare `reveals availability(max: N)`"
                    );
                    checks.push(quote! {
                        const _: () = {
                            let w = <#ty as ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#write_short) }>>::WRITE;
                            assert!(w.is_action || #has_read, #through_op);
                            assert!(!w.can_violate || #has_read || w.reveals, #may_violate);
                        };
                    });
                    if !target.path.is_self() && !follows_link {
                        let on_text = on.to_string();
                        let not_interaction = format!(
                            "operation `{full}`, target `{target_name}`: `{on_text}` is not an interaction type, so it cannot write to another Object; the interaction lives in a Link (reach the target through links(L), .to/.from, or create one with link(L))"
                        );
                        checks.push(quote! {
                            const _: () = assert!(<#on as ::aprumo::decl::Type>::META.interaction, #not_interaction);
                        });
                    }
                }
                Mode::Read | Mode::Reference | Mode::Create => {}
            }
        }
    }

    let group_text = group_name.to_string();
    let on_text = on.to_string();
    let short_text = short.to_string();
    let caller_kinds = callers.iter().map(|c| principal_kind(&c.to_string()));
    let mut all_links = declared_links.clone();
    for name in declared_unlinks {
        if !all_links.contains(&name) {
            all_links.push(name);
        }
    }
    let context_attrs = context.iter().map(|(name, ty)| {
        let (name, ty) = (name.to_string(), Ident::new(ty, on.span()));
        quote!(::aprumo::catalog::Attr { name: #name, ty: ::aprumo::catalog::AttrType::#ty })
    });

    Ok(quote! {
        impl ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#short_text) }> for #on {
            const WRITE: ::aprumo::decl::WriteMeta = ::aprumo::decl::WriteMeta {
                name: #full, is_action: false, can_violate: false, reveals: false,
            };
            const OPERATION: ::core::option::Option<::aprumo::decl::OperationMeta> =
                Some(::aprumo::decl::OperationMeta {
                    name: #full,
                    on: #on_text,
                    group: #group_text,
                    sensitive: #sensitive,
                    links: &[#(#all_links),*],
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

/// Finds `.link(L ...)`, `.link_all(L ...)` and `.unlink(L ...)` in `apply`
/// and refuses Links not declared on a target.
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
        let method_name = method.to_string();
        let is_link = method_name == "link" || method_name == "link_all";
        if !is_link && method_name != "unlink" {
            continue;
        }
        let after_dot =
            i > 0 && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '.');
        let Some(TokenTree::Group(args)) = tokens.get(i + 1) else {
            continue;
        };
        if !after_dot || args.delimiter() != Delimiter::Parenthesis {
            continue;
        }
        let Some(TokenTree::Ident(link)) = args.stream().into_iter().next() else {
            continue;
        };
        let link_name = link.to_string();
        let declared = if is_link { links } else { unlinks };
        if !declared.contains(&link_name) {
            let mode = if is_link { "link" } else { "unlink" };
            return Err(syn::Error::new(
                link.span(),
                format!(
                    "operation `{full}`: `apply` uses `{method_name}({link_name}, ..)` but no `uses` target declares `{mode}({link_name})`"
                ),
            ));
        }
    }
    Ok(())
}
