Declares a read model: a list of one type's Objects, served at
`GET /r/{root}/views/<name>`. Every key is required: nothing is implicit.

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
  - it follows the filters (they apply before the row-by-row decision), so
    a filter narrows what is counted;
  - a page that examines more rows takes longer.

  Below `max_scan` hidden matches, nothing shows: a filter matching only
  hidden rows answers exactly like one matching nothing. Keep `max_scan`
  low where hidden rows are sensitive.
- Filters: at most `MAX_FILTERS` (8) declared, each value at most
  `MAX_FILTER_VALUE_BYTES` (256); `cursor` is never a filter.
- Rows and answers may gain keys in later versions (`provenance` is
  reserved): clients ignore keys they do not know.
- Until `Tainted` exists, a list does not mark values an agent wrote:
  whoever shows them must treat them as untrusted.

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

### `scope: aggregate(...)` (from the 0.2, L4)

Counts and sums by declared combinations of dimensions, with suppression of
small groups. Not available yet: it is a compile error.

Listed in [`catalog!`](macro.catalog.html) under `read_models`.
