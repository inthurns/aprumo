Declares a Link between two Objects (or an Object and a principal).

```rust,ignore
define_link! { Debit: Transfer -> Account, ref }
define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder"),
               requires: [open(from)] }
define_link! { Approver: Transfer -> Person, ref, cedar_attr: role("approvers"),
               requires: [appoint(from)] }
define_link! { Share: Folder -> Person, grant(editing), requires: [] }
define_link! { Viewer: Folder -> Contact, grant(viewing), reshare: false }
define_link! { Member: Team -> Person, member_of }
```

- **Kind** (one): `ref`; `grant(<group>)` (gives the group on the subtree
  of `from`, to a Person or a Contact); `member_of`.
- **`cedar_attr`**: `owner("name")` (one principal; may point at oneself)
  or `role("name")` (a set; never oneself). Root policies read it as
  `resource.name`.
- **`requires: [op(from), op(to), ...]`**: Operations the caller must hold
  on an end to create or remove the Link; `[]` says it requires nothing.
  `base check` warns on a structural Link (`grant`, `member_of`,
  `cedar_attr`) that requires nothing.
- **`reshare: false`**: who holds a group through this Link cannot give it
  on.
- Structural Links (`grant`, `member_of`, `cedar_attr`) follow "do not
  escalate", and no agent writes them.

An Operation creates it with `link(L)` on a target, removes it with
`unlink(L)`. Listed in [`catalog!`](macro.catalog.html) under `links`.
