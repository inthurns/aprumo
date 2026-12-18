//! `define_role!`: a default role every new root gets, made of permission
//! groups (design §4, §7).
//!
//! ```text
//! define_role! { teller: [accounts, payments] }
//! ```
//!
//! A group no Operation is in is a compile error, raised by `catalog!`.
//! The one group of the base a role may name is `aprumo.inbox_own` (one's
//! own inbox, plan 0.3 R3).

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::ParseStream;
use syn::{Ident, Token};

use crate::common::{group, parse_with};
use proc_macro2::Delimiter;
use syn::ext::IdentExt;
use syn::spanned::Spanned;

/// The base's group a role may name, as written.
const INBOX_OWN: (&str, &str) = ("aprumo", "inbox_own");

/// `[group, aprumo.inbox_own, ...]`: plain names, and the one dotted name
/// of the base.
fn groups_of(value: &TokenStream) -> syn::Result<Vec<String>> {
    let what = "`define_role! { name: [group, ...] }`";
    let inner = group(value, Delimiter::Bracket, what)?;
    parse_with(inner, |input| {
        let mut groups = Vec::new();
        while !input.is_empty() {
            let first = Ident::parse_any(input)?;
            if input.peek(Token![.]) {
                let dot = input.parse::<Token![.]>()?;
                let second = Ident::parse_any(input)?;
                if first != INBOX_OWN.0 || second != INBOX_OWN.1 {
                    return Err(syn::Error::new(
                        dot.span(),
                        format!(
                            "`{first}.{second}` is not a group a role can name: a group is a plain name, and the only group of the base a role names is `aprumo.inbox_own`"
                        ),
                    ));
                }
                groups.push(format!("{first}.{second}"));
            } else {
                groups.push(first.to_string());
            }
            if input.is_empty() {
                break;
            }
            input.parse::<Token![,]>()?;
        }
        Ok(groups)
    })
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    parse_with(input, |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        input.parse::<Token![:]>()?;
        let rest: TokenStream = input.parse()?;
        let groups = groups_of(&rest)?;
        if groups.is_empty() {
            return Err(syn::Error::new(
                name.span(),
                "a role includes at least one group",
            ));
        }
        let role = name.to_string();
        Ok(quote! {
            #[doc = concat!("Default role `", #role, "`, declared with `define_role!`.")]
            #[allow(non_camel_case_types)]
            pub struct #name;

            impl ::aprumo::decl::Role for #name {
                const META: ::aprumo::decl::RoleMeta = ::aprumo::decl::RoleMeta {
                    name: #role,
                    groups: &[#(#groups),*],
                };
                fn decl() -> ::aprumo::catalog::RoleDecl {
                    ::aprumo::catalog::RoleDecl { name: #role, groups: vec![#(#groups),*] }
                }
            }
        })
    })
}
