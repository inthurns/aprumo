//! Example aprumo app: a bank with accounts and transfers.
//!
//! Until the declaration macros exist, the catalog is written by hand.

use aprumo::catalog::{
    Attr, AttrType, Catalog, CedarAttr, GroupDecl, LinkDecl, OperationDecl, RoleDecl, TypeDecl,
};
use aprumo::principal::PrincipalKind::{Integration, Person, System};

/// Everything the bank declares.
pub fn catalog() -> Catalog {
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
                to: Person,
                cedar_attr: Some(CedarAttr::Owner("holder")),
            },
            LinkDecl {
                name: "Approver",
                from: "Transfer",
                to: Person,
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
