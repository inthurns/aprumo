//! `catalog!`: the explicit list of everything an app declares.
//!
//! ```text
//! aprumo::catalog! {
//!   types: [Account, Transfer],
//!   links: [Holder, Approver],
//!   operations: [account.open, transfer.make],
//!   roles: [teller, manager],
//!   role_admin: staff,
//! }
//! ```
//!
//! Generates `pub fn catalog() -> Catalog`, with permission groups in the
//! order Operations first name them, and compile-time checks that cross
//! declarations: every item cited is listed, roles and grants name existing
//! groups, and an Operation that gives a grant of a group with a sensitive
//! Operation is itself `sensitive: true`. `role_admin` names the group
//! whose members may give and take roles (`role.give`, `role.take`), and is
//! required. `calendars` lists the `define_calendar!`s handlers use (each
//! one a handler uses is listed).

use proc_macro2::{Delimiter, TokenStream};
use quote::{quote, quote_spanned};
use syn::parse::ParseStream;
use syn::{Ident, Token};

use crate::common::{camel, entries, group, ident_list, parse_with, split_top};

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let body = parse_with(input, |input: ParseStream<'_>| entries(input))?;
    let (mut types, mut links, mut operations, mut roles) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut read_models: Vec<Ident> = Vec::new();
    let mut handlers: Vec<Ident> = Vec::new();
    let mut calendars: Vec<Ident> = Vec::new();
    let mut role_admin: Option<Ident> = None;
    for (key, value) in body {
        match key.to_string().as_str() {
            "types" => types = ident_list(&value, "`types: [Type, ...]`")?,
            "links" => links = ident_list(&value, "`links: [Link, ...]`")?,
            "operations" => operations = parse_operations(&value)?,
            "roles" => roles = ident_list(&value, "`roles: [role, ...]`")?,
            "read_models" => read_models = ident_list(&value, "`read_models: [name, ...]`")?,
            "handlers" => handlers = ident_list(&value, "`handlers: [name, ...]`")?,
            "calendars" => calendars = ident_list(&value, "`calendars: [name, ...]`")?,
            "role_admin" => role_admin = Some(syn::parse2(value)?),
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not a catalog! list (types, links, operations, roles, read_models, handlers, calendars, role_admin)"
                    ),
                ));
            }
        }
    }
    let Some(role_admin) = role_admin else {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "catalog! needs `role_admin: <group>`: the group whose members may give and take roles",
        ));
    };
    let role_admin_text = role_admin.to_string();

    // Each item once.
    let mut seen = Vec::new();
    let items = types
        .iter()
        .chain(&links)
        .chain(&roles)
        .chain(&read_models)
        .chain(&handlers)
        .chain(&calendars)
        .map(ToString::to_string);
    for name in items.chain(operations.iter().map(|(m, s)| format!("{m}.{s}"))) {
        if seen.contains(&name) {
            return Err(syn::Error::new(
                proc_macro2::Span::call_site(),
                format!("catalog! lists `{name}` twice"),
            ));
        }
        seen.push(name);
    }

    let write = |(module, short): &(Ident, Ident)| {
        let ty = Ident::new(&camel(&module.to_string()), module.span());
        let short = short.to_string();
        quote!(<#ty as ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#short) }>>)
    };
    let op_paths: Vec<TokenStream> = operations.iter().map(write).collect();
    let op_names: Vec<String> = operations.iter().map(|(m, s)| format!("{m}.{s}")).collect();
    let op_count = op_paths.len();

    // Checks, each with a message naming the item.
    let mut checks = Vec::new();
    for (i, (path, name)) in op_paths.iter().zip(&op_names).enumerate() {
        let not_op = format!("catalog!: `{name}` is an action, not an Operation");
        let type_missing =
            format!("catalog!: Operation `{name}` runs on a type missing from `types`");
        let link_missing =
            format!("catalog!: Operation `{name}` cites a Link missing from `links`");
        let renamed =
            format!("catalog!: `{name}` resolved to another declaration (name collision)");
        let cited_type = format!("catalog!: Operation `{name}` cites a type missing from `types`");
        let nested = format!(
            "catalog!: Operation `{name}` writes through an Operation missing from `operations`"
        );
        let grant = format!(
            "Operation `{name}` gives a grant of a group that has a sensitive Operation: it must be `sensitive: true`"
        );
        checks.push(quote! {
            assert!(#path::OPERATION.is_some(), #not_op);
            assert!(!#path::OPERATION.is_some() || ::aprumo::decl::same_name(OPERATIONS[#i].name, #name), #renamed);
            assert!(::aprumo::decl::types_listed(OPERATIONS[#i].types, TYPES), #cited_type);
            assert!(::aprumo::decl::operations_listed(OPERATIONS[#i].nested, OPERATIONS), #nested);
            assert!(::aprumo::decl::type_listed(TYPES, OPERATIONS[#i].on), #type_missing);
            assert!(::aprumo::decl::links_listed(OPERATIONS[#i].cites, LINKS), #link_missing);
            assert!(
                !::aprumo::decl::gives_sensitive_grant(&OPERATIONS[#i], OPERATIONS, LINKS)
                    || OPERATIONS[#i].sensitive,
                #grant
            );
        });
    }
    // `triggers` (plan 0.3, D8): each Operation lists exactly the handlers
    // it wakes. The error points at the Operation in this list.
    for (i, (module, _)) in operations.iter().enumerate() {
        checks.push(quote_spanned! {module.span()=>
            const _: () = if let Some(message) = ::aprumo::handler::triggers_mismatch(OPERATIONS, #i, HANDLERS) {
                panic!("{}", message.as_str());
            };
        });
    }
    for (i, handler) in handlers.iter().enumerate() {
        let alias =
            format!("catalog!: list handler `{handler}` by its declared name, not an alias");
        checks.push(quote! {
            const _: () = {
                assert!(::aprumo::decl::same_name(HANDLERS[#i].name, stringify!(#handler)), #alias);
                if let Some(message) = ::aprumo::handler::unknown_kind(OPERATIONS, HANDLERS, #i) {
                    panic!("{}", message.as_str());
                }
                if let Some(message) = ::aprumo::handler::calls_unlisted(OPERATIONS, HANDLERS, #i) {
                    panic!("{}", message.as_str());
                }
                if let Some(message) = ::aprumo::handler::owner_unlisted(ROLES, HANDLERS, #i) {
                    panic!("{}", message.as_str());
                }
                if let Some(message) = ::aprumo::handler::owner_lacks_group(OPERATIONS, ROLES, HANDLERS, #i) {
                    panic!("{}", message.as_str());
                }
                if let Some(message) = ::aprumo::handler::system_wakes_causer(OPERATIONS, HANDLERS, #i) {
                    panic!("{}", message.as_str());
                }
                if let Some(message) = ::aprumo::handler::calendar_unlisted(CALENDARS, HANDLERS, #i) {
                    panic!("{}", message.as_str());
                }
                if let Some(message) = ::aprumo::handler::deliver_unconfirmable(OPERATIONS, ROLES, HANDLERS, #i) {
                    panic!("{}", message.as_str());
                }
            };
        });
    }
    for calendar in &calendars {
        let alias =
            format!("catalog!: list calendar `{calendar}` by its declared name, not an alias");
        checks.push(quote! {
            assert!(
                ::aprumo::decl::same_name(<#calendar as ::aprumo::schedule::Calendar>::META.name, stringify!(#calendar)),
                #alias
            );
        });
    }
    for (i, link) in links.iter().enumerate() {
        let from_missing =
            format!("catalog!: Link `{link}` starts from a type missing from `types`");
        let to_missing = format!("catalog!: Link `{link}` points to a type missing from `types`");
        let no_group =
            format!("catalog!: Link `{link}` grants a group no Operation or permission is in");
        let requires =
            format!("catalog!: Link `{link}` requires an Operation missing from `operations`");
        let root_power = format!(
            "catalog!: Link `{link}` grants `{role_admin}`, the role_admin group: a power of the whole root cannot be granted on a subtree"
        );
        let contact = format!(
            "catalog!: Link `{link}` grants a Contact a group with an Operation Contacts cannot call"
        );
        checks.push(quote! {
            assert!(::aprumo::decl::type_listed(TYPES, LINKS[#i].from), #from_missing);
            assert!(!LINKS[#i].to_type || ::aprumo::decl::type_listed(TYPES, LINKS[#i].to), #to_missing);
            assert!(::aprumo::decl::role_groups_exist(TYPES, OPERATIONS, READ_MODELS, LINKS[#i].grants, #role_admin_text), #no_group);
            assert!(::aprumo::decl::operations_listed(LINKS[#i].requires, OPERATIONS), #requires);
            assert!(!::aprumo::decl::grants_group(&LINKS[#i], #role_admin_text), #root_power);
            assert!(::aprumo::decl::contact_grant_callable(&LINKS[#i], OPERATIONS), #contact);
        });
    }
    let no_admin_role = format!(
        "catalog!: no role includes `role_admin: {role_admin}`: nobody could give or take roles"
    );
    checks.push(quote! {
        assert!(
            ::aprumo::decl::some_role_has(&[#(<#roles as ::aprumo::decl::Role>::META),*], #role_admin_text),
            #no_admin_role
        );
    });
    for role in &roles {
        let head = format!("role `{role}` names group `");
        let tail = "`, which no Operation, permission or read model is in";
        checks.push(quote! {
            if let Some(group) = ::aprumo::decl::role_group_unknown(TYPES, OPERATIONS, READ_MODELS, <#role as ::aprumo::decl::Role>::META.groups, #role_admin_text) {
                panic!("{}", ::aprumo::decl::Message::new().push(#head).push(group).push(#tail).as_str());
            }
        });
    }
    for ty in &types {
        let ops_head = format!("catalog!: type `{ty}` lists `");
        let ops_tail = "` in `ops`, but `operations` does not list it";
        let parent = format!("catalog!: the parent of `{ty}` is missing from `types`");
        let referable = format!(
            "catalog!: `{ty}` can be created under its parent, which declares no permission `reference` (or `read`)"
        );
        let interaction =
            format!("catalog!: an interaction Link of `{ty}` is missing from `links`");
        checks.push(quote! {
            if let Some(op) = ::aprumo::decl::type_op_unlisted(&<#ty as ::aprumo::decl::Type>::META, OPERATIONS) {
                panic!("{}", ::aprumo::decl::Message::new().push(#ops_head).push(op).push(#ops_tail).as_str());
            }
            assert!(
                match <#ty as ::aprumo::decl::Type>::META.parent {
                    Some(parent) => ::aprumo::decl::type_listed(TYPES, parent),
                    None => true,
                },
                #parent
            );
            assert!(::aprumo::decl::links_listed(<#ty as ::aprumo::decl::Type>::META.links, LINKS), #interaction);
            assert!(::aprumo::decl::parent_referable(TYPES, &<#ty as ::aprumo::decl::Type>::META), #referable);
        });
    }

    let model_indexes: Vec<usize> = (0..read_models.len()).collect();
    Ok(quote! {
        /// Everything this app declares, as listed in `catalog!`.
        pub fn catalog() -> ::aprumo::catalog::Catalog {
            const OPERATIONS: &[::aprumo::decl::OperationMeta] = &[
                #(::aprumo::decl::operation_or_placeholder(#op_paths::OPERATION)),*
            ];
            const TYPES: &[::aprumo::decl::TypeMeta] = &[#(<#types as ::aprumo::decl::Type>::META),*];
            // Permissions of the types first (read, reference, create,
            // actions), then Operations: each is a Cedar action with one
            // rule, its group, in the order they first name it.
            let mut operations = Vec::new();
            let mut rules: Vec<(&'static str, &'static str)> = Vec::new();
            for ty in TYPES {
                for permission in ty.permissions {
                    operations.push(::aprumo::catalog::OperationDecl {
                        name: permission.full,
                        on: ty.name,
                        callers: vec![
                            ::aprumo::principal::PrincipalKind::Person,
                            ::aprumo::principal::PrincipalKind::Integration,
                            ::aprumo::principal::PrincipalKind::Contact,
                            ::aprumo::principal::PrincipalKind::System,
                        ],
                        agents: ::aprumo::catalog::Agents::Allow,
                        sensitive: false,
                        context: vec![],
                    });
                    rules.push((permission.full, permission.group));
                }
            }
            // Typed: an app with no Operation (`operations: []`) also compiles.
            let declared: [::core::option::Option<::aprumo::catalog::OperationDecl>; #op_count] =
                [#(#op_paths::operation_decl()),*];
            operations.extend(declared.into_iter().flatten());
            rules.extend(OPERATIONS.iter().map(|o| (o.name, o.group)));
            // Each read model's `<name>.view`, on its type, in its group.
            let models: &[::aprumo::decl::ReadModelMeta] =
                &[#(<#read_models as ::aprumo::decl::ReadModel>::META),*];
            let mut owned_views: Vec<::aprumo::catalog::OwnedViewDecl> = Vec::new();
            let mut aggregate_views: Vec<&'static str> = Vec::new();
            for model in models {
                // As declared: `callers:` and `agents:` decide who calls.
                operations.push(::aprumo::catalog::OperationDecl {
                    name: model.view,
                    on: model.on,
                    callers: model.callers.to_vec(),
                    agents: if model.agents { ::aprumo::catalog::Agents::Allow } else { ::aprumo::catalog::Agents::Never },
                    sensitive: false,
                    context: vec![],
                });
                rules.push((model.view, model.group));
                if let ::aprumo::decl::ReadScope::Aggregate(_) = model.scope {
                    aggregate_views.push(model.view);
                }
                // An owner read model: `view_own` too, in its own group.
                if let ::aprumo::decl::ReadScope::Owner { owner_attr, own_group, view_own, .. } = model.scope {
                    operations.push(::aprumo::catalog::OperationDecl {
                        name: view_own,
                        on: model.on,
                        callers: model.callers.to_vec(),
                        agents: if model.agents { ::aprumo::catalog::Agents::Allow } else { ::aprumo::catalog::Agents::Never },
                        sensitive: false,
                        context: vec![],
                    });
                    rules.push((view_own, own_group));
                    owned_views.push(::aprumo::catalog::OwnedViewDecl {
                        view_own,
                        view: model.view,
                        on: model.on,
                        owner_attr,
                    });
                }
            }
            // The role_admin group may hold no Operation of its own.
            let mut groups: Vec<::aprumo::catalog::GroupDecl> = Vec::new();
            for (name, group) in rules {
                match groups.iter_mut().find(|g| g.name == group) {
                    Some(found) => found.operations.push(name),
                    None => groups.push(::aprumo::catalog::GroupDecl { name: group, operations: vec![name] }),
                }
            }
            if !groups.iter().any(|g| g.name == #role_admin_text) {
                groups.push(::aprumo::catalog::GroupDecl { name: #role_admin_text, operations: vec![] });
            }
            // The base's group of one's own inbox (plan 0.3, R3): no
            // Operation of the app is in it; a role that names it holds it.
            let roles: Vec<::aprumo::catalog::RoleDecl> = vec![#(<#roles as ::aprumo::decl::Role>::decl()),*];
            if roles.iter().any(|r| r.groups.contains(&::aprumo::handler::INBOX_OWN_GROUP)) {
                groups.push(::aprumo::catalog::GroupDecl { name: ::aprumo::handler::INBOX_OWN_GROUP, operations: vec![] });
            }
            // Likewise the group of confirming one's agents' proposals (plan 0.4).
            if roles.iter().any(|r| r.groups.contains(&::aprumo::handler::CONFIRMATIONS_OWN_GROUP)) {
                groups.push(::aprumo::catalog::GroupDecl { name: ::aprumo::handler::CONFIRMATIONS_OWN_GROUP, operations: vec![] });
            }
            ::aprumo::catalog::Catalog {
                types: vec![#(<#types as ::aprumo::decl::Type>::decl()),*],
                links: vec![#(<#links as ::aprumo::decl::Link>::decl()),*],
                operations,
                groups,
                roles,
                owned_views,
                aggregate_views,
            }
        }

        /// Everything this app declares, as `const` metadata.
        pub const DECLARATIONS: ::aprumo::decl::Declarations = ::aprumo::decl::Declarations {
            types: &[#(<#types as ::aprumo::decl::Type>::META),*],
            links: &[#(<#links as ::aprumo::decl::Link>::META),*],
            operations: &[#(::aprumo::decl::operation_or_placeholder(#op_paths::OPERATION)),*],
            role_admin: #role_admin_text,
            runnables: &[#(#op_paths::RUNNABLE),*],
            read_models: &[#(<#read_models as ::aprumo::decl::ReadModel>::META),*],
            handlers: &[#(<#handlers as ::aprumo::handler::Handler>::RUN),*],
            calendars: &[#(<#calendars as ::aprumo::schedule::Calendar>::META),*],
        };

        const _: () = {
            const TYPES: &[::aprumo::decl::TypeMeta] = &[#(<#types as ::aprumo::decl::Type>::META),*];
            const READ_MODELS: &[::aprumo::decl::ReadModelMeta] =
                &[#(<#read_models as ::aprumo::decl::ReadModel>::META),*];
            const LINKS: &[::aprumo::decl::LinkMeta] = &[#(<#links as ::aprumo::decl::Link>::META),*];
            const OPERATIONS: &[::aprumo::decl::OperationMeta] = &[
                #(::aprumo::decl::operation_or_placeholder(#op_paths::OPERATION)),*
            ];
            const HANDLERS: &[::aprumo::handler::HandlerMeta] =
                &[#(<#handlers as ::aprumo::handler::Handler>::META),*];
            const ROLES: &[::aprumo::decl::RoleMeta] = &[#(<#roles as ::aprumo::decl::Role>::META),*];
            const CALENDARS: &[::aprumo::schedule::CalendarMeta] =
                &[#(<#calendars as ::aprumo::schedule::Calendar>::META),*];
            assert!(
                ::aprumo::decl::names_unique(&[#(<#calendars as ::aprumo::schedule::Calendar>::META.name),*]),
                "catalog!: two listed calendars share a name"
            );
            if let Some(message) = ::aprumo::handler::duplicate_handler(HANDLERS) {
                panic!("{}", message.as_str());
            }
            if let Some(message) = ::aprumo::handler::inbox_unheld(ROLES, HANDLERS) {
                panic!("{}", message.as_str());
            }
            // `agents: confirm`, and a delivery an agent sets off, need
            // someone who can confirm (plan 0.4).
            if let Some(message) = ::aprumo::handler::confirmations_unheld(OPERATIONS, ROLES, HANDLERS) {
                panic!("{}", message.as_str());
            }
            if let Some(name) = ::aprumo::decl::base_name_taken(&DECLARATIONS, ROLES, HANDLERS) {
                panic!("{}", ::aprumo::decl::Message::new()
                    .push("catalog!: `")
                    .push(name)
                    .push("` is a name of the base (it starts with `aprumo`, other than the groups `aprumo.inbox_own` and `aprumo.confirmations_own` in a role, or is an Operation of the base: role.give, role.take, grant.renounce, identity.add, identity.remove, delegation.give, delegation.take); rename it")
                    .as_str());
            }
            // Handlers that wake each other in a circle (plan 0.3, RV-22).
            if let Some(message) = ::aprumo::handler::handler_cycle::<#op_count>(OPERATIONS, HANDLERS) {
                panic!("{}", message.as_str());
            }
            #(assert!(
                ::aprumo::decl::same_name(<#types as ::aprumo::decl::Type>::META.name, stringify!(#types)),
                concat!("catalog!: list `", stringify!(#types), "` by its declared name, not an alias")
            );)*
            #(assert!(
                ::aprumo::decl::same_name(<#links as ::aprumo::decl::Link>::META.name, stringify!(#links)),
                concat!("catalog!: list `", stringify!(#links), "` by its declared name, not an alias")
            );)*
            assert!(
                ::aprumo::decl::names_unique(&[#(<#types as ::aprumo::decl::Type>::META.name),*]),
                "catalog!: two listed types share a name"
            );
            assert!(
                ::aprumo::decl::names_unique(&[#(<#links as ::aprumo::decl::Link>::META.name),*]),
                "catalog!: two listed Links share a name"
            );
            #(assert!(
                !::aprumo::decl::type_name_reserved(<#types as ::aprumo::decl::Type>::META.name),
                concat!("catalog!: type `", stringify!(#types), "` takes a name the base serves itself (`grants`, `views`, `messages`, `handlers`)")
            );)*
            assert!(
                ::aprumo::decl::routes_unique(&[#(#op_paths::RUNNABLE),*]),
                "catalog!: two Operations share an HTTP route, or one starts with a prefix of the base (`/grants`, `/views`, `/messages`, `/handlers`)"
            );
            // A group of views (G3): one message per reason, naming the read model.
            #(assert!(
                !matches!(::aprumo::decl::view_group_mix(TYPES, OPERATIONS, READ_MODELS, #model_indexes, #role_admin_text), Some(::aprumo::decl::ViewGroupMix::Operation)),
                concat!("catalog!: read model `", stringify!(#read_models), "`: its group also holds an Operation (holding the group to run it would also give the list); give the read model a group of views")
            );
            assert!(
                !matches!(::aprumo::decl::view_group_mix(TYPES, OPERATIONS, READ_MODELS, #model_indexes, #role_admin_text), Some(::aprumo::decl::ViewGroupMix::Permission)),
                concat!("catalog!: read model `", stringify!(#read_models), "`: its group also holds a permission of a type (holding the permission would also give the list); give the read model a group of views")
            );
            assert!(
                !matches!(::aprumo::decl::view_group_mix(TYPES, OPERATIONS, READ_MODELS, #model_indexes, #role_admin_text), Some(::aprumo::decl::ViewGroupMix::RoleAdmin)),
                concat!("catalog!: read model `", stringify!(#read_models), "`: its group is `role_admin` (who gives roles would also list); give the read model a group of views")
            );
            assert!(
                ::aprumo::decl::own_group_mix(TYPES, OPERATIONS, READ_MODELS, #model_indexes, #role_admin_text).is_none(),
                concat!("catalog!: read model `", stringify!(#read_models), "`: its `own_group` holds an Operation or a permission, or is `role_admin`; give it a group of views")
            );
            assert!(
                !matches!(::aprumo::decl::own_group_reach(LINKS, READ_MODELS, #model_indexes), Some(::aprumo::decl::OwnGroupReach::Granted)),
                concat!("catalog!: read model `", stringify!(#read_models), "`: a `grant` Link gives its `own_group`; the owner's group comes by a role only")
            );
            assert!(
                !matches!(::aprumo::decl::own_group_reach(LINKS, READ_MODELS, #model_indexes), Some(::aprumo::decl::OwnGroupReach::Manages)),
                concat!("catalog!: read model `", stringify!(#read_models), "`: its `own_group` is the `group` of a read model (who sees its own rows would see every row there); give it a group of its own")
            );)*
            // Aggregates (L4): disjoint scopes, differencing across the type,
            // one set of thresholds per dimension.
            #(match ::aprumo::decl::aggregate_scope_broken(TYPES, READ_MODELS, #model_indexes) {
                Some(::aprumo::decl::AggregateScopeBroken::NotAncestor) => panic!("{}", ::aprumo::decl::Message::new()
                    .push(concat!("catalog!: aggregate `", stringify!(#read_models), "`: `scope_type: "))
                    .push(<#read_models as ::aprumo::decl::ReadModel>::META.scope_type_name())
                    .push("` is not an ancestor of `")
                    .push(<#read_models as ::aprumo::decl::ReadModel>::META.on)
                    .push("` by `parent`; scope it by a type above it")
                    .as_str()),
                Some(::aprumo::decl::AggregateScopeBroken::Repeated) => panic!("{}", ::aprumo::decl::Message::new()
                    .push(concat!("catalog!: aggregate `", stringify!(#read_models), "`: `scope_type: "))
                    .push(<#read_models as ::aprumo::decl::ReadModel>::META.scope_type_name())
                    .push("` appears more than once in the `parent` chain of `")
                    .push(<#read_models as ::aprumo::decl::ReadModel>::META.on)
                    .push("` (its scopes would nest); scope it by a type the chain holds once")
                    .as_str()),
                None => {}
            }
            if let Some(link) = ::aprumo::decl::aggregate_grant_outside(LINKS, READ_MODELS, #model_indexes) {
                panic!("{}", ::aprumo::decl::Message::new()
                    .push(concat!("catalog!: aggregate `", stringify!(#read_models), "`: `grant` Link `"))
                    .push(link.name)
                    .push("` gives its group from `")
                    .push(::aprumo::decl::type_name_of(link.from))
                    .push("`, not from its `scope_type` `")
                    .push(<#read_models as ::aprumo::decl::ReadModel>::META.scope_type_name())
                    .push("` (scopes would overlap); give the group from the `scope_type`")
                    .as_str());
            }
            if let Some(other) = ::aprumo::decl::aggregate_differencing_missing(READ_MODELS, #model_indexes) {
                panic!("{}", ::aprumo::decl::Message::new()
                    .push(concat!("catalog!: aggregate `", stringify!(#read_models), "`: with `"))
                    .push(other)
                    .push("`, the aggregates on `")
                    .push(<#read_models as ::aprumo::decl::ReadModel>::META.on)
                    .push("` answer more than one combo; subtracting one from another can reveal a group `k` hides: write `differencing: accepted` in each")
                    .as_str());
            }
            if let Some((other, field)) = ::aprumo::decl::aggregate_limits_differ(READ_MODELS, #model_indexes) {
                panic!("{}", ::aprumo::decl::Message::new()
                    .push(concat!("catalog!: aggregate `", stringify!(#read_models), "` and `"))
                    .push(other)
                    .push("` differ in `")
                    .push(field)
                    .push("`; the aggregates on one type answer groups of the same rows (the grand total at least): give them the same `subject`, `k`, `grace` and `dominance`")
                    .as_str());
            })*
            #(assert!(
                ::aprumo::decl::type_listed(TYPES, <#read_models as ::aprumo::decl::ReadModel>::META.on_path),
                concat!("catalog!: read model `", stringify!(#read_models), "` lists a type missing from `types`")
            );)*
            #(assert!(
                !::aprumo::decl::read_model_names_a_type(TYPES, <#read_models as ::aprumo::decl::ReadModel>::META.name),
                concat!("catalog!: read model `", stringify!(#read_models), "` takes a type's name (its `view` would mix with the type's permissions)")
            );)*
            #(#checks)*
        };
    })
}

/// `[account.open, transfer.make]` → `(account, open)`, ...
fn parse_operations(value: &TokenStream) -> syn::Result<Vec<(Ident, Ident)>> {
    let inner = group(value, Delimiter::Bracket, "`operations: [type.op, ...]`")?;
    split_top(inner, ',')
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(|part| {
            parse_with(part, |input: ParseStream<'_>| {
                let module: Ident = input.parse()?;
                input.parse::<Token![.]>()?;
                let short: Ident = input.parse()?;
                Ok((module, short))
            })
        })
        .collect()
}
