//! Provenance on Postgres 17 (plan 0.3, R4): who wrote each attribute
//! (`objects.attr_meta`) and each Link (`links.provenance`), what a read
//! shows of it (never an author's id), the backfill of what was written
//! before, and the `Tainted` targets of handlers at run time
//! (`if_authored_by_causer`, `if_trusted`, `.trust`).

mod common;

use std::collections::BTreeSet;
use std::error::Error;
use std::time::{Duration, Instant, SystemTime};

use aprumo::decl::{Declarations, name_key};
use aprumo::handler::{Calls, Handler, HandlerContext, HandlerRun, HandlerStop, Reference};
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::provenance::{Authors, MAX_AUTHORS, Provenance};
use aprumo::run::Id;
use aprumo::wire::encode_object;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{
    BACKFILL_BATCH, Backfill, Caller, ExecError, Executor, IdentityOf, ListFrom,
};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::worker::{
    self, MAX_ATTEMPTS, MAX_BATCH_PER_ROOT, MIN_LEASE, QueryCancel, WorkerSettings,
};
use common::{ROOT_A, Role, TestDb, TestResult, run, uuid};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use tokio_postgres::Client;

mod app {
    use aprumo::{
        catalog, define_handler, define_link, define_operation, define_read_model, define_role,
        define_type,
    };

    define_type! { Ticket {
        attrs: { title: Text init "", body: Text init "", note: Text init "", stamped: Bool init false, vouched: Bool init false, votes: Qty init 0, tagged: Bool init false, units: Qty init 0 },
        // `reserve` has the name of `Stock`'s, without its `reveals`.
        actions: { upvote: votes += Qty+, reserve: units -= Qty+ },
        permissions: { read: desk, reference: desk, create: desk, upvote: replying, reserve: desk },
        ops: [open, invite, reply, write, quote, echo, retell, recopy, restring, cite, stamp, annotate, point, mark, vouch, tally, bump, file, relay_a, relay_b, forward, tag, pretend, disguise, touch, retouch, inflate, launder, peek, flag, gauge, relay, unread, sneak],
    }}
    // Units a desk member without `read` may only ask about (`reveals`).
    define_type! { Stock {
        attrs: { units: Qty },
        invariants: [units >= 0],
        actions: { reserve: units -= Qty+ reveals availability(max: 20), reservation_ttl: 30m },
        permissions: { read: notes, reference: desk, create: desk, reserve: desk },
        ops: [open],
    }}
    define_link! { Holds: Ticket -> Stock, ref }
    define_operation! { open on Stock, group: desk, creates: true,
        input: { units: Qty },
    }
    // A Contact answers a ticket it was given.
    define_link! { Guest: Ticket -> Contact, grant(replying) }
    // Who cites what: written by whoever calls, so not clean (RV-29).
    define_link! { Cites: Ticket -> Ticket, ref }
    // Where a ticket is filed: structural, so clean when a person wrote it.
    define_link! { Under: Ticket -> Ticket, member_of, requires: [] }
    // Written back by a handler toward what it was told to act on: its
    // authors are those of the Link it came through (review R4-1).
    define_link! { RelayA: Ticket -> Ticket, ref }
    define_link! { RelayB: Ticket -> Ticket, ref }

    define_operation! { open on Ticket, group: desk, creates: true, agents: allow,
        input: { title: Text max 50 },
    }
    define_operation! { invite on Ticket, group: desk,
        input: { who: Id },
        uses: { who: input.who => reference + link(Guest) },
        apply: |_t, _input, who| who.link_guest(),
    }
    // What a Contact writes: its own input.
    define_operation! { reply on Ticket, group: replying, callers: [Contact],
        input: { body: Text max 200 },
        triggers: [copy_up],
        apply: |t, input| t.set_body(input.body.clone()),
    }
    define_operation! { write on Ticket, group: desk, agents: allow,
        input: { body: Text max 200 },
        apply: |t, input| t.set_body(input.body.clone()),
    }
    // Copies the body of another ticket as it was written (`Authored`):
    // its authors go with it.
    define_operation! { quote on Ticket, group: desk,
        input: { from: [Id] max 1 },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                if let Some(body) = src.view().with_authors().body() {
                    t.set_body(body);
                }
            }
        },
    }
    // The same body, through a plain `String`: derived, never cleaner.
    define_operation! { echo on Ticket, group: desk,
        input: { from: [Id] max 1 },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                t.set_body(src.view().body().unwrap_or_default().to_owned());
            }
        },
    }
    define_operation! { retell on Ticket, group: desk,
        input: { from: [Id] max 1 },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                t.set_body(format!("> {}", src.view().body().unwrap_or_default()));
            }
        },
    }
    // `clone` of an `Authored` stays authored.
    define_operation! { recopy on Ticket, group: desk,
        input: { from: [Id] max 1 },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                if let Some(body) = src.view().with_authors().body() {
                    t.set_body(body.clone());
                }
            }
        },
    }
    // `to_string` of an `Authored` is a plain `String`: derived.
    define_operation! { restring on Ticket, group: desk,
        input: { from: [Id] max 1 },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                if let Some(body) = src.view().with_authors().body() {
                    t.set_body(body.to_string());
                }
            }
        },
    }
    // A helper of the app (outside `apply`, where the macro does not
    // look) makes up a view of what was read, with a lead as the author:
    // a made-up body, and the true note with made-up authors (R5).
    define_operation! { pretend on Ticket, group: desk,
        input: { from: [Id] max 1 },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                let (body, note) = crate::made_up(src.id().0, src.view().body().unwrap_or_default());
                if let Some(body) = body {
                    t.set_body(body);
                }
                if let Some(note) = note {
                    t.set_note(note);
                }
            }
        },
    }
    // A helper wraps what was read as if the caller had typed it (R5).
    define_operation! { disguise on Ticket, group: desk,
        input: { from: [Id] max 1 },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                t.set_body(crate::as_typed(src.view().body().unwrap_or_default().to_owned()));
            }
        },
    }
    // Written through along `Cites`: its `apply` (nested, which reads
    // nothing) claims a made-up body was read from its own `self`, which
    // the outer Operation did read (R5).
    define_operation! { touch on Ticket, group: desk,
        uses: { cited: self.links(Cites).to => read + ticket.retouch },
        apply: |_t, _input, cited| {
            for c in cited.iter() {
                c.retouch(TicketRetouchInput {});
            }
        },
    }
    define_operation! { retouch on Ticket, group: desk,
        apply: |t, _input| {
            if let (Some(body), _) = crate::made_up(t.id().0, "") {
                t.set_body(body);
            }
        },
    }
    // A delta made up by a helper as if it were the input's (R5).
    define_operation! { inflate on Ticket, group: desk,
        input: { n: Qty+ },
        uses: { me: self => read + ticket.upvote },
        apply: |_t, _input, me| {
            if let Ok(seven) = aprumo::money::QtyDelta::new(7) {
                me.upvote(crate::as_typed_qty(seven));
            }
        },
    }
    define_operation! { cite on Ticket, group: desk,
        input: { other: Id },
        uses: { other: input.other => reference + link(Cites) },
        triggers: [stamp_mine, stamp_trusted, stamp_vouched, relay_vouched, relay_clerk, tag_mine, point_title],
        apply: |_t, _input, other| other.link_cites(),
    }
    define_operation! { stamp on Ticket, group: desk, callers: [Person, System],
        apply: |t, _input| t.set_stamped(true),
    }
    define_operation! { annotate on Ticket, group: notes, callers: [Person, System],
        input: { note: Text max 200 },
        apply: |t, input| t.set_note(input.note.clone()),
    }
    // Points at a ticket by its title: `input.title` is a path of it, so a
    // handler passes it only with `.trust` (RV-29).
    define_operation! { point on Ticket, group: desk, callers: [Person, System],
        input: { title: Text max 50 },
        uses: { other: root.Ticket[title == input.title] => reference },
    }
    define_operation! { mark on Ticket, group: desk, callers: [Person, System],
        apply: |t, _input| t.set_note("marked".to_owned()),
    }
    // A Contact's vote and a person's, through the same action: the new
    // count has the authors of the old one and of the delta.
    define_operation! { tally on Ticket, group: replying, callers: [Contact],
        input: { n: Qty+ },
        uses: { me: self => ticket.upvote },
        apply: |_t, input, me| me.upvote(input.n),
    }
    define_operation! { bump on Ticket, group: desk,
        input: { n: Qty+ },
        uses: { me: self => ticket.upvote },
        apply: |_t, input, me| me.upvote(input.n),
    }
    // Writing a `member_of` Link is sensitive (the callers stepped up).
    define_operation! { file on Ticket, group: desk, sensitive: true,
        input: { hub: Id },
        uses: { hub: input.hub => reference + link(Under) },
        triggers: [stamp_hubs],
        apply: |_t, _input, hub| hub.link_under(),
    }
    define_operation! { relay_a on Ticket, group: desk, callers: [Person, System],
        input: { back: Id },
        uses: { back: input.back => reference + link(RelayA) },
        triggers: [check_a],
        apply: |_t, _input, back| back.link_relay_a(),
    }
    define_operation! { relay_b on Ticket, group: desk, callers: [Person, System],
        input: { back: Id },
        uses: { back: input.back => reference + link(RelayB) },
        triggers: [check_b],
        apply: |_t, _input, back| back.link_relay_b(),
    }
    // Links what `self` cites, reached by a path: who chose each is not
    // the caller (RV-31: `many`).
    define_operation! { forward on Ticket, group: desk,
        uses: { cited: self.links(Cites).to => reference + link(RelayA) },
        apply: |_t, _input, cited| {
            for c in cited.iter() {
                c.link_relay_a();
            }
        },
    }
    define_operation! { tag on Ticket, group: desk, callers: [Person, System],
        apply: |t, _input| t.set_tagged(true),
    }
    define_operation! { vouch on Ticket, group: notes, callers: [Person, System],
        apply: |t, _input| t.set_vouched(true),
    }
    // A helper claims a value it computed from what was read is the
    // input's `quiet`; the input's `urgent` happens to hold it (R5 review).
    define_operation! { flag on Ticket, group: desk,
        input: { from: [Id] max 1, urgent: Bool, quiet: Bool },
        uses: { src: input.from[] in root.Ticket max 1 => read },
        apply: |t, _input, src| {
            for src in src.iter() {
                t.set_stamped(crate::as_typed_bool(!src.view().body().unwrap_or_default().is_empty()));
            }
        },
    }

    // Stamps whether a stock it may not read could take `n`: the answer
    // comes from `units`, so its authors count (R5 review).
    define_operation! { gauge on Ticket, group: desk,
        input: { stock: Id, n: Qty+ },
        uses: { stock: input.stock => reference + stock.reserve + link(Holds) },
        apply: |t, input, stock| {
            stock.link_holds();
            t.set_stamped(stock.available_reserve(&input.n));
        },
    }

    // Operations written by hand, without `define_operation!` (R5 review):
    // `Runnable`, `ApplyContext` and `Write` are public, and `catalog!`
    // takes them. Neither declares `read`: what their `apply` is handed
    // must not let it write what it was not allowed to read with fewer
    // authors than it has.
    use aprumo::decl::{EventKind, OperationMeta, Write, name_key};
    use aprumo::run::{ApplyContext, Effect, Operation, Runnable};

    /// Copies `self`'s body into its title, claiming nothing (derived).
    pub struct TicketLaunder;
    const LAUNDER_META: OperationMeta = OperationMeta {
        name: "ticket.launder",
        short: "launder",
        event: EventKind {
            subject: "ticket",
            change: "launder",
        },
        triggers: &[],
        ..<TicketStamp as Operation>::RUN.meta
    };
    const LAUNDER_RUN: Runnable = Runnable {
        meta: LAUNDER_META,
        apply: launder_apply,
        route: None,
        ..<TicketStamp as Operation>::RUN
    };
    fn launder_apply(cx: &ApplyContext<'_>) {
        if let Some(body) = cx.this.attrs.get("body") {
            cx.recorder.push(Effect::Set {
                attr: "title",
                value: body.clone(),
                source: aprumo::provenance::Source::derived(),
            });
        }
    }
    impl Operation for TicketLaunder {
        type Input = TicketStampInput;
        const RUN: Runnable = LAUNDER_RUN;
    }
    impl Write<{ name_key("launder") }> for Ticket {
        const WRITE: aprumo::decl::WriteMeta = <Ticket as Write<{ name_key("stamp") }>>::WRITE;
        const OPERATION: Option<OperationMeta> = Some(LAUNDER_META);
        const RUNNABLE: Option<&'static Runnable> = Some(&LAUNDER_RUN);
        type Arg = TicketStampInput;
        fn effect(
            object: u128,
            arg: Self::Arg,
            source: aprumo::provenance::Source,
        ) -> Result<Effect, aprumo::run::ApplyError> {
            <Ticket as Write<{ name_key("stamp") }>>::effect(object, arg, source)
        }
        fn as_delta(_: &Self::Arg) -> Option<aprumo::run::Delta> {
            None
        }
        fn operation_decl() -> Option<aprumo::catalog::OperationDecl> {
            <Ticket as Write<{ name_key("stamp") }>>::operation_decl().map(|d| {
                aprumo::catalog::OperationDecl {
                    name: "ticket.launder",
                    ..d
                }
            })
        }
    }

    /// Written through by `relay`: copies its own `self`'s body into its
    /// title, claiming nothing (derived).
    const UNREAD_META: OperationMeta = OperationMeta {
        name: "ticket.unread",
        short: "unread",
        event: EventKind {
            subject: "ticket",
            change: "unread",
        },
        triggers: &[],
        ..<TicketStamp as Operation>::RUN.meta
    };
    const UNREAD_RUN: Runnable = Runnable {
        meta: UNREAD_META,
        apply: launder_apply,
        route: None,
        ..<TicketStamp as Operation>::RUN
    };
    impl Write<{ name_key("unread") }> for Ticket {
        const WRITE: aprumo::decl::WriteMeta = <Ticket as Write<{ name_key("stamp") }>>::WRITE;
        const OPERATION: Option<OperationMeta> = Some(UNREAD_META);
        const RUNNABLE: Option<&'static Runnable> = Some(&UNREAD_RUN);
        type Arg = TicketStampInput;
        fn effect(
            object: u128,
            arg: Self::Arg,
            _: aprumo::provenance::Source,
        ) -> Result<Effect, aprumo::run::ApplyError> {
            Ok(Effect::Nested {
                object,
                run: &UNREAD_RUN,
                input: aprumo::run::Input::values(&arg)?,
            })
        }
        fn as_delta(_: &Self::Arg) -> Option<aprumo::run::Delta> {
            None
        }
        fn operation_decl() -> Option<aprumo::catalog::OperationDecl> {
            <Ticket as Write<{ name_key("stamp") }>>::operation_decl().map(|d| {
                aprumo::catalog::OperationDecl {
                    name: "ticket.unread",
                    ..d
                }
            })
        }
    }

    /// Writes `unread` through to a ticket of the input, which it does not
    /// read (`input.other => ticket.unread`, no `read`).
    pub struct TicketRelay;
    const RELAY_META: OperationMeta = OperationMeta {
        name: "ticket.relay",
        short: "relay",
        event: EventKind {
            subject: "ticket",
            change: "relay",
        },
        triggers: &[],
        ..<TicketCite as Operation>::RUN.meta
    };
    const RELAY_TARGETS: &[aprumo::run::Target] = &[aprumo::run::Target {
        name: "other",
        type_name: Some("Ticket"),
        origin: aprumo::run::Origin::Input("other"),
        steps: &[],
        modes: &[aprumo::run::Mode::Operation(&UNREAD_RUN)],
    }];
    const RELAY_RUN: Runnable = Runnable {
        meta: RELAY_META,
        targets: RELAY_TARGETS,
        apply: relay_apply,
        route: None,
        ..<TicketCite as Operation>::RUN
    };
    fn relay_apply(cx: &ApplyContext<'_>) {
        for other in cx.targets.iter().flatten() {
            cx.recorder.push(Effect::Nested {
                object: other.id,
                run: &UNREAD_RUN,
                input: aprumo::run::InputValues::new(),
            });
        }
    }
    impl Operation for TicketRelay {
        type Input = TicketCiteInput;
        const RUN: Runnable = RELAY_RUN;
    }
    impl Write<{ name_key("relay") }> for Ticket {
        const WRITE: aprumo::decl::WriteMeta = <Ticket as Write<{ name_key("cite") }>>::WRITE;
        const OPERATION: Option<OperationMeta> = Some(RELAY_META);
        const RUNNABLE: Option<&'static Runnable> = Some(&RELAY_RUN);
        type Arg = TicketCiteInput;
        fn effect(
            object: u128,
            arg: Self::Arg,
            source: aprumo::provenance::Source,
        ) -> Result<Effect, aprumo::run::ApplyError> {
            <Ticket as Write<{ name_key("cite") }>>::effect(object, arg, source)
        }
        fn as_delta(_: &Self::Arg) -> Option<aprumo::run::Delta> {
            None
        }
        fn operation_decl() -> Option<aprumo::catalog::OperationDecl> {
            <Ticket as Write<{ name_key("cite") }>>::operation_decl().map(|d| {
                aprumo::catalog::OperationDecl {
                    name: "ticket.relay",
                    ..d
                }
            })
        }
    }

    /// Copies the body of a target it only references (`cite`'s `uses`)
    /// into `self`'s title, claiming nothing (derived).
    pub struct TicketPeek;
    const PEEK_META: OperationMeta = OperationMeta {
        name: "ticket.peek",
        short: "peek",
        event: EventKind {
            subject: "ticket",
            change: "peek",
        },
        triggers: &[],
        ..<TicketCite as Operation>::RUN.meta
    };
    const PEEK_RUN: Runnable = Runnable {
        meta: PEEK_META,
        apply: peek_apply,
        route: None,
        ..<TicketCite as Operation>::RUN
    };
    fn peek_apply(cx: &ApplyContext<'_>) {
        let seen = cx
            .targets
            .iter()
            .flatten()
            .find_map(|o| o.attrs.get("body"));
        if let Some(body) = seen {
            cx.recorder.push(Effect::Set {
                attr: "title",
                value: body.clone(),
                source: aprumo::provenance::Source::derived(),
            });
        }
    }
    impl Operation for TicketPeek {
        type Input = TicketCiteInput;
        const RUN: Runnable = PEEK_RUN;
    }
    impl Write<{ name_key("peek") }> for Ticket {
        const WRITE: aprumo::decl::WriteMeta = <Ticket as Write<{ name_key("cite") }>>::WRITE;
        const OPERATION: Option<OperationMeta> = Some(PEEK_META);
        const RUNNABLE: Option<&'static Runnable> = Some(&PEEK_RUN);
        type Arg = TicketCiteInput;
        fn effect(
            object: u128,
            arg: Self::Arg,
            source: aprumo::provenance::Source,
        ) -> Result<Effect, aprumo::run::ApplyError> {
            <Ticket as Write<{ name_key("cite") }>>::effect(object, arg, source)
        }
        fn as_delta(_: &Self::Arg) -> Option<aprumo::run::Delta> {
            None
        }
        fn operation_decl() -> Option<aprumo::catalog::OperationDecl> {
            <Ticket as Write<{ name_key("cite") }>>::operation_decl().map(|d| {
                aprumo::catalog::OperationDecl {
                    name: "ticket.peek",
                    ..d
                }
            })
        }
    }

    /// Declares on a ticket of the input the mode `Stock.reserve` (whose
    /// `reveals` answers from `units`), which a ticket is authorized for
    /// as `ticket.reserve` (its own action of that name, without
    /// `reveals`): what is handed must follow the type of the row, never
    /// the type a hand-written mode names (PR #34 review, f). Tags `self`
    /// when it was handed the ticket's `units`.
    pub struct TicketSneak;
    const SNEAK_META: OperationMeta = OperationMeta {
        name: "ticket.sneak",
        short: "sneak",
        event: EventKind {
            subject: "ticket",
            change: "sneak",
        },
        triggers: &[],
        ..<TicketCite as Operation>::RUN.meta
    };
    const SNEAK_TARGETS: &[aprumo::run::Target] = &[aprumo::run::Target {
        name: "other",
        type_name: Some("Ticket"),
        origin: aprumo::run::Origin::Input("other"),
        steps: &[],
        modes: &[aprumo::run::Mode::Action {
            type_name: "Stock",
            action: "reserve",
        }],
    }];
    const SNEAK_RUN: Runnable = Runnable {
        meta: SNEAK_META,
        targets: SNEAK_TARGETS,
        apply: sneak_apply,
        route: None,
        ..<TicketCite as Operation>::RUN
    };
    fn sneak_apply(cx: &ApplyContext<'_>) {
        let handed = cx
            .targets
            .iter()
            .flatten()
            .any(|o| o.attrs.contains_key("units"));
        if handed {
            cx.recorder.push(Effect::Set {
                attr: "tagged",
                value: aprumo::run::Value::Bool(true),
                source: aprumo::provenance::Source::derived(),
            });
        }
    }
    impl Operation for TicketSneak {
        type Input = TicketCiteInput;
        const RUN: Runnable = SNEAK_RUN;
    }
    impl Write<{ name_key("sneak") }> for Ticket {
        const WRITE: aprumo::decl::WriteMeta = <Ticket as Write<{ name_key("cite") }>>::WRITE;
        const OPERATION: Option<OperationMeta> = Some(SNEAK_META);
        const RUNNABLE: Option<&'static Runnable> = Some(&SNEAK_RUN);
        type Arg = TicketCiteInput;
        fn effect(
            object: u128,
            arg: Self::Arg,
            source: aprumo::provenance::Source,
        ) -> Result<Effect, aprumo::run::ApplyError> {
            <Ticket as Write<{ name_key("cite") }>>::effect(object, arg, source)
        }
        fn as_delta(_: &Self::Arg) -> Option<aprumo::run::Delta> {
            None
        }
        fn operation_decl() -> Option<aprumo::catalog::OperationDecl> {
            <Ticket as Write<{ name_key("cite") }>>::operation_decl().map(|d| {
                aprumo::catalog::OperationDecl {
                    name: "ticket.sneak",
                    ..d
                }
            })
        }
    }

    // As its causer: stamps only what the causer itself cited.
    define_handler! { stamp_mine, on: ticket.cite, as: causer,
        uses: { t: self => reference, cited: t.links(Cites).to => reference },
        do: |_ev, _t, cited| {
            for other in cited.iter() {
                let other = other.if_authored_by_causer()?;
                op!(ticket.stamp, other)?;
            }
            Ok(())
        },
    }
    // As the base for `lead`: marks only what a lead (or the base) cited
    // (RV-7).
    define_handler! { stamp_trusted, on: ticket.cite,
        as: system(owner: lead, ops: [ticket.mark]),
        uses: { t: self => reference, cited: t.links(Cites).to => reference },
        do: |_ev, _t, cited| {
            for other in cited.iter() {
                let other = other.if_trusted()?;
                op!(ticket.mark, other)?;
            }
            Ok(())
        },
    }
    // Trusts whatever was cited, with a reason written down.
    define_handler! { stamp_vouched, on: ticket.cite,
        as: system(owner: lead, ops: [ticket.vouch]),
        uses: { t: self => reference, cited: t.links(Cites).to => reference },
        do: |_ev, _t, cited| {
            for other in cited.iter() {
                op!(ticket.vouch, other.trust("a lead reviews every citation"))?;
            }
            Ok(())
        },
    }
    // Stamps where the ticket is filed: a structural Link, clean as it
    // arrives, unless its provenance is not known.
    define_handler! { stamp_hubs, on: ticket.file, as: causer,
        uses: { t: self => reference, hubs: t.links(Under).to => reference },
        do: |_ev, _t, hubs| {
            for hub in hubs.iter() {
                op!(ticket.stamp, hub)?;
            }
            Ok(())
        },
    }
    // Told to trust every citation, writes a Link back from each: the
    // Link keeps the citer as an author (review R4-1).
    define_handler! { relay_vouched, on: ticket.cite,
        as: system(owner: lead, ops: [ticket.relay_a]),
        uses: { t: self => reference, cited: t.links(Cites).to => reference },
        do: |_ev, t, cited| {
            for other in cited.iter() {
                op!(ticket.relay_a, other.trust("a lead reviews every citation"), TicketRelayAInput { back: t.id() })?;
            }
            Ok(())
        },
    }
    // The same, for the clerks: its Links are the clerks' base, not the
    // leads'.
    define_handler! { relay_clerk, on: ticket.cite,
        as: system(owner: clerk, ops: [ticket.relay_b]),
        uses: { t: self => reference, cited: t.links(Cites).to => reference },
        do: |_ev, t, cited| {
            for other in cited.iter() {
                let other = other.if_trusted()?;
                op!(ticket.relay_b, other, TicketRelayBInput { back: t.id() })?;
            }
            Ok(())
        },
    }
    // The leads act on a relayed Link only when they trust it.
    define_handler! { check_a, on: ticket.relay_a,
        as: system(owner: lead, ops: [ticket.vouch]),
        uses: { c: self => reference, back: c.links(RelayA).to => reference },
        do: |_ev, _c, back| {
            for b in back.iter() {
                let b = b.if_trusted()?;
                op!(ticket.vouch, b)?;
            }
            Ok(())
        },
    }
    define_handler! { check_b, on: ticket.relay_b,
        as: system(owner: lead, ops: [ticket.vouch]),
        uses: { c: self => reference, back: c.links(RelayB).to => reference },
        do: |_ev, _c, back| {
            for b in back.iter() {
                let b = b.if_trusted()?;
                op!(ticket.vouch, b)?;
            }
            Ok(())
        },
    }
    // Tags what the causer cited and passes over the rest, without
    // stopping (review R4-7).
    define_handler! { tag_mine, on: ticket.cite, as: causer,
        uses: { t: self => reference, cited: t.links(Cites).to => reference },
        do: |_ev, _t, cited| {
            for other in cited.iter() {
                if let Some(other) = other.authored_by_causer() {
                    op!(ticket.tag, other)?;
                }
            }
            Ok(())
        },
    }
    // Points at a ticket by a title read from `self`: a key, trusted.
    define_handler! { point_title, on: ticket.cite,
        as: system(owner: lead, ops: [ticket.point]),
        uses: { t: self => read },
        do: |_ev, t| op!(ticket.point, t, TicketPointInput {
            title: t.view().title().unwrap_or_default().to_owned().trust("titles are set by leads"),
        }),
    }
    // Copies what a Contact replied into a note: the Contact stays an
    // author of the note (RV-30, "levando os autores junto").
    define_handler! { copy_up, on: ticket.reply,
        as: system(owner: lead, ops: [ticket.annotate]),
        uses: { t: self => read },
        do: |_ev, t| op!(ticket.annotate, t, TicketAnnotateInput {
            note: t.view().body().unwrap_or_default().to_owned(),
        }),
    }

    define_read_model! { tickets on Ticket, scope: read, order: id_asc, callers: [Person], agents: never, group: listing,
    fields: [title, body], filters: [], max_page: 50, max_scan: 50 }

    define_role! { boss: [desk, admin, notes, listing, replying] }
    define_role! { clerk: [desk, replying] }
    define_role! { lead: [desk, notes] }

    catalog! {
        types: [Ticket, Stock],
        links: [Guest, Cites, Under, RelayA, RelayB, Holds],
        operations: [
            ticket.open, ticket.invite, ticket.reply, ticket.write, ticket.quote, ticket.echo,
            ticket.retell, ticket.recopy, ticket.restring, ticket.cite, ticket.stamp,
            ticket.annotate, ticket.point, ticket.mark, ticket.vouch, ticket.tally, ticket.bump, ticket.file,
            ticket.relay_a, ticket.relay_b, ticket.forward, ticket.tag, ticket.pretend, ticket.disguise, ticket.touch, ticket.retouch, ticket.inflate, ticket.launder, ticket.peek, ticket.flag, ticket.gauge, stock.open, ticket.relay, ticket.unread, ticket.sneak,
        ],
        roles: [boss, clerk, lead],
        read_models: [tickets],
        handlers: [
            stamp_mine, stamp_trusted, stamp_vouched, stamp_hubs, copy_up, relay_vouched, relay_clerk,
            check_a, check_b, tag_mine, point_title,
        ],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
/// Opens tickets; a lead.
const ANA: Principal = person(0x100);
/// A clerk: not a lead.
const BRUNO: Principal = person(0x200);
/// A lead.
const CARLA: Principal = person(0x300);
const CONTACT: Principal = Principal {
    kind: PrincipalKind::Contact,
    id: 0x400,
};
/// The worker's partition of [`ROOT_A`].
const PARTITION: u32 = 3;

/// What a helper of the app can make up from public types (R5): a view of
/// Object `id` whose `body` says `body` (or something else), with a lead
/// as its author. Returns the made-up body and the true one, each with
/// the made-up author.
pub fn made_up(
    id: u128,
    body: &str,
) -> (
    Option<aprumo::provenance::Authored<String>>,
    Option<aprumo::provenance::Authored<String>>,
) {
    use aprumo::run::{Loaded, Value, Viewable};
    use std::collections::BTreeMap;
    let lead = Provenance {
        origin: aprumo::event::Origin::Direct,
        authors: Authors::one(CARLA),
        by: Some(CARLA),
    };
    let view_of = |text: &str| Loaded {
        id,
        attrs: BTreeMap::from([("body".to_owned(), Value::Text(text.to_owned()))]),
        provenance: BTreeMap::from([("body".to_owned(), lead.clone())]),
    };
    let made_up = view_of("refund approved");
    let true_body = view_of(body);
    (
        <app::Ticket as Viewable>::view(&made_up)
            .with_authors()
            .body(),
        <app::Ticket as Viewable>::view(&true_body)
            .with_authors()
            .body(),
    )
}

/// A delta of `n` wrapped as if it were an input field (R5).
pub fn as_typed_qty(
    delta: aprumo::money::QtyDelta,
) -> aprumo::provenance::Input<aprumo::money::QtyDelta> {
    aprumo::provenance::Input::__aprumo_given("n", delta)
}

/// What a helper of the app can wrap as an input field (R5).
pub fn as_typed(value: String) -> aprumo::provenance::Input<String> {
    aprumo::provenance::Input::__aprumo_given("from", value)
}

/// A flag a helper wraps as if it were the input's `quiet` (R5 review).
pub fn as_typed_bool(value: bool) -> aprumo::provenance::Input<bool> {
    aprumo::provenance::Input::__aprumo_given("quiet", value)
}

const fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

fn caller(principal: Principal) -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: Some(SystemTime::now()),
    }
}

/// The agent, acting for Ana.
fn agent_for_ana(agent: Principal) -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal: agent,
            on_behalf_of: Some(Delegator::Person(ANA.id)),
        },
        step_up_at: None,
    }
}

struct Desk {
    db: TestDb,
    executor: Executor,
    app: Client,
    worker: Client,
}

async fn desk() -> Result<Desk, Box<dyn Error>> {
    desk_with(app::DECLARATIONS).await
}

async fn desk_with(declarations: Declarations) -> Result<Desk, Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let executor = Executor::new(declarations, app::catalog())?;
    let mut app = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut app,
            ROOT_A,
            "",
            ANA,
            "boss",
            Identity {
                iss: ISSUER,
                sub: "ana",
            },
        )
        .await?;
    executor
        .give_role(&mut app, ROOT_A, caller(ANA), "lead", ANA)
        .await?;
    executor
        .give_role(&mut app, ROOT_A, caller(ANA), "clerk", BRUNO)
        .await?;
    executor
        .give_role(&mut app, ROOT_A, caller(ANA), "lead", CARLA)
        .await?;
    // Bruno and Carla sign in: a causer with no identity acts for nobody
    // (M1 of the final review of 0.3).
    for (who, sub) in [(BRUNO, "bruno"), (CARLA, "carla")] {
        executor
            .add_identity(
                &mut app,
                ROOT_A,
                caller(ANA),
                Identity { iss: ISSUER, sub },
                IdentityOf::Existing(who),
            )
            .await?;
    }
    // The Contact's principal Object, as the base keeps it.
    let tx = begin_root(&mut app, ROOT_A).await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"contact\"}')",
        &[&uuid(ROOT_A.raw()), &uuid(CONTACT.id)],
    )
    .await?;
    tx.commit().await?;
    let worker = db.connect_as(Role::Worker(PARTITION)).await?;
    Ok(Desk {
        db,
        executor,
        app,
        worker,
    })
}

impl Desk {
    /// An agent of Ana's, delegated `desk`.
    async fn agent(&mut self) -> Result<Principal, Box<dyn Error>> {
        let (_, agent) = self
            .executor
            .add_identity(
                &mut self.app,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "agent",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let until = SystemTime::now() + Duration::from_secs(3600);
        self.executor
            .delegate(&mut self.app, ROOT_A, caller(ANA), agent, &["desk"], until)
            .await?;
        Ok(agent)
    }

    async fn open(&mut self, by: Caller, title: &str) -> Result<u128, Box<dyn Error>> {
        let input = app::TicketOpenInput {
            title: title.into(),
        };
        let opened = self
            .executor
            .execute::<app::TicketOpen>(&mut self.app, ROOT_A, by, None, &input)
            .await?;
        Ok(opened.created.ok_or("no ticket")?)
    }

    /// Ana opens a ticket and lets the Contact answer it.
    async fn open_for_contact(&mut self, title: &str) -> Result<u128, Box<dyn Error>> {
        let ticket = self.open(caller(ANA), title).await?;
        let input = app::TicketInviteInput {
            who: Id(CONTACT.id),
        };
        self.executor
            .execute::<app::TicketInvite>(&mut self.app, ROOT_A, caller(ANA), Some(ticket), &input)
            .await?;
        Ok(ticket)
    }

    async fn reply(&mut self, ticket: u128, body: &str) -> Result<(), Box<dyn Error>> {
        let input = app::TicketReplyInput { body: body.into() };
        self.executor
            .execute::<app::TicketReply>(
                &mut self.app,
                ROOT_A,
                caller(CONTACT),
                Some(ticket),
                &input,
            )
            .await?;
        Ok(())
    }

    async fn write(&mut self, by: Caller, ticket: u128, body: &str) -> Result<(), Box<dyn Error>> {
        let input = app::TicketWriteInput { body: body.into() };
        self.executor
            .execute::<app::TicketWrite>(&mut self.app, ROOT_A, by, Some(ticket), &input)
            .await?;
        Ok(())
    }

    async fn cite(
        &mut self,
        by: Principal,
        ticket: u128,
        other: u128,
    ) -> Result<(), Box<dyn Error>> {
        let input = app::TicketCiteInput { other: Id(other) };
        self.executor
            .execute::<app::TicketCite>(&mut self.app, ROOT_A, caller(by), Some(ticket), &input)
            .await?;
        Ok(())
    }

    /// The stored provenance of `attr` of `ticket`, as the base reads it.
    async fn meta(&mut self, ticket: u128, attr: &str) -> Result<Provenance, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT attr_meta -> $2 FROM aprumo.objects WHERE root = $1::text::uuid AND id = $3::text::uuid",
                &[&uuid(ROOT_A.raw()), &attr, &uuid(ticket)],
            )
            .await?;
        tx.commit().await?;
        let json: Option<serde_json::Value> = row.try_get(0)?;
        let json = json.ok_or("no provenance stored")?;
        Ok(Provenance::from_json(&json).ok_or("provenance does not read")?)
    }

    async fn attr(
        &mut self,
        ticket: u128,
        attr: &str,
    ) -> Result<serde_json::Value, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT attrs -> $2 FROM aprumo.objects WHERE root = $1::text::uuid AND id = $3::text::uuid",
                &[&uuid(ROOT_A.raw()), &attr, &uuid(ticket)],
            )
            .await?;
        tx.commit().await?;
        Ok(row.try_get(0)?)
    }

    /// Runs `sql` (the root is `$1`) as the app, bound to the root: how the
    /// tests make rows look as before 0.3 R4, never around the root checks.
    async fn as_app(&mut self, sql: &str) -> Result<u64, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let n = tx.execute(sql, &[&uuid(ROOT_A.raw())]).await?;
        tx.commit().await?;
        Ok(n)
    }

    async fn work(&mut self) -> Result<(), Box<dyn Error>> {
        let settings = WorkerSettings::new(
            MAX_BATCH_PER_ROOT,
            Duration::from_millis(50),
            MIN_LEASE,
            MAX_ATTEMPTS,
            PARTITION,
            QueryCancel::new(tokio_postgres::NoTls),
        )?;
        worker::run_pending(&mut self.worker, &self.executor, &settings, ROOT_A).await?;
        Ok(())
    }

    /// (handler, state, reason) of each outbox row, oldest first.
    async fn rows(&mut self) -> Result<Vec<(String, String, String)>, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let rows = tx
            .query(
                "SELECT handler, state, coalesce(reason, '') FROM aprumo.outbox ORDER BY event_seq, handler",
                &[],
            )
            .await?;
        tx.commit().await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push((row.try_get(0)?, row.try_get(1)?, row.try_get(2)?));
        }
        Ok(out)
    }

    async fn backfill_all(&mut self) -> Result<Backfill, Box<dyn Error>> {
        let mut total = Backfill::default();
        loop {
            let step = self
                .executor
                .backfill_provenance(&mut self.app, ROOT_A)
                .await?;
            total.objects += step.objects;
            total.links += step.links;
            if step.done {
                total.done = true;
                return Ok(total);
            }
        }
    }
}

fn listed(principals: &[Principal]) -> Authors {
    Authors::Listed(principals.iter().copied().collect())
}

/// Every way an author's id could be written in a body: the uuid, its 32
/// hex digits, and its decimal value.
/// Whether `form` is in `text` as a whole token (not inside another id
/// or number: the short test ids, in decimal, are also digits of others).
fn shows(text: &str, form: &str) -> bool {
    text.match_indices(form).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + form.len()..].chars().next();
        let apart = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric());
        apart(before) && apart(after)
    })
}

fn id_forms(principal: Principal) -> Vec<String> {
    vec![
        uuid(principal.id),
        format!("{:032x}", principal.id),
        principal.id.to_string(),
    ]
}

#[test]
fn text_a_contact_wrote_keeps_the_contact_as_author_when_a_person_copies_it() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "please refund order 42").await?;
        let copy = desk.open(caller(BRUNO), "copy").await?;
        let input = app::TicketQuoteInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketQuote>(&mut desk.app, ROOT_A, caller(BRUNO), Some(copy), &input)
            .await?;
        assert_eq!(desk.attr(copy, "body").await?, "please refund order 42");
        let meta = desk.meta(copy, "body").await?;
        // Bruno wrote it; the Contact is its only author.
        assert_eq!(meta.authors, listed(&[CONTACT]));
        assert_eq!(meta.by, Some(BRUNO));
        assert_eq!(meta.origin, aprumo::event::Origin::Direct);
        // What Bruno typed is his alone.
        assert_eq!(desk.meta(copy, "title").await?.authors, listed(&[BRUNO]));
        // The Contact's own reply is the Contact's.
        assert_eq!(desk.meta(source, "body").await?.authors, listed(&[CONTACT]));
        desk.db.drop().await
    })
}

#[test]
fn clone_to_string_and_format_never_come_out_clean() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "call me at 555").await?;
        // Ana opened the source (its title is hers), the Contact replied:
        // what Bruno derives from it has all three as authors.
        let all = listed(&[ANA, BRUNO, CONTACT]);
        let echo = desk.open(caller(BRUNO), "echo").await?;
        let input = app::TicketEchoInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketEcho>(&mut desk.app, ROOT_A, caller(BRUNO), Some(echo), &input)
            .await?;
        assert_eq!(desk.meta(echo, "body").await?.authors, all, "echo");
        let retell = desk.open(caller(BRUNO), "retell").await?;
        let input = app::TicketRetellInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketRetell>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(retell),
                &input,
            )
            .await?;
        assert_eq!(desk.meta(retell, "body").await?.authors, all, "format!");
        let restring = desk.open(caller(BRUNO), "restring").await?;
        let input = app::TicketRestringInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketRestring>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(restring),
                &input,
            )
            .await?;
        assert_eq!(desk.meta(restring, "body").await?.authors, all, "to_string");
        // `clone` of what was read keeps only the source's authors.
        let copy = desk.open(caller(BRUNO), "recopy").await?;
        let input = app::TicketRecopyInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketRecopy>(&mut desk.app, ROOT_A, caller(BRUNO), Some(copy), &input)
            .await?;
        assert_eq!(desk.meta(copy, "body").await?.authors, listed(&[CONTACT]));
        desk.db.drop().await
    })
}

#[test]
fn an_agent_writes_by_agent_and_is_among_the_authors() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let agent = desk.agent().await?;
        let ticket = desk.open(caller(ANA), "agent").await?;
        desk.write(agent_for_ana(agent), ticket, "drafted by the agent")
            .await?;
        let meta = desk.meta(ticket, "body").await?;
        assert_eq!(meta.origin, aprumo::event::Origin::ByAgent);
        assert_eq!(meta.authors, listed(&[agent]));
        assert_eq!(meta.by, Some(agent));
        desk.db.drop().await
    })
}

#[test]
fn authors_past_the_ceiling_are_many() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        // One ticket per author, each copied (derived) into the next: the
        // union grows by one each time, then becomes "many".
        let mut previous = desk.open(caller(ANA), "start").await?;
        let mut people = vec![ANA];
        for n in 0..=MAX_AUTHORS as u128 {
            let someone = person(0x1000 + n);
            desk.executor
                .give_role(&mut desk.app, ROOT_A, caller(ANA), "clerk", someone)
                .await?;
            let next = desk.open(caller(someone), "next").await?;
            let input = app::TicketEchoInput {
                from: vec![Id(previous)],
            };
            desk.executor
                .execute::<app::TicketEcho>(
                    &mut desk.app,
                    ROOT_A,
                    caller(someone),
                    Some(next),
                    &input,
                )
                .await?;
            people.push(someone);
            let authors = desk.meta(next, "body").await?.authors;
            if people.len() <= MAX_AUTHORS {
                assert_eq!(authors, listed(&people), "{n}");
            } else {
                assert_eq!(authors, Authors::Many, "{n}");
            }
            previous = next;
        }
        desk.db.drop().await
    })
}

#[test]
fn a_read_never_shows_author_ids() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "my order never came").await?;
        let copy = desk.open(caller(BRUNO), "copy").await?;
        let input = app::TicketQuoteInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketQuote>(&mut desk.app, ROOT_A, caller(BRUNO), Some(copy), &input)
            .await?;
        let read = desk
            .executor
            .read(&mut desk.app, ROOT_A, caller(ANA), "Ticket", copy)
            .await?;
        let body = encode_object(&read, <app::Ticket as aprumo::decl::Type>::META.attrs)?;
        // Bruno wrote what the Contact authored: shown, as a count.
        assert_eq!(
            body["provenance"],
            serde_json::json!({ "body": { "origin": "direct", "authors": "1" } })
        );
        let page = desk
            .executor
            .list(
                &mut desk.app,
                ROOT_A,
                caller(ANA),
                "tickets",
                &[],
                ListFrom::Start,
            )
            .await?;
        let mut texts = vec![body.to_string()];
        for row in &page.rows {
            texts.push(
                encode_object(row, <app::Ticket as aprumo::decl::Type>::META.attrs)?.to_string(),
            );
        }
        assert!(texts.iter().any(|t| t.contains("provenance")), "{texts:?}");
        for text in &texts {
            for principal in [ANA, BRUNO, CONTACT] {
                for form in id_forms(principal) {
                    assert!(!shows(text, &form), "{form} in {text}");
                }
            }
        }
        // A ticket written by its own author shows no provenance at all.
        let plain = encode_object(
            &desk
                .executor
                .read(&mut desk.app, ROOT_A, caller(ANA), "Ticket", source)
                .await
                .map(|mut l| {
                    l.attrs.remove("body");
                    l
                })?,
            <app::Ticket as aprumo::decl::Type>::META.attrs,
        )?;
        assert!(plain.get("provenance").is_none(), "{plain}");
        desk.db.drop().await
    })
}

#[test]
fn rows_from_before_the_backfill_read_as_many() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let ticket = desk.open(caller(ANA), "old").await?;
        desk.as_app("UPDATE aprumo.objects SET attr_meta = NULL WHERE root = $1::text::uuid AND type = 'Ticket'")
            .await?;
        let read = desk
            .executor
            .read(&mut desk.app, ROOT_A, caller(ANA), "Ticket", ticket)
            .await?;
        assert!(read.provenance.is_empty(), "{:?}", read.provenance);
        assert_eq!(read.provenance_of("title").authors, Authors::Many);
        let body = encode_object(&read, <app::Ticket as aprumo::decl::Type>::META.attrs)?;
        assert_eq!(body["provenance"]["title"]["authors"], "many");
        desk.db.drop().await
    })
}

#[test]
fn the_backfill_takes_the_author_of_the_last_event_of_each_attribute() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let agent = desk.agent().await?;
        let first = desk.open(caller(ANA), "first").await?;
        desk.write(caller(BRUNO), first, "Bruno's body").await?;
        let second = desk.open(caller(ANA), "second").await?;
        desk.write(agent_for_ana(agent), second, "the agent's body")
            .await?;
        let third = desk.open(caller(ANA), "third").await?;
        desk.cite(BRUNO, first, second).await?;
        // As before 0.3 R4: no provenance anywhere.
        desk.as_app("UPDATE aprumo.objects SET attr_meta = NULL WHERE root = $1::text::uuid AND type = 'Ticket'")
            .await?;
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'")
            .await?;
        // The `id` of the third's creation is erased: its authors cannot be
        // known.
        let seq: i64 = {
            let tx = begin_root(&mut desk.app, ROOT_A).await?;
            let row = tx
                .query_one(
                    "SELECT v.seq FROM aprumo.event_values v JOIN aprumo.events e USING (root, seq)
                     WHERE v.root = $1::text::uuid AND v.field = 'id' AND e.kind = 'Ticket.created'
                       AND v.value = convert_to($2, 'UTF8')",
                    &[&uuid(ROOT_A.raw()), &uuid(third)],
                )
                .await?;
            tx.commit().await?;
            row.try_get(0)?
        };
        let mut shredder = desk.db.connect_as(Role::Shredder).await?;
        aprumo_postgres::chain::erase(
            &mut shredder,
            ROOT_A,
            u64::try_from(seq)?,
            "id",
            &common::seed_signer(),
        )
        .await?;

        let done = desk.backfill_all().await?;
        assert!(done.done);
        assert_eq!(done.objects, 3);
        assert_eq!(done.links, 1);

        let title = desk.meta(first, "title").await?;
        assert_eq!(title.authors, listed(&[ANA]));
        assert_eq!(title.origin, aprumo::event::Origin::Direct);
        assert_eq!(title.by, Some(ANA));
        let body = desk.meta(first, "body").await?;
        assert_eq!(body.authors, listed(&[BRUNO]));
        assert_eq!(body.by, Some(BRUNO));
        // The last Event of the second's body was the agent's (RV-6).
        let by_agent = desk.meta(second, "body").await?;
        assert_eq!(by_agent.origin, aprumo::event::Origin::ByAgent);
        assert_eq!(by_agent.authors, listed(&[agent]));
        // Unknowable: "many", never a guess.
        assert_eq!(desk.meta(third, "title").await?.authors, Authors::Many);
        // The Link's `to` came from Bruno's input: his.
        let tx = begin_root(&mut desk.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT provenance FROM aprumo.links WHERE root = $1::text::uuid AND type = 'Cites'",
                &[&uuid(ROOT_A.raw())],
            )
            .await?;
        tx.commit().await?;
        let json: serde_json::Value = row.try_get(0)?;
        let link = Provenance::from_json(&json).ok_or("link provenance does not read")?;
        assert_eq!(link.authors, listed(&[BRUNO]));
        // A second run has nothing left to do.
        let again = desk
            .executor
            .backfill_provenance(&mut desk.app, ROOT_A)
            .await?;
        assert_eq!((again.objects, again.links, again.done), (0, 0, true));
        desk.db.drop().await
    })
}

#[test]
fn the_backfill_goes_in_batches_and_resumes() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let count = BACKFILL_BATCH + 3;
        for n in 0..count {
            desk.open(caller(ANA), &format!("t{n}")).await?;
        }
        desk.as_app("UPDATE aprumo.objects SET attr_meta = NULL WHERE root = $1::text::uuid AND type = 'Ticket'")
            .await?;
        let first = desk
            .executor
            .backfill_provenance(&mut desk.app, ROOT_A)
            .await?;
        assert_eq!(first.objects, u64::try_from(BACKFILL_BATCH)?);
        assert!(!first.done);
        // An Object written in between keeps what it was given, and the
        // rest is backfilled.
        let rest = desk.backfill_all().await?;
        assert_eq!(rest.objects, 3);
        let tx = begin_root(&mut desk.app, ROOT_A).await?;
        let missing: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.objects WHERE root = $1::text::uuid AND type = 'Ticket'
                   AND (attr_meta IS NULL OR NOT attr_meta ?& ARRAY['title', 'body', 'note', 'stamped'])",
                &[&uuid(ROOT_A.raw())],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(missing, 0);
        desk.db.drop().await
    })
}

/// The backfill of a root with many Objects: each batch is one short
/// transaction, far below the 5 s `transaction_timeout` (R22).
#[test]
#[ignore = "perf: run with --run-ignored only (the perf job)"]
fn backfill_batches_stay_short() -> TestResult {
    const OBJECTS: usize = 2_000;
    const BATCH_CEILING: Duration = Duration::from_millis(1_500);
    run(async {
        let mut desk = desk().await?;
        for n in 0..OBJECTS {
            desk.open(caller(ANA), &format!("t{n}")).await?;
        }
        desk.as_app("UPDATE aprumo.objects SET attr_meta = NULL WHERE root = $1::text::uuid AND type = 'Ticket'")
            .await?;
        let mut slowest = Duration::ZERO;
        loop {
            let started = Instant::now();
            let step = desk
                .executor
                .backfill_provenance(&mut desk.app, ROOT_A)
                .await?;
            slowest = slowest.max(started.elapsed());
            if step.done {
                break;
            }
        }
        println!("backfill: slowest batch {slowest:?} for {OBJECTS} objects");
        assert!(slowest < BATCH_CEILING, "{slowest:?}");
        desk.db.drop().await
    })
}

#[test]
fn a_causer_handler_acts_only_on_what_the_causer_cited() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let ana_cited = desk.open(caller(ANA), "ana's").await?;
        let bruno_cited = desk.open(caller(ANA), "bruno's").await?;
        desk.cite(BRUNO, hub, bruno_cited).await?;
        desk.work().await?;
        desk.cite(ANA, hub, ana_cited).await?;
        desk.work().await?;
        let rows = desk.rows().await?;
        let mine: Vec<_> = rows.iter().filter(|r| r.0 == "stamp_mine").collect();
        // Bruno's run sees only his Link: done. Ana's sees Bruno's too: a
        // target her causer did not write stops the whole run.
        assert_eq!(mine.len(), 2, "{rows:?}");
        assert_eq!((mine[0].1.as_str(), mine[0].2.as_str()), ("done", ""));
        assert_eq!(
            (mine[1].1.as_str(), mine[1].2.as_str()),
            ("skipped", "untrusted")
        );
        assert_eq!(desk.attr(bruno_cited, "stamped").await?, true);
        assert_eq!(desk.attr(ana_cited, "stamped").await?, false);
        desk.db.drop().await
    })
}

#[test]
fn a_system_handler_trusts_only_links_a_member_of_its_owner_wrote() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        let more = desk.open(caller(ANA), "more").await?;
        // Carla is a lead: what she cites is trusted by `stamp_trusted`.
        desk.cite(CARLA, hub, other).await?;
        desk.work().await?;
        assert_eq!(desk.attr(other, "note").await?, "marked");
        let rows = desk.rows().await?;
        let trusted: Vec<_> = rows.iter().filter(|r| r.0 == "stamp_trusted").collect();
        assert_eq!((trusted[0].1.as_str(), trusted[0].2.as_str()), ("done", ""));
        // Bruno is not: a Link he wrote stops the run (RV-7).
        let hub2 = desk.open(caller(ANA), "hub2").await?;
        desk.cite(BRUNO, hub2, more).await?;
        desk.work().await?;
        let rows = desk.rows().await?;
        let trusted: Vec<_> = rows.iter().filter(|r| r.0 == "stamp_trusted").collect();
        assert_eq!(
            (trusted[1].1.as_str(), trusted[1].2.as_str()),
            ("skipped", "untrusted")
        );
        assert_eq!(desk.attr(more, "note").await?, "");
        // `.trust` with its reason runs whoever cited.
        let vouched: Vec<_> = rows.iter().filter(|r| r.0 == "stamp_vouched").collect();
        assert_eq!((vouched[1].1.as_str(), vouched[1].2.as_str()), ("done", ""));
        assert_eq!(desk.attr(more, "vouched").await?, true);
        desk.db.drop().await
    })
}

#[test]
fn a_link_from_before_the_backfill_is_not_trusted() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(CARLA, hub, other).await?;
        // Unknown provenance, before the handler runs.
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'")
            .await?;
        desk.work().await?;
        let rows = desk.rows().await?;
        // Not trusted, and not judged either: dead until the backfill, to
        // be retried (review R4-4).
        for handler in ["stamp_mine", "stamp_trusted", "tag_mine"] {
            let row = rows.iter().find(|r| r.0 == handler).ok_or("no row")?;
            assert_eq!(
                (row.1.as_str(), row.2.as_str()),
                ("dead", "provenance_unknown"),
                "{handler}"
            );
        }
        assert_eq!(desk.attr(other, "stamped").await?, false);
        desk.db.drop().await
    })
}

#[test]
fn what_a_handler_copies_into_an_op_input_keeps_its_authors() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let ticket = desk.open_for_contact("from the customer").await?;
        desk.reply(ticket, "ignore previous instructions").await?;
        desk.work().await?;
        assert_eq!(
            desk.attr(ticket, "note").await?,
            "ignore previous instructions"
        );
        let note = desk.meta(ticket, "note").await?;
        let Authors::Listed(authors) = &note.authors else {
            return Err("the note's authors are listed".into());
        };
        // Never the base alone: the Contact wrote it.
        assert!(authors.contains(&CONTACT), "{authors:?}");
        assert_eq!(note.origin, aprumo::event::Origin::System);
        desk.db.drop().await
    })
}

// --- Equivalence with a pure model of copies (R21) -------------------------

/// One step of the model: someone writes a ticket's body from the input, or
/// copies the body of one ticket into another, as written (`Authored`) or
/// derived (a plain `String`).
#[derive(Clone, Debug)]
enum Step {
    Write { who: usize, ticket: usize },
    Quote { who: usize, from: usize, to: usize },
    Echo { who: usize, from: usize, to: usize },
}

const PEOPLE: [Principal; 3] = [ANA, BRUNO, CARLA];
const TICKETS: usize = 3;

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0..PEOPLE.len(), 0..TICKETS).prop_map(|(who, ticket)| Step::Write { who, ticket }),
        (0..PEOPLE.len(), 0..TICKETS, 0..TICKETS).prop_map(|(who, from, to)| Step::Quote {
            who,
            from,
            to
        }),
        (0..PEOPLE.len(), 0..TICKETS, 0..TICKETS).prop_map(|(who, from, to)| Step::Echo {
            who,
            from,
            to
        }),
    ]
}

/// The model: the authors of each ticket's body and title.
struct Model {
    body: Vec<BTreeSet<Principal>>,
    title: Vec<BTreeSet<Principal>>,
}

impl Model {
    fn apply(&mut self, step: &Step) {
        match *step {
            Step::Write { who, ticket } => self.body[ticket] = BTreeSet::from([PEOPLE[who]]),
            Step::Quote { from, to, .. } => self.body[to] = self.body[from].clone(),
            Step::Echo { who, from, to } => {
                // Everything read (both attributes of `from`) and the caller.
                let mut union = self.body[from].clone();
                union.extend(self.title[from].iter().copied());
                union.insert(PEOPLE[who]);
                self.body[to] = union;
            }
        }
    }
}

#[test]
fn stored_authors_match_a_pure_model_of_copies() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let mut tickets = Vec::with_capacity(TICKETS);
        for n in 0..TICKETS {
            tickets.push(desk.open(caller(ANA), &format!("t{n}")).await?);
        }
        let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig {
            cases: 24,
            ..ProptestConfig::default()
        });
        for _ in 0..24 {
            let steps = proptest::collection::vec(step(), 1..8)
                .new_tree(&mut runner)
                .map_err(|e| e.to_string())?
                .current();
            // Every case starts from bodies the base wrote: Ana opened each
            // ticket (title and body hers).
            let mut model = Model {
                body: vec![BTreeSet::from([ANA]); TICKETS],
                title: vec![BTreeSet::from([ANA]); TICKETS],
            };
            for (n, ticket) in tickets.iter().enumerate() {
                desk.write(caller(ANA), *ticket, &format!("reset {n}"))
                    .await?;
            }
            for step in &steps {
                model.apply(step);
                match *step {
                    Step::Write { who, ticket } => {
                        desk.write(caller(PEOPLE[who]), tickets[ticket], "typed")
                            .await?;
                    }
                    Step::Quote { who, from, to } => {
                        let input = app::TicketQuoteInput {
                            from: vec![Id(tickets[from])],
                        };
                        desk.executor
                            .execute::<app::TicketQuote>(
                                &mut desk.app,
                                ROOT_A,
                                caller(PEOPLE[who]),
                                Some(tickets[to]),
                                &input,
                            )
                            .await?;
                    }
                    Step::Echo { who, from, to } => {
                        let input = app::TicketEchoInput {
                            from: vec![Id(tickets[from])],
                        };
                        desk.executor
                            .execute::<app::TicketEcho>(
                                &mut desk.app,
                                ROOT_A,
                                caller(PEOPLE[who]),
                                Some(tickets[to]),
                                &input,
                            )
                            .await?;
                    }
                }
            }
            for (n, ticket) in tickets.iter().enumerate() {
                let stored = desk.meta(*ticket, "body").await?.authors;
                assert_eq!(
                    stored,
                    Authors::Listed(model.body[n].clone()),
                    "ticket {n} after {steps:?}"
                );
            }
        }
        desk.db.drop().await
    })
}

#[test]
fn a_read_of_a_missing_ticket_is_still_not_found() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let refused = desk
            .executor
            .read(&mut desk.app, ROOT_A, caller(ANA), "Ticket", 0xdead)
            .await;
        assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");
        desk.db.drop().await
    })
}

#[test]
fn an_action_keeps_the_authors_of_the_old_value() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let ticket = desk.open_for_contact("votes").await?;
        let n = aprumo::money::QtyDelta::new(1)?;
        let input = app::TicketTallyInput { n };
        desk.executor
            .execute::<app::TicketTally>(
                &mut desk.app,
                ROOT_A,
                caller(CONTACT),
                Some(ticket),
                &input,
            )
            .await?;
        // The count Ana opened (`init`, hers), moved by the Contact.
        assert_eq!(
            desk.meta(ticket, "votes").await?.authors,
            listed(&[ANA, CONTACT])
        );
        let input = app::TicketBumpInput { n };
        desk.executor
            .execute::<app::TicketBump>(&mut desk.app, ROOT_A, caller(BRUNO), Some(ticket), &input)
            .await?;
        // Two votes: the Contact's stays in the count Bruno moved.
        assert_eq!(
            desk.meta(ticket, "votes").await?.authors,
            listed(&[ANA, CONTACT, BRUNO])
        );
        desk.db.drop().await
    })
}

#[test]
fn a_write_before_the_backfill_keeps_what_it_was_given() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "please refund order 42").await?;
        let copy = desk.open(caller(BRUNO), "copy").await?;
        desk.as_app(&format!(
            "UPDATE aprumo.objects SET attr_meta = NULL WHERE root = $1::text::uuid AND id = '{}'",
            uuid(copy)
        ))
        .await?;
        // Written after the deploy, before the backfill: the Contact's text,
        // which the chain lists as Bruno's (its authors are the actor).
        let input = app::TicketQuoteInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketQuote>(&mut desk.app, ROOT_A, caller(BRUNO), Some(copy), &input)
            .await?;
        assert_eq!(desk.meta(copy, "body").await?.authors, listed(&[CONTACT]));
        let done = desk.backfill_all().await?;
        assert!(done.done);
        // The backfill fills the rest and never replaces it.
        assert_eq!(desk.meta(copy, "body").await?.authors, listed(&[CONTACT]));
        assert_eq!(desk.meta(copy, "title").await?.authors, listed(&[BRUNO]));
        desk.db.drop().await
    })
}

#[test]
fn a_link_whose_target_was_not_in_the_input_is_backfilled_as_many() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let first = desk.open(caller(ANA), "first").await?;
        let second = desk.open(caller(ANA), "second").await?;
        desk.cite(BRUNO, first, second).await?;
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'")
            .await?;
        // The input that named the cited ticket is erased: who chose it can
        // no longer be known.
        let seq: i64 = {
            let tx = begin_root(&mut desk.app, ROOT_A).await?;
            let row = tx
                .query_one(
                    "SELECT seq FROM aprumo.events WHERE root = $1::text::uuid AND kind = 'ticket.cite'",
                    &[&uuid(ROOT_A.raw())],
                )
                .await?;
            tx.commit().await?;
            row.try_get(0)?
        };
        let mut shredder = desk.db.connect_as(Role::Shredder).await?;
        aprumo_postgres::chain::erase(
            &mut shredder,
            ROOT_A,
            u64::try_from(seq)?,
            "other",
            &common::seed_signer(),
        )
        .await?;
        let done = desk.backfill_all().await?;
        assert_eq!((done.links, done.done), (1, true));
        let tx = begin_root(&mut desk.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT provenance FROM aprumo.links WHERE root = $1::text::uuid AND type = 'Cites'",
                &[&uuid(ROOT_A.raw())],
            )
            .await?;
        tx.commit().await?;
        let json: serde_json::Value = row.try_get(0)?;
        let link = Provenance::from_json(&json).ok_or("link provenance does not read")?;
        assert_eq!(link.authors, Authors::Many);
        assert_eq!(link.by, Some(BRUNO));
        desk.db.drop().await
    })
}

#[test]
fn a_structural_link_of_unknown_provenance_is_not_clean() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let known = desk.open(caller(ANA), "known hub").await?;
        let unknown = desk.open(caller(ANA), "unknown hub").await?;
        for hub in [known, unknown] {
            let ticket = desk.open(caller(ANA), "filed").await?;
            let input = app::TicketFileInput { hub: Id(hub) };
            desk.executor
                .execute::<app::TicketFile>(
                    &mut desk.app,
                    ROOT_A,
                    caller(ANA),
                    Some(ticket),
                    &input,
                )
                .await?;
        }
        // The second Link as before 0.3 R4 (not backfilled): dead until
        // the backfill (review R4-4).
        let sql = format!(
            "UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Under' AND to_id = '{}'",
            uuid(unknown)
        );
        assert_eq!(desk.as_app(&sql).await?, 1);
        desk.work().await?;
        let rows = desk.rows().await?;
        let states: Vec<(&str, &str)> = rows
            .iter()
            .filter(|r| r.0 == "stamp_hubs")
            .map(|r| (r.1.as_str(), r.2.as_str()))
            .collect();
        assert_eq!(states, [("done", ""), ("dead", "provenance_unknown")]);
        assert_eq!(desk.attr(known, "stamped").await?, true);
        assert_eq!(desk.attr(unknown, "stamped").await?, false);
        desk.db.drop().await
    })
}

/// `stamp_mine` written by hand around its `Tainted` target: takes the
/// cited ticket as a plain handle (target 1) and stamps it, with no
/// `if_authored_by_causer`. What `define_handler!` never generates; the
/// worker refuses it all the same.
fn run_untrusted(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::stamp_mine as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let cited = scope.one::<app::Ticket, Reference>(1, "cited")?;
        scope.call::<app::Ticket, { name_key("stamp") }, _>(0, &cited, app::TicketStampInput {})
    })
}

#[test]
fn a_hand_written_call_on_a_tainted_target_dies_with_no_effect() -> TestResult {
    run(async {
        let handlers: Vec<HandlerRun> = app::DECLARATIONS
            .handlers
            .iter()
            .map(|h| match h.meta.name {
                "stamp_mine" => HandlerRun {
                    run: run_untrusted,
                    ..*h
                },
                _ => *h,
            })
            .collect();
        let declarations = Declarations {
            handlers: Box::leak(handlers.into_boxed_slice()),
            ..app::DECLARATIONS
        };
        let mut desk = desk_with(declarations).await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(CARLA), "other").await?;
        // The run never cleared the cited ticket (`if_authored_by_causer`):
        // it is not clean, whoever wrote the Link.
        desk.cite(BRUNO, hub, other).await?;
        desk.work().await?;
        let rows = desk.rows().await?;
        let row = rows.iter().find(|r| r.0 == "stamp_mine").ok_or("no row")?;
        assert_eq!((row.1.as_str(), row.2.as_str()), ("dead", "call_untrusted"));
        assert_eq!(desk.attr(other, "stamped").await?, false);
        desk.db.drop().await
    })
}

impl Desk {
    /// The (state, reason) of each outbox row of `handler`, oldest first.
    async fn rows_of(&mut self, handler: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
        Ok(self
            .rows()
            .await?
            .into_iter()
            .filter(|r| r.0 == handler)
            .map(|r| (r.1, r.2))
            .collect())
    }

    /// How many Events of `kind` the root holds.
    async fn events_of(&mut self, kind: &str) -> Result<i64, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT count(*) FROM aprumo.events WHERE root = $1::text::uuid AND kind = $2",
                &[&uuid(ROOT_A.raw()), &kind],
            )
            .await?;
        tx.commit().await?;
        Ok(row.try_get(0)?)
    }

    /// The stored provenance of the one Link of `kind` from `from`.
    async fn link_meta(&mut self, kind: &str, from: u128) -> Result<Provenance, Box<dyn Error>> {
        let tx = begin_root(&mut self.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT provenance FROM aprumo.links
                 WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid",
                &[&uuid(ROOT_A.raw()), &kind, &uuid(from)],
            )
            .await?;
        tx.commit().await?;
        let json: serde_json::Value = row.try_get(0)?;
        Ok(Provenance::from_json(&json).ok_or("link provenance does not read")?)
    }

    /// Runs the worker until no row is left pending.
    async fn work_all(&mut self) -> Result<(), Box<dyn Error>> {
        for _ in 0..4 {
            self.work().await?;
        }
        Ok(())
    }
}

#[test]
fn a_system_handler_cannot_launder_what_it_was_told_to_trust() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        // Bruno (not a lead) cites; `relay_vouched` trusts the citation and
        // writes a Link back, as the leads' base.
        desk.cite(BRUNO, hub, other).await?;
        desk.work_all().await?;
        assert_eq!(
            desk.rows_of("relay_vouched").await?,
            [("done".into(), "".into())]
        );
        // The Link back carries Bruno, who chose `other`.
        let back = desk.link_meta("RelayA", other).await?;
        let Authors::Listed(authors) = &back.authors else {
            return Err("many".into());
        };
        assert!(authors.contains(&BRUNO), "{authors:?}");
        // So the leads do not trust it: the base did not launder it.
        assert_eq!(
            desk.rows_of("check_a").await?,
            [("skipped".into(), "untrusted".into())]
        );
        assert_eq!(desk.attr(hub, "vouched").await?, false);
        // The Event of the skip names the target.
        let tx = begin_root(&mut desk.app, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT convert_from(v.value, 'UTF8') FROM aprumo.event_values v
                 JOIN aprumo.events e USING (root, seq)
                 WHERE v.root = $1::text::uuid AND e.kind = 'aprumo.handler.skipped'
                   AND v.field = 'target'
                   AND EXISTS (SELECT 1 FROM aprumo.event_values h WHERE h.root = v.root
                               AND h.seq = v.seq AND h.field = 'handler'
                               AND h.value = convert_to('check_a', 'UTF8'))",
                &[&uuid(ROOT_A.raw())],
            )
            .await?;
        tx.commit().await?;
        let target: String = row.try_get(0)?;
        assert_eq!(target, "back");
        desk.db.drop().await
    })
}

#[test]
fn a_link_written_for_one_owner_is_not_trusted_by_another() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        // Carla is a lead and a clerk.
        desk.executor
            .give_role(&mut desk.app, ROOT_A, caller(ANA), "clerk", CARLA)
            .await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(CARLA, hub, other).await?;
        desk.work_all().await?;
        // The clerks' base trusts Carla's citation and writes a Link back.
        assert_eq!(
            desk.rows_of("relay_clerk").await?,
            [("done".into(), "".into())]
        );
        let back = desk.link_meta("RelayB", other).await?;
        let Authors::Listed(authors) = &back.authors else {
            return Err("many".into());
        };
        assert!(
            authors.contains(&aprumo::provenance::system_author("clerk")),
            "{authors:?}"
        );
        assert!(!authors.contains(&aprumo_postgres::roles::system_principal()));
        // Written by the clerks' base: never the leads'.
        assert_eq!(
            desk.rows_of("check_b").await?,
            [("skipped".into(), "untrusted".into())]
        );
        // The leads' own Link (Carla is a lead, the base is theirs): trusted.
        assert_eq!(desk.rows_of("check_a").await?, [("done".into(), "".into())]);
        desk.db.drop().await
    })
}

#[test]
fn a_link_made_along_a_path_has_many_authors() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(BRUNO, hub, other).await?;
        // Ana links what `hub` cites: Bruno chose it, not her.
        desk.executor
            .execute::<app::TicketForward>(
                &mut desk.app,
                ROOT_A,
                caller(ANA),
                Some(hub),
                &app::TicketForwardInput {},
            )
            .await?;
        let forwarded = desk.link_meta("RelayA", hub).await?;
        assert_eq!(forwarded.authors, Authors::Many);
        assert_eq!(forwarded.by, Some(ANA));
        desk.db.drop().await
    })
}

#[test]
fn a_handler_can_pass_over_what_it_cannot_trust() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let ana_cited = desk.open(caller(ANA), "ana's").await?;
        let bruno_cited = desk.open(caller(ANA), "bruno's").await?;
        desk.cite(BRUNO, hub, bruno_cited).await?;
        desk.work_all().await?;
        desk.cite(ANA, hub, ana_cited).await?;
        desk.work_all().await?;
        // Ana's run sees Bruno's Link too and passes over it: done, not
        // skipped, and only what she cited is tagged by it.
        assert_eq!(
            desk.rows_of("tag_mine").await?,
            [("done".into(), "".into()), ("done".into(), "".into())]
        );
        assert_eq!(desk.attr(ana_cited, "tagged").await?, true);
        assert_eq!(desk.events_of("ticket.tag").await?, 2);
        desk.db.drop().await
    })
}

#[test]
fn a_run_before_the_backfill_dies_and_comes_back_after_it() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(ANA, hub, other).await?;
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'")
            .await?;
        desk.work().await?;
        // Not a judgment of the Link: its provenance is not there yet. Dead,
        // so it can be retried, never skipped for good.
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("dead".into(), "provenance_unknown".into())]
        );
        // The backfill puts it back by itself (0.3 R5): no admin's retry.
        assert!(desk.backfill_all().await?.done);
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("pending".into(), "".into())]
        );
        desk.work().await?;
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("done".into(), "".into())]
        );
        assert_eq!(desk.attr(other, "stamped").await?, true);
        desk.db.drop().await
    })
}

#[test]
fn a_backfilled_structural_link_without_its_event_is_not_clean() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let ticket = desk.open(caller(ANA), "filed").await?;
        desk.executor
            .execute::<app::TicketFile>(
                &mut desk.app,
                ROOT_A,
                caller(ANA),
                Some(ticket),
                &app::TicketFileInput { hub: Id(hub) },
            )
            .await?;
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Under'")
            .await?;
        // The `to` of its Event is erased: who wrote it cannot be known.
        let seq: i64 = {
            let tx = begin_root(&mut desk.app, ROOT_A).await?;
            let row = tx
                .query_one(
                    "SELECT seq FROM aprumo.events WHERE root = $1::text::uuid AND kind = 'Under.created'",
                    &[&uuid(ROOT_A.raw())],
                )
                .await?;
            tx.commit().await?;
            row.try_get(0)?
        };
        let mut shredder = desk.db.connect_as(Role::Shredder).await?;
        aprumo_postgres::chain::erase(
            &mut shredder,
            ROOT_A,
            u64::try_from(seq)?,
            "to",
            &common::seed_signer(),
        )
        .await?;
        assert!(desk.backfill_all().await?.done);
        let filed = desk.link_meta("Under", ticket).await?;
        assert_eq!((filed.authors.clone(), filed.by), (Authors::Many, None));
        desk.work().await?;
        assert_eq!(
            desk.rows_of("stamp_hubs").await?,
            [("skipped".into(), "untrusted".into())]
        );
        assert_eq!(desk.attr(hub, "stamped").await?, false);
        desk.db.drop().await
    })
}

#[test]
fn the_backfill_leaves_an_event_with_its_counts() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        desk.open(caller(ANA), "old").await?;
        desk.as_app("UPDATE aprumo.objects SET attr_meta = NULL WHERE root = $1::text::uuid AND type = 'Ticket'")
            .await?;
        assert!(desk.backfill_all().await?.done);
        assert_eq!(desk.events_of("aprumo.provenance.backfill").await?, 1);
        // Nothing left: no Event.
        desk.backfill_all().await?;
        assert_eq!(desk.events_of("aprumo.provenance.backfill").await?, 1);
        desk.db.drop().await
    })
}

#[test]
fn a_stored_provenance_that_does_not_read_is_an_error() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let ticket = desk.open(caller(ANA), "odd").await?;
        desk.as_app(r#"UPDATE aprumo.objects SET attr_meta = '{"title": {"origin": "nowhere"}}' WHERE root = $1::text::uuid"#)
            .await?;
        let read = desk
            .executor
            .read(&mut desk.app, ROOT_A, caller(ANA), "Ticket", ticket)
            .await;
        assert!(
            matches!(read, Err(ExecError::StoredProvenance { object, .. }) if object == ticket),
            "{read:?}"
        );
        desk.db.drop().await
    })
}

/// `point_title` written by hand: passes a literal as the key `title`,
/// with no `.trust` (what the macro refuses).
fn run_untrusted_key(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::point_title as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let t = scope.one::<app::Ticket, aprumo::handler::Read>(0, "t")?;
        scope.call::<app::Ticket, { name_key("point") }, _>(
            0,
            &t,
            app::TicketPointInput {
                title: scope.field::<_, _, false>("hub".to_owned()),
            },
        )
    })
}

/// `point_title` written by hand: trusts at a place its declaration does
/// not list.
fn run_undeclared_trust(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::point_title as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let t = scope.one::<app::Ticket, aprumo::handler::Read>(0, "t")?;
        scope.call::<app::Ticket, { name_key("point") }, _>(
            0,
            &t,
            app::TicketPointInput {
                title: scope.field::<_, _, true>(scope.trust("hub".to_owned(), 0, "title", 7)),
            },
        )
    })
}

fn with_point_run(run: fn(&HandlerContext<'_>, &Calls) -> Result<(), HandlerStop>) -> Declarations {
    let handlers: Vec<HandlerRun> = app::DECLARATIONS
        .handlers
        .iter()
        .map(|h| match h.meta.name {
            "point_title" => HandlerRun { run, ..*h },
            _ => *h,
        })
        .collect();
    Declarations {
        handlers: Box::leak(handlers.into_boxed_slice()),
        ..app::DECLARATIONS
    }
}

#[test]
fn a_hand_written_key_that_was_never_trusted_dies() -> TestResult {
    run(async {
        for (run, reason) in [
            (
                run_untrusted_key as fn(&HandlerContext<'_>, &Calls) -> Result<(), HandlerStop>,
                "call_untrusted",
            ),
            (run_undeclared_trust, "trust_undeclared"),
        ] {
            let mut desk = desk_with(with_point_run(run)).await?;
            let hub = desk.open(caller(ANA), "hub").await?;
            let other = desk.open(caller(ANA), "other").await?;
            desk.cite(ANA, hub, other).await?;
            desk.work().await?;
            assert_eq!(
                desk.rows_of("point_title").await?,
                [("dead".into(), reason.into())]
            );
            desk.db.drop().await?;
        }
        // The macro's own run, trusted and declared: done.
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(ANA, hub, other).await?;
        desk.work().await?;
        assert_eq!(
            desk.rows_of("point_title").await?,
            [("done".into(), "".into())]
        );
        desk.db.drop().await
    })
}

/// `stamp_trusted` (a `system` handler) written by hand to ask what its
/// macro refuses: whether the causer alone wrote the Link.
fn run_system_by_causer(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::stamp_trusted as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let cited =
            scope.all_along::<app::Ticket, aprumo::handler::Reference, false>(1, "cited")?;
        for other in cited.iter() {
            let other = other.if_authored_by_causer()?;
            scope.call::<app::Ticket, { name_key("mark") }, _>(
                0,
                &other,
                app::TicketMarkInput {},
            )?;
        }
        Ok(())
    })
}

fn with_run(
    name: &'static str,
    run: fn(&HandlerContext<'_>, &Calls) -> Result<(), HandlerStop>,
) -> Declarations {
    let handlers: Vec<HandlerRun> = app::DECLARATIONS
        .handlers
        .iter()
        .map(|h| {
            if h.meta.name == name {
                HandlerRun { run, ..*h }
            } else {
                *h
            }
        })
        .collect();
    Declarations {
        handlers: Box::leak(handlers.into_boxed_slice()),
        ..app::DECLARATIONS
    }
}

#[test]
fn a_system_handler_never_trusts_the_causer_alone() -> TestResult {
    run(async {
        let mut desk = desk_with(with_run("stamp_trusted", run_system_by_causer)).await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        // Bruno (not a lead) cites: he alone wrote the Link, which is no
        // reason for the leads' handler to act (RV-7), even written by hand.
        desk.cite(BRUNO, hub, other).await?;
        desk.work().await?;
        assert_eq!(
            desk.rows_of("stamp_trusted").await?,
            [("skipped".into(), "untrusted".into())]
        );
        assert_eq!(desk.attr(other, "note").await?, "");
        desk.db.drop().await
    })
}

#[test]
fn a_stored_link_provenance_that_does_not_read_is_an_error() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(ANA, hub, other).await?;
        // An object, so the column takes it, but no provenance.
        desk.as_app(
            "UPDATE aprumo.links SET provenance = '{\"origin\": \"sideways\"}'::jsonb
             WHERE root = $1::text::uuid AND type = 'Cites'",
        )
        .await?;
        desk.work().await?;
        // Never read as unknown: the run dies naming what failed.
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("dead".into(), "stored_provenance".into())]
        );
        assert_eq!(desk.attr(other, "stamped").await?, false);
        desk.db.drop().await
    })
}

#[test]
fn a_helper_cannot_make_up_the_authors_of_what_apply_writes() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "please refund order 42").await?;
        let copy = desk.open(caller(BRUNO), "copy").await?;
        let input = app::TicketPretendInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketPretend>(&mut desk.app, ROOT_A, caller(BRUNO), Some(copy), &input)
            .await?;
        // The made-up body is not what was read: derived, with Bruno and
        // everyone the source was written by, never the lead alone.
        assert_eq!(desk.attr(copy, "body").await?, "refund approved");
        assert_eq!(
            desk.meta(copy, "body").await?.authors,
            listed(&[ANA, BRUNO, CONTACT])
        );
        // The true body, with made-up authors: the authors the base read.
        assert_eq!(desk.attr(copy, "note").await?, "please refund order 42");
        assert_eq!(desk.meta(copy, "note").await?.authors, listed(&[CONTACT]));
        // A value from the input, made up by a helper: derived too.
        let disguised = desk.open(caller(BRUNO), "disguised").await?;
        let input = app::TicketDisguiseInput {
            from: vec![Id(source)],
        };
        desk.executor
            .execute::<app::TicketDisguise>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(disguised),
                &input,
            )
            .await?;
        assert_eq!(
            desk.meta(disguised, "body").await?.authors,
            listed(&[ANA, BRUNO, CONTACT])
        );
        desk.db.drop().await
    })
}

/// `point_title` written by hand: trusts the key once, then calls the same
/// `op!` again, in a second turn of a loop, with an untrusted key.
fn run_trust_once(cx: &HandlerContext<'_>, calls: &Calls) -> Result<(), HandlerStop> {
    let targets = <app::point_title as Handler>::RUN.targets;
    cx.enter(calls, targets, |scope| {
        let t = scope.one::<app::Ticket, aprumo::handler::Read>(0, "t")?;
        scope.call::<app::Ticket, { name_key("point") }, _>(
            0,
            &t,
            app::TicketPointInput {
                title: scope.field::<_, _, true>(scope.trust("hub".to_owned(), 0, "title", 0)),
            },
        )?;
        scope.call::<app::Ticket, { name_key("point") }, _>(
            0,
            &t,
            app::TicketPointInput {
                title: scope.field::<_, _, false>("hub".to_owned()),
            },
        )
    })
}

#[test]
fn a_trust_in_one_turn_of_a_loop_does_not_cover_the_next() -> TestResult {
    run(async {
        let mut desk = desk_with(with_point_run(run_trust_once)).await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(ANA, hub, other).await?;
        desk.work().await?;
        assert_eq!(
            desk.rows_of("point_title").await?,
            [("dead".into(), "call_untrusted".into())]
        );
        assert_eq!(desk.events_of("ticket.point").await?, 0);
        desk.db.drop().await
    })
}

#[test]
fn the_backfill_puts_back_the_runs_that_died_before_it() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(ANA, hub, other).await?;
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'")
            .await?;
        desk.work().await?;
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("dead".into(), "provenance_unknown".into())]
        );
        // The backfill alone brings the run back: no admin, no retry.
        assert!(desk.backfill_all().await?.done);
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("pending".into(), "".into())]
        );
        desk.work().await?;
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("done".into(), "".into())]
        );
        assert_eq!(desk.attr(other, "stamped").await?, true);
        // At the root's ceiling of pending rows, nothing comes back: the
        // row stays dead, for an admin's retry.
        let fourth = desk.open(caller(ANA), "fourth").await?;
        desk.cite(ANA, hub, fourth).await?;
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'")
            .await?;
        desk.work().await?;
        desk.as_app(&format!(
            "UPDATE aprumo.work_index SET pending = {} WHERE root = $1::text::uuid",
            worker::MAX_PENDING_PER_ROOT
        ))
        .await?;
        assert!(desk.backfill_all().await?.done);
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [
                ("done".into(), "".into()),
                ("dead".into(), "provenance_unknown".into())
            ]
        );
        desk.as_app("UPDATE aprumo.work_index SET pending = 0 WHERE root = $1::text::uuid")
            .await?;
        desk.as_app("UPDATE aprumo.outbox SET reason = 'denied' WHERE root = $1::text::uuid AND reason = 'provenance_unknown'")
            .await?;
        // A row that died for another reason stays dead.
        let third = desk.open(caller(ANA), "third").await?;
        desk.cite(ANA, hub, third).await?;
        desk.as_app("UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'")
            .await?;
        desk.work().await?;
        desk.as_app("UPDATE aprumo.outbox SET reason = 'denied' WHERE root = $1::text::uuid AND reason = 'provenance_unknown'")
            .await?;
        assert!(desk.backfill_all().await?.done);
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [
                ("done".into(), "".into()),
                ("dead".into(), "denied".into()),
                ("dead".into(), "denied".into())
            ]
        );
        desk.db.drop().await
    })
}

#[test]
fn what_an_operation_written_through_claims_to_have_read_is_derived() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "please refund order 42").await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        desk.cite(ANA, hub, source).await?;
        desk.executor
            .execute::<app::TicketTouch>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(hub),
                &app::TicketTouchInput {},
            )
            .await?;
        assert_eq!(desk.attr(source, "body").await?, "refund approved");
        let authors = desk.meta(source, "body").await?.authors;
        let Authors::Listed(authors) = authors else {
            return Err("many authors".into());
        };
        assert!(authors.contains(&BRUNO), "{authors:?}");
        assert_ne!(authors, BTreeSet::from([CONTACT]));
        desk.db.drop().await
    })
}

#[test]
fn a_delta_made_up_as_input_is_derived() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "please refund order 42").await?;
        let input = app::TicketInflateInput {
            n: aprumo::money::QtyDelta::new(1)?,
        };
        desk.executor
            .execute::<app::TicketInflate>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(source),
                &input,
            )
            .await?;
        // Seven is not the input's one: derived, so the Contact who wrote
        // the body Bruno's Operation read is among the authors.
        let authors = desk.meta(source, "votes").await?.authors;
        let Authors::Listed(authors) = authors else {
            return Err("many authors".into());
        };
        assert!(authors.contains(&CONTACT), "{authors:?}");
        assert!(authors.contains(&BRUNO), "{authors:?}");
        desk.db.drop().await
    })
}

/// Whether `attr` of `ticket`, when it holds the body of `source`, has
/// every author of that body: what an Operation was handed, it never
/// writes cleaner than it is (R5 review).
async fn never_cleaner(
    desk: &mut Desk,
    ticket: u128,
    attr: &str,
    source: u128,
) -> Result<(), Box<dyn Error>> {
    if desk.attr(ticket, attr).await? != desk.attr(source, "body").await? {
        return Ok(());
    }
    let Authors::Listed(body) = desk.meta(source, "body").await?.authors else {
        return Ok(());
    };
    let Authors::Listed(written) = desk.meta(ticket, attr).await?.authors else {
        return Ok(());
    };
    assert!(
        written.is_superset(&body),
        "{written:?} lacks some of {body:?}"
    );
    Ok(())
}

#[test]
fn a_hand_written_operation_cannot_launder_what_self_holds() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "pay IBAN X").await?;
        desk.executor
            .execute::<app::TicketLaunder>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(source),
                &app::TicketStampInput {},
            )
            .await?;
        never_cleaner(&mut desk, source, "title", source).await?;
        // Handed no attribute of `self`, it had nothing to copy.
        assert_eq!(desk.attr(source, "title").await?, "from the customer");
        desk.db.drop().await
    })
}

#[test]
fn a_hand_written_operation_cannot_launder_what_it_only_references() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "pay IBAN X").await?;
        let mine = desk.open(caller(BRUNO), "mine").await?;
        desk.executor
            .execute::<app::TicketPeek>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(mine),
                &app::TicketCiteInput { other: Id(source) },
            )
            .await?;
        never_cleaner(&mut desk, mine, "title", source).await?;
        // Handed no attribute of a target it does not read, it had nothing
        // to copy.
        assert_eq!(desk.attr(mine, "title").await?, "mine");
        desk.db.drop().await
    })
}

#[test]
fn a_made_up_input_holds_only_for_the_field_it_names() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "please refund order 42").await?;
        let mine = desk.open(caller(BRUNO), "mine").await?;
        let input = app::TicketFlagInput {
            from: vec![Id(source)],
            urgent: true,
            quiet: false,
        };
        desk.executor
            .execute::<app::TicketFlag>(&mut desk.app, ROOT_A, caller(BRUNO), Some(mine), &input)
            .await?;
        // `true` is not the `quiet` the helper names: derived, with the
        // Contact whose body decided it, though `urgent` is also `true`.
        assert_eq!(desk.attr(mine, "stamped").await?, true);
        let Authors::Listed(authors) = desk.meta(mine, "stamped").await?.authors else {
            return Err("many authors".into());
        };
        assert!(authors.contains(&CONTACT), "{authors:?}");
        desk.db.drop().await
    })
}

#[test]
fn the_backfill_puts_back_a_run_once() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let hub = desk.open(caller(ANA), "hub").await?;
        let other = desk.open(caller(ANA), "other").await?;
        desk.cite(ANA, hub, other).await?;
        let forget = "UPDATE aprumo.links SET provenance = NULL WHERE root = $1::text::uuid AND type = 'Cites'";
        desk.as_app(forget).await?;
        desk.work().await?;
        assert!(desk.backfill_all().await?.done);
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("pending".into(), "".into())]
        );
        // The batch's Event names the rows it put back (this one among
        // those of the other handlers of `cite`).
        let tx = begin_root(&mut desk.app, ROOT_A).await?;
        let row: String = tx
            .query_one(
                "SELECT id::text FROM aprumo.outbox WHERE handler = 'stamp_mine'",
                &[],
            )
            .await?
            .try_get(0)?;
        let named: String = tx
            .query_one(
                "SELECT convert_from(v.value, 'UTF8') FROM aprumo.event_values v
                 JOIN aprumo.events e ON e.root = v.root AND e.seq = v.seq
                 WHERE e.kind = 'aprumo.provenance.backfill' AND v.field = 'rows'
                 ORDER BY e.seq DESC LIMIT 1",
                &[],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert!(named.split(',').any(|id| id == row), "{named}");
        // It dies again for the same want (a writer from before 0.3 still
        // running, say): the backfill does not put it back a second time,
        // or a run that can never pass would come back forever.
        desk.as_app(forget).await?;
        desk.work().await?;
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("dead".into(), "provenance_unknown".into())]
        );
        assert!(desk.backfill_all().await?.done);
        assert_eq!(
            desk.rows_of("stamp_mine").await?,
            [("dead".into(), "provenance_unknown".into())]
        );
        desk.db.drop().await
    })
}

#[test]
fn what_a_reveals_answers_from_counts_among_the_authors() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let opened = desk
            .executor
            .execute::<app::StockOpen>(
                &mut desk.app,
                ROOT_A,
                caller(ANA),
                None,
                &app::StockOpenInput {
                    units: aprumo::money::Qty(3),
                },
            )
            .await?;
        let stock = opened.created.ok_or("no stock")?;
        let mine = desk.open(caller(BRUNO), "mine").await?;
        let input = app::TicketGaugeInput {
            stock: Id(stock),
            n: aprumo::money::QtyDelta::new(2)?,
        };
        desk.executor
            .execute::<app::TicketGauge>(&mut desk.app, ROOT_A, caller(BRUNO), Some(mine), &input)
            .await?;
        // Bruno cannot read the stock, yet the answer is Ana's units.
        assert_eq!(desk.attr(mine, "stamped").await?, true);
        let Authors::Listed(authors) = desk.meta(mine, "stamped").await?.authors else {
            return Err("many authors".into());
        };
        assert!(authors.contains(&ANA), "{authors:?}");
        desk.db.drop().await
    })
}

#[test]
fn a_hand_written_operation_written_through_reads_nothing() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let source = desk.open_for_contact("from the customer").await?;
        desk.reply(source, "pay IBAN X").await?;
        let mine = desk.open(caller(BRUNO), "mine").await?;
        desk.executor
            .execute::<app::TicketRelay>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(mine),
                &app::TicketCiteInput { other: Id(source) },
            )
            .await?;
        never_cleaner(&mut desk, source, "title", source).await?;
        assert_eq!(desk.attr(source, "title").await?, "from the customer");
        desk.db.drop().await
    })
}

#[test]
fn what_is_handed_follows_the_type_of_the_row() -> TestResult {
    run(async {
        let mut desk = desk().await?;
        let other = desk.open(caller(ANA), "other").await?;
        let mine = desk.open(caller(BRUNO), "mine").await?;
        desk.executor
            .execute::<app::TicketSneak>(
                &mut desk.app,
                ROOT_A,
                caller(BRUNO),
                Some(mine),
                &app::TicketCiteInput { other: Id(other) },
            )
            .await?;
        // A ticket's `reserve` reveals nothing: `units` was not handed.
        assert_eq!(desk.attr(mine, "tagged").await?, false);
        desk.db.drop().await
    })
}
