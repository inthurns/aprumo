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

### `scope: owner(<Link>)` (from the 0.2, L3)

Rows the caller owns (through the Link's `cedar_attr: owner`), or, for a
manager, the rows where `group` holds: the whole root by a role, the
subtree by a grant. Not available yet: it is a compile error.

### `scope: aggregate(...)` (from the 0.2, L4)

Counts and sums by declared combinations of dimensions, with suppression of
small groups. Not available yet: it is a compile error.

Listed in [`catalog!`](macro.catalog.html) under `read_models`.
