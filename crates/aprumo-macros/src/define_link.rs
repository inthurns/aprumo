//! `define_link!` (design §3.2).
//!
//! ```text
//! define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder") }
//! define_link! { CanManage: Account -> Person, grant(accounts), requires: edit(from) }
//! define_link! { Viewer: Folder -> Contact, grant(viewing), reshare: false }
//! ```
//!
//! A grant points to a Person or a Contact only. `reshare: false` stops
//! whoever holds a group through this Link from giving it on.

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::parse::ParseStream;
use syn::{Ident, LitStr, Token};

use crate::common::{PRINCIPALS, parse_with, principal_kind};

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    parse_with(input, |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        input.parse::<Token![:]>()?;
        let from: Ident = input.parse()?;
        input.parse::<Token![->]>()?;
        let to: Ident = input.parse()?;
        input.parse::<Token![,]>()?;

        // Kind: parent | member_of | grant(groups) | ref.
        let mut grants: Vec<Ident> = Vec::new();
        let kind = if input.peek(Token![ref]) {
            input.parse::<Token![ref]>()?;
            quote!(Ref)
        } else {
            let word: Ident = input.parse()?;
            match word.to_string().as_str() {
                "parent" => quote!(Parent),
                "member_of" => quote!(MemberOf),
                "grant" => {
                    let groups;
                    syn::parenthesized!(groups in input);
                    grants = groups
                        .parse_terminated(<Ident as syn::parse::Parse>::parse, Token![,])?
                        .into_iter()
                        .collect();
                    if grants.is_empty() {
                        return Err(syn::Error::new(
                            word.span(),
                            "a grant names its groups: grant(a, b)",
                        ));
                    }
                    quote!(Grant)
                }
                other => {
                    return Err(syn::Error::new(
                        word.span(),
                        format!(
                            "unknown Link kind `{other}` (parent, member_of, grant(groups), ref)"
                        ),
                    ));
                }
            }
        };

        let mut requires = Vec::new();
        let mut requirement_checks = Vec::new();
        let mut required = Vec::new();
        let mut cedar_attr = quote!(None);
        let mut has_cedar_attr = false;
        let mut owner_attr = quote!(None);
        let mut reshare = true;
        while input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let key: Ident = input.parse()?;
            input.parse::<Token![:]>()?;
            match key.to_string().as_str() {
                "requires" => {
                    // `requires: op(side)` or a list, `requires: [op(side), ...]`
                    // (`[]` writes that the Link requires nothing).
                    let mut entries: Vec<(Ident, Ident)> = Vec::new();
                    if input.peek(syn::token::Bracket) {
                        let list;
                        syn::bracketed!(list in input);
                        while !list.is_empty() {
                            let operation: Ident = list.parse()?;
                            let side;
                            syn::parenthesized!(side in list);
                            entries.push((operation, side.parse()?));
                            if !list.is_empty() {
                                list.parse::<Token![,]>()?;
                            }
                        }
                    } else {
                        let operation: Ident = input.parse()?;
                        let side;
                        syn::parenthesized!(side in input);
                        entries.push((operation, side.parse()?));
                    }
                    for (operation, side) in entries {
                        let op_span = operation.span();
                        let end = match side.to_string().as_str() {
                            "from" => &from,
                            "to" => &to,
                            _ => {
                                return Err(syn::Error::new(
                                    side.span(),
                                    "requires names `from` or `to`",
                                ));
                            }
                        };
                        if PRINCIPALS.contains(&end.to_string().as_str()) {
                            return Err(syn::Error::new(
                                side.span(),
                                "requires names an Operation of an Object type, not of a principal",
                            ));
                        }
                        let side = if side == "from" {
                            quote!(From)
                        } else {
                            quote!(To)
                        };
                        let operation = operation.to_string();
                        let message = format!(
                            "Link `{name}` requires `{operation}`, which is no Operation of `{end}`"
                        );
                        required.push(quote!((<#end as ::aprumo::decl::Type>::PATH, #operation)));
                        // Spanned at the Operation's name (the type too): a typo
                        // points there.
                        let end_at = Ident::new(&end.to_string(), op_span);
                        requirement_checks.push(quote_spanned! {op_span=>
                            const _: () = assert!(
                                <#end_at as ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#operation) }>>::OPERATION.is_some(),
                                #message
                            );
                        });
                        requires.push(quote!(::aprumo::catalog::Requirement {
                            operation: #operation,
                            side: ::aprumo::catalog::LinkSide::#side,
                        }));
                    }
                }
                "cedar_attr" => {
                    if !PRINCIPALS.contains(&to.to_string().as_str()) {
                        return Err(syn::Error::new(
                            key.span(),
                            "cedar_attr needs a principal at `to` (Person, Agent, Integration, Contact, System)",
                        ));
                    }
                    let form: Ident = input.parse()?;
                    let args;
                    syn::parenthesized!(args in input);
                    let attr: LitStr = args.parse()?;
                    let variant = match form.to_string().as_str() {
                        "owner" => quote!(Owner),
                        "role" => quote!(Role),
                        _ => {
                            return Err(syn::Error::new(
                                form.span(),
                                "cedar_attr is owner(\"name\") or role(\"name\")",
                            ));
                        }
                    };
                    cedar_attr = quote!(Some(::aprumo::catalog::CedarAttr::#variant(#attr)));
                    has_cedar_attr = true;
                    if form == "owner" {
                        owner_attr = quote!(Some(#attr));
                    }
                }
                "reshare" => {
                    if grants.is_empty() {
                        return Err(syn::Error::new(
                            key.span(),
                            "reshare applies to grant Links",
                        ));
                    }
                    reshare = input.parse::<syn::LitBool>()?.value;
                }
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "`{other}` is not supported in define_link! (requires, cedar_attr, reshare)"
                        ),
                    ));
                }
            }
        }

        let (link_name, from_name, to_name) = (name.to_string(), from.to_string(), to.to_string());
        if !grants.is_empty() && !matches!(to_name.as_str(), "Person" | "Contact") {
            return Err(syn::Error::new(
                to.span(),
                format!(
                    "grant Link `{link_name}` points to `{to_name}`: a grant goes to a Person or a Contact"
                ),
            ));
        }
        let to_type = !PRINCIPALS.contains(&to_name.as_str());
        let to_meta = if to_type {
            quote!(<#to as ::aprumo::decl::Type>::PATH)
        } else {
            quote!(#to_name)
        };
        let to_type_meta = if to_type {
            quote!(Some(<#to as ::aprumo::decl::Type>::META))
        } else {
            quote!(None)
        };
        let to_end = if to_type {
            quote!(::aprumo::catalog::LinkEnd::Type(#to_name))
        } else {
            let kind = principal_kind(&to_name);
            quote!(::aprumo::catalog::LinkEnd::Principal(#kind))
        };
        let grant_names: Vec<String> = grants.iter().map(ToString::to_string).collect();
        // Structural: creating or removing it changes who may do what.
        let structural = has_cedar_attr || kind.to_string() != "Ref";
        // A person can receive a `deliver` (plan 0.3, R3); other
        // principals cannot.
        let to_object = if to_type {
            quote!(#to)
        } else if to_name == "Person" {
            quote!(::aprumo::handler::PersonPrincipal)
        } else {
            quote!(::aprumo::handler::NotAnObject)
        };
        let to_check = to_type.then(|| {
            quote! {
                const _: () = assert!(
                    ::aprumo::decl::same_name(<#to as ::aprumo::decl::Type>::META.name, #to_name),
                    concat!("Link `", #link_name, "`: write `to` by its declared name, not an alias")
                );
            }
        });

        Ok(quote! {
            #[doc = concat!("Link `", #link_name, "`, declared with `define_link!`.")]
            pub struct #name;

            impl ::aprumo::decl::Link for #name {
                const PATH: &'static str = concat!(module_path!(), "::", #link_name);
                const META: ::aprumo::decl::LinkMeta = ::aprumo::decl::LinkMeta {
                    name: #link_name,
                    path: <Self as ::aprumo::decl::Link>::PATH,
                    from: <#from as ::aprumo::decl::Type>::PATH,
                    to: #to_meta,
                    to_type: #to_type,
                    kind: ::aprumo::catalog::LinkKind::#kind,
                    grants: &[#(#grant_names),*],
                    reshare: #reshare,
                    requires: &[#(#required),*],
                    owner_attr: #owner_attr,
                    structural: #structural,
                };
                const TO: ::core::option::Option<::aprumo::decl::TypeMeta> = #to_type_meta;
                fn decl() -> ::aprumo::catalog::LinkDecl {
                    ::aprumo::catalog::LinkDecl {
                        name: #link_name,
                        from: #from_name,
                        to: #to_end,
                        kind: ::aprumo::catalog::LinkKind::#kind,
                        grants: vec![#(#grant_names),*],
                        requires: vec![#(#requires),*],
                        cedar_attr: #cedar_attr,
                    }
                }
            }

            impl ::aprumo::handler::Subject for #name {
                type Object = #from;
                const SOURCE: ::aprumo::handler::KindSource = ::aprumo::handler::KindSource::Link;
            }

            impl ::aprumo::handler::LinkTo for #name {
                type To = #to_object;
            }

            const _: () = assert!(
                ::aprumo::decl::same_name(<#from as ::aprumo::decl::Type>::META.name, #from_name),
                concat!("Link `", #link_name, "`: write `from` by its declared name, not an alias")
            );
            #to_check
            #(#requirement_checks)*
        })
    })
}
