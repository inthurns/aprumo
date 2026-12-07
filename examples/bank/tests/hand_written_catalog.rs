//! The macros generate exactly the catalog written by hand in M3.

use aprumo::catalog::{
    Attr, AttrType, Catalog, CedarAttr, GroupDecl, LinkDecl, LinkEnd, LinkKind, OperationDecl,
    RoleDecl, TypeDecl,
};
use aprumo::principal::PrincipalKind::{Integration, Person, System};

#[test]
fn macros_generate_the_hand_written_catalog() {
    assert_eq!(bank::catalog(), hand_written());
}

/// The catalog of M3, written by hand.
fn hand_written() -> Catalog {
    Catalog {
        types: vec![
            TypeDecl {
                name: "Account",
                access: vec![Attr {
                    name: "frozen",
                    ty: AttrType::Bool,
                }],
            },
            TypeDecl {
                name: "Transfer",
                access: vec![],
            },
        ],
        links: vec![
            LinkDecl {
                name: "Holder",
                from: "Account",
                to: LinkEnd::Principal(Person),
                kind: LinkKind::Ref,
                grants: vec![],
                requires: vec![],
                cedar_attr: Some(CedarAttr::Owner("holder")),
            },
            LinkDecl {
                name: "Approver",
                from: "Transfer",
                to: LinkEnd::Principal(Person),
                kind: LinkKind::Ref,
                grants: vec![],
                requires: vec![],
                cedar_attr: Some(CedarAttr::Role("approvers")),
            },
        ],
        operations: vec![
            OperationDecl {
                name: "account.open",
                on: "Account",
                callers: vec![Person],
                agents: true,
                sensitive: false,
                context: vec![],
            },
            OperationDecl {
                name: "account.freeze",
                on: "Account",
                callers: vec![Person, System],
                agents: false,
                sensitive: false,
                context: vec![],
            },
            OperationDecl {
                name: "account.close",
                on: "Account",
                callers: vec![Person],
                agents: false,
                sensitive: true,
                context: vec![],
            },
            OperationDecl {
                name: "transfer.make",
                on: "Transfer",
                callers: vec![Person, Integration],
                agents: false,
                sensitive: false,
                context: vec![Attr {
                    name: "amount",
                    ty: AttrType::Long,
                }],
            },
        ],
        groups: vec![
            GroupDecl {
                name: "accounts",
                operations: vec!["account.open", "account.freeze"],
            },
            GroupDecl {
                name: "closing",
                operations: vec!["account.close"],
            },
            GroupDecl {
                name: "payments",
                operations: vec!["transfer.make"],
            },
        ],
        roles: vec![
            RoleDecl {
                name: "teller",
                groups: vec!["accounts", "payments"],
            },
            RoleDecl {
                name: "manager",
                groups: vec!["accounts", "closing", "payments"],
            },
        ],
    }
}
