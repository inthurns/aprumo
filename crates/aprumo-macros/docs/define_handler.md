Declares a handler: a reaction to an Event, run after the commit, in a
transaction of its own (since 0.3).

```rust,ignore
// As whoever caused the Event, with her permissions when it runs.
define_handler! { mark_large_orders, on: Order.created, as: causer,
    uses: { o: self => read, stores: o.links(Desk).to => reference },
    do: |_ev, o, _stores| {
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
  name given to it) and `L` is a structural Link (`parent`, `grant`,
  `member_of`, `cedar_attr`) from `self`'s type; modes are `read` and `reference`. A
  handler never writes: only the Operations it calls do.
- **`do: |ev, targets...| ...`**: gets the Event (a `HandlerEvent`: root,
  position, kind, causer) and one handle per target (a `Handle`, or
  `Handles` for a Link followed; `view()` when `read`, `id()` always);
  returns `Result<(), HandlerStop>`. Only two macros and `deliver` are
  allowed in it:
  - `guard!(cond)?`: when `cond` does not hold, the run ends with no
    effect. That is *skipped*, not an error (an Operation's `check` that
    refuses is the error, 422). The `?` is required.
  - `op!(<type>.<op>, target[, <Type><Op>Input { field: value, ... }])`,
    followed by `?` or ending its block: calls an Operation on a target of
    this handler (whose type must be the Operation's); without an input,
    the Operation's input is empty. Each field takes a value of its own
    type, and an `Id` only from `.id()` of a target (until `Tainted`
    values, 0.3 milestone R4); a list of them as
    `targets.iter().map(|t| t.id()).collect::<Vec<_>>()`. An `op!` without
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

Every Operation that can generate the kind lists the handler in its
`triggers: [...]`, exactly; `catalog!` names what is missing or extra, and
`base fix` rewrites those lists from the sources. Handlers whose calls lead
back to an Operation that wakes them form a cycle, refused with its path.

Listed in [`catalog!`](macro.catalog.html) under `handlers`. `base explain
<handler>` shows its kind, authority, reads and calls, and `base explain
<type.op>` the handlers an Operation wakes.
