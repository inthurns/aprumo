//! The `base` command on the sales example: `explain` of the owner list
//! and of the report.

use aprumo::authz::Authorizer;
use aprumo::id::RootId;

const POLICIES: &str = include_str!("../policies.cedar");

#[test]
fn explain_shows_who_sees_and_who_moves_an_owned_row() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = sales::catalog();
    let policies =
        Authorizer::new(catalog.clone())?.root_policies(RootId::from_raw(0), POLICIES)?;
    for name in ["my_sales", "my_sales.view", "my_sales.view_own"] {
        let text =
            aprumo_cli::explain::explain(name, &sales::DECLARATIONS, &catalog, Some(&policies))
                .ok_or("no read model")?;
        assert!(
            text.contains(
                "calling it: my_sales.view_own (group selling) or my_sales.view (group sales_view)"
            ),
            "{text}"
        );
        // The director holds both groups: it sees the whole root.
        assert!(
            text.contains(
                "roles with both groups: director (they see the whole root by sales_view)"
            ),
            "{text}"
        );
        assert!(
            text.contains("each row: (its owner and my_sales.view_own) or my_sales.view, and no forbid on order.read"),
            "{text}"
        );
        // The policy `order.read when resource.seller == principal` unlocks
        // `sales_admin` through `seller`: moving the owner needs it too.
        assert!(
            text.contains("moving the owner (Seller): oneself, only on an Object being created; otherwise, held on that Object (role or grant): sales_view; and sales_admin (unlocked through `seller` by the root policies)"),
            "{text}"
        );
    }
    let without = aprumo_cli::explain::explain("my_sales", &sales::DECLARATIONS, &catalog, None)
        .ok_or("no read model")?;
    assert!(
        without.contains(
            "the groups root policies unlock through `seller` (pass --policies to list them)"
        ),
        "{without}"
    );
    Ok(())
}

#[test]
fn explain_shows_the_reports_scopes_suppression_and_residues()
-> Result<(), Box<dyn std::error::Error>> {
    let catalog = sales::catalog();
    for name in ["sales_report", "sales_report.view"] {
        let text = aprumo_cli::explain::explain(name, &sales::DECLARATIONS, &catalog, None)
            .ok_or("no read model")?;
        for expected in [
            "scopes: by a role, the whole root: director",
            "without one, a block per grant on a Store (disjoint subtrees, never their union): Manages",
            "a group hides with: fewer than 5 distinct subjects besides whoever asks; one subject past 80% of the count or of a sum (of absolute values)",
            "grace: 30d;",
            "ceilings: 500 groups (then truncated: true), 50000 rows a scope, 50 scopes and 50000 rows a query (then 422 aggregate_too_large), 60 queries a person an hour (then 429)",
            "residues: subtracting combos may reveal a hidden group (differencing: accepted); a new row of one's own counts at once; grace delays a change, never erases it (two queries across its end tell the row apart); a scope emptied by a sealing tells a row of it was sealed, and whoever may seal may keep a scope hidden; a root policy edited and the asker's own roles or agent count at once; a 422 tells a scope is large (or how varied its rows are to a forbid); each query writes an Event (never poll)",
        ] {
            assert!(text.contains(expected), "{expected}\n---\n{text}");
        }
    }
    Ok(())
}

// A handler, as `base explain <handler>` shows it.
#[test]
fn each_handler_is_explained() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = sales::catalog();
    let mut text = String::new();
    for name in [
        "mark_large_orders",
        "review_reassigned",
        "tell_new_seller",
        "review_stale_orders",
        "morning_round",
        "br_business",
        "order.place",
    ] {
        text.push_str(
            &aprumo_cli::explain::explain(name, &sales::DECLARATIONS, &catalog, None)
                .ok_or("not explained")?,
        );
        text.push('\n');
    }
    insta::assert_snapshot!(text);
    Ok(())
}
