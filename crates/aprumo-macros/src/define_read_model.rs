//! `define_read_model!`: a list of one type's Objects (plan-leitura L2).
//!
//! ```text
//! define_read_model! { accounts on Account, group: listing,
//!   fields: [number, balance], filters: [number], max_page: 50, max_scan: 500 }
//! ```
//!
//! Calling it needs `<name>.view` (in `group`, by a role, a grant or a root
//! policy); each row needs `<type>.read`. Every key is required: nothing is
//! implicit.

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::ParseStream;
use syn::{Ident, LitInt, Token};

use crate::common::{entries, ident_list, parse_with};

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    parse_with(input, |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        let on_kw: Ident = input.parse()?;
        if on_kw != "on" {
            return Err(syn::Error::new(
                on_kw.span(),
                "`define_read_model! { name on Type, group: ..., fields: [...], filters: [...], max_page: N, max_scan: N }`",
            ));
        }
        let on: Ident = input.parse()?;
        input.parse::<Token![,]>()?;
        let body = entries(input)?;
        let (mut group, mut fields, mut filters, mut max_page, mut max_scan) =
            (None, None, None, None, None);
        for (key, value) in body {
            match key.to_string().as_str() {
                "group" => group = Some(syn::parse2::<Ident>(value)?),
                "fields" => fields = Some(ident_list(&value, "`fields: [attr, ...]`")?),
                "filters" => filters = Some(ident_list(&value, "`filters: [attr, ...]`")?),
                "max_page" => max_page = Some(syn::parse2::<LitInt>(value)?.base10_parse::<u32>()?),
                "max_scan" => max_scan = Some(syn::parse2::<LitInt>(value)?.base10_parse::<u32>()?),
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "`{other}` is not a define_read_model! key (group, fields, filters, max_page, max_scan)"
                        ),
                    ));
                }
            }
        }
        let missing = |what: &str| {
            syn::Error::new(
                name.span(),
                format!("define_read_model! needs `{what}`: nothing is implicit"),
            )
        };
        let group = group.ok_or_else(|| missing("group: <group>"))?;
        let fields = fields.ok_or_else(|| missing("fields: [attr, ...]"))?;
        let filters = filters.ok_or_else(|| missing("filters: [attr, ...] (or [])"))?;
        let max_page = max_page.ok_or_else(|| missing("max_page: N"))?;
        let max_scan = max_scan.ok_or_else(|| missing("max_scan: N"))?;
        if fields.is_empty() {
            return Err(syn::Error::new(
                name.span(),
                "a read model shows at least one field",
            ));
        }

        let name_text = name.to_string();
        let group_text = group.to_string();
        let view = format!("{name_text}.view");
        let field_names: Vec<String> = fields.iter().map(ToString::to_string).collect();
        let filter_names: Vec<String> = filters.iter().map(ToString::to_string).collect();
        let on_meta = quote!(<#on as ::aprumo::decl::Type>::META);
        let no_read = format!(
            "read model `{name_text}`: `{on}` declares no `read` permission (every row passes `<type>.read`)"
        );
        let field_checks = field_names.iter().map(|f| {
            let message = format!("read model `{name_text}`: `{on}` has no attribute `{f}`");
            quote!(assert!(::aprumo::decl::type_has_attr(&#on_meta, #f), #message);)
        });
        let filter_checks = filter_names.iter().map(|f| {
            let message = format!(
                "read model `{name_text}`: filter `{f}` must be an attribute of `{on}` of type Text, Bool, Int or Qty"
            );
            quote!(assert!(::aprumo::decl::attr_filterable(&#on_meta, #f), #message);)
        });
        let ceilings = format!(
            "read model `{name_text}`: 1 <= max_page <= MAX_PAGE_CEILING and max_page <= max_scan <= MAX_SCAN_CEILING"
        );
        Ok(quote! {
            #[doc = concat!("Read model `", #name_text, "`, declared with `define_read_model!`.")]
            #[allow(non_camel_case_types)]
            pub struct #name;

            impl ::aprumo::decl::ReadModel for #name {
                const META: ::aprumo::decl::ReadModelMeta = ::aprumo::decl::ReadModelMeta {
                    name: #name_text,
                    on: #on_meta.name,
                    on_path: <#on as ::aprumo::decl::Type>::PATH,
                    group: #group_text,
                    view: #view,
                    fields: &[#(#field_names),*],
                    filters: &[#(#filter_names),*],
                    max_page: #max_page,
                    max_scan: #max_scan,
                };
            }

            const _: () = {
                assert!(::aprumo::decl::has_permission(#on_meta.permissions, "read"), #no_read);
                #(#field_checks)*
                #(#filter_checks)*
                assert!(::aprumo::decl::read_model_ceilings_ok(#max_page, #max_scan), #ceilings);
            };
        })
    })
}
