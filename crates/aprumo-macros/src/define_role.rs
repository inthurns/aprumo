//! `define_role!`: a default role every new root gets, made of permission
//! groups (design §4, §7).
//!
//! ```text
//! define_role! { teller: [accounts, payments] }
//! ```
//!
//! A group no Operation is in is a compile error, raised by `catalog!`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::ParseStream;
use syn::{Ident, Token};

use crate::common::{ident_list, parse_with};

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    parse_with(input, |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        input.parse::<Token![:]>()?;
        let rest: TokenStream = input.parse()?;
        let groups = ident_list(&rest, "`define_role! { name: [group, ...] }`")?;
        if groups.is_empty() {
            return Err(syn::Error::new(
                name.span(),
                "a role includes at least one group",
            ));
        }
        let role = name.to_string();
        let groups: Vec<String> = groups.iter().map(ToString::to_string).collect();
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
