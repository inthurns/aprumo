//! `define_type!` (design §3.1).
//!
//! ```text
//! define_type! { Account {
//!   attrs: { number: Text unique(lookup), balance: Money(BRL), frozen: Bool access },
//!   invariants: [balance >= 0],
//!   actions: { credit: balance += Money+, debit: balance -= Money+ },
//!   ops: [open],
//! }}
//! ```

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::{format_ident, quote};
use syn::parse::ParseStream;
use syn::{Ident, LitInt, Token};

use crate::common::{PRINCIPALS, duration_secs, entries, group, ident_list, parse_with, snake};

/// Attribute types an attribute may have. Anything else that looks like a
/// type is taken as the id of another Object, which must be a Link.
const VALUE_TYPES: [&str; 5] = ["Text", "Bool", "Int", "Money", "Qty"];

struct Attr {
    name: Ident,
    ty: AttrType,
    access: bool,
    lookup: bool,
}

#[derive(Clone)]
enum AttrType {
    Text,
    Bool,
    Int,
    Money(Option<Ident>),
    Qty,
}

struct Invariant {
    attr: Ident,
    cmp: &'static str,
    bound: i128,
}

struct Action {
    name: Ident,
    attr: Ident,
    up: bool,
    money: bool,
    reveals_max: Option<u64>,
}

struct Interaction {
    link: Ident,
    to: Ident,
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let (name, body) = parse_with(input, |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        let content;
        syn::braced!(content in input);
        Ok((name, entries(&content)?))
    })?;

    let mut attrs = Vec::new();
    let mut invariants = Vec::new();
    let mut actions = Vec::new();
    let mut ops = Vec::new();
    let mut parent = None;
    let mut uniques = Vec::new();
    let mut interactions = Vec::new();
    let mut reservation_ttl = None;
    for (key, value) in body {
        match key.to_string().as_str() {
            "attrs" => attrs = parse_attrs(&value)?,
            "invariants" => invariants = parse_invariants(&value)?,
            "actions" => (actions, reservation_ttl) = parse_actions(&value)?,
            "ops" => ops = ident_list(&value, "`ops: [name, ...]`")?,
            "parent" => parent = Some(syn::parse2::<Ident>(value)?),
            "constraints" => uniques = parse_constraints(&value)?,
            "interaction" => interactions = parse_interaction(&value)?,
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not supported in define_type! yet (attrs, invariants, actions, ops, parent, constraints, interaction)"
                    ),
                ));
            }
        }
    }

    // Every attribute an invariant, action or constraint names exists.
    let find = |attr: &Ident| attrs.iter().find(|a| a.name == *attr);
    for inv in &invariants {
        let Some(a) = find(&inv.attr) else {
            return Err(syn::Error::new(inv.attr.span(), "unknown attribute"));
        };
        if matches!(a.ty, AttrType::Text | AttrType::Bool) {
            return Err(syn::Error::new(
                inv.attr.span(),
                "invariants compare numbers",
            ));
        }
    }
    for action in &actions {
        let Some(a) = find(&action.attr) else {
            return Err(syn::Error::new(action.attr.span(), "unknown attribute"));
        };
        let fits = match a.ty {
            AttrType::Money(_) => action.money,
            AttrType::Qty => !action.money,
            AttrType::Text | AttrType::Bool | AttrType::Int => false,
        };
        if !fits {
            return Err(syn::Error::new(
                action.attr.span(),
                "an action's delta matches its attribute: `Money+` on Money, `Qty+` on Qty",
            ));
        }
    }
    for key in &uniques {
        for attr in key {
            if find(attr).is_none() {
                return Err(syn::Error::new(attr.span(), "unknown attribute"));
            }
        }
    }
    if actions.iter().any(|a| a.reveals_max.is_some()) && reservation_ttl.is_none() {
        return Err(syn::Error::new(
            name.span(),
            "an action with `reveals` needs `reservation_ttl: <duration>` in `actions`: reservations by actors without `read` expire",
        ));
    }

    let type_name = name.to_string();
    if PRINCIPALS.contains(&type_name.as_str()) || type_name == "External" {
        return Err(syn::Error::new(
            name.span(),
            format!("`{type_name}` is a principal kind; choose another type name"),
        ));
    }
    let module = snake(&type_name);

    // Metadata.
    let attr_metas = attrs.iter().map(|a| {
        let attr = a.name.to_string();
        let ty = match &a.ty {
            AttrType::Text => quote!(::aprumo::decl::ValueType::Text),
            AttrType::Bool => quote!(::aprumo::decl::ValueType::Bool),
            AttrType::Int => quote!(::aprumo::decl::ValueType::Int),
            AttrType::Qty => quote!(::aprumo::decl::ValueType::Qty),
            AttrType::Money(None) => quote!(::aprumo::decl::ValueType::AnyMoney),
            AttrType::Money(Some(code)) => {
                let code = code.to_string();
                quote!(::aprumo::decl::ValueType::Money(#code))
            }
        };
        let (access, lookup) = (a.access, a.lookup);
        quote!(::aprumo::decl::AttrMeta { name: #attr, ty: #ty, access: #access, lookup: #lookup })
    });
    let invariant_metas = invariants.iter().map(|i| {
        let attr = i.attr.to_string();
        let cmp = format_ident!("{}", i.cmp);
        let bound = i.bound;
        quote!(::aprumo::decl::Invariant { attr: #attr, cmp: ::aprumo::decl::Cmp::#cmp, bound: #bound })
    });
    let action_metas = actions.iter().map(|a| {
        let action = a.name.to_string();
        let attr = a.attr.to_string();
        let direction = if a.up { quote!(Up) } else { quote!(Down) };
        let reveals = match a.reveals_max {
            Some(max) => quote!(Some(#max)),
            None => quote!(None),
        };
        quote!(::aprumo::decl::ActionMeta {
            name: #action, attr: #attr,
            direction: ::aprumo::decl::Direction::#direction,
            reveals_max: #reveals,
        })
    });
    let unique_metas = uniques.iter().map(|key| {
        let names = key.iter().map(|a| a.to_string());
        quote!(&[#(#names),*])
    });
    let op_names = ops.iter().map(|o| o.to_string());
    let parent_meta = match &parent {
        Some(p) => {
            quote!(Some(<#p as ::aprumo::decl::Type>::PATH))
        }
        None => quote!(None),
    };
    let ttl = match reservation_ttl {
        Some(secs) => quote!(Some(#secs)),
        None => quote!(None),
    };
    let interaction = !interactions.is_empty();
    let interaction_links = interactions.iter().map(|i| {
        let link = &i.link;
        quote!(<#link as ::aprumo::decl::Link>::PATH)
    });
    let interaction_ends = interactions.iter().map(|i| {
        let to = &i.to;
        quote!(<#to as ::aprumo::decl::Type>::PATH)
    });

    // Authorization view: `access` attributes.
    let mut access = Vec::new();
    for a in attrs.iter().filter(|a| a.access) {
        let attr = a.name.to_string();
        let ty = match a.ty {
            AttrType::Bool => quote!(Bool),
            AttrType::Int => quote!(Long),
            AttrType::Text => quote!(Text),
            _ => {
                return Err(syn::Error::new(
                    a.name.span(),
                    "`access` attributes are Bool, Int or Text (policies cannot read Money or Qty)",
                ));
            }
        };
        access.push(
            quote!(::aprumo::catalog::Attr { name: #attr, ty: ::aprumo::catalog::AttrType::#ty }),
        );
    }

    // Each action is a write target of the type, keyed by its name.
    let action_impls = actions.iter().map(|a| {
        let full = format!("{module}.{}", a.name);
        let short = a.name.to_string();
        let can_violate = invariants.iter().any(|i| {
            i.attr == a.attr
                && if a.up {
                    matches!(i.cmp, "Le" | "Lt")
                } else {
                    matches!(i.cmp, "Ge" | "Gt")
                }
        });
        let reveals = a.reveals_max.is_some();
        quote! {
            impl ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#short) }> for #name {
                const WRITE: ::aprumo::decl::WriteMeta = ::aprumo::decl::WriteMeta {
                    name: #full, is_action: true, can_violate: #can_violate, reveals: #reveals, sensitive: false,
                };
                const OPERATION: ::core::option::Option<::aprumo::decl::OperationMeta> = None;
                fn operation_decl() -> ::core::option::Option<::aprumo::catalog::OperationDecl> {
                    None
                }
            }
        }
    });

    // Compile-time checks across declarations.
    let currency_checks = attrs.iter().filter_map(|a| match &a.ty {
        AttrType::Money(Some(code)) => {
            let code_text = code.to_string();
            let message = format!(
                "attribute `{type_name}.{}`: `{code_text}` is not an ISO 4217 currency",
                a.name
            );
            Some(quote! {
                const _: () = assert!(::aprumo::money::Currency::from_code(#code_text).is_some(), #message);
            })
        }
        _ => None,
    });
    let parent_check = parent
        .as_ref()
        .map(|p| quote!(const _: ::aprumo::decl::TypeMeta = <#p as ::aprumo::decl::Type>::META;));
    let interaction_checks = interactions.iter().map(|i| {
        let (link, to) = (&i.link, &i.to);
        let (to_text, link_text) = (to.to_string(), link.to_string());
        let message = format!(
            "interaction end `{link_text}` must be a Link from `{type_name}` to `{to_text}`"
        );
        quote! {
            const _: () = {
                let link = <#link as ::aprumo::decl::Link>::META;
                assert!(
                    ::aprumo::decl::same_name(link.from, <#name as ::aprumo::decl::Type>::PATH)
                        && ::aprumo::decl::same_name(link.to, <#to as ::aprumo::decl::Type>::PATH),
                    #message
                );
            };
        }
    });

    Ok(quote! {
        #[doc = concat!("Object type `", #type_name, "`, declared with `define_type!`.")]
        pub struct #name;

        impl ::aprumo::decl::Type for #name {
            const PATH: &'static str = concat!(module_path!(), "::", #type_name);
            const META: ::aprumo::decl::TypeMeta = ::aprumo::decl::TypeMeta {
                name: #type_name,
                path: <Self as ::aprumo::decl::Type>::PATH,
                interaction: #interaction,
                parent: #parent_meta,
                attrs: &[#(#attr_metas),*],
                invariants: &[#(#invariant_metas),*],
                actions: &[#(#action_metas),*],
                uniques: &[#(#unique_metas),*],
                reservation_ttl_secs: #ttl,
                ops: &[#(#op_names),*],
                links: &[#(#interaction_links),*],
                ends: &[#(#interaction_ends),*],
            };
            fn decl() -> ::aprumo::catalog::TypeDecl {
                ::aprumo::catalog::TypeDecl { name: #type_name, access: vec![#(#access),*] }
            }
        }

        #(#action_impls)*
        #(#currency_checks)*
        #parent_check
        #(#interaction_checks)*
    })
}

fn parse_attrs(value: &TokenStream) -> syn::Result<Vec<Attr>> {
    let inner = group(value, Delimiter::Brace, "`attrs: { name: Type, ... }`")?;
    let mut out = Vec::new();
    for (name, spec) in parse_with(inner, entries)? {
        let mut tokens = spec.into_iter().peekable();
        let ty_ident = match tokens.next() {
            Some(TokenTree::Ident(i)) => i,
            other => {
                let span = other.map_or(name.span(), |t| t.span());
                return Err(syn::Error::new(span, "expected an attribute type"));
            }
        };
        let ty_text = ty_ident.to_string();
        if !VALUE_TYPES.contains(&ty_text.as_str()) {
            let message = if ty_text.chars().next().is_some_and(char::is_uppercase) {
                format!(
                    "attribute `{name}` would hold the id of another Object (`{ty_text}`); a reference is a Link: declare it with define_link!"
                )
            } else {
                format!(
                    "unknown attribute type `{ty_text}` (Text, Bool, Int, Money, Money(XXX), Qty)"
                )
            };
            return Err(syn::Error::new(ty_ident.span(), message));
        }
        let mut ty = match ty_text.as_str() {
            "Text" => AttrType::Text,
            "Bool" => AttrType::Bool,
            "Int" => AttrType::Int,
            "Qty" => AttrType::Qty,
            _ => AttrType::Money(None),
        };
        if let (AttrType::Money(_), Some(TokenTree::Group(g))) = (&ty, tokens.peek())
            && g.delimiter() == Delimiter::Parenthesis
        {
            let code: Ident = syn::parse2(g.stream())?;
            ty = AttrType::Money(Some(code));
            tokens.next();
        }
        let (mut access, mut lookup) = (false, false);
        while let Some(marker) = tokens.next() {
            let TokenTree::Ident(marker) = marker else {
                return Err(syn::Error::new(marker.span(), "expected a marker"));
            };
            match marker.to_string().as_str() {
                "access" => access = true,
                "display" => {}
                "unique" => {
                    let arg = tokens.next();
                    let is_lookup = matches!(&arg, Some(TokenTree::Group(g)) if g.stream().to_string() == "lookup");
                    if !is_lookup {
                        return Err(syn::Error::new(marker.span(), "write `unique(lookup)`"));
                    }
                    lookup = true;
                }
                other => {
                    return Err(syn::Error::new(
                        marker.span(),
                        format!(
                            "marker `{other}` is not supported yet (access, display, unique(lookup))"
                        ),
                    ));
                }
            }
        }
        out.push(Attr {
            name,
            ty,
            access,
            lookup,
        });
    }
    Ok(out)
}

fn parse_invariants(value: &TokenStream) -> syn::Result<Vec<Invariant>> {
    let inner = group(value, Delimiter::Bracket, "`invariants: [attr >= 0, ...]`")?;
    parse_with(inner, |input| {
        let mut out = Vec::new();
        while !input.is_empty() {
            let attr: Ident = input.parse()?;
            let cmp = if input.peek(Token![>=]) {
                input.parse::<Token![>=]>()?;
                "Ge"
            } else if input.peek(Token![<=]) {
                input.parse::<Token![<=]>()?;
                "Le"
            } else if input.peek(Token![>]) {
                input.parse::<Token![>]>()?;
                "Gt"
            } else if input.peek(Token![<]) {
                input.parse::<Token![<]>()?;
                "Lt"
            } else {
                return Err(input
                    .error("an invariant is `attr >= n`, `attr > n`, `attr <= n` or `attr < n`"));
            };
            let negative = input.peek(Token![-]);
            if negative {
                input.parse::<Token![-]>()?;
            }
            let bound: LitInt = input.parse()?;
            let bound: i128 = bound.base10_parse()?;
            out.push(Invariant {
                attr,
                cmp,
                bound: if negative { -bound } else { bound },
            });
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(out)
    })
}

fn parse_actions(value: &TokenStream) -> syn::Result<(Vec<Action>, Option<u64>)> {
    let inner = group(
        value,
        Delimiter::Brace,
        "`actions: { name: attr += Money+, ... }`",
    )?;
    let mut out = Vec::new();
    let mut ttl = None;
    for (name, spec) in parse_with(inner, entries)? {
        if name == "reservation_ttl" {
            ttl = Some(duration_secs(&spec)?);
            continue;
        }
        let action = parse_with(spec, |input| {
            let attr: Ident = input.parse()?;
            let up = if input.peek(Token![+=]) {
                input.parse::<Token![+=]>()?;
                true
            } else {
                input.parse::<Token![-=]>()?;
                false
            };
            let delta: Ident = input.parse()?;
            if delta != "Money" && delta != "Qty" {
                return Err(syn::Error::new(
                    delta.span(),
                    "an action's delta is `Money+` or `Qty+`",
                ));
            }
            input.parse::<Token![+]>()?;
            let mut reveals_max = None;
            if !input.is_empty() {
                let word: Ident = input.parse()?;
                let kind: Ident = input.parse()?;
                if word != "reveals" || kind != "availability" {
                    return Err(syn::Error::new(
                        word.span(),
                        "write `reveals availability(max: N)`",
                    ));
                }
                let args;
                syn::parenthesized!(args in input);
                let max_word: Ident = args.parse()?;
                if max_word != "max" {
                    return Err(syn::Error::new(
                        max_word.span(),
                        "write `availability(max: N)`",
                    ));
                }
                args.parse::<Token![:]>()?;
                let max: LitInt = args.parse()?;
                reveals_max = Some(max.base10_parse::<u64>()?);
            }
            Ok(Action {
                name: name.clone(),
                attr,
                up,
                money: delta == "Money",
                reveals_max,
            })
        })?;
        out.push(action);
    }
    Ok((out, ttl))
}

fn parse_constraints(value: &TokenStream) -> syn::Result<Vec<Vec<Ident>>> {
    let inner = group(
        value,
        Delimiter::Bracket,
        "`constraints: [unique(a, b), ...]`",
    )?;
    parse_with(inner, |input| {
        let mut out = Vec::new();
        while !input.is_empty() {
            let kind: Ident = input.parse()?;
            if kind != "unique" {
                return Err(syn::Error::new(
                    kind.span(),
                    format!("constraint `{kind}` is not supported yet (unique)"),
                ));
            }
            let args;
            syn::parenthesized!(args in input);
            let attrs = args.parse_terminated(<Ident as syn::parse::Parse>::parse, Token![,])?;
            out.push(attrs.into_iter().collect());
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(out)
    })
}

fn parse_interaction(value: &TokenStream) -> syn::Result<Vec<Interaction>> {
    let inner = group(
        value,
        Delimiter::Brace,
        "`interaction: { end: Link -> Type, ... }`",
    )?;
    let mut out = Vec::new();
    for (_end, spec) in parse_with(inner, entries)? {
        let (link, to) = parse_with(spec, |input| {
            let link: Ident = input.parse()?;
            input.parse::<Token![->]>()?;
            let to: Ident = input.parse()?;
            Ok((link, to))
        })?;
        out.push(Interaction { link, to });
    }
    Ok(out)
}
