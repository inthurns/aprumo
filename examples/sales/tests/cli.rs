//! The `base` command on the sales example: `explain` of the owner list.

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
