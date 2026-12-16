//! `define_read_model!`: a list of one type's Objects (plan-leitura L2).
//!
//! ```text
//! define_read_model! { accounts on Account, scope: read, group: listing,
//!   order: id_asc, callers: [Person], agents: never,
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
                "`define_read_model! { name on Type, scope: read, group: ..., order: id_asc, callers: [Person], agents: never, fields: [...], filters: [...], max_page: N, max_scan: N }`",
            ));
        }
        let on: Ident = input.parse()?;
        input.parse::<Token![,]>()?;
        let body = entries(input)?;
        let (mut group, mut fields, mut filters, mut max_page, mut max_scan) =
            (None, None, None, None, None);
        let (mut scope, mut order, mut callers, mut agents) = (None, None, None, None);
        for (key, value) in body {
            match key.to_string().as_str() {
                "group" => group = Some(syn::parse2::<Ident>(value)?),
                "fields" => fields = Some(ident_list(&value, "`fields: [attr, ...]`")?),
                "filters" => filters = Some(ident_list(&value, "`filters: [attr, ...]`")?),
                "max_page" => max_page = Some(syn::parse2::<LitInt>(value)?.base10_parse::<u32>()?),
                "max_scan" => max_scan = Some(syn::parse2::<LitInt>(value)?.base10_parse::<u32>()?),
                "scope" => scope = Some(parse_scope(&value)?),
                "order" => order = Some(parse_order(&value)?),
                "callers" => callers = Some(parse_callers(&value)?),
                "agents" => agents = Some(parse_agents(&value)?),
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "`{other}` is not a define_read_model! key (scope, group, order, callers, agents, fields, filters, max_page, max_scan)"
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
        let scope = scope.ok_or_else(|| missing("scope: read"))?;
        let order = order.ok_or_else(|| missing("order: id_asc | id_desc"))?;
        let callers = callers.ok_or_else(|| missing("callers: [Person, ...]"))?;
        let agents = agents.ok_or_else(|| missing("agents: allow | never"))?;
        if let Some(cursor) = filters.iter().find(|f| *f == "cursor") {
            return Err(syn::Error::new(
                cursor.span(),
                "`cursor` cannot be a filter: the query string's `cursor` is the page cursor",
            ));
        }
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
        let filter_count = filters.len();
        let too_many_filters = format!(
            "read model `{name}` declares {filter_count} filters: at most aprumo::decl::MAX_FILTERS"
        );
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
                    scope: #scope,
                    order: #order,
                    callers: &[#(#callers),*],
                    agents: #agents,
                };
            }

            const _: () = {
                assert!(::aprumo::decl::has_permission(#on_meta.permissions, "read"), #no_read);
                #(#field_checks)*
                #(#filter_checks)*
                assert!(::aprumo::decl::read_model_ceilings_ok(#max_page, #max_scan), #ceilings);
                assert!(
                    #filter_count <= ::aprumo::decl::MAX_FILTERS,
                    #too_many_filters
                );
            };
        })
    })
}

/// `scope: read` (the only scope before L3/L4: `owner(...)` and
/// `aggregate(...)` come later in the 0.2).
fn parse_scope(value: &TokenStream) -> syn::Result<TokenStream> {
    parse_with(value.clone(), |input: ParseStream<'_>| {
        let word: Ident = input.parse()?;
        let rest: TokenStream = input.parse()?;
        match word.to_string().as_str() {
            "read" if rest.is_empty() => Ok(quote!(::aprumo::decl::ReadScope::Read)),
            "owner" | "aggregate" => Err(syn::Error::new(
                word.span(),
                format!(
                    "`scope: {word}(...)` arrives in the 0.2 (L3 for owner, L4 for aggregate); today write `scope: read`"
                ),
            )),
            _ => Err(syn::Error::new(
                word.span(),
                "write `scope: read` (each row needs `<type>.read`)",
            )),
        }
    })
}

/// `order: id_asc` or `order: id_desc`.
fn parse_order(value: &TokenStream) -> syn::Result<TokenStream> {
    let word: Ident = syn::parse2(value.clone())?;
    match word.to_string().as_str() {
        "id_asc" => Ok(quote!(::aprumo::decl::ListOrder::IdAsc)),
        "id_desc" => Ok(quote!(::aprumo::decl::ListOrder::IdDesc)),
        _ => Err(syn::Error::new(
            word.span(),
            "write `order: id_asc` (oldest first) or `order: id_desc` (newest first)",
        )),
    }
}

/// `callers: [Person, Integration, Contact, System]` (agents: `agents:`).
fn parse_callers(value: &TokenStream) -> syn::Result<Vec<TokenStream>> {
    let kinds = ident_list(value, "`callers: [Person, ...]`")?;
    if kinds.is_empty() {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "`callers` names at least one kind",
        ));
    }
    kinds
        .iter()
        .map(|kind| match kind.to_string().as_str() {
            "Person" | "Integration" | "Contact" | "System" => {
                Ok(quote!(::aprumo::principal::PrincipalKind::#kind))
            }
            _ => Err(syn::Error::new(
                kind.span(),
                "callers are Person, Integration, Contact or System (`agents:` governs agents)",
            )),
        })
        .collect()
}

/// `agents: allow` (an agent acting for a person, within its delegation)
/// or `agents: never`.
fn parse_agents(value: &TokenStream) -> syn::Result<bool> {
    let word: Ident = syn::parse2(value.clone())?;
    match word.to_string().as_str() {
        "allow" => Ok(true),
        "never" => Ok(false),
        _ => Err(syn::Error::new(
            word.span(),
            "write `agents: allow` or `agents: never`",
        )),
    }
}
