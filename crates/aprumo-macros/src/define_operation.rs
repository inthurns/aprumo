//! `define_operation!` (design §4).
//!
//! ```text
//! define_operation! { make on Transfer, group: payments, creates: true,
//!   input: { src: Id, dst: Text max 20, amount: Money(BRL)+ },
//!   uses: { src: input.src => read + account.debit,
//!           dst: root.Account[number == input.dst] => account.credit },
//!   apply: |t, input, src, dst| { src.debit(input.amount); dst.credit(input.amount) },
//! }
//! ```
//!
//! Generates the typed input (`TransferMakeInput`), the Operation marker
//! (`TransferMake`, a [`Runnable`] for the executor) and one handle per
//! target with only the methods its modes allow; `apply` and `check` receive
//! them. Checked here, at compile time:
//! - every mode is `read`, `reference`, `create`, `link(L)`, `unlink(L)` or
//!   a named write `<type>.<action_or_operation>`;
//! - a write to another Object is allowed only as an end of an interaction
//!   type, or along a Link of the Operation's own type to the written type;
//! - writing through an Operation needs `read`, and that Operation has no
//!   targets of its own; an action that may violate an invariant needs
//!   `read` or `reveals`; sensitivity is inherited;
//! - the permissions the modes need are declared by the target types;
//! - every `input.x` of a path is a declared input field of the right kind;
//! - with `creates: true`, every attribute comes from the input or `init`;
//! - paths take at most 3 steps, lists name a `max`.
//!
//! [`Runnable`]: ::aprumo::run::Runnable

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::{format_ident, quote};
use syn::parse::ParseStream;
use syn::{Ident, LitBool, Token};

use crate::common::{
    Origin, PRINCIPALS, Step, camel, entries, group, ident_list, parse_path, parse_with,
    principal_kind, snake, split_top,
};

/// Context attribute types an Operation may declare.
const CONTEXT_TYPES: [(&str, &str); 3] = [("Bool", "Bool"), ("Int", "Long"), ("Text", "Text")];

/// `agents:` as written (omitted is `never`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum AgentsWord {
    Never,
    Allow,
    Confirm,
}

/// Short names reserved for permissions.
const PERMISSION_NAMES: [&str; 3] = ["read", "reference", "create"];

enum Mode {
    Read,
    Reference,
    Create,
    Link(Ident),
    Unlink(Ident),
    /// `<module>.<short>`: an action or Operation of type `camel(module)`.
    Write {
        module: Ident,
        short: Ident,
    },
}

struct Use {
    name: Ident,
    path: crate::common::UsePath,
    modes: Vec<Mode>,
}

/// An input field as declared.
struct Field {
    name: Ident,
    optional: bool,
    personal: bool,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Id,
    Ids(u32),
    Text(u32),
    Bool,
    Int,
    Money(Option<Ident>),
    MoneyDelta(Option<Ident>),
    Qty,
    QtyDelta,
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let (short, on, body) = parse_with(input, |input: ParseStream<'_>| {
        let short: Ident = input.parse()?;
        let on_word: Ident = input.parse()?;
        if on_word != "on" {
            return Err(syn::Error::new(
                on_word.span(),
                "write `<name> on <Type>, ...`",
            ));
        }
        let on: Ident = input.parse()?;
        input.parse::<Token![,]>()?;
        Ok((short, on, entries(input)?))
    })?;

    let on_text = on.to_string();
    let full = format!("{}.{short}", snake(&on_text));
    if PERMISSION_NAMES.contains(&short.to_string().as_str()) {
        return Err(syn::Error::new(
            short.span(),
            format!("`{short}` names a permission; choose another Operation name"),
        ));
    }
    let mut group_name: Option<Ident> = None;
    let mut callers = vec![Ident::new("Person", on.span())];
    let mut agents = AgentsWord::Never;
    // `agents: <word>`, for the errors that blame it.
    let mut agents_tokens = TokenStream::new();
    let mut writes_access: Vec<Ident> = Vec::new();
    let mut sensitive = false;
    let mut creates = false;
    let mut expose: Option<Option<String>> = Some(None);
    let mut context = Vec::new();
    let mut fields: Vec<Field> = Vec::new();
    let mut uses = Vec::new();
    let mut check = None;
    let mut apply = None;
    let mut triggers: Vec<Ident> = Vec::new();
    for (key, value) in body {
        match key.to_string().as_str() {
            "group" => group_name = Some(syn::parse2(value)?),
            "callers" => callers = ident_list(&value, "`callers: [Person, ...]`")?,
            "agents" => {
                let word: Ident = syn::parse2(value)?;
                agents_tokens = quote!(#key: #word);
                agents = match word.to_string().as_str() {
                    "allow" => AgentsWord::Allow,
                    "confirm" => AgentsWord::Confirm,
                    "never" => AgentsWord::Never,
                    _ => {
                        return Err(syn::Error::new(
                            word.span(),
                            "write `agents: allow`, `agents: confirm` or `agents: never`",
                        ));
                    }
                };
            }
            "writes_access" => {
                writes_access = ident_list(&value, "`writes_access: [attribute, ...]`")?;
            }
            "sensitive" => sensitive = syn::parse2::<LitBool>(value)?.value,
            "creates" => creates = syn::parse2::<LitBool>(value)?.value,
            "context" => context = parse_context(&value)?,
            "expose" => expose = parse_expose(&value)?,
            "input" => fields = parse_input(&value)?,
            "uses" => uses = parse_uses(&value)?,
            "check" => check = Some(no_reserved(value)?),
            "apply" => apply = Some(no_reserved(value)?),
            "triggers" => triggers = ident_list(&value, "`triggers: [handler, ...]`")?,
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not supported in define_operation! yet (group, callers, agents, writes_access, sensitive, creates, context, input, uses, triggers, check, apply, expose)"
                    ),
                ));
            }
        }
    }
    let Some(group_name) = group_name else {
        return Err(syn::Error::new(
            short.span(),
            format!(
                "operation `{full}` needs `group: <name>`: its permission group is its only rule"
            ),
        ));
    };
    for caller in &callers {
        if !PRINCIPALS.contains(&caller.to_string().as_str()) || caller == "Agent" {
            return Err(syn::Error::new(
                caller.span(),
                "callers are Person, Integration, Contact or System (`agents:` governs agents)",
            ));
        }
    }

    // Every `input.x` of a path is a declared field of the right kind.
    for target in &uses {
        check_input_refs(&target.path.origin, &fields)?;
    }
    check_agents(
        &full,
        (agents, &agents_tokens),
        sensitive,
        &writes_access,
        &uses,
        &fields,
    )?;

    // The HTTP route under `/r/{root}`: written, or `/<type>/{id}/<op>`
    // (`/<type>/<op>` when creating). An existing `self` is `{id}`.
    let route_spec = match &expose {
        None => quote!(None),
        Some(written) => {
            let route = match written {
                Some(path) => {
                    check_route(path, creates, &short)?;
                    path.clone()
                }
                None if creates => format!("/{}/{short}", snake(&on_text)),
                None => format!("/{}/{{id}}/{short}", snake(&on_text)),
            };
            quote!(Some(#route))
        }
    };

    // Names of everything generated.
    let marker = format_ident!("{}{}", on, camel(&short.to_string()));
    let input_struct = format_ident!("{}Input", marker);
    let given_struct = format_ident!("{}Given", marker);
    // The input fields the Operation finds Objects by: a handler passes
    // them only clean or `.trust`ed (plan 0.3, RV-29).
    let mut keys: Vec<String> = Vec::new();
    for target in &uses {
        let key = match &target.path.origin {
            Origin::Input(field) => field.to_string(),
            Origin::Lookup { input, .. } | Origin::List { input, .. } => input.to_string(),
            Origin::SelfObject | Origin::Parent | Origin::Actor => continue,
        };
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    let self_handle = format_ident!("{}Self", marker);
    let hidden = format_ident!("__aprumo_handles_{}", snake(&marker.to_string()));
    let on_path = quote!(<#on as ::aprumo::decl::Type>::PATH);
    let on_meta = quote!(<#on as ::aprumo::decl::Type>::META);

    // Compile-time checks. Types and Links are compared by identity.
    let mut checks = Vec::new();
    let alias = format!(
        "operation `{full}`: write the type by its declared name, not an alias (`{on_text}`)"
    );
    checks.push(quote! {
        const _: () = assert!(::aprumo::decl::same_name(#on_meta.name, #on_text), #alias);
    });
    if creates {
        let names: Vec<String> = fields.iter().map(|f| f.name.to_string()).collect();
        let head = format!("operation `{full}` creates a `{on_text}`: attribute `");
        let tail = "` needs an input field of the same name or an `init`";
        checks.push(quote! {
            const _: () = if let Some(attr) = ::aprumo::decl::creation_gap(#on_meta.attrs, &[#(#names),*]) {
                panic!("{}", ::aprumo::decl::Message::new().push(#head).push(attr).push(#tail).as_str());
            };
        });
        let permission = format!(
            "operation `{full}` creates a `{on_text}`: `{on_text}` declares no permission `create`"
        );
        checks.push(quote! {
            const _: () = assert!(::aprumo::decl::has_permission(#on_meta.permissions, "create"), #permission);
        });
    }

    let mut cites: Vec<Ident> = Vec::new();
    let mut cited_types: Vec<Ident> = Vec::new();
    let mut nested = Vec::new();
    // What it writes, for the kinds of its Events: (type, write) pairs and
    // the Operations written through (`None` for an action).
    let mut write_kinds: Vec<(Ident, String)> = Vec::new();
    let mut nested_ops = Vec::new();
    // What it writes, with the type of each (for `personal` → `unique`).
    let mut typed_writes = Vec::new();
    let allows = agents == AgentsWord::Allow;
    let confirms = agents == AgentsWord::Confirm;
    let mut target_specs = Vec::new();
    let mut handle_items = Vec::new();
    let mut handle_names: Vec<Ident> = Vec::new();
    let mut handle_bindings = Vec::new();
    let mut handle_params = Vec::new();
    let mut handle_args = Vec::new();
    let mut handle_types = Vec::new();
    let mut target_idents = Vec::new();
    for (index, target) in uses.iter().enumerate() {
        let target_name = &target.name;
        let target_text = target_name.to_string();
        let (types, followed) = target.path.named();
        for ty in types
            .into_iter()
            .filter(|t| !PRINCIPALS.contains(&t.to_string().as_str()))
        {
            cited_types.push(ty.clone());
        }
        cites.extend(followed.into_iter().cloned());

        // Links created or removed here start from this Operation's type;
        // creating or removing a `member_of` is sensitive.
        let mut created: Vec<&Ident> = Vec::new();
        for mode in &target.modes {
            let (Mode::Link(link) | Mode::Unlink(link)) = mode else {
                continue;
            };
            if matches!(mode, Mode::Link(_)) {
                created.push(link);
            }
            cites.push(link.clone());
            let from = format!(
                "operation `{full}`, target `{target_name}`: Link `{link}` must start from `{on_text}`"
            );
            let member = format!(
                "operation `{full}` creates or removes `member_of` Link `{link}`: it must be `sensitive: true`"
            );
            let removes = matches!(mode, Mode::Unlink(_));
            checks.push(quote! {
                const _: () = {
                    let link = <#link as ::aprumo::decl::Link>::META;
                    assert!(::aprumo::decl::same_name(link.from, #on_path), #from);
                    assert!(!matches!(link.kind, ::aprumo::catalog::LinkKind::MemberOf) || #sensitive, #member);
                    // An agent creates or removes no structural Link
                    // unless a person confirms (plan 0.4, D2).
                    if #allows && ::aprumo::decl::agent_structural_link(&link) {
                        panic!("{}", ::aprumo::decl::allow_structural_link(#full, &link, #removes).as_str());
                    }
                };
            });
        }
        // Creating or removing a Link references its target.
        let references = target
            .modes
            .iter()
            .any(|m| matches!(m, Mode::Read | Mode::Reference));
        if let Some(link) = created_or_removed(&target.modes)
            && !references
        {
            return Err(syn::Error::new(
                link.span(),
                format!(
                    "operation `{full}`, target `{target_name}`: `link({link})`/`unlink({link})` references the target; add `reference` (or `read`)"
                ),
            ));
        }
        // Following an existing Link counts only along this type's own Link.
        let own_link = match (&target.path.origin, target.path.steps.as_slice()) {
            (Origin::SelfObject, [Step::Links(link)] | [Step::Links(link), Step::To]) => Some(link),
            _ => None,
        };
        // The type the path ends on, when the path names it.
        let path_type: Option<&Ident> = match (&target.path.origin, target.path.steps.last()) {
            (_, Some(Step::Children(ty))) => Some(ty),
            (Origin::Lookup { ty, .. } | Origin::List { ty, .. }, None) => Some(ty),
            (Origin::SelfObject, None) => Some(&on),
            _ => None,
        };
        let has_read = target.modes.iter().any(|m| matches!(m, Mode::Read));
        let along_links: Vec<&Ident> = created.iter().copied().chain(own_link).collect();

        // The type of the target's Objects, when known at compile time.
        let mut known_type: Option<Ident> = path_type
            .filter(|t| !PRINCIPALS.contains(&t.to_string().as_str()))
            .cloned();

        let mut mode_specs = Vec::new();
        let mut methods = Vec::new();
        for mode in &target.modes {
            match mode {
                Mode::Read => mode_specs.push(quote!(::aprumo::run::Mode::Read)),
                Mode::Reference => mode_specs.push(quote!(::aprumo::run::Mode::Reference)),
                Mode::Create => mode_specs.push(quote!(::aprumo::run::Mode::Create)),
                Mode::Link(link) => {
                    mode_specs.push(
                        quote!(::aprumo::run::Mode::Link(&<#link as ::aprumo::decl::Link>::META)),
                    );
                    let method = format_ident!("link_{}", snake(&link.to_string()));
                    methods.push(quote! {
                        #[doc = concat!("Creates Link `", stringify!(#link), "` from `self` to this target.")]
                        pub fn #method(&self) {
                            self.recorder.push(::aprumo::run::Effect::Link {
                                link: &<#link as ::aprumo::decl::Link>::META,
                                to: self.object.id,
                            });
                        }
                    });
                }
                Mode::Unlink(link) => {
                    mode_specs.push(
                        quote!(::aprumo::run::Mode::Unlink(&<#link as ::aprumo::decl::Link>::META)),
                    );
                    let method = format_ident!("unlink_{}", snake(&link.to_string()));
                    methods.push(quote! {
                        #[doc = concat!("Removes Link `", stringify!(#link), "` from `self` to this target.")]
                        pub fn #method(&self) {
                            self.recorder.push(::aprumo::run::Effect::Unlink {
                                link: &<#link as ::aprumo::decl::Link>::META,
                                to: self.object.id,
                            });
                        }
                    });
                }
                Mode::Write {
                    module,
                    short: write,
                } => {
                    let ty_text = camel(&module.to_string());
                    let ty = Ident::new(&ty_text, module.span());
                    let write_text = format!("{module}.{write}");
                    let write_short = write.to_string();
                    if target.path.is_self() && ty_text != on_text {
                        return Err(syn::Error::new(
                            module.span(),
                            format!(
                                "operation `{full}`, target `{target_name}` is `self`, a `{on_text}`: it cannot be written as `{ty_text}`"
                            ),
                        ));
                    }
                    known_type.get_or_insert_with(|| ty.clone());
                    cited_types.push(ty.clone());
                    let write_trait = quote!(<#ty as ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#write_short) }>>);
                    let ty_path = quote!(<#ty as ::aprumo::decl::Type>::PATH);
                    nested.push(quote! {
                        if #write_trait::WRITE.is_action { ("", "") } else { (#ty_path, #write_short) }
                    });
                    nested_ops.push(quote!(#write_trait::OPERATION));
                    typed_writes
                        .push(quote!((#write_trait::WRITE, <#ty as ::aprumo::decl::Type>::META)));
                    if !write_kinds
                        .iter()
                        .any(|(t, w)| *t == ty && *w == write_short)
                    {
                        write_kinds.push((ty.clone(), write_short.clone()));
                    }
                    mode_specs.push(quote!(::aprumo::run::write_mode(#write_trait::RUNNABLE, #ty_text, #write_short)));
                    let collision =
                        format!("`{write_text}` resolved to another declaration (name collision)");
                    let inherits = format!(
                        "operation `{full}` writes through sensitive Operation `{write_text}`: it must be `sensitive: true`"
                    );
                    let through_op = format!(
                        "operation `{full}`, target `{target_name}`: writing through Operation `{write_text}` needs `read` on the target"
                    );
                    let nested_targets = format!(
                        "operation `{full}`: Operation `{write_text}`, written through, cannot have `uses` of its own or create an Object yet"
                    );
                    let may_violate = format!(
                        "operation `{full}`, target `{target_name}`: action `{write_text}` may violate an invariant; the target needs `read`, or the action must declare `reveals availability(max: N)`"
                    );
                    let permission = format!(
                        "operation `{full}`, target `{target_name}`: `{ty_text}` declares no permission `{write_short}`"
                    );
                    checks.push(quote! {
                        const _: () = {
                            let w = #write_trait::WRITE;
                            assert!(::aprumo::decl::same_name(w.name, #write_text), #collision);
                            assert!(w.is_action || #has_read, #through_op);
                            assert!(!w.sensitive || #sensitive, #inherits);
                            assert!(::aprumo::run::nestable(#write_trait::RUNNABLE), #nested_targets);
                            assert!(!w.can_violate || #has_read || w.reveals, #may_violate);
                            assert!(
                                !w.is_action
                                    || ::aprumo::decl::has_permission(<#ty as ::aprumo::decl::Type>::META.permissions, #write_short),
                                #permission
                            );
                        };
                    });
                    methods.push(quote! {
                        #[doc = concat!("Writes `", #write_text, "` to this target.")]
                        pub fn #write(&self, arg: impl ::aprumo::provenance::WriteArg<#write_trait::Arg>) {
                            let (arg, source) = ::aprumo::provenance::WriteArg::split(arg);
                            ::aprumo::run::record(self.recorder, #write_trait::effect(self.object.id, arg, source));
                        }
                    });
                    if !has_read {
                        let available = format_ident!("available_{}", write);
                        methods.push(quote! {
                            #[doc = concat!("Whether `", #write_text, "` could take `n` (only with `reveals`, up to its maximum).")]
                            pub fn #available(&self, n: &#write_trait::Arg) -> bool {
                                let Some(delta) = #write_trait::as_delta(n) else {
                                    self.recorder.fail(::aprumo::run::ApplyError::NotRevealed { action: #write_short });
                                    return false;
                                };
                                match ::aprumo::run::available(&<#ty as ::aprumo::decl::Type>::META, self.object, #write_short, delta) {
                                    Ok(answer) => answer,
                                    Err(error) => {
                                        self.recorder.fail(error);
                                        false
                                    }
                                }
                            }
                        });
                    }
                    if let Some(end) = path_type {
                        let message = format!(
                            "operation `{full}`, target `{target_name}`: the path reaches `{end}`, but `{write_text}` writes a `{ty_text}`"
                        );
                        checks.push(quote! {
                            const _: () = assert!(
                                ::aprumo::decl::same_name(<#end as ::aprumo::decl::Type>::PATH, #ty_path),
                                #message
                            );
                        });
                    }
                    if target.path.is_self() {
                        continue;
                    }
                    for link in &along_links {
                        let message = format!(
                            "operation `{full}`, target `{target_name}`: Link `{link}` does not lead from `{on_text}` to `{ty_text}`, the type `{write_text}` writes"
                        );
                        checks.push(quote! {
                            const _: () = {
                                let link = <#link as ::aprumo::decl::Link>::META;
                                assert!(
                                    ::aprumo::decl::same_name(link.from, #on_path)
                                        && link.to_type
                                        && ::aprumo::decl::same_name(link.to, #ty_path),
                                    #message
                                );
                            };
                        });
                    }
                    if along_links.is_empty() {
                        let not_an_end = format!(
                            "operation `{full}`, target `{target_name}`: `{on_text}` cannot write a `{ty_text}`; another Object is written only as an end of an interaction type, or along a Link of `{on_text}` (self.links(L).to, or link(L) on the target)"
                        );
                        checks.push(quote! {
                            const _: () = assert!(::aprumo::decl::contains(#on_meta.ends, #ty_path), #not_an_end);
                        });
                    }
                }
            }
        }

        // Permissions for read/reference, when the type is known here (the
        // executor authorizes them in any case).
        if let Some(ty) = &known_type {
            for (needed, alternatives) in [
                ("read", ["read", "read"]),
                ("reference", ["reference", "read"]),
            ] {
                let uses_it = target.modes.iter().any(|m| match m {
                    Mode::Read => needed == "read",
                    // The parent of a new Object is referenced.
                    Mode::Reference | Mode::Create => needed == "reference",
                    _ => false,
                });
                if !uses_it {
                    continue;
                }
                let [first, second] = alternatives;
                let message = format!(
                    "operation `{full}`, target `{target_name}`: `{ty}` declares no permission `{needed}`"
                );
                checks.push(quote! {
                    const _: () = assert!(
                        ::aprumo::decl::has_permission(<#ty as ::aprumo::decl::Type>::META.permissions, #first)
                            || ::aprumo::decl::has_permission(<#ty as ::aprumo::decl::Type>::META.permissions, #second),
                        #message
                    );
                });
            }
        }

        // `agents: confirm`: the person confirming sees every Object shown
        // without `read` by its `display` attributes (plan 0.4, RV-4). A
        // principal is shown by its id and identities (RV3-12); `self` is
        // checked below. Checked here where the type is known (a named
        // type, `parent`, `self.parent`, a `create`, a Link of this type or
        // one it creates); any other target is refused by the confirmation
        // view in C2a3 (D-0237).
        if confirms && !has_read && !target.path.is_self() {
            let mode = target
                .modes
                .iter()
                .find(|m| !matches!(m, Mode::Read))
                .map(mode_text)
                .unwrap_or_default();
            let actor = matches!(target.path.origin, Origin::Actor) && target.path.steps.is_empty();
            // `parent` and `self.parent`: the type's `parent`.
            let parent_of_self = matches!(
                (&target.path.origin, target.path.steps.as_slice()),
                (Origin::Parent, []) | (Origin::SelfObject, [Step::Parent])
            );
            if let Some(ty) = &known_type {
                checks.push(quote! {
                    const _: () = if !::aprumo::decl::has_display(&<#ty as ::aprumo::decl::Type>::META) {
                        panic!("{}", ::aprumo::decl::display_missing(#full, &<#ty as ::aprumo::decl::Type>::META, #target_text, #mode).as_str());
                    };
                });
            } else if parent_of_self || target.modes.iter().any(|m| matches!(m, Mode::Create)) {
                // `parent`, or the parent of the new Object: the type's
                // `parent`.
                checks.push(quote! {
                    const _: () = if let Some(ty) = <#on as ::aprumo::decl::Type>::PARENT
                        && !::aprumo::decl::has_display(&ty)
                    {
                        panic!("{}", ::aprumo::decl::display_missing(#full, &ty, #target_text, #mode).as_str());
                    };
                });
            } else if let (false, Some(link)) = (actor, along_links.first()) {
                checks.push(quote! {
                    const _: () = if let Some(ty) = <#link as ::aprumo::decl::Link>::TO
                        && !::aprumo::decl::has_display(&ty)
                    {
                        panic!("{}", ::aprumo::decl::display_missing(#full, &ty, #target_text, #mode).as_str());
                    };
                });
            }
        }

        // Runtime spec of the target.
        let origin = origin_spec(&target.path.origin);
        let steps = target.path.steps.iter().map(|step| match step {
            Step::Parent => quote!(::aprumo::run::PathStep::Parent),
            Step::Children(ty) => {
                let name = ty.to_string();
                quote!(::aprumo::run::PathStep::Children(#name))
            }
            Step::Links(link) => {
                quote!(::aprumo::run::PathStep::Links(&<#link as ::aprumo::decl::Link>::META))
            }
            Step::To => quote!(::aprumo::run::PathStep::To),
        });
        let type_name = match &known_type {
            Some(ty) => {
                let name = ty.to_string();
                quote!(Some(#name))
            }
            None => quote!(None),
        };
        target_specs.push(quote! {
            ::aprumo::run::Target {
                name: #target_text,
                type_name: #type_name,
                origin: #origin,
                steps: &[#(#steps),*],
                modes: &[#(#mode_specs),*],
            }
        });

        // Typed handle.
        let handle = format_ident!("{}{}", marker, camel(&target_text));
        let view = match (&known_type, has_read) {
            (Some(ty), true) => quote! {
                /// The target's attributes (needs `read`).
                pub fn view(&self) -> <#ty as ::aprumo::run::Viewable>::View<'a> {
                    <#ty as ::aprumo::run::Viewable>::view(self.object)
                }
            },
            _ => TokenStream::new(),
        };
        let collection = is_collection(&target.path);
        let item_doc = format!("Target `{target_text}` of `{full}`.");
        handle_names.push(handle.clone());
        handle_items.push(quote! {
            #[doc = #item_doc]
            pub struct #handle<'a> {
                object: &'a ::aprumo::run::Loaded,
                recorder: &'a ::aprumo::run::Recorder,
            }

            impl<'a> #handle<'a> {
                #[doc(hidden)]
                pub(super) fn __new(object: &'a ::aprumo::run::Loaded, recorder: &'a ::aprumo::run::Recorder) -> Self {
                    Self { object, recorder }
                }
                /// Id of the Object.
                pub fn id(&self) -> ::aprumo::run::Id {
                    ::aprumo::run::Id(self.object.id)
                }
                #view
                #(#methods)*
            }
        });
        let index_lit = index;
        let missing = quote! {
            __aprumo_cx.recorder.fail(::aprumo::run::ApplyError::MissingTarget { target: #target_text });
        };
        if collection {
            let all = format_ident!("{}All", handle);
            let all_doc = format!("The Objects of target `{target_text}` of `{full}`.");
            handle_names.push(all.clone());
            handle_items.push(quote! {
                #[doc = #all_doc]
                pub struct #all<'a> {
                    objects: &'a [::aprumo::run::Loaded],
                    recorder: &'a ::aprumo::run::Recorder,
                }

                impl<'a> #all<'a> {
                    #[doc(hidden)]
                    pub(super) fn __new(objects: &'a [::aprumo::run::Loaded], recorder: &'a ::aprumo::run::Recorder) -> Self {
                        Self { objects, recorder }
                    }
                    /// Number of Objects.
                    pub fn len(&self) -> usize {
                        self.objects.len()
                    }
                    /// Whether there are none.
                    pub fn is_empty(&self) -> bool {
                        self.objects.is_empty()
                    }
                    /// Each Object, as a handle.
                    pub fn iter(&self) -> impl Iterator<Item = #handle<'a>> + 'a {
                        let recorder = self.recorder;
                        self.objects.iter().map(move |object| #handle { object, recorder })
                    }
                }
            });
            handle_bindings.push(quote! {
                let Some(__aprumo_objects) = __aprumo_cx.targets.get(#index_lit) else {
                    #missing
                    return None;
                };
                let #target_name = #all::__new(__aprumo_objects, __aprumo_cx.recorder);
            });
            handle_params.push(quote!(&#all<'_>));
            handle_types.push(quote!(#all<'a>));
        } else {
            handle_bindings.push(quote! {
                let Some(__aprumo_object) = __aprumo_cx.targets.get(#index_lit).and_then(|objects| objects.first()) else {
                    #missing
                    return None;
                };
                let #target_name = #handle::__new(__aprumo_object, __aprumo_cx.recorder);
            });
            handle_params.push(quote!(&#handle<'_>));
            handle_types.push(quote!(#handle<'a>));
        }
        handle_args.push(quote!(&#target_name));
        target_idents.push(target_name.clone());
    }

    // `agents:` and `writes_access` across declarations (plan 0.4).
    let self_read = uses.iter().any(|u| {
        u.path.is_self()
            && u.path.steps.is_empty()
            && u.modes.iter().any(|m| matches!(m, Mode::Read))
    });
    if confirms && !creates && !self_read {
        checks.push(quote! {
            const _: () = if !::aprumo::decl::has_display(&#on_meta) {
                panic!("{}", ::aprumo::decl::display_missing_self(#full, &#on_meta).as_str());
            };
        });
    }
    let agents_meta = match agents {
        AgentsWord::Never => quote!(::aprumo::catalog::Agents::Never),
        AgentsWord::Allow => quote!(::aprumo::catalog::Agents::Allow),
        AgentsWord::Confirm => quote!(::aprumo::catalog::Agents::Confirm),
    };
    checks.push(quote! {
        const _: () = if let Some(message) = ::aprumo::decl::nested_agents(#full, #agents_meta, &[#(#nested_ops),*]) {
            panic!("{}", message.as_str());
        };
    });
    let access_names: Vec<String> = writes_access.iter().map(ToString::to_string).collect();
    checks.push(quote! {
        const _: () = if let Some(message) = ::aprumo::decl::writes_access_wrong(&#on_meta, &[#(#access_names),*]) {
            panic!("{}", message.as_str());
        };
    });
    if creates {
        let field_names: Vec<String> = fields.iter().map(|f| f.name.to_string()).collect();
        let head = format!(
            "operation `{full}` creates {} `{on_text}` and its input has `",
            article(&on_text)
        );
        let tail = "`, an `access` attribute: declare `writes_access: [";
        let end = "]`, or take it out of the input (an `init` stays the app's)";
        checks.push(quote! {
            const _: () = if let Some(attr) = ::aprumo::decl::creation_access_gap(&#on_meta, &[#(#field_names),*], &[#(#access_names),*]) {
                panic!("{}", ::aprumo::decl::Message::new().push(#head).push(attr).push(#tail).push(attr).push(#end).as_str());
            };
        });
    }
    if confirms {
        let personal: Vec<String> = fields
            .iter()
            .filter(|f| f.personal)
            .map(|f| f.name.to_string())
            .collect();
        checks.push(quote! {
            const _: () = if let Some(message) = ::aprumo::decl::personal_unique(#full, &#on_meta, #creates, &[#(#personal),*], &[#(#typed_writes),*]) {
                panic!("{}", message.as_str());
            };
        });
    }
    // The setter of each `access` attribute it declares (and only those).
    let access_impls = writes_access.iter().map(|attr| {
        let attr = attr.to_string();
        let attr_marker =
            quote!(<#on as ::aprumo::run::AttrMarker<{ ::aprumo::decl::name_key(#attr) }>>::Marker);
        quote! {
            impl ::aprumo::run::__sealed::Declared<#attr_marker> for #marker {}
            impl ::aprumo::run::WritesAccess<#attr_marker> for #marker {}
        }
    });

    let unique = |list: Vec<Ident>| {
        let mut out: Vec<Ident> = Vec::new();
        for item in list {
            if !out.contains(&item) {
                out.push(item);
            }
        }
        out
    };
    let cites = unique(cites);
    let cited_types = unique(cited_types);
    let cite_paths = cites
        .iter()
        .map(|l| quote!(<#l as ::aprumo::decl::Link>::PATH));
    let type_paths = cited_types
        .iter()
        .map(|t| quote!(<#t as ::aprumo::decl::Type>::PATH));
    let link_views = cites
        .iter()
        .map(|l| quote!(<#l as ::aprumo::decl::Link>::META));
    let mut created_links: Vec<Ident> = Vec::new();
    for mode in uses.iter().flat_map(|u| &u.modes) {
        if let Mode::Link(link) | Mode::Unlink(link) = mode
            && !created_links.contains(link)
        {
            created_links.push(link.clone());
        }
    }
    let link_paths = created_links
        .iter()
        .map(|l| quote!(<#l as ::aprumo::decl::Link>::PATH));
    let link_metas: Vec<TokenStream> = created_links
        .iter()
        .map(|l| quote!(<#l as ::aprumo::decl::Link>::META))
        .collect();
    let mut removed_links: Vec<Ident> = Vec::new();
    for mode in uses.iter().flat_map(|u| &u.modes) {
        if let Mode::Unlink(link) = mode
            && !removed_links.contains(link)
        {
            removed_links.push(link.clone());
        }
    }
    let unlink_paths = removed_links
        .iter()
        .map(|l| quote!(<#l as ::aprumo::decl::Link>::PATH));

    // The kinds of the Events it may cause (an over-approximation, plan
    // 0.3 RV-22): `self` created or updated, each named write and
    // `<Type>.updated` of its type, each Link created or removed.
    let mut kinds = vec![if creates {
        quote!(::aprumo::decl::EventKind { subject: #on_meta.name, change: "created" })
    } else {
        quote!(::aprumo::decl::EventKind { subject: #on_meta.name, change: "updated" })
    }];
    let mut written_types: Vec<Ident> = vec![on.clone()];
    for (ty, write) in &write_kinds {
        kinds.push(quote!(::aprumo::decl::EventKind { subject: <#ty as ::aprumo::decl::Type>::META.name, change: #write }));
        if !written_types.contains(ty) {
            written_types.push(ty.clone());
            kinds.push(quote!(::aprumo::decl::EventKind { subject: <#ty as ::aprumo::decl::Type>::META.name, change: "updated" }));
        }
    }
    let mut link_kinds: Vec<(Ident, &str)> = Vec::new();
    for mode in uses.iter().flat_map(|u| &u.modes) {
        let (link, change) = match mode {
            Mode::Link(link) => (link, "created"),
            Mode::Unlink(link) => (link, "removed"),
            _ => continue,
        };
        if !link_kinds.iter().any(|(l, c)| l == link && *c == change) {
            link_kinds.push((link.clone(), change));
        }
    }
    for (link, change) in &link_kinds {
        kinds.push(quote!(::aprumo::decl::EventKind { subject: <#link as ::aprumo::decl::Link>::META.name, change: #change }));
    }
    let written_metas = written_types
        .iter()
        .map(|t| quote!(<#t as ::aprumo::decl::Type>::META));
    let snake_on = snake(&on_text);
    let system = callers.iter().any(|c| c == "System");
    let trigger_names: Vec<String> = triggers.iter().map(ToString::to_string).collect();
    // Each handler named in `triggers` exists (`catalog!` checks the list).
    let trigger_checks = triggers.iter().map(|h| {
        quote! {
            const _: () = assert!(
                ::aprumo::decl::same_name(<#h as ::aprumo::handler::Handler>::META.name, stringify!(#h)),
                concat!("`triggers`: write handler `", stringify!(#h), "` by its declared name, not an alias")
            );
        }
    });

    let group_text = group_name.to_string();
    let short_text = short.to_string();
    let caller_kinds = callers.iter().map(|c| principal_kind(&c.to_string()));
    let contact = callers.iter().any(|c| c == "Contact");
    let context_attrs = context.iter().map(|(name, ty)| {
        let (name, ty) = (name.to_string(), Ident::new(ty, on.span()));
        quote!(::aprumo::catalog::Attr { name: #name, ty: ::aprumo::catalog::AttrType::#ty })
    });

    // Typed input.
    let input_doc = format!("Input of `{full}`.");
    let input_fields = fields.iter().map(|f| {
        let name = &f.name;
        let ty = rust_type(&f.kind);
        let ty = if f.optional {
            quote!(::core::option::Option<#ty>)
        } else {
            ty
        };
        let doc = format!("Input field `{name}`.");
        quote!(#[doc = #doc] pub #name: #ty)
    });
    let field_specs = fields.iter().map(|f| {
        let name = f.name.to_string();
        let kind = kind_spec(&f.kind);
        let (optional, personal) = (f.optional, f.personal);
        quote!(::aprumo::run::InputField { name: #name, kind: #kind, optional: #optional, personal: #personal })
    });
    let field_count = fields.len();
    let to_values = fields.iter().enumerate().map(|(i, f)| {
        let name = &f.name;
        let name_text = name.to_string();
        let convert = to_value(&f.kind, quote!(value));
        let value = if f.optional {
            quote! {
                match &self.#name {
                    Some(value) => #convert,
                    None => ::aprumo::run::InputValue::Absent,
                }
            }
        } else {
            quote!({ let value = &self.#name; #convert })
        };
        quote! {
            let value = #value;
            ::aprumo::run::check_field(&FIELDS[#i], &value)?;
            values.insert(#name_text, value);
        }
    });
    let from_values = fields.iter().map(|f| {
        let name = &f.name;
        let name_text = name.to_string();
        let (pattern, value) = from_value(&f.kind);
        if f.optional {
            quote! {
                #name: match values.get(#name_text) {
                    None | Some(::aprumo::run::InputValue::Absent) => None,
                    #pattern => Some(#value),
                    _ => return Err(::aprumo::run::InputError::Shape { field: #name_text }),
                }
            }
        } else {
            quote! {
                #name: match values.get(#name_text) {
                    #pattern => #value,
                    _ => return Err(::aprumo::run::InputError::Shape { field: #name_text }),
                }
            }
        }
    });

    // apply and check, wrapped around the typed handles.
    let given_fields = fields.iter().map(|f| {
        let name = &f.name;
        let ty = rust_type(&f.kind);
        let ty = if f.optional {
            quote!(::core::option::Option<::aprumo::provenance::Input<#ty>>)
        } else {
            quote!(::aprumo::provenance::Input<#ty>)
        };
        let doc = format!("Input field `{name}`, authored by the caller.");
        quote!(#[doc = #doc] pub #name: #ty)
    });
    let given_values = fields.iter().map(|f| {
        let name = &f.name;
        let field = name.to_string();
        if f.optional {
            quote!(#name: #name.map(|v| ::aprumo::provenance::Input::__aprumo_given(#field, v)))
        } else {
            quote!(#name: ::aprumo::provenance::Input::__aprumo_given(#field, #name))
        }
    });
    let field_names: Vec<&Ident> = fields.iter().map(|f| &f.name).collect();
    let given_doc = format!(
        "Input of `{full}` as `apply` and `check` see it: each field an `Input<T>`, authored by the caller."
    );
    let params = quote!(&#self_handle<'_, #marker>, &#given_struct, #(#handle_params),*);
    let args = quote!(&__aprumo_self, &__aprumo_input, #(#handle_args),*);
    let call_apply = match &apply {
        Some(closure) => quote! {
            fn __aprumo_call<F: FnOnce(#params)>(f: F) -> F { f }
            (__aprumo_call(#closure))(#args);
        },
        None => quote!(let _ = (&__aprumo_self, &__aprumo_input, #(&#target_idents),*);),
    };
    let (check_fn, check_spec) = match &check {
        Some(closure) => (
            quote! {
                fn __check(__aprumo_cx: &::aprumo::run::ApplyContext<'_>) -> bool {
                    let Some((__aprumo_self, __aprumo_input, #(#target_idents),*)) = Self::__bind(__aprumo_cx) else {
                        return false;
                    };
                    fn __aprumo_call<F: FnOnce(#params) -> bool>(f: F) -> F { f }
                    (__aprumo_call(#closure))(#args)
                }
            },
            quote!(Some(#marker::__check)),
        ),
        None => (TokenStream::new(), quote!(None)),
    };

    Ok(quote! {
        #[doc = #input_doc]
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct #input_struct {
            #(#input_fields,)*
        }

        impl #input_struct {
            /// The fields the Operation finds Objects by (a handler's
            /// `op!` passes them clean or `.trust`ed).
            #[doc(hidden)]
            pub const __APRUMO_KEYS: &'static [&'static str] = &[#(#keys),*];
        }

        #[doc = #given_doc]
        #[derive(Clone, Debug)]
        pub struct #given_struct {
            #(#given_fields,)*
        }

        impl ::aprumo::run::Input for #input_struct {
            fn values(&self) -> ::core::result::Result<::aprumo::run::InputValues, ::aprumo::run::InputError> {
                const FIELDS: [::aprumo::run::InputField; #field_count] = #marker::FIELDS;
                let mut values = ::aprumo::run::InputValues::new();
                #(#to_values)*
                Ok(values)
            }
            fn from_values(values: &::aprumo::run::InputValues) -> ::core::result::Result<Self, ::aprumo::run::InputError> {
                Ok(Self { #(#from_values,)* })
            }
        }

        #[doc = concat!("Operation `", #full, "`, declared with `define_operation!`.")]
        pub struct #marker;

        // The handles live in a module of their own: `apply` and `check`,
        // written in the app's module, cannot reach their fields.
        #[doc(hidden)]
        #[allow(non_snake_case, unused_imports)]
        mod #hidden {
        use super::*;

        #[doc = concat!("`self` of `", #full, "`.")]
        ///
        /// Its typed setters (`set_<attr>`) come from the type. Reading its
        /// attributes needs a target `self => read` in `uses`. `Op` is the
        /// Operation: an `access` setter exists only for one that declares it.
        pub struct #self_handle<'a, Op> {
            object: &'a ::aprumo::run::Loaded,
            set: <#on as ::aprumo::run::Settable>::Set<'a, Op>,
        }

        impl<'a, Op> #self_handle<'a, Op> {
            #[doc(hidden)]
            pub(super) fn __new(
                object: &'a ::aprumo::run::Loaded,
                set: <#on as ::aprumo::run::Settable>::Set<'a, Op>,
            ) -> Self {
                Self { object, set }
            }
            /// Id of `self`.
            pub fn id(&self) -> ::aprumo::run::Id {
                ::aprumo::run::Id(self.object.id)
            }
        }

        impl<'a, Op> ::core::ops::Deref for #self_handle<'a, Op> {
            type Target = <#on as ::aprumo::run::Settable>::Set<'a, Op>;
            fn deref(&self) -> &Self::Target {
                &self.set
            }
        }

        #(#handle_items)*
        }
        #[allow(unused_imports)]
        pub use #hidden::{#self_handle #(, #handle_names)*};

        impl #marker {
            const FIELDS: [::aprumo::run::InputField; #field_count] = [#(#field_specs),*];
            const META: ::aprumo::decl::OperationMeta = ::aprumo::decl::OperationMeta {
                name: #full,
                short: #short_text,
                on: #on_path,
                group: #group_text,
                sensitive: #sensitive,
                contact: #contact,
                links: &[#(#link_paths),*],
                cites: &[#(#cite_paths),*],
                types: &[#(#type_paths),*],
                nested: &[#(#nested),*],
                link_views: &[#(#link_views),*],
                event: ::aprumo::decl::EventKind { subject: #snake_on, change: #short_text },
                kinds: &[#(#kinds),*],
                structural: ::aprumo::decl::structural_cause(
                    &[#(#link_metas),*],
                    &[#(#written_metas),*],
                    &[#(#nested_ops),*],
                ),
                system: #system,
                triggers: &[#(#trigger_names),*],
                agents: #agents_meta,
                writes_access: &[#(#access_names),*],
                unlinks: &[#(#unlink_paths),*],
                agent_structural: ::aprumo::decl::agent_structural_cause(
                    &[#(#link_metas),*],
                    #on_meta.name,
                    &[#(#access_names),*],
                    &[#(#nested_ops),*],
                ),
            };

            /// Self, input and target handles for `apply` and `check`.
            #[allow(clippy::type_complexity)]
            fn __bind<'a>(
                __aprumo_cx: &'a ::aprumo::run::ApplyContext<'a>,
            ) -> ::core::option::Option<(#self_handle<'a, #marker>, #given_struct, #(#handle_types),*)> {
                let __aprumo_input = match <#input_struct as ::aprumo::run::Input>::from_values(__aprumo_cx.input) {
                    Ok(input) => input,
                    Err(error) => {
                        __aprumo_cx.recorder.fail(error.into());
                        return None;
                    }
                };
                let #input_struct { #(#field_names,)* } = __aprumo_input;
                let __aprumo_input = #given_struct { #(#given_values,)* };
                let __aprumo_self = #self_handle::__new(
                    __aprumo_cx.this,
                    <#on as ::aprumo::run::Settable>::setter::<#marker>(__aprumo_cx.recorder),
                );
                #(#handle_bindings)*
                Some((__aprumo_self, __aprumo_input, #(#target_idents),*))
            }

            fn __apply(__aprumo_cx: &::aprumo::run::ApplyContext<'_>) {
                let Some((__aprumo_self, __aprumo_input, #(#target_idents),*)) = Self::__bind(__aprumo_cx) else {
                    return;
                };
                #call_apply
            }

            #check_fn
        }

        impl ::aprumo::run::Operation for #marker {
            type Input = #input_struct;
            const RUN: ::aprumo::run::Runnable = ::aprumo::run::Runnable {
                meta: #marker::META,
                self_type: &#on_meta,
                creates: #creates,
                input: &#marker::FIELDS,
                targets: &[#(#target_specs),*],
                check: #check_spec,
                apply: #marker::__apply,
                route: #route_spec,
            };
        }

        impl ::aprumo::decl::Write<{ ::aprumo::decl::name_key(#short_text) }> for #on {
            const WRITE: ::aprumo::decl::WriteMeta = ::aprumo::decl::WriteMeta {
                name: #full, is_action: false, can_violate: false, reveals: false, sensitive: #sensitive,
            };
            const OPERATION: ::core::option::Option<::aprumo::decl::OperationMeta> = Some(#marker::META);
            const RUNNABLE: ::core::option::Option<&'static ::aprumo::run::Runnable> =
                Some(&<#marker as ::aprumo::run::Operation>::RUN);
            type Arg = #input_struct;
            fn effect(object: u128, arg: Self::Arg, _: ::aprumo::provenance::Source) -> ::core::result::Result<::aprumo::run::Effect, ::aprumo::run::ApplyError> {
                Ok(::aprumo::run::Effect::Nested {
                    object,
                    run: &<#marker as ::aprumo::run::Operation>::RUN,
                    input: ::aprumo::run::Input::values(&arg)?,
                })
            }
            fn as_delta(_: &Self::Arg) -> ::core::option::Option<::aprumo::run::Delta> {
                None
            }
            fn operation_decl() -> ::core::option::Option<::aprumo::catalog::OperationDecl> {
                Some(::aprumo::catalog::OperationDecl {
                    name: #full,
                    on: #on_text,
                    callers: vec![#(#caller_kinds),*],
                    agents: #agents_meta,
                    sensitive: #sensitive,
                    context: vec![#(#context_attrs),*],
                })
            }
        }

        #(#access_impls)*
        #(#checks)*
        #(#trigger_checks)*
    })
}

/// What `agents:` and `writes_access` refuse here, where the macro alone
/// knows (plan 0.4): `confirm` on a `sensitive` Operation, `confirm` with
/// `writes_access`, an attribute listed twice, and a lookup by a
/// `personal` field under `confirm` (case (a) of `personal` → `unique`).
fn check_agents(
    full: &str,
    (agents, agents_tokens): (AgentsWord, &TokenStream),
    sensitive: bool,
    writes_access: &[Ident],
    uses: &[Use],
    fields: &[Field],
) -> syn::Result<()> {
    for (i, attr) in writes_access.iter().enumerate() {
        if writes_access[..i].contains(attr) {
            return Err(syn::Error::new(
                attr.span(),
                format!("`writes_access` names `{attr}` twice"),
            ));
        }
    }
    if agents != AgentsWord::Confirm {
        return Ok(());
    }
    if sensitive {
        return Err(syn::Error::new_spanned(
            agents_tokens,
            format!(
                "operation `{full}` is `sensitive` and says `agents: confirm`: agents never run `sensitive` Operations, confirmed or not. Write `agents: never`"
            ),
        ));
    }
    if let Some(attr) = writes_access.first() {
        return Err(syn::Error::new(
            attr.span(),
            format!(
                "operation `{full}` writes `{attr}`, an `access` attribute, and says `agents: confirm`: an agent does not write `access` attributes in this release. Write `agents: never`"
            ),
        ));
    }
    for target in uses {
        let Origin::Lookup { input, .. } = &target.path.origin else {
            continue;
        };
        if fields.iter().any(|f| f.name == *input && f.personal) {
            return Err(syn::Error::new(
                input.span(),
                format!(
                    "operation `{full}` is `agents: confirm` and finds `{}` by `input.{input}`, a `personal` field: a proposal would reveal, try by try, whether that value exists. Write `agents: never`. If the target can be found otherwise, find it by `Id` and drop the lookup",
                    target.name
                ),
            ));
        }
    }
    Ok(())
}

/// `a` or `an`, before `word` in a message.
fn article(word: &str) -> &'static str {
    match word.chars().next() {
        Some('A' | 'E' | 'I' | 'O' | 'U' | 'a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    }
}

/// A mode as written, for a message.
fn mode_text(mode: &Mode) -> String {
    match mode {
        Mode::Read => "read".to_owned(),
        Mode::Reference => "reference".to_owned(),
        Mode::Create => "create".to_owned(),
        Mode::Link(link) => format!("link({link})"),
        Mode::Unlink(link) => format!("unlink({link})"),
        Mode::Write { module, short } => format!("{module}.{short}"),
    }
}

/// A target whose path can reach several Objects.
fn is_collection(path: &crate::common::UsePath) -> bool {
    matches!(path.origin, Origin::List { .. })
        || path
            .steps
            .iter()
            .any(|s| matches!(s, Step::Children(_) | Step::Links(_)))
}

fn origin_spec(origin: &Origin) -> TokenStream {
    match origin {
        Origin::SelfObject => quote!(::aprumo::run::Origin::SelfObject),
        Origin::Parent => quote!(::aprumo::run::Origin::Parent),
        Origin::Actor => quote!(::aprumo::run::Origin::Actor),
        Origin::Input(field) => {
            let field = field.to_string();
            quote!(::aprumo::run::Origin::Input(#field))
        }
        Origin::Lookup { ty, attr, input } => {
            let (ty, attr, input) = (ty.to_string(), attr.to_string(), input.to_string());
            quote!(::aprumo::run::Origin::Lookup { type_name: #ty, attr: #attr, input: #input })
        }
        Origin::List { ty, input, max } => {
            let (ty, input) = (ty.to_string(), input.to_string());
            quote!(::aprumo::run::Origin::List { type_name: #ty, input: #input, max: #max })
        }
    }
}

/// Every `input.x` a path names is a declared field of the right kind.
fn check_input_refs(origin: &Origin, fields: &[Field]) -> syn::Result<()> {
    let find = |name: &Ident| fields.iter().find(|f| f.name == *name);
    match origin {
        Origin::Input(name) => match find(name) {
            Some(Field {
                kind: Kind::Id,
                optional: false,
                ..
            }) => Ok(()),
            _ => Err(syn::Error::new(
                name.span(),
                format!("path `input.{name}` needs a required input field `{name}: Id`"),
            )),
        },
        Origin::Lookup { input, .. } => match find(input) {
            Some(Field {
                kind: Kind::Text(_) | Kind::Int,
                optional: false,
                ..
            }) => Ok(()),
            _ => Err(syn::Error::new(
                input.span(),
                format!(
                    "lookup by `input.{input}` needs a required input field `{input}` (Text or Int)"
                ),
            )),
        },
        Origin::List { input, max, .. } => match find(input) {
            Some(Field {
                kind: Kind::Ids(field_max),
                optional: false,
                ..
            }) if field_max == max => Ok(()),
            _ => Err(syn::Error::new(
                input.span(),
                format!(
                    "list path `input.{input}[] ... max {max}` needs a required input field `{input}: [Id] max {max}`"
                ),
            )),
        },
        Origin::SelfObject | Origin::Parent | Origin::Actor => Ok(()),
    }
}

fn parse_input(value: &TokenStream) -> syn::Result<Vec<Field>> {
    let inner = group(value, Delimiter::Brace, "`input: { name: Type, ... }`")?;
    let mut out = Vec::new();
    for (name, spec) in parse_with(inner, entries)? {
        let mut tokens: Vec<TokenTree> = spec.into_iter().collect();
        let optional = matches!(tokens.first(), Some(TokenTree::Punct(p)) if p.as_char() == '?');
        if optional {
            tokens.remove(0);
        }
        let personal = matches!(tokens.last(), Some(TokenTree::Ident(i)) if i == "personal");
        if personal {
            tokens.pop();
        }
        let kind = parse_kind(&tokens, &name)?;
        out.push(Field {
            name,
            optional,
            personal,
            kind,
        });
    }
    Ok(out)
}

/// `Id`, `[Id] max N`, `Text max N`, `Bool`, `Int`, `Money`, `Money(XXX)`,
/// `Money+`, `Money(XXX)+`, `Qty`, `Qty+`.
fn parse_kind(tokens: &[TokenTree], name: &Ident) -> syn::Result<Kind> {
    let text = tokens
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    let bad = || {
        syn::Error::new(
            name.span(),
            format!(
                "input field `{name}`: `{text}` is not an input type (Id, [Id] max N, Text max N, Bool, Int, Money(XXX), Money(XXX)+, Qty, Qty+)"
            ),
        )
    };
    let max_of = |rest: &[TokenTree]| -> syn::Result<u32> {
        match rest {
            [TokenTree::Ident(word), TokenTree::Literal(n)] if word == "max" => {
                let n: syn::LitInt = syn::parse2(TokenTree::Literal(n.clone()).into())?;
                n.base10_parse()
            }
            _ => Err(syn::Error::new(
                name.span(),
                format!("input field `{name}`: write its maximum (`max N`): no limit is implicit"),
            )),
        }
    };
    let plus = |rest: &[TokenTree]| matches!(rest, [TokenTree::Punct(p)] if p.as_char() == '+');
    match tokens {
        [TokenTree::Group(g), rest @ ..]
            if g.delimiter() == Delimiter::Bracket && g.stream().to_string() == "Id" =>
        {
            Ok(Kind::Ids(max_of(rest)?))
        }
        [TokenTree::Ident(word), rest @ ..] => match word.to_string().as_str() {
            "Id" if rest.is_empty() => Ok(Kind::Id),
            "Bool" if rest.is_empty() => Ok(Kind::Bool),
            "Int" if rest.is_empty() => Ok(Kind::Int),
            "Text" => Ok(Kind::Text(max_of(rest)?)),
            "Qty" if rest.is_empty() => Ok(Kind::Qty),
            "Qty" if plus(rest) => Ok(Kind::QtyDelta),
            "Money" => {
                let (currency, rest) = match rest {
                    [TokenTree::Group(g), rest @ ..] if g.delimiter() == Delimiter::Parenthesis => {
                        (Some(syn::parse2::<Ident>(g.stream())?), rest)
                    }
                    _ => (None, rest),
                };
                if rest.is_empty() {
                    Ok(Kind::Money(currency))
                } else if plus(rest) {
                    Ok(Kind::MoneyDelta(currency))
                } else {
                    Err(bad())
                }
            }
            _ => Err(bad()),
        },
        _ => Err(bad()),
    }
}

fn rust_type(kind: &Kind) -> TokenStream {
    match kind {
        Kind::Id => quote!(::aprumo::run::Id),
        Kind::Ids(_) => quote!(::std::vec::Vec<::aprumo::run::Id>),
        Kind::Text(_) => quote!(::std::string::String),
        Kind::Bool => quote!(bool),
        Kind::Int => quote!(i64),
        Kind::Money(_) => quote!(::aprumo::money::Money),
        Kind::MoneyDelta(_) => quote!(::aprumo::money::MoneyDelta),
        Kind::Qty => quote!(::aprumo::money::Qty),
        Kind::QtyDelta => quote!(::aprumo::money::QtyDelta),
    }
}

fn kind_spec(kind: &Kind) -> TokenStream {
    let currency = |c: &Option<Ident>| match c {
        Some(code) => {
            let code = code.to_string();
            quote!(Some(#code))
        }
        None => quote!(None),
    };
    match kind {
        Kind::Id => quote!(::aprumo::run::InputKind::Id),
        Kind::Ids(max) => quote!(::aprumo::run::InputKind::Ids { max: #max }),
        Kind::Text(max) => quote!(::aprumo::run::InputKind::Text { max: #max }),
        Kind::Bool => quote!(::aprumo::run::InputKind::Bool),
        Kind::Int => quote!(::aprumo::run::InputKind::Int),
        Kind::Money(c) => {
            let c = currency(c);
            quote!(::aprumo::run::InputKind::Money(#c))
        }
        Kind::MoneyDelta(c) => {
            let c = currency(c);
            quote!(::aprumo::run::InputKind::MoneyDelta(#c))
        }
        Kind::Qty => quote!(::aprumo::run::InputKind::Qty),
        Kind::QtyDelta => quote!(::aprumo::run::InputKind::QtyDelta),
    }
}

/// Converts `value` (a reference to the field's Rust value) to an
/// `InputValue`.
fn to_value(kind: &Kind, value: TokenStream) -> TokenStream {
    match kind {
        Kind::Id => quote!(::aprumo::run::InputValue::Id(#value.0)),
        Kind::Ids(_) => {
            quote!(::aprumo::run::InputValue::Ids(#value.iter().map(|id| id.0).collect()))
        }
        Kind::Text(_) => {
            quote!(::aprumo::run::InputValue::Value(::aprumo::run::Value::Text(#value.clone())))
        }
        Kind::Bool => quote!(::aprumo::run::InputValue::Value(::aprumo::run::Value::Bool(*#value))),
        Kind::Int => quote!(::aprumo::run::InputValue::Value(::aprumo::run::Value::Int(*#value))),
        Kind::Money(_) => {
            quote!(::aprumo::run::InputValue::Value(::aprumo::run::Value::Money(*#value)))
        }
        Kind::MoneyDelta(_) => quote!(::aprumo::run::InputValue::MoneyDelta(*#value)),
        Kind::Qty => quote!(::aprumo::run::InputValue::Value(::aprumo::run::Value::Qty(*#value))),
        Kind::QtyDelta => quote!(::aprumo::run::InputValue::QtyDelta(*#value)),
    }
}

/// A pattern over `Option<&InputValue>` and the expression it yields.
fn from_value(kind: &Kind) -> (TokenStream, TokenStream) {
    let v = quote!(::aprumo::run::Value);
    let iv = quote!(::aprumo::run::InputValue);
    match kind {
        Kind::Id => (quote!(Some(#iv::Id(id))), quote!(::aprumo::run::Id(*id))),
        Kind::Ids(_) => (
            quote!(Some(#iv::Ids(ids))),
            quote!(ids.iter().map(|id| ::aprumo::run::Id(*id)).collect()),
        ),
        Kind::Text(_) => (
            quote!(Some(#iv::Value(#v::Text(text)))),
            quote!(text.clone()),
        ),
        Kind::Bool => (quote!(Some(#iv::Value(#v::Bool(b)))), quote!(*b)),
        Kind::Int => (quote!(Some(#iv::Value(#v::Int(n)))), quote!(*n)),
        Kind::Money(_) => (quote!(Some(#iv::Value(#v::Money(m)))), quote!(*m)),
        Kind::MoneyDelta(_) => (quote!(Some(#iv::MoneyDelta(d))), quote!(*d)),
        Kind::Qty => (quote!(Some(#iv::Value(#v::Qty(q)))), quote!(*q)),
        Kind::QtyDelta => (quote!(Some(#iv::QtyDelta(d))), quote!(*d)),
    }
}

fn parse_context(value: &TokenStream) -> syn::Result<Vec<(Ident, &'static str)>> {
    let inner = group(value, Delimiter::Brace, "`context: { name: Type, ... }`")?;
    let mut out = Vec::new();
    for (name, ty) in parse_with(inner, entries)? {
        if name == "via" {
            return Err(syn::Error::new(
                name.span(),
                "`via` is the base's context attribute (`direct` or `handler`): name this one otherwise",
            ));
        }
        if name == "confirmed_by" {
            return Err(syn::Error::new(
                name.span(),
                "`confirmed_by` is the base's context attribute (who confirmed a confirmed call): name this one otherwise",
            ));
        }
        let ty: Ident = syn::parse2(ty)?;
        let Some((_, cedar)) = CONTEXT_TYPES.iter().find(|(dsl, _)| ty == dsl) else {
            return Err(syn::Error::new(
                ty.span(),
                "context attributes are Bool, Int or Text",
            ));
        };
        out.push((name, *cedar));
    }
    Ok(out)
}

fn parse_uses(value: &TokenStream) -> syn::Result<Vec<Use>> {
    let inner = group(
        value,
        Delimiter::Brace,
        "`uses: { name: path => modes, ... }`",
    )?;
    let mut out = Vec::new();
    for (name, spec) in parse_with(inner, entries)? {
        if name.to_string().starts_with("__aprumo") {
            return Err(syn::Error::new(
                name.span(),
                "names starting with `__aprumo` are reserved",
            ));
        }
        let (path, modes) = split_arrow(spec, &name)?;
        let path = parse_path(path)?;
        let modes = split_top(modes, '+')
            .into_iter()
            .map(|mode| parse_mode(mode, &name))
            .collect::<syn::Result<Vec<_>>>()?;
        out.push(Use { name, path, modes });
    }
    Ok(out)
}

/// Splits `path => modes` at the top-level `=>`.
fn split_arrow(spec: TokenStream, name: &Ident) -> syn::Result<(TokenStream, TokenStream)> {
    let tokens: Vec<TokenTree> = spec.into_iter().collect();
    for i in 0..tokens.len().saturating_sub(1) {
        let (TokenTree::Punct(a), TokenTree::Punct(b)) = (&tokens[i], &tokens[i + 1]) else {
            continue;
        };
        if a.as_char() == '=' && b.as_char() == '>' {
            let path = tokens[..i].iter().cloned().collect();
            let modes = tokens[i + 2..].iter().cloned().collect();
            return Ok((path, modes));
        }
    }
    Err(syn::Error::new(
        name.span(),
        format!("write `{name}: <path> => <modes>`"),
    ))
}

fn parse_mode(tokens: TokenStream, target: &Ident) -> syn::Result<Mode> {
    let text = tokens.to_string();
    parse_with(tokens, |input| {
        let word: Ident = syn::ext::IdentExt::parse_any(input)?;
        let mode = match word.to_string().as_str() {
            "read" => Mode::Read,
            "reference" => Mode::Reference,
            "create" => Mode::Create,
            "link" | "unlink" => {
                let args;
                syn::parenthesized!(args in input);
                let link: Ident = args.parse()?;
                if word == "link" {
                    Mode::Link(link)
                } else {
                    Mode::Unlink(link)
                }
            }
            _ if input.peek(Token![.]) => {
                input.parse::<Token![.]>()?;
                let short: Ident = input.parse()?;
                Mode::Write {
                    module: word,
                    short,
                }
            }
            _ => {
                return Err(syn::Error::new(
                    word.span(),
                    format!(
                        "mode `{text}` on target `{target}`: a write to another target names an action or Operation (`<type>.<action>`); modes are read, reference, create, link(L), unlink(L) and named writes"
                    ),
                ));
            }
        };
        if !input.is_empty() {
            return Err(input.error(format!("unexpected tokens in mode `{text}`")));
        }
        Ok(mode)
    })
}

/// The first Link a target's modes create or remove.
fn created_or_removed(modes: &[Mode]) -> Option<&Ident> {
    modes.iter().find_map(|m| match m {
        Mode::Link(link) | Mode::Unlink(link) => Some(link),
        _ => None,
    })
}

/// `expose: http`, `expose: http(path: "/...")` or `expose: none`.
fn parse_expose(value: &TokenStream) -> syn::Result<Option<Option<String>>> {
    parse_with(value.clone(), |input| {
        let word: Ident = input.parse()?;
        match word.to_string().as_str() {
            "none" => Ok(None),
            "http" if input.is_empty() => Ok(Some(None)),
            "http" => {
                let args;
                syn::parenthesized!(args in input);
                let key: Ident = args.parse()?;
                if key != "path" {
                    return Err(syn::Error::new(key.span(), "write `http(path: \"/...\")`"));
                }
                args.parse::<Token![:]>()?;
                let path: syn::LitStr = args.parse()?;
                Ok(Some(Some(path.value())))
            }
            _ => Err(syn::Error::new(
                word.span(),
                "expose is `http`, `http(path: \"/...\")` or `none`",
            )),
        }
    })
}

/// A written route: under `/r/{root}`, plain segments of `a-z`, `0-9`, `_`
/// and `-`, and `{id}` exactly when `self` exists.
fn check_route(path: &str, creates: bool, short: &Ident) -> syn::Result<()> {
    let segments: Vec<&str> = path.split('/').collect();
    let plain = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    };
    let well_formed = path.starts_with('/')
        && segments.iter().skip(1).all(|s| *s == "{id}" || plain(s))
        && segments.iter().filter(|s| **s == "{id}").count() == usize::from(!creates);
    if well_formed {
        return Ok(());
    }
    Err(syn::Error::new(
        short.span(),
        format!(
            "route `{path}`: segments of a-z, 0-9, `_`, `-`, starting with `/`, and `{{id}}` once when the Operation runs on an existing Object (never when it creates)"
        ),
    ))
}

/// `apply` and `check` as written, refusing any name that starts with
/// `__aprumo`: those are the base's (`Input::__aprumo_given` wraps an
/// input field), never the app's.
// Refs: review R4.
fn no_reserved(tokens: TokenStream) -> syn::Result<TokenStream> {
    for token in tokens.clone() {
        match token {
            proc_macro2::TokenTree::Ident(ident)
                if syn::ext::IdentExt::unraw(&ident)
                    .to_string()
                    .to_ascii_lowercase()
                    .starts_with("__aprumo") =>
            {
                return Err(syn::Error::new(
                    ident.span(),
                    "names starting with `__aprumo` are reserved: `apply` and `check` take values from the input, the targets and `view().with_authors()`",
                ));
            }
            proc_macro2::TokenTree::Group(group) => {
                no_reserved(group.stream())?;
            }
            _ => {}
        }
    }
    Ok(tokens)
}
