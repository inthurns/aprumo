Declares a handler: a reaction to an Event, run after the commit, in a
transaction of its own (since 0.3).

```rust,ignore
// As whoever caused the Event, with her permissions when it runs.
define_handler! { mark_large_orders, on: Order.created, as: causer,
    uses: { o: self => read },
    do: |_ev, o| {
        guard!(o.view().total().is_some_and(|t| t.minor >= LARGE_ORDER_MINOR))?;
        op!(order.mark_large, o)
    },
}

// As the base, with the groups of `director`, calling only what `ops` lists.
define_handler! { review_reassigned, on: order.reassign,
    as: system(owner: director, ops: [order.flag_review]),
    uses: { o: self => reference },
    do: |_ev, o| op!(order.flag_review, o),
}

// Along a `ref` Link (`define_link! { Watcher: Order -> Person, ref, .. }`)
// a target arrives `Tainted`: the run cleans it before it uses it.
define_handler! { tell_watchers, on: order.relocate, as: causer,
    uses: { o: self => read, w: o.links(Watcher).to => reference },
    do: |_ev, _o, w| {
        for person in w.iter() {
            deliver(person.if_authored_by_causer()?, fields: [region], channel: inbox)?;
        }
        Ok(())
    },
}
```

- **`on`** (required): the kind of Event it listens to, case-sensitive.
  - `<type>.<op>` (lower case): an Operation ran; `self` is its Object.
  - `<Type>.created`, `<Type>.updated`, `<Type>.<change>`: an Object of
    the type changed; `self` is that Object.
  - `<Link>.created`, `<Link>.removed`: a Link changed; `self` is its
    `from` end.
  - Never a kind of the base (`aprumo.*`); `catalog!` refuses a kind no
    listed Operation generates, and names the closest one.
  - `Tick("<cron>")` or `Tick("<cron>", tz: <calendar>)` (since 0.3): a
    schedule, no Event. Five fields (minute, hour, day of the month,
    month, day of the week 0-6 with Sunday 0), numbers only (`*`, `a`,
    `a-b`, `*/step`, `a-b/step`, lists with `,`; never `a/step`), in UTC or in the zone of a
    [`define_calendar!`](macro.define_calendar.html). Refused when it
    compiles: six fields (seconds: below `MIN_TICK`, one minute), both
    day fields restricted, a cron that never fires. A `Tick` acts as
    `system`, with no `uses` (no `self`), no causer and no `after`. Missed
    firings fire once. A new `Tick`, or a changed cron or zone, reaches
    roots the worker finds at its first visit after the deploy; a root
    created before 0.3 needs `Executor::schedule` once.
- **`after`** (since 0.3): `after: 30m` (`s`, `m`, `h`, `d`; 1 s to
  `MAX_AFTER`, 365 days) or `after: N business_days(<calendar>)` (1 to
  `MAX_BUSINESS_DAYS`, 200; same local time, in the calendar's zone). The
  row waits until then; a count past `MAX_AFTER_DAYS` days is born `dead`
  (`after_too_far`). Until due, the row stays out of the queue, in
  `MAX_WAITING_PER_ROOT` (100 000) per root, past which the Operation is
  refused whole (`too_many_waiting`, a 429); due, it enters the queue
  (`MAX_PENDING_PER_ROOT`) only when there is room.
- **`as`** (required): whose authority its Operations run with.
  - `causer`: whoever caused the Event, with her permissions when the
    handler runs. It calls no `sensitive` Operation.
  - `system(owner: <role>, ops: [<type.op>, ...])`: the base, with the
    groups of the role `owner` (a listed role). `ops` is exact: every
    `op!` names one of them, and each of them is called. None is
    `sensitive` or structural (creates or removes a structural Link, or
    writes an Object with an `access` attribute), each has `System` among
    its `callers`, and `owner` holds the group of each.
- **`uses { name: path => modes }`**: what the `do` reads. Paths are
  `self` and `<target>.links(L).to`, where `<target>` is `self` (or the
  name given to it) and `L` is a Link from `self`'s type: a structural one
  (`parent`, `grant`, `member_of`, `cedar_attr`), whose targets arrive
  clean, or a `ref` one, whose targets arrive `Tainted` (below). Modes
  are `read` and `reference`. A handler never writes: only the
  Operations it calls do.
- **Clean and `Tainted` targets** (since 0.3): `self` and the targets
  along a structural Link are clean. A target along a `ref` Link arrives
  as `Tainted<Handles>`: `iter()`, `len()` and `view()` on each (to read
  and compare), but no `.id()`, and it is neither an `op!` target nor a
  `deliver` recipient. To use one:
  - `x.if_trusted()?` gives the clean handle, or ends the run `skipped`
    (`untrusted`, the skipped Event names the target) like a `guard!`.
    For `as: causer`, the Link was written by the causer alone; for
    `as: system`, every author of the Link is the base writing for this
    `owner` or a person holding the `owner` role now.
  - `x.if_authored_by_causer()?` (`as: causer` only): the Link was
    written by the causer alone; else `skipped` (`untrusted`).
  - `x.trusted()` and `x.authored_by_causer()` give an `Option` instead:
    the run passes over that Object and goes on.
  - `x.trust("reason")`, as a whole `op!` argument (a target or a field
    value) or as a whole `deliver` recipient, trusts it at that place
    only, with a literal reason, not empty, on one line, no space at
    either end. Each one needs an entry in `trust.lock`, checked by
    `base check --trust-lock <file>` (keep the file under CODEOWNERS):
    `<handler> op<i>.<argument> #<k> <hash> <reason>` (`deliver<i>.to`
    for a recipient; `i` counts the `op!`s, or the `deliver`s, of the
    handler from 0, `k` the `.trust`s at that argument, and `hash` is the
    expression's), which `base check` prints for a `.trust` without one.

  In every case the Link must have been written directly or by the base,
  by a known writer. A structural Link written by an agent, imported, or
  by an unknown writer ends the run `skipped` (`untrusted`) before the
  `do`; a Link with no provenance stored yet (written before 0.3, until
  `Executor::backfill_provenance` fills the root) ends it `dead`
  (`provenance_unknown`), and the backfill puts it back once.
- **`do: |ev, targets...| ...`**: gets the Event (a `HandlerEvent`: root,
  position, kind, causer) and one handle per target (a `Handle`, or
  `Handles` for a Link followed; `view()` when `read`, `id()` always);
  returns `Result<(), HandlerStop>`. Only two macros and `deliver` are
  allowed in it:
  - `guard!(cond)?`: when `cond` does not hold, the run ends with no
    effect. That is *skipped*, not an error (an Operation's `check` that
    refuses is the error, 422). The `?` is required.
  - `op!(<type>.<op>, target[, <Type><Op>Input { field: value, ... }])`,
    followed by `?` or ending its block: calls an Operation on a clean
    target of this handler (whose type must be the Operation's); without
    an input, the Operation's input is empty. Each field takes a value of
    its own type. A **key field**, one that finds a target of the called
    Operation (`input.x`, `root.T[attr == input.x]`, `input.xs[] in ...`
    in its `uses`), takes only the id of a clean handle (`.id()`; a list
    as `targets.iter().map(|t| t.id()).collect::<Vec<_>>()`) or
    `value.trust("reason")`, never a literal; other fields take plain
    values. The called Operation runs in the row's work transaction, so
    the whole row (every `op!` and `deliver`) has `ROW_DEADLINE` (3 s,
    `aprumo_postgres::worker`), not the 5 s of a direct call: past it the
    statement is cancelled and the row tried again later. An `op!` without
    `?` may only end a block of the `do`, never sit inside `()`, `[]` or a
    block used as a value. No `guard!` nor `op!` may sit inside the
    arguments of another, and no attribute (`#[...]`) nor `async` is
    allowed in the `do`. If the `do` ends in an error, none of its calls is
    kept; and a `guard!` that did not hold or an `op!` that failed fails
    the whole run even when its `Result` was dropped (in a closure, a
    labeled block, an `if` used as a value).
  - `deliver(person, fields: [attr, ...], channel: inbox)?` (since 0.3):
    a message to `person`'s inbox about `self`. The `?` is required.
    `person` is a clean handle of a `Person` (a target along a Link
    `-> Person`, which the handler sees as `PersonPrincipal`): along a
    structural Link it is clean; along a `ref` Link it arrives `Tainted`
    and needs `x.if_authored_by_causer()?`, `x.if_trusted()?` (or the
    `Option` forms), or `x.trust("reason")` as the whole recipient, whose
    `trust.lock` entry is `<handler> deliver<i>.to #<k> <hash> <reason>`.
    A `Tainted` handle, a `Contact`, an agent or any other type does not
    compile. `fields` are attributes of `self`'s type, each once, at most
    `MAX_DELIVER_FIELDS` (16); naming any needs `uses { s: self => read }`
    (`fields: []` sends the reference alone). A `Tick` has no `self`, so
    it cannot `deliver`. `channel: email` comes in 0.8. Every `op!` and
    `deliver` of a run count together against `MAX_CALLS_PER_RUN` (64):
    past it the run dies (`too_many_effects`).

    Each person who may read, by their own roles and grants when the
    worker runs, every Object the handler reads (and `self`), and
    reference every other Object it took, gets the message; anyone else
    is passed over with no trace, and nothing else of the run depends on
    it (the `op!`s, the other messages, the row, how many Events it
    writes: one `aprumo.message.delivered` per run).

    Until the confirmations of 0.4, a run an agent set off (as its
    causer, or through the Operation that woke a `system` handler, down
    the whole chain) that asks for a `deliver` dies `deliver_by_agent`
    before any effect, its `op!`s included. Only the runs that deliver
    are refused: a run of `op!`s alone runs as usual for an agent.
    Nothing is copied: a read of the message reads `self` again, as the
    reader may see it then. People read their inbox through the group
    `aprumo.inbox_own`, which some role must include.
  - The type an `op!` names must resolve, in the `do`, to the same type
    as in the handler's module (a `use` in the `do` cannot rename one).
  - Listen on the Operation's own Event (`comment.post`) to reach every
    mention of a comment once: a handler on `<Link>.created` runs once
    per Link, and its `uses` reaches all the Links of `self`, not the one
    of its Event.

  Handles and ids carry a brand of their run: the compiler refuses one
  made elsewhere as a target or an input (E0521, "borrowed data escapes
  outside of closure"). Names starting with
  `__aprumo` (raw or not) are reserved.

**Why a run ended so.** A run that does not end `done` keeps a code,
never a value, which a person of `role_admin` reads
(`Executor::dead_handler_rows`):

- `skipped`: `guard` (a `guard!` did not hold), `target_missing`,
  `target_unreadable` (the handler's authority cannot read a target now),
  `target_changed`, `untrusted` (above).
- `dead`, and `retry_handler` puts it back: the causer has no identity
  left (`causer_unauthenticated`) or its delegation changed
  (`delegation_changed`); `provenance_unknown`; the `do` too slow or
  panicking (`do_timeout`, `do_panicked`); past `MAX_CALLS_PER_RUN`
  (`too_many_effects`); a `deliver` by an agent's run
  (`deliver_by_agent`) or that breaks its declaration
  (`deliver_undeclared`, `deliver_untrusted`, `deliver_not_a_person`,
  `deliver_without_self`); a call the declaration does not allow
  (`call_*`, `trust_undeclared`); an Operation that refused (its error in
  snake case: `denied`, `invariant`, `check_failed`, ...); a database error
  (`storage_<SQLSTATE>`); out of attempts (`max_attempts`, or
  `max_attempts:<SQLSTATE>` after a transient failure, as `57014` for a
  row cancelled at its deadline).
- born `dead`, never put back: the codes of
  `aprumo_postgres::worker::BORN_DEAD` (`too_deep`, `system_causer`,
  `snapshot_too_large`, `snapshot_missing`, `after_too_far`,
  `malformed_row`).

The whole table, with what each means, is in the doc of
`aprumo_postgres::worker`.

Every Operation that can generate the kind lists the handler in its
`triggers: [...]`, exactly; `catalog!` names what is missing or extra, and
`base fix` rewrites those lists from the sources. Handlers whose calls lead
back to an Operation that wakes them form a cycle, refused with its path.

Listed in [`catalog!`](macro.catalog.html) under `handlers`. `base explain
<handler>` shows its kind, authority, reads and calls, and `base explain
<type.op>` the handlers an Operation wakes.
