//! Aggregates on Postgres 17 (plan-leitura L4): suppression by distinct
//! subjects (`k`, without whoever asks) and by dominance, disjoint scopes,
//! the grace of a change, a row a `forbid` seals, the ceiling of use and
//! the Event of each query.

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{
    AggScope, Aggregated, Caller, DimValue, ExecError, Executor, IdentityOf, Measured,
};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run};
use tokio_postgres::Client;

mod app {
    use aprumo::{
        catalog, define_link, define_operation, define_read_model, define_role, define_type,
    };

    define_type! { Store {
        attrs: { name: Text },
        permissions: { read: reading, reference: reading, create: opening },
        ops: [open, entrust],
    }}
    define_type! { Order {
        attrs: { region: Text, channel: Text, total: Money(BRL), sealed: Bool access init false },
        parent: Store,
        permissions: { read: reading, create: placing },
        ops: [relocate, reassign],
    }}
    define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
    // A store's manager: the report of that store.
    define_link! { Manages: Store -> Person, grant(report), requires: [] }

    define_operation! { open on Store, group: opening, creates: true,
        input: { name: Text max 50 },
        apply: |store, input| store.set_name(input.name.clone()),
    }
    define_operation! { entrust on Store, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + link(Manages) },
        apply: |_store, _input, who| who.link_manages(),
    }
    define_operation! { relocate on Order, group: managing,
        input: { region: Text max 20 },
        apply: |order, input| order.set_region(input.region.clone()),
    }
    define_operation! { reassign on Order, group: managing,
        input: { from: Id, to: Id },
        uses: {
            from: input.from => reference + unlink(Seller),
            to: input.to => reference + link(Seller),
        },
        apply: |_order, _input, from, to| {
            from.unlink_seller();
            to.link_seller();
        },
    }

    define_read_model! { sales on Order,
        scope: aggregate(
            subject: Seller,
            scope_type: Store,
            dims: [region, channel, created(month)],
            combos: [[region], [channel], [region, created(month)], []],
            measures: [count, sum(total)],
            k: 5,
            dominance: 80,
            grace: 30d,
            differencing: accepted,
            max_groups: 3,
            max_rows: 200,
        ),
        group: report,
        order: dims,
        callers: [Person],
        agents: allow,
    }

    define_role! { owner: [opening, placing, managing, reading, granting, report, admin] }
    define_role! { analyst: [report] }
    define_role! { clerk: [managing, reading] }

    catalog! {
        types: [Store, Order],
        links: [Seller, Manages],
        operations: [store.open, store.entrust, order.relocate, order.reassign],
        roles: [owner, analyst, clerk],
        read_models: [sales],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
const ANA: Principal = person(0x500);

const fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

/// Seller number `n` (0x600 + n).
const fn seller(n: u128) -> Principal {
    person(0x600 + n)
}

fn caller(principal: Principal) -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: Some(std::time::SystemTime::now()),
    }
}

/// A root owned by Ana (with `policies`), stores `north` and `south`, and
/// sellers 0..16.
struct Shop {
    executor: Executor,
    client: Client,
    north: u128,
    south: u128,
}

async fn shop(db: &TestDb, policies: &str) -> Result<Shop, Box<dyn Error>> {
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut client,
            ROOT_A,
            policies,
            ANA,
            "owner",
            Identity {
                iss: ISSUER,
                sub: "ana",
            },
        )
        .await?;
    let tx = begin_root(&mut client, ROOT_A).await?;
    for n in 0..16 {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(seller(n).id)],
        )
        .await?;
    }
    tx.commit().await?;
    let mut stores = [0; 2];
    for (i, name) in ["north", "south"].into_iter().enumerate() {
        let input = app::StoreOpenInput { name: name.into() };
        let made = executor
            .execute::<app::StoreOpen>(&mut client, ROOT_A, caller(ANA), None, &input)
            .await?;
        stores[i] = made.created.ok_or("no store")?;
    }
    Ok(Shop {
        executor,
        client,
        north: stores[0],
        south: stores[1],
    })
}

impl Shop {
    /// An order in `store`, sold by `who`, by SQL (no change recorded: as
    /// if placed with its values).
    async fn order(
        &mut self,
        store: u128,
        region: &str,
        total: i64,
        who: Principal,
    ) -> Result<u128, Box<dyn Error>> {
        let id = aprumo_postgres::new_id()?;
        let tx = begin_root(&mut self.client, ROOT_A).await?;
        let attrs = serde_json::json!({
            "region": region,
            "channel": "web",
            "total": { "minor": total.to_string(), "currency": "BRL" },
            "sealed": false,
        });
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Order', $3::text::uuid, $4)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(id),
                &common::uuid(store),
                &attrs,
            ],
        )
        .await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
             VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid, true)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(id),
                &common::uuid(who.id),
            ],
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// One order of 100 in `region` for each of sellers `from..to`.
    async fn orders(
        &mut self,
        store: u128,
        region: &str,
        sellers: std::ops::Range<u128>,
    ) -> Result<Vec<u128>, Box<dyn Error>> {
        let mut ids = Vec::new();
        for n in sellers {
            ids.push(self.order(store, region, 100, seller(n)).await?);
        }
        Ok(ids)
    }

    async fn give(&mut self, role: &str, who: Principal) -> TestResult {
        self.executor
            .give_role(&mut self.client, ROOT_A, caller(ANA), role, who)
            .await?;
        Ok(())
    }

    async fn entrust(&mut self, store: u128, who: Principal) -> TestResult {
        let input = app::StoreEntrustInput { who: Id(who.id) };
        self.executor
            .execute::<app::StoreEntrust>(
                &mut self.client,
                ROOT_A,
                caller(ANA),
                Some(store),
                &input,
            )
            .await?;
        Ok(())
    }

    async fn ask(
        &mut self,
        who: Caller,
        by: &[&str],
        filters: &[(&str, &str)],
    ) -> Result<Aggregated, ExecError> {
        let by: Vec<String> = by.iter().map(|b| (*b).to_owned()).collect();
        let filters: Vec<(String, String)> = filters
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect();
        self.executor
            .aggregate(&mut self.client, ROOT_A, who, "sales", &by, &filters)
            .await
    }

    /// The regions shown in the root's block, by region, with their count.
    async fn regions(&mut self, who: Caller) -> Result<Vec<(String, u64)>, Box<dyn Error>> {
        let answer = self.ask(who, &["region"], &[]).await?;
        let [block] = answer.scopes.as_slice() else {
            return Err("not one block".into());
        };
        Ok(shown(block))
    }

    /// How many Events the root has.
    async fn events(&mut self) -> Result<i64, Box<dyn Error>> {
        let tx = begin_root(&mut self.client, ROOT_A).await?;
        let n: i64 = tx
            .query_one("SELECT count(*) FROM aprumo.events", &[])
            .await?
            .try_get(0)?;
        tx.commit().await?;
        Ok(n)
    }
}

/// Every recorded change leaves the grace: the owner of the database
/// empties the record (no row trigger runs on TRUNCATE). Dating a change
/// in the past would need SQL the lint keeps to the attack tests on the
/// root checks (D-0023): the window's bound itself is a pending item.
async fn past_the_grace(admin: &Client) -> TestResult {
    admin
        .batch_execute("TRUNCATE aprumo.dimension_changes")
        .await?;
    Ok(())
}

/// A block's groups as (first dimension, count).
fn shown(block: &aprumo_postgres::executor::ScopeBlock) -> Vec<(String, u64)> {
    block
        .groups
        .iter()
        .map(|g| {
            let dim = match g.dims.first().map(|(_, v)| v) {
                Some(DimValue::Text(t)) => t.clone(),
                other => format!("{other:?}"),
            };
            let count = g
                .measures
                .iter()
                .find_map(|(name, m)| match (name.as_str(), m) {
                    ("count", Measured::Count(n)) => Some(*n),
                    _ => None,
                })
                .unwrap_or(0);
            (dim, count)
        })
        .collect()
}

// --- Suppression -------------------------------------------------------------

#[test]
fn a_group_needs_five_sellers_besides_whoever_asks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // `sul`: 4 sellers. `norte`: 5. `leste`: 5, one of them Ana.
        shop.orders(north, "sul", 0..4).await?;
        shop.orders(north, "norte", 4..9).await?;
        shop.orders(north, "leste", 9..13).await?;
        shop.order(north, "leste", 100, ANA).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("norte".to_owned(), 5)]
        );
        db.drop().await
    })
}

#[test]
fn many_rows_of_one_seller_never_complete_k() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.orders(north, "sul", 0..4).await?;
        for _ in 0..20 {
            shop.order(north, "sul", 1, seller(0)).await?;
        }
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        db.drop().await
    })
}

#[test]
fn a_dominant_seller_hides_the_group() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // By count: seller 0 has 25 of 30 rows (83%).
        shop.orders(north, "sul", 0..5).await?;
        for _ in 0..25 {
            shop.order(north, "sul", 1, seller(0)).await?;
        }
        // By sum, with opposite signs: seller 5 sold 900 and returned 900
        // (net 0, but 1800 of 1840 in absolute value).
        shop.orders(north, "norte", 5..10).await?;
        // `orders` gives 100 each; seller 5's own are large and opposite.
        shop.order(north, "norte", 900, seller(5)).await?;
        shop.order(north, "norte", -900, seller(5)).await?;
        // `leste`: five even sellers, shown.
        shop.orders(north, "leste", 0..5).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("leste".to_owned(), 5)]
        );
        db.drop().await
    })
}

#[test]
fn two_sellers_from_old_data_count_as_none() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // `sul`: sellers 0..4, and an order of 0.1 with two sellers (4 and
        // 5, the second without the owner slot). Counted as either, `sul`
        // would show 5.
        shop.orders(north, "sul", 0..4).await?;
        let both = shop.order(north, "sul", 100, seller(4)).await?;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(both),
                &common::uuid(seller(5).id),
            ],
        )
        .await?;
        tx.commit().await?;
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        db.drop().await
    })
}

// --- What may be asked --------------------------------------------------------

/// A query: its combo and its filters.
type Asked = (
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
);

#[test]
fn anything_malformed_is_the_same_bad_request() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let before = shop.events().await?;
        let asked: [Asked; 6] = [
            (&["channel", "region"], &[]),
            (&["region", "region"], &[]),
            (&["seller"], &[]),
            (&["region"], &[("channel", "web")]),
            (&["region"], &[("region", "a"), ("region", "b")]),
            (
                &["region", "created(month)"],
                &[("created(month)", "2026-1")],
            ),
        ];
        for (by, filters) in asked {
            let answer = shop.ask(caller(ANA), by, filters).await;
            assert!(
                matches!(answer, Err(ExecError::BadFilter)),
                "{by:?} {filters:?}: {answer:?}"
            );
        }
        // A 400 writes nothing.
        assert_eq!(shop.events().await?, before);
        db.drop().await
    })
}

#[test]
fn whoever_may_not_ask_gets_403_before_anything() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let before = shop.events().await?;
        // No role, no grant: 403, whatever is asked.
        for by in [&["region"][..], &["nonsense"][..]] {
            let answer = shop.ask(caller(seller(0)), by, &[]).await;
            assert!(matches!(answer, Err(ExecError::Denied)), "{answer:?}");
        }
        assert_eq!(shop.events().await?, before);
        db.drop().await
    })
}

// --- Scopes -------------------------------------------------------------------

#[test]
fn a_manager_of_two_stores_gets_two_blocks_never_their_union() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let (north, south) = (shop.north, shop.south);
        // In each store alone, `sul` has 3 sellers; together, 6.
        shop.orders(north, "sul", 0..3).await?;
        shop.orders(south, "sul", 3..6).await?;
        shop.orders(north, "norte", 0..5).await?;
        let carla = seller(11);
        shop.entrust(north, carla).await?;
        shop.entrust(south, carla).await?;
        let answer = shop.ask(caller(carla), &["region"], &[]).await?;
        let mut expected = vec![AggScope::Object(north), AggScope::Object(south)];
        expected.sort();
        let scopes: Vec<AggScope> = answer.scopes.iter().map(|b| b.scope).collect();
        assert_eq!(scopes, expected);
        for block in &answer.scopes {
            let groups = shown(block);
            let wanted = match block.scope == AggScope::Object(north) {
                true => vec![("norte".to_owned(), 5)],
                false => vec![],
            };
            assert_eq!(groups, wanted);
        }
        db.drop().await
    })
}

#[test]
fn renouncing_a_store_never_changes_the_other_block() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let (north, south) = (shop.north, shop.south);
        shop.orders(north, "norte", 0..5).await?;
        shop.orders(north, "sul", 0..3).await?;
        shop.orders(south, "sul", 3..8).await?;
        let carla = seller(11);
        shop.entrust(north, carla).await?;
        shop.entrust(south, carla).await?;
        let before = shop.ask(caller(carla), &["region"], &[]).await?;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let link: String = tx
            .query_one(
                "SELECT id::text FROM aprumo.links WHERE type = 'Manages' AND from_id = $1::text::uuid",
                &[&common::uuid(south)],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        let link = u128::from_str_radix(&link.replace('-', ""), 16)?;
        shop.executor
            .renounce_grant(&mut shop.client, ROOT_A, caller(carla), link)
            .await?;
        let after = shop.ask(caller(carla), &["region"], &[]).await?;
        let north_block = |a: &Aggregated| {
            a.scopes
                .iter()
                .find(|b| b.scope == AggScope::Object(north))
                .cloned()
        };
        assert_eq!(after.scopes.len(), 1);
        assert_eq!(north_block(&after), north_block(&before));
        db.drop().await
    })
}

// --- Residues (documented in the macro's doc) ---------------------------------

#[test]
fn residue_subtraction_between_combos_is_measured() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // `norte` (5 sellers) shows; `sul` (2) is hidden by `region`, but
        // the grand total minus the regions shown gives its count: the
        // residue `differencing: accepted` takes on.
        shop.orders(north, "norte", 0..5).await?;
        shop.orders(north, "sul", 5..7).await?;
        let shown: u64 = shop
            .regions(caller(ANA))
            .await?
            .iter()
            .map(|(_, n)| n)
            .sum();
        let total = shop.ask(caller(ANA), &[], &[]).await?;
        let [block] = total.scopes.as_slice() else {
            return Err("not one block".into());
        };
        let all = shown_count(block);
        assert_eq!(all - shown, 2, "the residue: the hidden group's count");
        db.drop().await
    })
}

#[test]
fn residue_a_new_row_counts_at_once() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.orders(north, "norte", 0..5).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("norte".to_owned(), 5)]
        );
        // A new order has no grace (its values are its first): it counts
        // at once, so two queries tell it apart.
        shop.order(north, "norte", 100, seller(5)).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("norte".to_owned(), 6)]
        );
        db.drop().await
    })
}

/// The count of a block's one group (the grand total).
fn shown_count(block: &aprumo_postgres::executor::ScopeBlock) -> u64 {
    shown(block).first().map_or(0, |(_, n)| *n)
}

// --- Grace ------------------------------------------------------------------

#[test]
fn a_change_counts_only_after_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        // `norte`: 6 sellers. Moving 5 of their orders to `ilha` (twice,
        // through `oeste`) would show `ilha` with 5 and hide `norte`.
        let ids = shop.orders(north, "norte", 0..6).await?;
        for region in ["oeste", "ilha"] {
            for id in &ids[..5] {
                let input = app::OrderRelocateInput {
                    region: region.into(),
                };
                shop.executor
                    .execute::<app::OrderRelocate>(
                        &mut shop.client,
                        ROOT_A,
                        caller(ANA),
                        Some(*id),
                        &input,
                    )
                    .await?;
            }
        }
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("norte".to_owned(), 6)]
        );
        // Past the grace.
        let admin = db.connect_as(Role::Admin).await?;
        past_the_grace(&admin).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("ilha".to_owned(), 5)]
        );
        drop(admin);
        db.drop().await
    })
}

#[test]
fn a_new_seller_counts_only_after_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        // `sul`: 4 sellers and a second order of seller 0. Handing that
        // order to seller 4 would make 5.
        shop.orders(north, "sul", 0..4).await?;
        let moved = shop.order(north, "sul", 100, seller(0)).await?;
        let input = app::OrderReassignInput {
            from: Id(seller(0).id),
            to: Id(seller(4).id),
        };
        shop.executor
            .execute::<app::OrderReassign>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(moved),
                &input,
            )
            .await?;
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        let admin = db.connect_as(Role::Admin).await?;
        past_the_grace(&admin).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)]
        );
        drop(admin);
        db.drop().await
    })
}

#[test]
fn the_app_never_dates_a_change_itself() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        let id = shop.order(north, "sul", 100, seller(0)).await?;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let dated = tx
            .execute(
                "INSERT INTO aprumo.dimension_changes (root, object_id, attr, old_value, new_value, changed_at)
                 VALUES ($1::text::uuid, $2::text::uuid, 'region', '\"sul\"', '\"x\"', now() - interval '40 days')",
                &[&common::uuid(ROOT_A.raw()), &common::uuid(id)],
            )
            .await;
        assert!(dated.is_err(), "{dated:?}");
        drop(tx);
        // Nor rewrites or erases one.
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let aged = tx
            .execute(
                "UPDATE aprumo.dimension_changes SET changed_at = now()",
                &[],
            )
            .await;
        assert!(aged.is_err(), "{aged:?}");
        drop(tx);
        db.drop().await
    })
}

// --- Rows a forbid seals ------------------------------------------------------

#[test]
fn a_sealed_row_never_counts() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(
            &db,
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when { resource.sealed };"#,
        )
        .await?;
        let north = shop.north;
        // `sul`: 5 sellers, one of whose orders is sealed.
        let ids = shop.orders(north, "sul", 0..5).await?;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, '{sealed}', 'true')
             WHERE id = $1::text::uuid",
            &[&common::uuid(ids[0])],
        )
        .await?;
        tx.commit().await?;
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        db.drop().await
    })
}

#[test]
fn root_policies_never_permit_an_aggregate_nor_forbid_it_by_row() -> TestResult {
    run(async {
        let authorizer = aprumo::authz::Authorizer::new(app::catalog())?;
        let permit = authorizer.root_policies(
            ROOT_A,
            r#"permit(principal, action == Aprumo::Action::"sales.view", resource);"#,
        );
        assert!(
            matches!(
                permit,
                Err(aprumo::authz::PolicyError::PermitOnAggregate { .. })
            ),
            "{permit:?}"
        );
        let by_row = authorizer.root_policies(
            ROOT_A,
            r#"forbid(principal, action == Aprumo::Action::"sales.view", resource) when { resource.sealed };"#,
        );
        assert!(
            matches!(
                by_row,
                Err(aprumo::authz::PolicyError::ResourceForbidOnAggregate { .. })
            ),
            "{by_row:?}"
        );
        // A forbid on the whole action holds: 403.
        let db = TestDb::fresh().await?;
        let mut shop = shop(
            &db,
            r#"forbid(principal, action == Aprumo::Action::"sales.view", resource);"#,
        )
        .await?;
        let answer = shop.ask(caller(ANA), &["region"], &[]).await;
        assert!(matches!(answer, Err(ExecError::Denied)), "{answer:?}");
        db.drop().await
    })
}

#[test]
fn a_policy_that_fails_to_evaluate_denies() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // Overflows when evaluated. Were it skipped (Cedar's own default)
        // or computed, it would not fire: only "an error is Deny" refuses.
        let mut shop = shop(
            &db,
            r#"forbid(principal, action == Aprumo::Action::"sales.view", resource) when { 9223372036854775807 + 1 == 0 };"#,
        )
        .await?;
        let answer = shop.ask(caller(ANA), &["region"], &[]).await;
        assert!(matches!(answer, Err(ExecError::Denied)), "{answer:?}");
        db.drop().await
    })
}

// --- Size, truncation ---------------------------------------------------------

#[test]
fn more_groups_than_the_ceiling_are_truncated_after_suppression() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // Five groups of five, and a small one first in order (`a`).
        shop.orders(north, "a", 0..2).await?;
        for region in ["b", "c", "d", "e", "f"] {
            shop.orders(north, region, 0..5).await?;
        }
        let answer = shop.ask(caller(ANA), &["region"], &[]).await?;
        let [block] = answer.scopes.as_slice() else {
            return Err("not one block".into());
        };
        let names: Vec<String> = shown(block).into_iter().map(|(r, _)| r).collect();
        assert_eq!(names, vec!["b", "c", "d"]);
        assert!(block.truncated);
        db.drop().await
    })
}

#[test]
fn a_scope_past_max_rows_is_the_fixed_422_and_writes_its_event() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let (north, south) = (shop.north, shop.south);
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
             SELECT $1::text::uuid, gen_random_uuid(), 'Order', $2::text::uuid,
                    '{\"region\": \"x\", \"channel\": \"web\", \"total\": {\"minor\": \"1\", \"currency\": \"BRL\"}, \"sealed\": false}'
             FROM generate_series(1, 201)",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(south)],
        )
        .await?;
        tx.commit().await?;
        let before = shop.events().await?;
        let answer = shop.ask(caller(ANA), &["region"], &[]).await;
        assert!(
            matches!(answer, Err(ExecError::AggregateTooLarge)),
            "{answer:?}"
        );
        assert_eq!(shop.events().await?, before + 1);
        // A manager of the north store alone is under the ceiling.
        let carla = seller(11);
        shop.entrust(north, carla).await?;
        assert!(shop.ask(caller(carla), &["region"], &[]).await.is_ok());
        db.drop().await
    })
}

// --- Use and audit ------------------------------------------------------------

#[test]
fn every_accepted_query_writes_one_event_and_nothing_else() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.orders(north, "sul", 0..5).await?;
        let before = state(&mut shop.client).await?;
        shop.ask(caller(ANA), &["region"], &[("region", "sul")])
            .await?;
        let after = state(&mut shop.client).await?;
        assert_eq!(
            (after.0, after.1, after.2, after.3),
            (before.0, before.1, before.2, before.3 + 1)
        );
        // The Event says what was asked, by whom, and never the answer.
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let rows = tx
            .query(
                "SELECT e.kind, e.actor_id::text, v.field, convert_from(v.value, 'UTF8')
                 FROM aprumo.events e JOIN aprumo.event_values v ON v.root = e.root AND v.seq = e.seq
                 WHERE e.seq = (SELECT max(seq) FROM aprumo.events) ORDER BY v.field",
                &[],
            )
            .await?;
        tx.commit().await?;
        let fields: Vec<(String, String)> = rows
            .iter()
            .map(|r| Ok((r.try_get(2)?, r.try_get(3)?)))
            .collect::<Result<_, tokio_postgres::Error>>()?;
        let kind: String = rows.first().ok_or("no event")?.try_get(0)?;
        assert_eq!(kind, "aprumo.aggregate.queried");
        assert_eq!(
            fields,
            vec![
                ("combo".to_owned(), "region".to_owned()),
                ("filters".to_owned(), "region=sul".to_owned()),
                ("outcome".to_owned(), "ok".to_owned()),
                ("read_model".to_owned(), "sales".to_owned()),
                ("scopes".to_owned(), "root".to_owned()),
            ]
        );
        // The chain still verifies with the new kind.
        aprumo_postgres::chain::verify(&mut shop.client, ROOT_A, &[]).await?;
        db.drop().await
    })
}

/// Objects, Links, recorded changes and Events in the root.
async fn state(client: &mut Client) -> Result<(i64, i64, i64, i64), Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let row = tx
        .query_one(
            "SELECT (SELECT count(*) FROM aprumo.objects),
                    (SELECT count(*) FROM aprumo.links),
                    (SELECT count(*) FROM aprumo.dimension_changes),
                    (SELECT count(*) FROM aprumo.events)",
            &[],
        )
        .await?;
    let counts = (
        row.try_get(0)?,
        row.try_get(1)?,
        row.try_get(2)?,
        row.try_get(3)?,
    );
    tx.commit().await?;
    Ok(counts)
}

#[test]
fn the_sixty_first_query_in_the_hour_is_429_and_only_the_first_writes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let agent = agent(&mut shop, ANA, &["report"]).await?;
        // The person and her agent count together.
        for n in 0..60 {
            let who = if n % 2 == 0 { caller(ANA) } else { agent };
            shop.ask(who, &["region"], &[]).await?;
        }
        let before = shop.events().await?;
        for who in [caller(ANA), agent, caller(ANA)] {
            let answer = shop.ask(who, &["region"], &[]).await;
            assert!(matches!(answer, Err(ExecError::RateLimited)), "{answer:?}");
        }
        assert_eq!(shop.events().await?, before + 1);
        db.drop().await
    })
}

#[test]
fn an_agent_asks_with_the_group_delegated_and_its_event_names_both() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let without = agent(&mut shop, ANA, &["reading"]).await?;
        let answer = shop.ask(without, &["region"], &[]).await;
        assert!(matches!(answer, Err(ExecError::Denied)), "{answer:?}");
        let with = agent(&mut shop, ANA, &["report"]).await?;
        shop.ask(with, &["region"], &[]).await?;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let row = tx
            .query_one(
                "SELECT actor_kind, actor_id::text, on_behalf_kind, on_behalf_id::text
                 FROM aprumo.events WHERE seq = (SELECT max(seq) FROM aprumo.events)",
                &[],
            )
            .await?;
        tx.commit().await?;
        let (kind, actor, behalf_kind, behalf): (String, String, Option<String>, Option<String>) = (
            row.try_get(0)?,
            row.try_get(1)?,
            row.try_get(2)?,
            row.try_get(3)?,
        );
        assert_eq!(kind, "agent");
        assert_eq!(actor, common::uuid(with.actor.principal.id));
        assert_eq!(behalf_kind.as_deref(), Some("person"));
        assert_eq!(behalf, Some(common::uuid(ANA.id)));
        db.drop().await
    })
}

/// `who`'s agent, delegated `groups` (each call, a new agent).
async fn agent(shop: &mut Shop, who: Principal, groups: &[&str]) -> Result<Caller, Box<dyn Error>> {
    let (_, agent) = shop
        .executor
        .add_identity(
            &mut shop.client,
            ROOT_A,
            caller(ANA),
            Identity {
                iss: ISSUER,
                sub: &format!("agent-{}", aprumo_postgres::new_id()?),
            },
            IdentityOf::New(PrincipalKind::Agent),
        )
        .await?;
    let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    shop.executor
        .delegate(&mut shop.client, ROOT_A, caller(who), agent, groups, soon)
        .await?;
    Ok(Caller {
        root: ROOT_A,
        actor: Actor {
            principal: agent,
            on_behalf_of: Some(Delegator::Person(who.id)),
        },
        step_up_at: None,
    })
}
