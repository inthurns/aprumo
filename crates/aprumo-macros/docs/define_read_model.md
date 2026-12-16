Declares a read model: a list of one type's Objects, served at
`GET /r/{root}/views/<name>`.

```rust,ignore
define_read_model! { accounts on Account,
    group: listing,          // the group of `accounts.view`, its own
    fields: [number, balance],
    filters: [number],       // equality, `?number=001`; Text, Bool, Int or Qty
    max_page: 50,            // rows a page returns (at most MAX_PAGE_CEILING)
    max_scan: 500,           // rows a page examines (at most MAX_SCAN_CEILING)
}
```

- **Calling it** needs `<name>.view`, in `group`, by a role, a grant or a
  root policy. With no chance of it anywhere, the answer is 403 before any
  Object is looked at. A `view` that comes from a grant lists only the
  grant's subtree.
- **Each row** also needs `<type>.read` (Cedar, row by row). With `view` and
  no readable row, the list is empty (200).
- **Pages** go in id order (creation order) with an opaque, encrypted
  cursor. There is no total count. A page stops at `max_page` rows or
  `max_scan` examined rows, so a page may be short with a next cursor.
- The type must declare `read`. `fields` and `filters` name its attributes.
  Every key is required: nothing is implicit.

Listed in [`catalog!`](macro.catalog.html) under `read_models`.
