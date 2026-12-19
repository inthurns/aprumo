Declares an Operation: the only way state changes.

```rust,ignore
define_operation! { make on Transfer, group: payments, creates: true,
    callers: [Person, Integration],       // default: [Person]
    agents: allow,                        // allow | confirm | never (omitted is `never`)
    sensitive: false,                     // true: step-up, never agents
    expose: http,                         // http | http(path: "/...") | none
    context: { amount: Int },             // values root policies may read
    input: { src: Id, dst: Text max 20, amount: Money(BRL)+ },
    uses: {
        src: input.src => read + account.debit + link(Debit),
        dst: root.Account[number == input.dst] => reference + account.credit + link(Credit),
    },
    triggers: [],                         // the handlers it wakes; may be left out when none
    check: |_transfer, input, _src, _dst| input.dst != "000", // false refuses (422)
    apply: |transfer, input, src, dst| {
        src.debit(input.amount);
        src.link_debit();
        dst.credit(input.amount);
        dst.link_credit();
    },
}
```

- **`group`** (required): the permission group a role or a grant needs.
- **`agents:`** (since 0.4): `allow` (an agent may call it for its person,
  within its delegation), `confirm` (an agent's call waits for its person
  to confirm it) or `never`. `agents:` omitted is `agents: never`. Refused
  at compile time: `allow` on an Operation that creates or removes a
  structural Link (`grant`, `member_of`, a `cedar_attr`), itself or
  through an Operation it writes through; `confirm` on a `sensitive`
  Operation, or with `writes_access` (its own or that of an Operation it
  writes through); an Operation open to more
  agents than one it writes through (`allow` over `confirm` or `never`,
  `confirm` over `never`); and, under `confirm`, every Object shown without
  `read` whose type has no `display` attribute (principals are shown by id
  and identities) and any path from a `personal` input field to a
  `unique` attribute.
- **`writes_access: [attr, ...]`** (since 0.4): the `access` attributes of
  its own type it may set. The setter of an `access` attribute
  (`set_frozen`) compiles only in an Operation that declares it; without
  it the error (E0277) names the attribute and its type ("operation
  `AccountFreeze` sets `frozen`, an `access` attribute of `Account`,
  without declaring it"), with the Operation by its generated marker
  (`<Type><Name>`). The executor refuses any other `access` write, for
  every caller. An agent
  writes no `access` attribute in 0.4 (`agents: allow` with
  `writes_access` compiles, and agents are refused at run time).
- **`uses { name: path => modes }`**: every Object the Operation touches,
  and how. The executor refuses any other write.
  - *Paths* start at `self`, `parent`, `actor`, `input.x` (an `Id`),
    `root.T[attr == input.x]` (a `unique(lookup)`) or
    `input.xs[] in root.T max N`, then take at most 3 steps: `.parent`,
    `.children(T)`, `.links(L)`, `.to`. Going through an Object (other than
    `self`) needs `read` on it.
  - *Modes*, joined by `+`: `read`, `reference`, `create`,
    `<type>.<action_or_operation>`, `link(L)`, `unlink(L)`.
- **`apply`** gets `self`, the input and one typed handle per target, with
  only the methods its modes allow (`debit`, `link_debit`, ...); `self` has
  typed setters (`set_<attr>`). **`check`** returns `false` to refuse
  (`CheckFailed`) and never writes.
  Both receive only what `uses` lets them read: `self` comes with no
  attributes (reading them takes a target `self => read`, e.g.
  `uses { me: self => read }`), and a target without `read` comes with only
  the attribute a `reveals` of its action answers for (`available(n)`).
  Each input field arrives as an `Input<T>` (it reads as `T`): a setter
  or action given it records the caller as the value's author (design
  §4). Setters and actions take any sealed `Given<T>` (a plain `T`, an
  `Input<T>`, an attribute as read); a value computed in `apply` is
  recorded as derived, with the authors of everything the Operation
  read. The executor holds a claim only when the value is the one it
  names (the input's field, or the attribute as loaded): the app cannot
  make up a cleaner one.
- **`triggers: [handler, ...]`** (since 0.3): every listed handler whose
  `on` this Operation can generate, and no other; `catalog!` names what is
  missing or extra, and `base fix` rewrites the list. It counts the kinds
  of the Operations it writes through (`<type>.<op>` modes). Left out, it
  is `[]`.
- Generates `<Type><Op>Input` (the input) and `<Type><Op>` (the Operation,
  run by `Executor::execute`).

Listed in [`catalog!`](macro.catalog.html) under `operations`, and in its
type's `ops`. `base explain <type.op>` shows what it locks, needs and writes.
