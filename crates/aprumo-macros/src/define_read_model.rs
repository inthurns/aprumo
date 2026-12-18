//! `define_read_model!`: a list of one type's Objects.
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
// Refs: plan-leitura L2.

use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::ParseStream;
use syn::{Ident, LitInt, Token};

use proc_macro2::Delimiter;

use crate::common::{duration_secs, entries, group, ident_list, parse_with};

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
        let mut own_group: Option<Ident> = None;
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
                "own_group" => own_group = Some(syn::parse2::<Ident>(value)?),
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "`{other}` is not a define_read_model! key (scope, own_group, group, order, callers, agents, fields, filters, max_page, max_scan)"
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
        if let Some(Scope::Aggregate(aggregate)) = scope {
            let extra = [
                ("fields", fields.is_some()),
                ("filters", filters.is_some()),
                ("max_page", max_page.is_some()),
                ("max_scan", max_scan.is_some()),
                ("own_group", own_group.is_some()),
            ];
            if let Some((key, _)) = extra.iter().find(|(_, set)| *set) {
                return Err(syn::Error::new(
                    name.span(),
                    format!(
                        "`{key}` does not exist in `scope: aggregate(...)`: an aggregate answers groups, never rows (its ceilings are `max_groups` and `max_rows`)"
                    ),
                ));
            }
            let order = order.ok_or_else(|| missing("order: dims"))?;
            if order.to_string() != quote!(::aprumo::decl::ListOrder::Dims).to_string() {
                return Err(syn::Error::new(
                    name.span(),
                    "`scope: aggregate(...)` takes `order: dims` only (its groups go by their dimensions)",
                ));
            }
            let callers = callers.ok_or_else(|| missing("callers: [Person]"))?;
            let agents = agents.ok_or_else(|| missing("agents: allow | never"))?;
            let person = quote!(::aprumo::principal::PrincipalKind::Person).to_string();
            if callers.iter().any(|c| c.to_string() != person) {
                return Err(syn::Error::new(
                    name.span(),
                    "an aggregate is called by a Person only (`callers: [Person]`; agents by `agents:`): a Contact, an Integration or the System has no person to leave out of the count",
                ));
            }
            return Ok(expand_aggregate(
                &name, &on, &group, &aggregate, &callers, agents,
            ));
        }
        if matches!(order, Some(ref o) if o.to_string() == quote!(::aprumo::decl::ListOrder::Dims).to_string())
        {
            return Err(syn::Error::new(
                name.span(),
                "`order: dims` belongs to `scope: aggregate(...)`; a list takes `id_asc` or `id_desc`",
            ));
        }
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
        // In `scope: owner` a row shows without `<type>.read`, only its
        // `fields`: a filter on anything else would tell that attribute.
        if let Scope::Owner(_) = scope
            && let Some(hidden) = filters.iter().find(|f| !fields.contains(f))
        {
            return Err(syn::Error::new(
                hidden.span(),
                format!(
                    "filter `{hidden}` is not in `fields`: in `scope: owner` a row shows only its fields (no `read`), and a filter on another attribute would tell its value"
                ),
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
        // The scope: `read` needs the type's `read`; `owner(<Link>)` needs
        // `own_group` (a group of its own) and an owner Link from the type
        // to a Person, and replaces `read`.
        let (scope_meta, scope_checks) = match (&scope, &own_group) {
            (Scope::Read, None) => (
                quote!(::aprumo::decl::ReadScope::Read),
                quote!(assert!(::aprumo::decl::has_permission(#on_meta.permissions, "read"), #no_read);),
            ),
            (Scope::Read, Some(extra)) => {
                return Err(syn::Error::new(
                    extra.span(),
                    "`own_group` belongs to `scope: owner(<Link>)` only",
                ));
            }
            (Scope::Owner(_), None) => {
                return Err(missing("own_group: <group> (who sees the rows they own)"));
            }
            (Scope::Aggregate(_), _) => {
                return Err(syn::Error::new(name.span(), "unreachable: aggregate"));
            }
            (Scope::Owner(link), Some(own)) => {
                if *own == group {
                    return Err(syn::Error::new(
                        own.span(),
                        "`own_group` and `group` differ: the owner's group and the manager's",
                    ));
                }
                let own_text = own.to_string();
                let view_own = format!("{name_text}.view_own");
                let link_meta = quote!(<#link as ::aprumo::decl::Link>::META);
                let not_owner = format!(
                    "read model `{name_text}`: `{link}` is not a `cedar_attr: owner(...)` Link from `{on}` to Person"
                );
                (
                    quote!(::aprumo::decl::ReadScope::Owner {
                        link: #link_meta.name,
                        owner_attr: ::aprumo::decl::owner_attr_of(&#link_meta),
                        own_group: #own_text,
                        view_own: #view_own,
                    }),
                    quote!(assert!(
                        ::aprumo::decl::owner_link_of(&#link_meta, <#on as ::aprumo::decl::Type>::PATH),
                        #not_owner
                    );),
                )
            }
        };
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
                    scope: #scope_meta,
                    order: #order,
                    callers: &[#(#callers),*],
                    agents: #agents,
                };
            }

            const _: () = {
                #scope_checks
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

/// The scope as written.
enum Scope {
    /// `scope: read`.
    Read,
    /// `scope: owner(<Link>)`.
    Owner(Ident),
    /// `scope: aggregate(...)`.
    Aggregate(Box<Aggregate>),
}

/// `scope: aggregate(...)` as written (every key required).
struct Aggregate {
    subject: Ident,
    scope_type: Ident,
    dims: Vec<Dim>,
    combos: Vec<Vec<String>>,
    measures: Vec<Measure>,
    k: u32,
    /// `None`: `dominance: accepted`.
    dominance: Option<u8>,
    grace_secs: u64,
    differencing: bool,
    max_groups: u32,
    max_rows: u32,
}

/// A dimension as written.
enum Dim {
    Attr(Ident),
    /// `created(day|month|year)`.
    Created(Ident),
}

impl Dim {
    fn name(&self) -> String {
        match self {
            Self::Attr(a) => a.to_string(),
            Self::Created(g) => format!("created({g})"),
        }
    }
}

/// A measure as written.
enum Measure {
    Count,
    Sum(Ident),
}

/// Parses the inside of `aggregate(...)`.
fn parse_aggregate(word: &Ident, args: TokenStream) -> syn::Result<Aggregate> {
    let body = parse_with(args, entries)?;
    let (mut subject, mut scope_type, mut dims, mut combos, mut measures) =
        (None, None, None, None, None);
    let (mut k, mut dominance, mut grace, mut differencing, mut max_groups, mut max_rows) =
        (None, None, None, None, None, None);
    for (key, value) in body {
        match key.to_string().as_str() {
            "subject" => subject = Some(syn::parse2::<Ident>(value)?),
            "scope_type" => scope_type = Some(syn::parse2::<Ident>(value)?),
            "dims" => dims = Some(parse_dims(&value)?),
            "combos" => combos = Some(parse_combos(&value)?),
            "measures" => measures = Some(parse_measures(&value)?),
            "k" => k = Some(syn::parse2::<LitInt>(value)?.base10_parse::<u32>()?),
            "dominance" => dominance = Some(parse_dominance(&value)?),
            "grace" => grace = Some(duration_secs(&value)?),
            "differencing" => {
                let word: Ident = syn::parse2(value)?;
                if word != "accepted" {
                    return Err(syn::Error::new(
                        word.span(),
                        "write `differencing: accepted` (or leave it out with a single combo)",
                    ));
                }
                differencing = Some(true);
            }
            "max_groups" => max_groups = Some(syn::parse2::<LitInt>(value)?.base10_parse::<u32>()?),
            "max_rows" => max_rows = Some(syn::parse2::<LitInt>(value)?.base10_parse::<u32>()?),
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not a key of `aggregate(...)` (subject, scope_type, dims, combos, measures, k, dominance, grace, differencing, max_groups, max_rows)"
                    ),
                ));
            }
        }
    }
    let missing = |what: &str| {
        syn::Error::new(
            word.span(),
            format!("`aggregate(...)` needs `{what}`: nothing is implicit"),
        )
    };
    let aggregate = Aggregate {
        subject: subject.ok_or_else(|| missing("subject: <owner Link>"))?,
        scope_type: scope_type.ok_or_else(|| missing("scope_type: <Type>"))?,
        dims: dims.ok_or_else(|| missing("dims: [...]"))?,
        combos: combos.ok_or_else(|| missing("combos: [[...], ...]"))?,
        measures: measures.ok_or_else(|| missing("measures: [count, ...]"))?,
        k: k.ok_or_else(|| missing("k: N (distinct subjects per group, at least 5)"))?,
        dominance: dominance.ok_or_else(|| missing("dominance: <50..=100> | accepted"))?,
        grace_secs: grace.ok_or_else(|| missing("grace: <duration>"))?,
        differencing: differencing.unwrap_or(false),
        max_groups: max_groups.ok_or_else(|| missing("max_groups: N"))?,
        max_rows: max_rows.ok_or_else(|| missing("max_rows: N"))?,
    };
    check_aggregate(word, &aggregate)?;
    Ok(aggregate)
}

/// What one aggregate can tell from its own text.
fn check_aggregate(word: &Ident, a: &Aggregate) -> syn::Result<()> {
    let error = |message: String| Err(syn::Error::new(word.span(), message));
    let names: Vec<String> = a.dims.iter().map(Dim::name).collect();
    if names.is_empty() {
        return error("`dims` names at least one dimension".to_owned());
    }
    if let Some(twice) = names
        .iter()
        .enumerate()
        .find(|(i, n)| names[..*i].contains(n))
    {
        return error(format!("dimension `{}` is listed twice", twice.1));
    }
    if a.combos.is_empty() {
        return error(
            "`combos` lists at least one combination (`[]` is the grand total)".to_owned(),
        );
    }
    for (i, combo) in a.combos.iter().enumerate() {
        if let Some(unknown) = combo.iter().find(|d| !names.contains(d)) {
            return error(format!(
                "combo `[{}]`: `{unknown}` is not in `dims`",
                combo.join(", ")
            ));
        }
        if let Some(twice) = combo
            .iter()
            .enumerate()
            .find(|(j, d)| combo[..*j].contains(d))
        {
            return error(format!(
                "combo `[{}]` repeats `{}`",
                combo.join(", "),
                twice.1
            ));
        }
        let same = |other: &Vec<String>| {
            other.len() == combo.len() && other.iter().all(|d| combo.contains(d))
        };
        if a.combos[..i].iter().any(same) {
            return error(format!("combo `[{}]` is listed twice", combo.join(", ")));
        }
    }
    if a.combos.len() > 1 && !a.differencing {
        return error(format!(
            "{} combos answer overlapping groups: subtracting one from another can reveal a group that `k` hides. Write `differencing: accepted` to accept that residue, or keep one combo",
            a.combos.len()
        ));
    }
    if a.measures.is_empty() {
        return error("`measures` lists at least one measure (`count`)".to_owned());
    }
    Ok(())
}

fn parse_dims(value: &TokenStream) -> syn::Result<Vec<Dim>> {
    let inner = group(
        value,
        Delimiter::Bracket,
        "`dims: [attr, created(month), ...]`",
    )?;
    parse_with(inner, |input: ParseStream<'_>| {
        let mut dims = Vec::new();
        while !input.is_empty() {
            let word: Ident = input.parse()?;
            if word == "created" && input.peek(syn::token::Paren) {
                let args;
                syn::parenthesized!(args in input);
                let granularity: Ident = args.parse()?;
                if !matches!(granularity.to_string().as_str(), "day" | "month" | "year") {
                    return Err(syn::Error::new(
                        granularity.span(),
                        "write `created(day)`, `created(month)` or `created(year)`",
                    ));
                }
                dims.push(Dim::Created(granularity));
            } else {
                dims.push(Dim::Attr(word));
            }
            if input.is_empty() {
                break;
            }
            input.parse::<Token![,]>()?;
        }
        Ok(dims)
    })
}

fn parse_combos(value: &TokenStream) -> syn::Result<Vec<Vec<String>>> {
    let inner = group(value, Delimiter::Bracket, "`combos: [[dim, ...], ...]`")?;
    parse_with(inner, |input: ParseStream<'_>| {
        let mut combos = Vec::new();
        while !input.is_empty() {
            let content;
            syn::bracketed!(content in input);
            let tokens: TokenStream = content.parse()?;
            let dims = parse_dims(&quote!([#tokens]))?;
            combos.push(dims.iter().map(Dim::name).collect());
            if input.is_empty() {
                break;
            }
            input.parse::<Token![,]>()?;
        }
        Ok(combos)
    })
}

fn parse_measures(value: &TokenStream) -> syn::Result<Vec<Measure>> {
    let inner = group(
        value,
        Delimiter::Bracket,
        "`measures: [count, sum(attr), ...]`",
    )?;
    parse_with(inner, |input: ParseStream<'_>| {
        let mut measures = Vec::new();
        while !input.is_empty() {
            let word: Ident = input.parse()?;
            match word.to_string().as_str() {
                "count" => measures.push(Measure::Count),
                "sum" => {
                    let args;
                    syn::parenthesized!(args in input);
                    measures.push(Measure::Sum(args.parse()?));
                }
                _ => {
                    return Err(syn::Error::new(
                        word.span(),
                        "a measure is `count` or `sum(attr)`",
                    ));
                }
            }
            if input.is_empty() {
                break;
            }
            input.parse::<Token![,]>()?;
        }
        Ok(measures)
    })
}

/// `dominance: 80` (percent) or `dominance: accepted`.
fn parse_dominance(value: &TokenStream) -> syn::Result<Option<u8>> {
    if let Ok(word) = syn::parse2::<Ident>(value.clone()) {
        if word == "accepted" {
            return Ok(None);
        }
        return Err(syn::Error::new(
            word.span(),
            "write `dominance: <percent>` (50 to 100) or `dominance: accepted`",
        ));
    }
    let lit: LitInt = syn::parse2(value.clone())?;
    Ok(Some(lit.base10_parse::<u8>()?))
}

/// The expansion of a read model `scope: aggregate(...)`.
fn expand_aggregate(
    name: &Ident,
    on: &Ident,
    group: &Ident,
    a: &Aggregate,
    callers: &[TokenStream],
    agents: bool,
) -> TokenStream {
    let name_text = name.to_string();
    let group_text = group.to_string();
    let view = format!("{name_text}.view");
    let on_meta = quote!(<#on as ::aprumo::decl::Type>::META);
    let subject = &a.subject;
    let subject_meta = quote!(<#subject as ::aprumo::decl::Link>::META);
    let scope_type = &a.scope_type;
    let dims = a.dims.iter().map(|d| match d {
        Dim::Attr(attr) => {
            let text = attr.to_string();
            quote!(::aprumo::decl::AggDim::Attr(#text))
        }
        Dim::Created(g) => {
            let variant = match g.to_string().as_str() {
                "day" => quote!(Day),
                "month" => quote!(Month),
                _ => quote!(Year),
            };
            quote!(::aprumo::decl::AggDim::Created(::aprumo::decl::Granularity::#variant))
        }
    });
    let combos = a.combos.iter().map(|combo| quote!(&[#(#combo),*]));
    let measures = a.measures.iter().map(|m| match m {
        Measure::Count => quote!(::aprumo::decl::AggMeasure::Count),
        Measure::Sum(attr) => {
            let text = attr.to_string();
            quote!(::aprumo::decl::AggMeasure::Sum(#text))
        }
    });
    let dominance = match a.dominance {
        Some(p) => quote!(::aprumo::decl::Dominance::Percent(#p)),
        None => quote!(::aprumo::decl::Dominance::Accepted),
    };
    let (k, grace, differencing, max_groups, max_rows) =
        (a.k, a.grace_secs, a.differencing, a.max_groups, a.max_rows);
    let not_owner = format!(
        "read model `{name_text}`: subject `{subject}` is not a `cedar_attr: owner(...)` Link from `{on}` to Person"
    );
    let dim_checks = a.dims.iter().filter_map(|d| match d {
        Dim::Attr(attr) => {
            let text = attr.to_string();
            let message = format!(
                "read model `{name_text}`: dimension `{text}` must be an attribute of `{on}` of type Text, Bool or Int, in no `unique` and not `lookup` (never money or quantity)"
            );
            Some(quote!(assert!(::aprumo::decl::attr_dimension_ok(&#on_meta, #text), #message);))
        }
        Dim::Created(_) => None,
    });
    let sum_checks = a.measures.iter().filter_map(|m| match m {
        Measure::Sum(attr) => {
            let text = attr.to_string();
            let message = format!(
                "read model `{name_text}`: `sum({text})` needs an attribute of `{on}` of type Money (fixed currency), Qty or Int"
            );
            Some(quote!(assert!(::aprumo::decl::attr_summable(&#on_meta, #text), #message);))
        }
        Measure::Count => None,
    });
    let meta_name = quote::format_ident!("__APRUMO_AGGREGATE_{}", name_text.to_uppercase());
    let bound_checks = [
        ("K", "`k` is at least MIN_K (5): fewer distinct subjects single people out"),
        ("Dominance", "`dominance` is a percent from MIN_DOMINANCE (50) to MAX_DOMINANCE (100), or `accepted`"),
        ("Grace", "`grace` is from MIN_GRACE_SECS (1d) to MAX_GRACE_SECS (365d)"),
        ("MaxGroups", "`max_groups` is from 1 to MAX_GROUPS_CEILING (1000)"),
        ("MaxRows", "`max_rows` is from 1 to MAX_AGG_ROWS_CEILING (50000)"),
    ]
    .into_iter()
    .map(|(bound, why)| {
        let bound = quote::format_ident!("{bound}");
        let message = format!("read model `{name_text}`: {why}");
        quote!(assert!(
            !matches!(::aprumo::decl::aggregate_bound_broken(&#meta_name), Some(::aprumo::decl::AggregateBound::#bound)),
            #message
        );)
    });
    quote! {
        #[doc = concat!("Read model `", #name_text, "` (an aggregate), declared with `define_read_model!`.")]
        #[allow(non_camel_case_types)]
        pub struct #name;

        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        pub const #meta_name: ::aprumo::decl::AggregateMeta = ::aprumo::decl::AggregateMeta {
            subject: #subject_meta.name,
            subject_attr: ::aprumo::decl::owner_attr_of(&#subject_meta),
            scope_type: <#scope_type as ::aprumo::decl::Type>::META.name,
            scope_type_path: <#scope_type as ::aprumo::decl::Type>::PATH,
            dims: &[#(#dims),*],
            combos: &[#(#combos),*],
            measures: &[#(#measures),*],
            k: #k,
            dominance: #dominance,
            grace_secs: #grace,
            differencing: #differencing,
            max_groups: #max_groups,
            max_rows: #max_rows,
        };

        impl ::aprumo::decl::ReadModel for #name {
            const META: ::aprumo::decl::ReadModelMeta = ::aprumo::decl::ReadModelMeta {
                name: #name_text,
                on: #on_meta.name,
                on_path: <#on as ::aprumo::decl::Type>::PATH,
                group: #group_text,
                view: #view,
                fields: &[],
                filters: &[],
                max_page: 0,
                max_scan: 0,
                scope: ::aprumo::decl::ReadScope::Aggregate(&#meta_name),
                order: ::aprumo::decl::ListOrder::Dims,
                callers: &[#(#callers),*],
                agents: #agents,
            };
        }

        const _: () = {
            assert!(
                ::aprumo::decl::owner_link_of(&#subject_meta, <#on as ::aprumo::decl::Type>::PATH),
                #not_owner
            );
            #(#dim_checks)*
            #(#sum_checks)*
            #(#bound_checks)*
        };
    }
}

/// `scope: read`, `scope: owner(<Link>)` or `scope: aggregate(...)`.
fn parse_scope(value: &TokenStream) -> syn::Result<Scope> {
    parse_with(value.clone(), |input: ParseStream<'_>| {
        let word: Ident = input.parse()?;
        match word.to_string().as_str() {
            "read" if input.is_empty() => Ok(Scope::Read),
            "owner" => {
                let args;
                syn::parenthesized!(args in input);
                let link: Ident = args.parse()?;
                if !args.is_empty() || !input.is_empty() {
                    return Err(syn::Error::new(
                        word.span(),
                        "write `scope: owner(<Link>)`, the Rust name of the owner Link",
                    ));
                }
                Ok(Scope::Owner(link))
            }
            "aggregate" => {
                let args;
                syn::parenthesized!(args in input);
                let args: TokenStream = args.parse()?;
                if !input.is_empty() {
                    return Err(syn::Error::new(
                        word.span(),
                        "write `scope: aggregate(...)`",
                    ));
                }
                Ok(Scope::Aggregate(Box::new(parse_aggregate(&word, args)?)))
            }
            _ => Err(syn::Error::new(
                word.span(),
                "write `scope: read` (each row needs `<type>.read`), `scope: owner(<Link>)` or `scope: aggregate(...)`",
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
        "dims" => Ok(quote!(::aprumo::decl::ListOrder::Dims)),
        _ => Err(syn::Error::new(
            word.span(),
            "write `order: id_asc` (oldest first), `order: id_desc` (newest first) or, for an aggregate, `order: dims`",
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
