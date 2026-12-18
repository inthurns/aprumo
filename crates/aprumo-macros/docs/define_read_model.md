Declares a read model of one type, served at `GET /r/{root}/views/<name>`:
a list of its Objects (`scope: read` or `scope: owner(<Link>)`) or an
aggregate report of groups (`scope: aggregate(...)`). Every key is
required: nothing is implicit.

```rust,ignore
define_read_model! { accounts on Account,
    scope: read,             // who decides each row (see the scopes below)
    group: listing,          // the group of `accounts.view`: a group of views
    order: id_asc,           // or id_desc (newest first); the cursor is bound to it
    callers: [Person],       // Person, Integration, Contact, System
    agents: never,           // or allow: an agent acting for a person, within its delegation
    fields: [number, balance],
    filters: [number],       // equality, `?number=001`; Text, Bool, Int or Qty
    max_page: 50,            // rows a page returns (at most MAX_PAGE_CEILING)
    max_scan: 500,           // rows a page examines (at most MAX_SCAN_CEILING)
}
```

## Calling a list

- **Calling it** needs `<name>.view`, in `group`, by a role, a grant or a
  root policy, and a caller kind in `callers` (an agent: `agents: allow`
  and the group delegated). With no chance of it anywhere, the answer is
  403 before any Object is looked at, whatever the filters or the cursor.
- **`group` is a group of views:** several read models may share it, but
  no Operation and no permission of a type may be in it (else holding the
  group to run an Operation would also give the list).
- A `view` that comes from a grant lists only the grant's subtree.
- **Pages** go in the declared order with an opaque, encrypted cursor
  (bound to the root, the caller, the read model, its order and the
  filters; it expires after 15 minutes). There is no total count. A page
  stops at `max_page` rows or `max_scan` examined rows.
- **What a page tells about rows the caller cannot see:** after a full
  page, `next` comes only if another visible row follows among those
  examined. Rows past the scan ceiling were not examined, so `next` also
  comes when the ceiling stopped the page. A short or empty page with `next`
  thus says "at least `max_scan` rows matched here, some of them hidden".
  That is the documented residue, and it has limits worth knowing:
  - it is per page and adds up across pages: someone who may list can
    count hidden matches roughly, in units of `max_scan`;
  - it never depends on the filters: they apply after the row-by-row
    decision, so a filter matching only hidden rows answers exactly like
    one matching nothing, page after page;
  - a page that examines more rows takes longer.

  The price: a filter does not narrow the scan. A filter matching few rows
  of a large list may give short or empty pages with `next`; follow it.
  Keep `max_scan` low where hidden rows are sensitive.
- Filters: at most `MAX_FILTERS` (8) declared, each value at most
  `MAX_FILTER_VALUE_BYTES` (256); `cursor` is never a filter.
  In `scope: owner` every filter is one of the `fields` (a row shows there
  without `read`: a filter on another attribute would tell its value).
- Rows and answers may gain keys in later versions: clients ignore keys
  they do not know.
- A list row shows `provenance` as a `GET` does (design §4): an attribute
  whose last write was not `direct` (an agent's, a copy, a value derived
  from what others wrote, one from before 0.3.0) is marked with its
  origin; whoever shows a marked value must treat it as untrusted.

## Scopes

### `scope: read`

Each row also needs `<type>.read` (Cedar, row by row): the type must
declare `read`. With `view` and no readable row, the list is empty (200).

### `scope: owner(<Link>)`

```rust,ignore
define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [place(from)] }

define_read_model! { my_sales on Order,
    scope: owner(Seller),    // the Rust name of the owner Link
    own_group: selling,      // who holds it sees the rows they own
    group: sales_view,       // a manager: the whole root by a role, a subtree by a grant
    order: id_desc,
    callers: [Person],
    agents: allow,
    fields: [total, region, channel],
    filters: [channel],
    max_page: 50,
    max_scan: 500,
}
```

- The Link starts at the listed type, points to `Person` and has
  `cedar_attr: owner(...)`; `own_group` and `group` differ and are both
  groups of views. The type need not declare `read`.
- `own_group` comes by a role only: `catalog!` refuses a `grant` Link that
  gives it, and an `own_group` that is the `group` of any read model (who
  sees its own rows would see every row there).
- Two actions: `<name>.view_own` (in `own_group`; the base forbids it on a
  row the caller does not own) and `<name>.view` (in `group`). A row shows
  if either allows it and no `forbid` denies it: the base's, those on
  either action, **and those on `<type>.read`**. The permits of
  `<type>.read` never show a row here.
- Root policies never `permit` either action, and a root policy naming one
  names both (a `forbid` then holds on both paths): anything else is
  refused when the policies are set.
- An agent acting for a person: the person is the owner, and the groups
  must be delegated. An agent acting for a role has no person behind it:
  403.
- A role holding both groups sees the whole root (by `group`); `base
  explain <name>` says so.
- **One owner per Object:** a second owner Link of the kind is the generic
  conflict. Writing it for oneself is allowed only on an Object the same
  Operation creates; anything else (taking an existing row, giving a row
  away, renouncing it) needs, on that Object (by a role, or a grant on it
  or an ancestor), the `group` of **every** owner read model over that
  Link, and what root policies unlock through the attribute. An owner Link
  that no read model lists by and no root policy reads needs only its
  `requires` and the Operation's group.
- **Old data with two owners** (from before the one-owner rule): nothing on
  that Object is allowed until it is cleaned (the CHANGELOG has the SQL).
- **The detail of a row:** the list does not give `<type>.read`. To let an
  owner open what she owns, add a root policy
  `permit(principal, action == Aprumo::Action::"order.read", resource) when { resource has seller && resource.seller == principal };`
  (see `examples/sales`).

### `scope: aggregate(...)`

Counts and sums by declared combinations of dimensions, never rows. A group
that could single people out is hidden.

```rust,ignore
define_read_model! { sales_report on Order,
    scope: aggregate(
        subject: Seller,              // the owner Link: whose rows they are (one per row)
        scope_type: Store,            // grants of the report count only on a Store
        dims: [region, channel, created(month)],
        combos: [[region], [region, created(month)], [channel, created(month)]],
        measures: [count, sum(total)],
        k: 5,                         // distinct subjects a group needs (at least MIN_K = 5)
        dominance: 80,                // the most one subject may weigh, in %; or `accepted`
        grace: 30d,                   // a change counts after this (1d to 365d)
        differencing: accepted,       // required with more than one combo (see residues)
        max_groups: 500,              // groups a block shows (at most MAX_GROUPS_CEILING)
        max_rows: 50_000,             // rows a scope may hold (at most MAX_AGG_ROWS_CEILING)
    ),
    group: sales_report,
    order: dims,                      // the only order of an aggregate
    callers: [Person],                // a Person only: someone to leave out of `k`
    agents: allow,
}
```

**Declaring it.** Every key is required, and each rule below is a compile
error:
- `subject` follows the rules of `owner(<Link>)`.
- `scope_type` is an ancestor of the type by `parent`, once in the chain.
  Every `grant` Link that gives `group` starts from it, so the scopes never
  overlap.
- A dimension is an attribute of type Text, Bool or Int (never `unique`,
  money or quantity), or `created(day|month|year)`, from the id's time
  (immutable).
- A combo is a set of declared dimensions; `[]` is the grand total.
- `sum(attr)` takes a Money of fixed currency, a Qty or an Int.
- `fields`, `filters`, `max_page`, `max_scan` and `own_group` do not exist
  in an aggregate.
- Aggregates on one type use the same `subject`, `k`, `grace` and
  `dominance`: they answer groups of the same rows (the grand total at
  least), so one could show what another hides. More than one combo among all of them needs
  `differencing: accepted` in each.

**Asking.** `GET /r/{root}/views/<name>?by=region,created(month)&region=sul`:
- `by` is required, once: a declared combo, its names in any order (`by=`
  is the grand total).
- Filters are equalities on the combo's dimensions. A missing, repeated or
  undeclared `by`, a filter outside the combo, a `cursor` or any other
  parameter: the same 400.
- **Who:** `<name>.view`, in `group`.
  - By a role: one scope, the whole root.
  - Otherwise: one scope per grant of `group`, each the subtree of its
    `scope_type` Object.
  - None: 403, before anything is read.
  - An agent needs `group` delegated; an agent for a role (no person
    behind it) gets 403.
  - A root policy may not `permit` the view, nor `forbid` it on a condition
    about the resource (refused when the root's policies are set). A
    `forbid` of the whole action holds.

**The answer.**

```json
{"scopes": [{"scope": "root",
  "groups": [{"dims": {"region": "sul", "created(month)": "2026-11"},
              "measures": {"count": "42", "sum(total)": {"minor": "1234500", "currency": "BRL"}}}],
  "truncated": false}]}
```

- One block per scope (`"root"` or the Object's id), never their union.
- Counts and sums are decimal strings; `count` counts rows. How many
  subjects a group has is never told. Sums are exact (128 bits).
- A dimension of an `Int` is a JSON integer; `created(...)` is the period
  of the row's id in UTC (`YYYY`, `YYYY-MM` or `YYYY-MM-DD`). A row without
  the attribute falls in the group `null`, which no filter selects.
- **A group is hidden** when it has fewer than `k` distinct subjects
  besides whoever asks (and the person an agent acts for). It is also
  hidden when one subject weighs more than `dominance`% of the count or of
  a sum; a sum's weight is the sum of absolute values, so entries of
  opposite sign never hide a dominant subject. Dominance, like `k`, leaves
  out whoever asks: rows of one's own never dilute another's weight.
- A row without a subject counts for nothing: none, or two from old data.
  A subject removed within `grace` with none put back still counts for the
  old one until `grace` passes.
- A row a root `forbid` on `<type>.read` denies counts for nothing either,
  whether it denies the row now or as it was `grace` ago (Cedar, row by
  row; rows Cedar sees alike, with the same `access` attributes and
  `cedar_attr` Links, share one evaluation, unless a forbid names an Object
  of the type or the row changed what a forbid reads within `grace`).
- **Sealing:** a row a `forbid` denies now but not `grace` ago (sealed
  within the grace) never counts, and its whole scope answers no group,
  in every combo (`"groups": []`, `"truncated": false`), until `grace`
  passes. So comparing two queries across the sealing, within `grace`,
  never gives the row's values, not even through another combo.
- A summed value that does not read as its type (or past what a stored
  value reaches) is an error (500), never a zero.
- **Grace:** a change of a dimension, a summed value, the subject, an
  `access` attribute or a `cedar_attr` Link, on a row that already existed,
  counts only after `grace`. Until then the row counts
  with its value before the first change in the window. The change is
  recorded in the same transaction, dated by the database. A row created
  in someone else's name (its subject is not the person behind whoever
  creates it) waits `grace` too, outside every group; one's own new row
  counts at once. So a row an integration, a handler or the system creates
  for a person waits `grace` too (an import counts after it).
- `dominance: 100` never hides a group (no subject passes 100%): it is
  the same as `accepted`, written as a share.
- Moving a row's subject (creating or removing the subject Link for
  someone else) needs `group` too, besides what `owner(...)` asks.
- Past `max_groups` visible groups (after hiding), the first ones in order,
  with `"truncated": true`.
- A scope with more than `max_rows` rows, a shown group's sum past 128
  bits, a root `forbid` on `<type>.read` that must weigh more than
  `MAX_AGG_FORBID_EVALUATIONS` (5 000) rows apart, or more than
  `MAX_AGG_LINK_CHANGES` (5 000) recorded `cedar_attr` Link changes within
  `grace` to undo: 422
  `{"error": "aggregate_too_large"}`. The two ceilings also hold for the
  query as a whole: rows read across its scopes past
  `MAX_AGG_ROWS_CEILING`, Cedar evaluations past
  `MAX_AGG_FORBID_EVALUATIONS`, or more than `MAX_AGG_SCOPES_PER_QUERY`
  (50) scopes give the same 422.
- A grouped value that does not read as its type (or an `Int` past
  `MAX_JSON_INT`) is the same 500, never `null`.
- Past `MAX_AGGREGATE_QUERIES_PER_PERSON_PER_HOUR` (60) queries in the
  clock hour, counting a person with its agents: 429
  `{"error": "rate_limited"}`.
- Every accepted query writes one Event `aprumo.aggregate.queried`
  (`read_model`, `combo`, `scopes` as 32 hex digits, `filters` as a JSON
  object of the filters asked, `outcome`; never the answer). A filter value
  is at most `MAX_FILTER_VALUE_BYTES` (256): past it, the same 400. A 422 also writes one, and so does the first 429 of an hour; a
  403 or a 400 writes nothing. The answer leaves after the commit.

**Residues** (what an aggregate still tells; accept them knowingly):
- **Subtraction between combos:** with `[region]` and `[]`, the grand total
  minus the regions shown is the count of the hidden ones. That is why more
  than one combo needs `differencing: accepted`.
- **New rows over time:** a row one creates as one's own has no grace (its
  values are its first), so two queries apart in time tell it apart.
- **The size ceiling is a signal:** a 422 tells that a scope holds more
  than `max_rows` rows, or, with a root `forbid` on `<type>.read`, how
  varied its rows are to that forbid.
- **Grace delays, it never erases:** a change counts after `grace`; two
  queries across that moment tell the row apart, exactly in a group no
  other row enters or leaves. The write and both queries are Events.
- **Sealing shows as an empty scope:** a scope with rows that answers no
  group tells that a row of it was sealed within `grace`, and when;
  whoever may seal (and unseal) may keep a whole scope's report hidden.
  Give those Operations only to whom may read the rows.
- **What is not recorded counts at once:** a root policy edited (a new
  `forbid` naming a row takes it out at once), and the asker's own roles,
  grants or agent (a `forbid` on the principal).
- **Every query writes an Event:** do not poll an aggregate; the ceiling of
  use and the chain both grow with each call.

Listed in [`catalog!`](macro.catalog.html) under `read_models`.
