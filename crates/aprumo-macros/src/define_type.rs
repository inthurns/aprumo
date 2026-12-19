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
    /// `display`: a confirmation shows it when the Object is shown without
    /// `read`.
    display: bool,
    lookup: bool,
    /// `init <value>`, as an `::aprumo::decl::Init` expression.
    init: Option<TokenStream>,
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
    let mut permissions: Vec<(Ident, Ident)> = Vec::new();
    let mut reservation_ttl = None;
    let mut expose_read = false;
    for (key, value) in body {
        match key.to_string().as_str() {
            "attrs" => attrs = parse_attrs(&value)?,
            "invariants" => invariants = parse_invariants(&value)?,
            "actions" => (actions, reservation_ttl) = parse_actions(&value)?,
            "ops" => ops = ident_list(&value, "`ops: [name, ...]`")?,
            "parent" => parent = Some(syn::parse2::<Ident>(value)?),
            "constraints" => uniques = parse_constraints(&value)?,
            "interaction" => interactions = parse_interaction(&value)?,
            "expose" => expose_read = parse_expose_read(&value)?,
            "permissions" => {
                let inner = group(
                    &value,
                    Delimiter::Brace,
                    "`permissions: { read: group, ... }`",
                )?;
                for (permission, group_name) in parse_with(inner, entries)? {
                    permissions.push((permission, syn::parse2(group_name)?));
                }
            }
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not supported in define_type! yet (attrs, invariants, actions, ops, parent, constraints, interaction, permissions, expose)"
                    ),
                ));
            }
        }
    }

    // `expose: http(read)` is opt-in and needs a declared `read`.
    let read_route = if expose_read {
        if !permissions.iter().any(|(p, _)| p == "read") {
            return Err(syn::Error::new(
                name.span(),
                "`expose: http(read)` needs `permissions: { read: <group> }`: reading is authorized by it",
            ));
        }
        let route = format!("/{}/{{id}}", snake(&name.to_string()));
        quote!(Some(#route))
    } else {
        quote!(None)
    };

    // The view has `id()` and `with_authors()` of its own.
    if let Some(clash) = attrs
        .iter()
        .find(|a| a.name == "with_authors" || a.name == "id")
    {
        return Err(syn::Error::new(
            clash.name.span(),
            format!(
                "attribute `{}` would clash with the view's own `{}()`; rename it",
                clash.name, clash.name
            ),
        ));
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
        // Only an Operation that declares `writes_access` sets an `access`
        // attribute (plan 0.4, RV4-1).
        if a.access {
            return Err(syn::Error::new(
                action.name.span(),
                format!(
                    "action `{}` changes `{}`, an `access` attribute: actions never write `access`. Write it in an Operation that declares `writes_access: [{}]`",
                    action.name, a.name, a.name
                ),
            ));
        }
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
    // Permissions: read, reference, create and the actions, each once.
    for (i, (permission, _)) in permissions.iter().enumerate() {
        let known = ["read", "reference", "create"].contains(&permission.to_string().as_str())
            || actions.iter().any(|a| a.name == *permission);
        if !known {
            return Err(syn::Error::new(
                permission.span(),
                format!(
                    "unknown permission `{permission}` (read, reference, create, or an action of this type)"
                ),
            ));
        }
        if permissions[..i].iter().any(|(p, _)| p == permission) {
            return Err(syn::Error::new(
                permission.span(),
                format!("permission `{permission}` is written twice"),
            ));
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
        let (access, display, lookup) = (a.access, a.display, a.lookup);
        let init = match &a.init {
            Some(init) => quote!(Some(#init)),
            None => quote!(None),
        };
        quote!(::aprumo::decl::AttrMeta { name: #attr, ty: #ty, access: #access, display: #display, lookup: #lookup, init: #init })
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
    let parent_type_meta = match &parent {
        Some(p) => quote!(Some(<#p as ::aprumo::decl::Type>::META)),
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
        let (arg, delta) = if a.money {
            (quote!(::aprumo::money::MoneyDelta), quote!(Money))
        } else {
            (quote!(::aprumo::money::QtyDelta), quote!(Qty))
        };
        quote! {
            impl ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#short) }> for #name {
                const WRITE: ::aprumo::decl::WriteMeta = ::aprumo::decl::WriteMeta {
                    name: #full, is_action: true, can_violate: #can_violate, reveals: #reveals, sensitive: false,
                };
                const OPERATION: ::core::option::Option<::aprumo::decl::OperationMeta> = None;
                const RUNNABLE: ::core::option::Option<&'static ::aprumo::run::Runnable> = None;
                type Arg = #arg;
                fn effect(object: u128, arg: Self::Arg, source: ::aprumo::provenance::Source) -> ::core::result::Result<::aprumo::run::Effect, ::aprumo::run::ApplyError> {
                    Ok(::aprumo::run::Effect::Action {
                        object,
                        action: #short,
                        delta: ::aprumo::run::Delta::#delta(arg),
                        source,
                    })
                }
                fn as_delta(arg: &Self::Arg) -> ::core::option::Option<::aprumo::run::Delta> {
                    Some(::aprumo::run::Delta::#delta(*arg))
                }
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

    let permission_names: Vec<String> = permissions.iter().map(|(p, _)| p.to_string()).collect();
    let permission_groups: Vec<String> = permissions.iter().map(|(_, g)| g.to_string()).collect();
    let permission_full: Vec<String> = permissions
        .iter()
        .map(|(p, _)| format!("{module}.{p}"))
        .collect();

    // A read-only view with one getter per attribute (`read` hands it out).
    let view = format_ident!("{}Read", name);
    let getters = attrs.iter().map(|a| {
        let getter = &a.name;
        let attr = a.name.to_string();
        let (ty, pattern, value) = match a.ty {
            AttrType::Text => (
                quote!(&'a str),
                quote!(::aprumo::run::Value::Text(v)),
                quote!(v.as_str()),
            ),
            AttrType::Bool => (
                quote!(bool),
                quote!(::aprumo::run::Value::Bool(v)),
                quote!(*v),
            ),
            AttrType::Int => (
                quote!(i64),
                quote!(::aprumo::run::Value::Int(v)),
                quote!(*v),
            ),
            AttrType::Money(_) => (
                quote!(::aprumo::money::Money),
                quote!(::aprumo::run::Value::Money(v)),
                quote!(*v),
            ),
            AttrType::Qty => (
                quote!(::aprumo::money::Qty),
                quote!(::aprumo::run::Value::Qty(v)),
                quote!(*v),
            ),
        };
        quote! {
            #[doc = concat!("`", #attr, "`, if stored.")]
            pub fn #getter(&self) -> ::core::option::Option<#ty> {
                match self.0.attrs.get(#attr) {
                    Some(#pattern) => Some(#value),
                    _ => None,
                }
            }
        }
    });

    // The same getters, each value with its authors (`Authored<T>`), built
    // by the base from the Object as loaded.
    let authored_view = format_ident!("{}Authored", name);
    let authored_getters = attrs.iter().map(|a| {
        let getter = &a.name;
        let attr = a.name.to_string();
        let ty = match a.ty {
            AttrType::Text => quote!(::std::string::String),
            AttrType::Bool => quote!(bool),
            AttrType::Int => quote!(i64),
            AttrType::Money(_) => quote!(::aprumo::money::Money),
            AttrType::Qty => quote!(::aprumo::money::Qty),
        };
        quote! {
            #[doc = concat!("`", #attr, "`, if stored, with its authors: a setter given it records them.")]
            pub fn #getter(&self) -> ::core::option::Option<::aprumo::provenance::Authored<#ty>> {
                self.0.authored::<#ty>(#attr)
            }
        }
    });

    // Typed setters for `self` (an Operation on this type writes its own
    // attributes only through them).
    let setter = format_ident!("{}Set", name);
    let hidden = format_ident!("__aprumo_setters_{}", snake(&name.to_string()));
    let setters = attrs.iter().map(|a| {
        let method = format_ident!("set_{}", a.name);
        let attr = a.name.to_string();
        let (ty, value) = match a.ty {
            AttrType::Text => (
                quote!(::std::string::String),
                quote!(::aprumo::run::Value::Text(value)),
            ),
            AttrType::Bool => (quote!(bool), quote!(::aprumo::run::Value::Bool(value))),
            AttrType::Int => (quote!(i64), quote!(::aprumo::run::Value::Int(value))),
            AttrType::Money(_) => (
                quote!(::aprumo::money::Money),
                quote!(::aprumo::run::Value::Money(value)),
            ),
            AttrType::Qty => (
                quote!(::aprumo::money::Qty),
                quote!(::aprumo::run::Value::Qty(value)),
            ),
        };
        // The setter of an `access` attribute exists only for an
        // Operation that declares it in `writes_access` (plan 0.4, RV4-1).
        let bound = if a.access {
            let writes = format_ident!("{}_{}_writes", name, a.name);
            quote!(where Op: access::#writes)
        } else {
            TokenStream::new()
        };
        quote! {
            #[doc = concat!("Sets `", #attr, "` of `self`: to a value (derived: its authors are the caller's and those of everything the Operation read), an input field (`input.x`, the caller's) or a value read with its authors (`view().with_authors()`, theirs).")]
            pub fn #method(&self, value: impl ::aprumo::provenance::Given<#ty>) #bound {
                let (value, source) = ::aprumo::provenance::Given::given(value);
                ::aprumo::run::set(&<#name as ::aprumo::decl::Type>::META, self.0, #attr, #value, source);
            }
        }
    });
    // One marker per attribute, named `<Type>_<attr>`: what an Operation's
    // `writes_access` names (an error about an `access` setter shows it).
    let attr_markers: Vec<Ident> = attrs
        .iter()
        .map(|a| format_ident!("{}_{}", name, a.name))
        .collect();
    let attr_keys: Vec<String> = attrs.iter().map(|a| a.name.to_string()).collect();
    // One trait per `access` attribute, the bound of its setter: its
    // `on_unimplemented` names the attribute and the type in words (plan
    // 0.4, RV4-1).
    let access_traits = attrs.iter().filter(|a| a.access).map(|a| {
        let marker = format_ident!("{}_{}", name, a.name);
        let writes = format_ident!("{}_{}_writes", name, a.name);
        let attr = a.name.to_string();
        let message = format!(
            "operation `{{Self}}` sets `{attr}`, an `access` attribute of `{type_name}`, without declaring it"
        );
        let label = format!("`{attr}` is an `access` attribute of `{type_name}`");
        let note = format!(
            "add `writes_access: [{attr}]` to the `define_operation!` of `{{Self}}` (`define_operation! {{{{ <name> on {type_name}, ... }}}}`)"
        );
        quote! {
            #[doc = concat!("Operation `Self` declares `writes_access: [", #attr, "]`.")]
            #[diagnostic::on_unimplemented(message = #message, label = #label, note = #note)]
            #[allow(non_camel_case_types)]
            pub trait #writes: ::aprumo::run::WritesAccess<#marker> {}
            impl<T: ::aprumo::run::WritesAccess<#marker>> #writes for T {}
        }
    });

    Ok(quote! {
        // The setters live in a module of their own: `apply`, written in the
        // app's module, cannot reach the recorder inside.
        #[doc(hidden)]
        #[allow(non_snake_case, unused_imports)]
        mod #hidden {
            use super::*;

            #[doc = concat!("Setters of a `", #type_name, "` (on `self` in `apply`), for Operation `Op`.")]
            pub struct #setter<'a, Op>(&'a ::aprumo::run::Recorder, ::core::marker::PhantomData<Op>);

            impl<'a, Op> #setter<'a, Op> {
                #(#setters)*
            }

            impl ::aprumo::run::Settable for super::#name {
                type Set<'a, Op> = #setter<'a, Op>;
                fn setter<Op>(recorder: &::aprumo::run::Recorder) -> Self::Set<'_, Op> {
                    #setter(recorder, ::core::marker::PhantomData)
                }
            }

            /// The attribute markers (`writes_access` names them).
            pub mod access {
                #(
                    #[doc = concat!("Attribute `", #attr_keys, "` of `", #type_name, "`.")]
                    #[allow(non_camel_case_types)]
                    pub struct #attr_markers;
                )*
                #(#access_traits)*
            }

            #(
                impl ::aprumo::run::AttrMarker<{ ::aprumo::decl::name_key(#attr_keys) }> for super::#name {
                    type Marker = access::#attr_markers;
                }
            )*
        }
        #[allow(unused_imports)]
        pub use #hidden::#setter;

        #[doc = concat!("Object type `", #type_name, "`, declared with `define_type!`.")]
        pub struct #name;

        #[doc = concat!("Read-only view of a `", #type_name, "`.")]
        pub struct #view<'a>(&'a ::aprumo::run::Loaded);

        impl<'a> #view<'a> {
            /// Id of the Object.
            pub fn id(&self) -> ::aprumo::run::Id {
                ::aprumo::run::Id(self.0.id)
            }
            /// The same attributes, each with its authors.
            pub fn with_authors(&self) -> #authored_view<'a> {
                #authored_view(self.0)
            }
            #(#getters)*
        }

        #[doc = concat!("View of a `", #type_name, "` whose values keep their authors.")]
        pub struct #authored_view<'a>(&'a ::aprumo::run::Loaded);

        impl<'a> #authored_view<'a> {
            #(#authored_getters)*
        }

        impl ::aprumo::run::Viewable for #name {
            type View<'a> = #view<'a>;
            fn view(object: &::aprumo::run::Loaded) -> Self::View<'_> {
                #view(object)
            }
        }

        impl ::aprumo::handler::Subject for #name {
            type Object = Self;
            const SOURCE: ::aprumo::handler::KindSource = ::aprumo::handler::KindSource::Object;
        }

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
                permissions: &[#(::aprumo::decl::PermissionMeta {
                    name: #permission_names,
                    full: #permission_full,
                    group: #permission_groups,
                }),*],
                read_route: #read_route,
            };
            const PARENT: ::core::option::Option<::aprumo::decl::TypeMeta> = #parent_type_meta;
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
        let (mut access, mut display, mut lookup) = (false, false, false);
        let mut init = None;
        while let Some(marker) = tokens.next() {
            let TokenTree::Ident(marker) = marker else {
                return Err(syn::Error::new(marker.span(), "expected a marker"));
            };
            match marker.to_string().as_str() {
                "access" => access = true,
                "init" => init = Some(parse_init(&mut tokens, &ty, &marker)?),
                "display" => display = true,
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
            display,
            lookup,
            init,
        });
    }
    Ok(out)
}

/// `init <value>`: a literal of the attribute's type (minor units for Money,
/// which must have a fixed currency).
fn parse_init(
    tokens: &mut std::iter::Peekable<proc_macro2::token_stream::IntoIter>,
    ty: &AttrType,
    marker: &Ident,
) -> syn::Result<TokenStream> {
    let negative = matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '-');
    if negative {
        tokens.next();
    }
    let Some(value) = tokens.next() else {
        return Err(syn::Error::new(marker.span(), "write `init <value>`"));
    };
    let wrong = || {
        syn::Error::new(
            value.span(),
            "`init` takes a literal of the attribute's type",
        )
    };
    let integer = |sign: bool| -> syn::Result<i128> {
        let lit: LitInt = syn::parse2(value.clone().into()).map_err(|_| wrong())?;
        let n: i128 = lit.base10_parse()?;
        Ok(if sign { -n } else { n })
    };
    Ok(match ty {
        AttrType::Text if !negative => {
            let lit: syn::LitStr = syn::parse2(value.clone().into()).map_err(|_| wrong())?;
            quote!(::aprumo::decl::Init::Text(#lit))
        }
        AttrType::Bool if !negative => {
            let lit: syn::LitBool = syn::parse2(value.clone().into()).map_err(|_| wrong())?;
            quote!(::aprumo::decl::Init::Bool(#lit))
        }
        AttrType::Int => {
            let n = i64::try_from(integer(negative)?).map_err(|_| wrong())?;
            quote!(::aprumo::decl::Init::Int(#n))
        }
        AttrType::Qty => {
            let n = integer(negative)?;
            quote!(::aprumo::decl::Init::Qty(#n))
        }
        AttrType::Money(Some(_)) => {
            let n = integer(negative)?;
            quote!(::aprumo::decl::Init::Money(#n))
        }
        AttrType::Money(None) => {
            return Err(syn::Error::new(
                marker.span(),
                "`init` on Money needs a fixed currency: Money(XXX)",
            ));
        }
        _ => return Err(wrong()),
    })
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

/// `expose: http(read)`: a `GET` of one Object, opt-in. `expose: none` is
/// the default and needs no writing.
fn parse_expose_read(value: &TokenStream) -> syn::Result<bool> {
    parse_with(value.clone(), |input| {
        let kind: Ident = input.parse()?;
        if kind == "none" {
            return Ok(false);
        }
        if kind != "http" {
            return Err(syn::Error::new(
                kind.span(),
                "`expose: http(read)` or `expose: none`",
            ));
        }
        let args;
        syn::parenthesized!(args in input);
        let what: Ident = args.parse()?;
        if what != "read" || !args.is_empty() {
            return Err(syn::Error::new(
                what.span(),
                "`expose: http(read)`: the only HTTP a type exposes is reading one Object",
            ));
        }
        Ok(true)
    })
}
