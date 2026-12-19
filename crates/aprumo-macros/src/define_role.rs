//! `define_role!`: a default role every new root gets, made of permission
//! groups (design §4, §7).
//!
//! ```text
//! define_role! { teller: [accounts, payments] }
//! ```
//!
//! A group no Operation is in is a compile error, raised by `catalog!`.
//! The groups of the base a role may name are `aprumo.inbox_own` (one's
//! own inbox) and `aprumo.confirmations_own` (confirming what one's agents
//! propose).

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::ParseStream;
use syn::{Ident, Token};

use crate::common::{group, parse_with};
use proc_macro2::Delimiter;
use syn::ext::IdentExt;

/// The base's groups a role may name, as written.
const BASE_GROUPS: [(&str, &str); 2] = [("aprumo", "inbox_own"), ("aprumo", "confirmations_own")];

/// `[group, aprumo.inbox_own, ...]`: plain names, and the dotted names of
/// the base.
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
                let base = BASE_GROUPS.iter().any(|(a, b)| first == a && second == b);
                if !base {
                    return Err(syn::Error::new_spanned(
                        quote::quote!(#first #dot #second),
                        format!(
                            "`{first}.{second}` is not a group a role can name: a group is a plain name, and the only groups of the base a role names are `aprumo.inbox_own` and `aprumo.confirmations_own`"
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
