//! Aggregates on Postgres 17 (plan-leitura L4): suppression by distinct
//! subjects (`k`, without whoever asks) and by dominance, disjoint scopes,
//! the grace of a change, a row a `forbid` seals, the ceiling of use and
//! the Event of each query.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;

use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{
    AggScope, Aggregated, Caller, DimValue, ExecError, Executor, IdentityOf, Measured, canonical,
};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, ROOT_B, Role, TestDb, TestResult, run};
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
        attrs: {
            region: Text, channel: Text, total: Money(BRL), units: Qty, items: Int,
            sealed: Bool access init false,
        },
        parent: Store,
        permissions: { read: reading, create: placing },
        ops: [place_for, relocate, reassign, release, seal, unseal, retotal, recount],
    }}
    define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
    // A type whose only aggregate counts by `created(...)`: its `access`
    // attributes wait the grace all the same (D-0040).
    define_type! { Visit {
        attrs: { note: Text, sealed: Bool access init false },
        parent: Store,
        permissions: { read: reading, create: placing },
        ops: [close],
    }}
    define_link! { Visitor: Visit -> Person, ref, cedar_attr: owner("visitor"), requires: [] }
    define_operation! { close on Visit, group: managing,
        writes_access: [sealed],
        input: {},
        apply: |visit, _input| visit.set_sealed(true),
    }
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
    // An order sold by someone else (`who`): its seller counts after the
    // grace.
    define_operation! { place_for on Order, group: placing, creates: true,
        input: {
            store: Id, region: Text max 20, channel: Text max 20, total: Money(BRL),
            units: Qty, items: Int, who: Id,
        },
        uses: { store: input.store => create, who: input.who => reference + link(Seller) },
        apply: |order, input, _store, who| {
            order.set_region(input.region.clone());
            order.set_channel(input.channel.clone());
            order.set_total(input.total);
            order.set_units(input.units);
            order.set_items(input.items);
            who.link_seller();
        },
    }
    // The seller taken away, none put back.
    define_operation! { release on Order, group: managing,
        input: { from: Id },
        uses: { from: input.from => reference + unlink(Seller) },
        apply: |_order, _input, from| from.unlink_seller(),
    }
    // What a forbid reads, and a summed value (D-0030: each waits the
    // grace too).
    define_operation! { seal on Order, group: managing,
        writes_access: [sealed],
        input: {},
        apply: |order, _input| order.set_sealed(true),
    }
    define_operation! { unseal on Order, group: managing,
        writes_access: [sealed],
        input: {},
        apply: |order, _input| order.set_sealed(false),
    }
    define_operation! { recount on Order, group: managing,
        input: { units: Qty },
        apply: |order, input| order.set_units(input.units),
    }
    define_operation! { retotal on Order, group: managing,
        input: { total: Money(BRL) },
        apply: |order, input| order.set_total(input.total),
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

    // The perf model: the ceiling of rows (same `k`, `grace`, `dominance`:
    // it shares dimensions with `sales`).
    define_read_model! { big_sales on Order,
        scope: aggregate(
            subject: Seller,
            scope_type: Store,
            dims: [region, created(month)],
            combos: [[region, created(month)]],
            measures: [count, sum(total)],
            k: 5,
            dominance: 80,
            grace: 30d,
            differencing: accepted,
            max_groups: 1_000,
            max_rows: 50_000,
        ),
        group: report,
        order: dims,
        callers: [Person],
        agents: allow,
    }

    // Sums of a Qty and an Int (same `k`, `grace`, `dominance`: it shares
    // `region`).
    define_read_model! { units_sales on Order,
        scope: aggregate(
            subject: Seller,
            scope_type: Store,
            dims: [region],
            combos: [[region]],
            measures: [count, sum(units), sum(items)],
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

    define_read_model! { visits on Visit,
        scope: aggregate(
            subject: Visitor,
            scope_type: Store,
            dims: [created(month)],
            combos: [[]],
            measures: [count],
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
        types: [Store, Order, Visit],
        links: [Seller, Manages, Visitor],
        operations: [
            store.open, store.entrust, order.place_for, order.relocate, order.reassign,
            order.release, order.seal, order.unseal, order.retotal, order.recount, visit.close,
        ],
        roles: [owner, analyst, clerk],
        read_models: [sales, big_sales, units_sales, visits],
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
        self.order_with_id(id, store, region, total, who).await
    }

    /// The sum of `total` of `region`'s group as Ana sees it (by role).
    async fn total_of(&mut self, region: &str) -> Result<i128, Box<dyn Error>> {
        let answer = self.ask(caller(ANA), &["region"], &[]).await?;
        let group = answer
            .scopes
            .iter()
            .flat_map(|b| &b.groups)
            .find(|g| g.dims.first().map(|(_, v)| v) == Some(&DimValue::Text(region.to_owned())))
            .ok_or("no group")?;
        match group.measures.iter().find(|(n, _)| n == "sum(total)") {
            Some((_, Measured::Money { minor, .. })) => Ok(*minor),
            _ => Err("no sum".into()),
        }
    }

    /// An order with the id given (a policy may name it).
    async fn order_with_id(
        &mut self,
        id: u128,
        store: u128,
        region: &str,
        total: i64,
        who: Principal,
    ) -> Result<u128, Box<dyn Error>> {
        let tx = begin_root(&mut self.client, ROOT_A).await?;
        let attrs = serde_json::json!({
            "region": region,
            "channel": "web",
            "total": { "minor": total.to_string(), "currency": "BRL" },
            "units": "1",
            "items": "1",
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

    /// Order `id` sealed (`true`) or unsealed by Ana (a clerk), through the
    /// executor: the change is recorded (D-0030).
    async fn set_sealed(&mut self, id: u128, sealed: bool) -> TestResult {
        let input = app::OrderSealInput {};
        if sealed {
            self.executor
                .execute::<app::OrderSeal>(&mut self.client, ROOT_A, caller(ANA), Some(id), &input)
                .await?;
            return Ok(());
        }
        let input = app::OrderUnsealInput {};
        self.executor
            .execute::<app::OrderUnseal>(&mut self.client, ROOT_A, caller(ANA), Some(id), &input)
            .await?;
        Ok(())
    }

    /// Order `id`'s total set to `minor` by Ana, through the executor.
    async fn retotal(&mut self, id: u128, minor: i128) -> TestResult {
        let input = app::OrderRetotalInput {
            total: aprumo::money::Money {
                minor,
                currency: aprumo::money::Currency::from_code("BRL").ok_or("BRL")?,
            },
        };
        self.executor
            .execute::<app::OrderRetotal>(&mut self.client, ROOT_A, caller(ANA), Some(id), &input)
            .await?;
        Ok(())
    }

    /// The groups of combo `by` shown in the root's block, as (the first
    /// dimension, count).
    async fn groups_by(&mut self, by: &[&str]) -> Result<Vec<(String, u64)>, Box<dyn Error>> {
        let answer = self.ask(caller(ANA), by, &[]).await?;
        Ok(answer.scopes.first().map(shown).unwrap_or_default())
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
/// empties the record (no row trigger runs on TRUNCATE). The window's bound
/// itself is tested by dating changes back (`age_changes`, D-0024).
async fn past_the_grace(admin: &Client) -> TestResult {
    admin
        .batch_execute("TRUNCATE aprumo.dimension_changes")
        .await?;
    Ok(())
}

/// Dates every recorded change of `root` `by` earlier (D-0024, the owner's
/// named exception): the superuser fixes `app.root` for this transaction
/// only, so the root checks still hold, and moves `changed_at` back. The
/// lint sanctions this one `set_config` in this file alone, and CODEOWNERS
/// covers the file.
async fn age_changes(admin: &mut Client, root: RootId, hours: i32) -> TestResult {
    let root = common::uuid(root.raw()).to_string();
    let tx = admin.transaction().await?;
    tx.execute("SELECT set_config('app.root', $1, true)", &[&root])
        .await?;
    // Hours, never days: a day of `interval` follows the session's time
    // zone, the grace (`make_interval(secs => ...)`) does not.
    tx.execute(
        "UPDATE aprumo.dimension_changes SET changed_at = changed_at - make_interval(hours => $2)
         WHERE root = $1::text::uuid",
        &[&root, &hours],
    )
    .await?;
    tx.commit().await?;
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

#[test]
fn whoever_asks_never_dilutes_a_dominant_seller() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // Seller 0 sold 1000, sellers 1..4 one each: 1000 of 1004, hidden.
        shop.order(north, "sul", 1000, seller(0)).await?;
        for n in 1..5 {
            shop.order(north, "sul", 1, seller(n)).await?;
        }
        // Ana sells 300 herself (her rows count at once): 1000 of 1304
        // would be under 80%. What she sold is hers to subtract.
        for _ in 0..3 {
            shop.order(north, "sul", 100, ANA).await?;
        }
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        // By count too: seller 0 with 20 rows (of total 0, so no sum
        // weighs), sellers 1..4 one each: 20 of 24 (83%). With Ana's 3,
        // 20 of 27 (74%) would show.
        for _ in 0..20 {
            shop.order(north, "norte", 0, seller(0)).await?;
        }
        shop.orders(north, "norte", 1..5).await?;
        for _ in 0..3 {
            shop.order(north, "norte", 0, ANA).await?;
        }
        let regions = shop.regions(caller(ANA)).await?;
        assert!(!regions.iter().any(|(r, _)| r == "norte"), "{regions:?}");
        db.drop().await
    })
}

#[test]
fn moving_a_seller_needs_the_report_group_too() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // A clerk moves orders (`managing`) but holds no `report`: moving
        // a subject could shape the report's groups.
        let clerk = seller(13);
        shop.give("clerk", clerk).await?;
        let moved = shop.order(north, "sul", 100, seller(0)).await?;
        let input = app::OrderReassignInput {
            from: Id(seller(0).id),
            to: Id(seller(1).id),
        };
        let answer = shop
            .executor
            .execute::<app::OrderReassign>(
                &mut shop.client,
                ROOT_A,
                caller(clerk),
                Some(moved),
                &input,
            )
            .await;
        assert!(
            matches!(answer, Err(ExecError::NotFound | ExecError::Denied)),
            "{answer:?}"
        );
        db.drop().await
    })
}

#[test]
fn a_row_sold_by_someone_else_waits_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // `sul`: four sellers. Ana places a fifth order in seller 4's name:
        // at once it would complete `k` (and could isolate a value she
        // knows); it counts after the grace.
        shop.orders(north, "sul", 0..4).await?;
        let input = app::OrderPlaceForInput {
            store: Id(north),
            region: "sul".into(),
            channel: "web".into(),
            total: aprumo::money::Money {
                minor: 100,
                currency: aprumo::money::Currency::from_code("BRL").ok_or("BRL")?,
            },
            units: aprumo::money::Qty(1),
            items: 1,
            who: Id(seller(4).id),
        };
        shop.executor
            .execute::<app::OrderPlaceFor>(&mut shop.client, ROOT_A, caller(ANA), None, &input)
            .await?;
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        let admin = db.connect_as(Role::Admin).await?;
        past_the_grace(&admin).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)]
        );
        db.drop().await
    })
}

/// D-0030 (the owner's decision): a seller taken away, none put back,
/// still counts for that seller during the grace; past it, the row is out.
#[test]
fn a_row_whose_seller_left_counts_for_her_during_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        let ids = shop.orders(north, "sul", 0..5).await?;
        let before = shop.total_of("sul").await?;
        let input = app::OrderReleaseInput {
            from: Id(seller(4).id),
        };
        shop.executor
            .execute::<app::OrderRelease>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(ids[4]),
                &input,
            )
            .await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)],
            "within the grace the row still counts for its old seller"
        );
        assert_eq!(shop.total_of("sul").await?, before);
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        drop(admin);
        db.drop().await
    })
}

#[test]
fn sums_of_qty_and_int_are_exact() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        let ids = shop.orders(north, "sul", 0..5).await?;
        // A Qty past 64 bits stays exact (each row: 2^70).
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        for id in &ids {
            tx.execute(
                "UPDATE aprumo.objects SET attrs = attrs || '{\"units\": \"1180591620717411303424\", \"items\": \"7\"}'
                 WHERE id = $1::text::uuid",
                &[&common::uuid(*id)],
            )
            .await?;
        }
        tx.commit().await?;
        let by = vec!["region".to_owned()];
        let answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                "units_sales",
                &by,
                &[],
            )
            .await?;
        let group = answer
            .scopes
            .first()
            .and_then(|b| b.groups.first())
            .ok_or("no group")?;
        let sum = |name: &str| {
            group
                .measures
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, m)| m.clone())
        };
        assert_eq!(sum("sum(units)"), Some(Measured::Sum(5 * (1_i128 << 70))));
        assert_eq!(sum("sum(items)"), Some(Measured::Sum(35)));
        db.drop().await
    })
}

#[test]
fn a_stored_value_that_does_not_read_is_an_error_never_zero() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        let ids = shop.orders(north, "sul", 0..5).await?;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "UPDATE aprumo.objects SET attrs = attrs || '{\"items\": \"seven\"}' WHERE id = $1::text::uuid",
            &[&common::uuid(ids[0])],
        )
        .await?;
        tx.commit().await?;
        let by = vec!["region".to_owned()];
        let answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                "units_sales",
                &by,
                &[],
            )
            .await;
        assert!(
            matches!(answer, Err(ExecError::StoredValue { attr: "items", .. })),
            "{answer:?}"
        );
        // Past what a stored value reaches: the same error.
        let past = (aprumo::money::REACHABLE + 1).to_string();
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "UPDATE aprumo.objects SET attrs = attrs || jsonb_build_object('items', '1', 'units', $2::text)
             WHERE id = $1::text::uuid",
            &[&common::uuid(ids[0]), &past],
        )
        .await?;
        tx.commit().await?;
        let answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                "units_sales",
                &by,
                &[],
            )
            .await;
        assert!(
            matches!(answer, Err(ExecError::StoredValue { attr: "units", .. })),
            "{answer:?}"
        );
        db.drop().await
    })
}

#[test]
fn an_agent_for_a_role_never_asks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let (_, robot) = shop
            .executor
            .add_identity(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "robot",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        shop.give("owner", robot).await?;
        let for_role = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: robot,
                on_behalf_of: Some(Delegator::Role(aprumo_postgres::roles::role_id("owner"))),
            },
            step_up_at: None,
        };
        let answer = shop.ask(for_role, &["region"], &[]).await;
        assert!(matches!(answer, Err(ExecError::Denied)), "{answer:?}");
        db.drop().await
    })
}

#[test]
fn the_person_behind_an_agent_is_left_out_of_k() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        // Four sellers and Ana: five, but Ana's agent asks for her.
        shop.orders(north, "sul", 0..4).await?;
        shop.order(north, "sul", 100, ANA).await?;
        let agent = agent(&mut shop, ANA, &["report"]).await?;
        let answer = shop.ask(agent, &["region"], &[]).await?;
        let [block] = answer.scopes.as_slice() else {
            return Err("not one block".into());
        };
        assert_eq!(shown(block), vec![]);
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
        // A filter value past `MAX_FILTER_VALUE_BYTES` too (it would go to
        // the Event, kept for good); one at the ceiling is asked.
        let past = "a".repeat(aprumo::decl::MAX_FILTER_VALUE_BYTES + 1);
        let refused = shop
            .ask(caller(ANA), &["region"], &[("region", &past)])
            .await;
        assert!(matches!(refused, Err(ExecError::BadFilter)), "{refused:?}");
        // A 400 writes nothing.
        assert_eq!(shop.events().await?, before);
        let at = "a".repeat(aprumo::decl::MAX_FILTER_VALUE_BYTES);
        let asked = shop.ask(caller(ANA), &["region"], &[("region", &at)]).await;
        assert!(asked.is_ok(), "{asked:?}");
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

/// The `grace: 30d` of the `sales` aggregates, in hours.
const GRACE_HOURS: i32 = 30 * 24;

/// The bound of the window itself (D-0024): a change one hour short of
/// `grace` still counts as it was; one hour past, as it is. This proves the
/// window's length to the hour; `>` against `>=` at the exact bound (one
/// microsecond) is out of reach without an injectable clock (R27).
#[test]
fn the_grace_ends_exactly_at_its_bound() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        let ids = shop.orders(north, "norte", 0..6).await?;
        for id in &ids[..5] {
            let input = app::OrderRelocateInput {
                region: "ilha".into(),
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
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS - 1).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("norte".to_owned(), 6)],
            "one hour short of the grace, the old values count"
        );
        age_changes(&mut admin, ROOT_A, 2).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("ilha".to_owned(), 5)],
            "one hour past the grace, the new values count"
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
        assert_eq!(sqlstate(&dated).as_deref(), Some("AP009"), "{dated:?}");
        drop(tx);
        // Nor rewrites or erases one.
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let aged = tx
            .execute(
                "UPDATE aprumo.dimension_changes SET changed_at = now()",
                &[],
            )
            .await;
        assert_eq!(sqlstate(&aged).as_deref(), Some("42501"), "{aged:?}");
        drop(tx);
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let erased = tx
            .execute("DELETE FROM aprumo.dimension_changes", &[])
            .await;
        assert_eq!(sqlstate(&erased).as_deref(), Some("42501"), "{erased:?}");
        drop(tx);
        db.drop().await
    })
}

// --- Rows a forbid seals ------------------------------------------------------

/// An order a policy names (a UUIDv7 of 2026).
const NAMED_ORDER: u128 = 0x0194_0000_0000_7000_8000_0000_0000_0001;

fn naming_one_order() -> String {
    format!(
        r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when {{ resource == Aprumo::Order::"{:032x}/{NAMED_ORDER:032x}" }};"#,
        ROOT_A.raw()
    )
}

#[test]
fn a_forbid_naming_one_row_hides_that_row_alone() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, &naming_one_order()).await?;
        let north = shop.north;
        // Seller 0's two orders look alike to Cedar but for the id: the one
        // named is out, the other counts (never one answer for both).
        shop.order_with_id(NAMED_ORDER, north, "sul", 100, seller(0))
            .await?;
        shop.orders(north, "sul", 0..5).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)]
        );
        db.drop().await
    })
}

#[test]
fn rows_cedar_weighs_apart_past_the_ceiling_are_the_same_422() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, &naming_one_order()).await?;
        // A forbid naming an Order: each row its own evaluation, one past
        // `MAX_AGG_FORBID_EVALUATIONS`.
        let rows = i32::try_from(aprumo::decl::MAX_AGG_FORBID_EVALUATIONS)? + 1;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "WITH made AS (
                 SELECT n, gen_random_uuid() AS id FROM generate_series(1, $3::int) AS n
             ), orders AS (
                 INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                 SELECT $1::text::uuid, id, 'Order', $2::text::uuid,
                        '{\"region\": \"x\", \"channel\": \"web\", \"total\": {\"minor\": \"1\", \"currency\": \"BRL\"}, \"units\": \"1\", \"items\": \"1\", \"sealed\": false}'
                 FROM made
             )
             INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
             SELECT $1::text::uuid, gen_random_uuid(), 'Seller', id,
                    ('00000000-0000-0000-0000-' || lpad(to_hex(1536 + n % 7), 12, '0'))::uuid, true
             FROM made",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(shop.north), &rows],
        )
        .await?;
        tx.commit().await?;
        let before = shop.events().await?;
        let by = vec!["region".to_owned(), "created(month)".to_owned()];
        let answer = shop
            .executor
            .aggregate(&mut shop.client, ROOT_A, caller(ANA), "big_sales", &by, &[])
            .await;
        assert!(
            matches!(answer, Err(ExecError::AggregateTooLarge)),
            "{answer:?}"
        );
        assert_eq!(shop.events().await?, before + 1);
        db.drop().await
    })
}

#[test]
fn a_forbid_on_one_seller_hides_her_rows_alone() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // Rows alike but for their seller: each weighed by its own Link.
        let policy = format!(
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when {{ resource has seller && resource.seller == Aprumo::Person::"{:032x}/{:032x}" }};"#,
            ROOT_A.raw(),
            seller(0).id
        );
        let mut shop = shop(&db, &policy).await?;
        let north = shop.north;
        shop.orders(north, "sul", 0..6).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)]
        );
        db.drop().await
    })
}

const SEALED: &str = r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when { resource.sealed };"#;

/// D-0030: a summed value edited counts as it was during the grace.
#[test]
fn editing_a_sum_counts_only_after_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        let ids = shop.orders(north, "sul", 0..6).await?;
        let before = shop.total_of("sul").await?;
        shop.retotal(ids[1], 7).await?;
        assert_eq!(shop.total_of("sul").await?, before, "within the grace");
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        assert_eq!(shop.total_of("sul").await?, before - 93, "past the grace");
        drop(admin);
        db.drop().await
    })
}

/// D-0040: a row sealed never counts again (the forbid holds at once), and
/// during the grace its whole block is hidden, in every combo: no
/// comparison across the sealing, within the grace, gives the row's values
/// (not even its dimensions, by crossing combos).
#[test]
fn sealing_a_row_hides_its_groups_during_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, SEALED).await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        // Six sellers in `sul`, six in `norte`, all on the web: sealing one
        // row of `sul` would leave five, still shown.
        let ids = shop.orders(north, "sul", 0..6).await?;
        shop.orders(north, "norte", 10..16).await?;
        let before = shop.total_of("sul").await?;
        shop.set_sealed(ids[0], true).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![],
            "the whole block is hidden, `norte` too"
        );
        assert_eq!(shop.groups_by(&["channel"]).await?, vec![], "`web` hidden");
        assert_eq!(shop.groups_by(&[]).await?, vec![], "the total hidden");
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        // Past the grace: shown without the row (the residue at the end of
        // the grace, as for any change).
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("norte".to_owned(), 6), ("sul".to_owned(), 5)]
        );
        assert_eq!(shop.total_of("sul").await?, before - 100);
        drop(admin);
        db.drop().await
    })
}

/// D-0030, from the review: a row moved, then sealed just before the move
/// leaves the grace. Hiding only the group the row was in `grace` ago would
/// bring the old group back without it an hour later; every value it had
/// stays hidden.
#[test]
fn a_move_then_a_seal_never_isolates_a_row() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, SEALED).await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        let ids = shop.orders(north, "sul", 0..6).await?;
        shop.orders(north, "norte", 10..16).await?;
        let input = app::OrderRelocateInput {
            region: "norte".into(),
        };
        shop.executor
            .execute::<app::OrderRelocate>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(ids[0]),
                &input,
            )
            .await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS - 1).await?;
        shop.set_sealed(ids[0], true).await?;
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        // The move leaves the grace; the seal does not.
        age_changes(&mut admin, ROOT_A, 2).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![],
            "`sul` stays hidden while the seal is within the grace"
        );
        drop(admin);
        db.drop().await
    })
}

/// D-0030: sealing through a `cedar_attr` Link (the row handed to a seller
/// a forbid names) hides its groups too: the Links of then come from the
/// record.
#[test]
fn handing_a_row_to_a_forbidden_seller_hides_its_groups() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let policy = format!(
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when {{ resource has seller && resource.seller == Aprumo::Person::"{:032x}/{:032x}" }};"#,
            ROOT_A.raw(),
            seller(15).id
        );
        let mut shop = shop(&db, &policy).await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        let ids = shop.orders(north, "sul", 0..7).await?;
        let input = app::OrderReassignInput {
            from: Id(seller(0).id),
            to: Id(seller(15).id),
        };
        shop.executor
            .execute::<app::OrderReassign>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(ids[0]),
                &input,
            )
            .await?;
        assert_eq!(shop.regions(caller(ANA)).await?, vec![]);
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 6)]
        );
        drop(admin);
        db.drop().await
    })
}

/// D-0040, from the review: a type whose only aggregate counts by
/// `created(...)` records its `access` attributes too, so sealing a visit
/// hides the total during the grace.
#[test]
fn sealing_hides_the_total_of_an_aggregate_by_creation_alone() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(
            &db,
            r#"forbid(principal, action == Aprumo::Action::"visit.read", resource) when { resource.sealed };"#,
        )
        .await?;
        let north = shop.north;
        let root = common::uuid(ROOT_A.raw());
        let mut visits = Vec::new();
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        for n in 0..6 {
            let id = aprumo_postgres::new_id()?;
            tx.execute(
                "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                 VALUES ($1::text::uuid, $2::text::uuid, 'Visit', $3::text::uuid, '{\"note\": \"n\", \"sealed\": false}')",
                &[&root, &common::uuid(id), &common::uuid(north)],
            )
            .await?;
            tx.execute(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 VALUES ($1::text::uuid, $2::text::uuid, 'Visitor', $3::text::uuid, $4::text::uuid, true)",
                &[&root, &common::uuid(aprumo_postgres::new_id()?), &common::uuid(id), &common::uuid(seller(n).id)],
            )
            .await?;
            visits.push(id);
        }
        tx.commit().await?;
        let total = |answer: &Aggregated| -> u64 { answer.scopes.first().map_or(0, shown_count) };
        let answer = shop
            .executor
            .aggregate(&mut shop.client, ROOT_A, caller(ANA), "visits", &[], &[])
            .await?;
        assert_eq!(total(&answer), 6);
        shop.executor
            .execute::<app::VisitClose>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(visits[0]),
                &app::VisitCloseInput {},
            )
            .await?;
        let answer = shop
            .executor
            .aggregate(&mut shop.client, ROOT_A, caller(ANA), "visits", &[], &[])
            .await?;
        assert_eq!(total(&answer), 0, "the total is hidden during the grace");
        db.drop().await
    })
}

/// D-0040: a summed `Qty` (no `minor`) edited counts as it was too.
#[test]
fn editing_a_qty_sum_counts_only_after_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        let ids = shop.orders(north, "sul", 0..6).await?;
        let units = |answer: &Aggregated| -> Option<i128> {
            answer
                .scopes
                .first()?
                .groups
                .first()?
                .measures
                .iter()
                .find_map(|(n, m)| match (n.as_str(), m) {
                    ("sum(units)", Measured::Sum(v)) => Some(*v),
                    _ => None,
                })
        };
        let by = vec!["region".to_owned()];
        let answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                "units_sales",
                &by,
                &[],
            )
            .await?;
        assert_eq!(units(&answer), Some(6));
        let input = app::OrderRecountInput {
            units: aprumo::money::Qty(10),
        };
        shop.executor
            .execute::<app::OrderRecount>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(ids[0]),
                &input,
            )
            .await?;
        let answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                "units_sales",
                &by,
                &[],
            )
            .await?;
        assert_eq!(units(&answer), Some(6), "within the grace");
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        let answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                "units_sales",
                &by,
                &[],
            )
            .await?;
        assert_eq!(units(&answer), Some(15), "past the grace");
        drop(admin);
        db.drop().await
    })
}

/// D-0040: handing a row back from a forbidden seller unseals it only after
/// the grace (forbidden then: out).
#[test]
fn handing_a_row_back_from_a_forbidden_seller_waits_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let policy = format!(
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when {{ resource has seller && resource.seller == Aprumo::Person::"{:032x}/{:032x}" }};"#,
            ROOT_A.raw(),
            seller(15).id
        );
        let mut shop = shop(&db, &policy).await?;
        let north = shop.north;
        shop.orders(north, "sul", 0..6).await?;
        let held = shop.order(north, "sul", 100, seller(15)).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 6)]
        );
        let input = app::OrderReassignInput {
            from: Id(seller(15).id),
            to: Id(seller(6).id),
        };
        shop.executor
            .execute::<app::OrderReassign>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(held),
                &input,
            )
            .await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 6)],
            "within the grace the row stays out"
        );
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 7)]
        );
        drop(admin);
        db.drop().await
    })
}

/// D-0040: the record of `cedar_attr` Link changes a query reads has a
/// ceiling: past `MAX_AGG_LINK_CHANGES`, the fixed 422.
#[test]
fn more_link_changes_than_the_ceiling_are_the_same_422() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, SEALED).await?;
        let north = shop.north;
        let ids = shop.orders(north, "sul", 0..6).await?;
        // Changes the app may add (only additions, dated by the database).
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let n = i64::try_from(aprumo::decl::MAX_AGG_LINK_CHANGES + 1)?;
        tx.execute(
            "INSERT INTO aprumo.dimension_changes (root, object_id, attr, old_value, new_value)
             SELECT $1::text::uuid, $2::text::uuid, 'Seller', NULL, to_jsonb($3::text)
             FROM generate_series(1, $4::bigint)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(ids[0]),
                &common::uuid(seller(0).id),
                &n,
            ],
        )
        .await?;
        tx.commit().await?;
        let got = shop.ask(caller(ANA), &["region"], &[]).await;
        assert!(matches!(got, Err(ExecError::AggregateTooLarge)), "{got:?}");
        db.drop().await
    })
}

/// D-0030: unsealing waits the grace too (a row forbidden then or now is
/// out).
#[test]
fn unsealing_counts_only_after_the_grace() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, SEALED).await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        let ids = shop.orders(north, "sul", 0..6).await?;
        shop.set_sealed(ids[0], true).await?;
        let mut admin = db.connect_as(Role::Admin).await?;
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)]
        );
        shop.set_sealed(ids[0], false).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)],
            "within the grace the row stays out"
        );
        age_changes(&mut admin, ROOT_A, GRACE_HOURS + 1).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 6)]
        );
        drop(admin);
        db.drop().await
    })
}

/// D-0030: a row that waits its seller's grace (D-0027) never counted, so
/// sealing it hides nothing.
#[test]
fn sealing_a_row_that_never_counted_hides_nothing() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, SEALED).await?;
        let north = shop.north;
        shop.give("clerk", ANA).await?;
        shop.orders(north, "sul", 0..5).await?;
        let input = app::OrderPlaceForInput {
            store: Id(north),
            region: "sul".into(),
            channel: "web".into(),
            total: aprumo::money::Money {
                minor: 100,
                currency: aprumo::money::Currency::from_code("BRL").ok_or("BRL")?,
            },
            units: aprumo::money::Qty(1),
            items: 1,
            who: Id(seller(9).id),
        };
        let placed = shop
            .executor
            .execute::<app::OrderPlaceFor>(&mut shop.client, ROOT_A, caller(ANA), None, &input)
            .await?;
        let id = placed.created.ok_or("no order")?;
        shop.set_sealed(id, true).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)]
        );
        db.drop().await
    })
}

#[test]
fn more_scopes_than_a_query_answers_are_the_same_422() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        // A manager of one store past `MAX_AGG_SCOPES_PER_QUERY`: refused
        // before any row is read, with its Event.
        let carla = seller(11);
        let stores = aprumo::decl::MAX_AGG_SCOPES_PER_QUERY + 1;
        for n in 0..stores {
            let input = app::StoreOpenInput {
                name: format!("store {n}"),
            };
            let made = shop
                .executor
                .execute::<app::StoreOpen>(&mut shop.client, ROOT_A, caller(ANA), None, &input)
                .await?;
            shop.entrust(made.created.ok_or("no store")?, carla).await?;
        }
        let before = shop.events().await?;
        let answer = shop.ask(caller(carla), &["region"], &[]).await;
        assert!(
            matches!(answer, Err(ExecError::AggregateTooLarge)),
            "{answer:?}"
        );
        assert_eq!(shop.events().await?, before + 1);
        assert_eq!(last_outcome(&mut shop.client).await?, "too_large");
        db.drop().await
    })
}

#[test]
fn a_mirrored_root_never_counts_and_never_asks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        let mut ids = Vec::new();
        for n in 0..6 {
            ids.push(shop.order(north, "sul", 100, seller(n)).await?);
        }
        let before = shop.ask(caller(ANA), &["region"], &[]).await?;
        assert_eq!(groups_of(&before), vec![("sul".to_owned(), 6)]);

        // Root B mirrors A: the same people, an Order with each of A's ids
        // (other region, other seller), more sellers in A's region, and a
        // recent change of region on each of A's ids. Nothing of it counts
        // in A.
        let in_b = Caller {
            root: ROOT_B,
            ..caller(ANA)
        };
        shop.executor
            .create_root(
                &mut shop.client,
                ROOT_B,
                "",
                ANA,
                "owner",
                Identity {
                    iss: ISSUER,
                    sub: "ana",
                },
            )
            .await?;
        let tx = begin_root(&mut shop.client, ROOT_B).await?;
        for n in 0..16 {
            tx.execute(
                "INSERT INTO aprumo.objects (root, id, type, attrs)
                 VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
                &[&common::uuid(ROOT_B.raw()), &common::uuid(seller(n).id)],
            )
            .await?;
        }
        tx.commit().await?;
        let input = app::StoreOpenInput {
            name: "mirror".into(),
        };
        let store_b = shop
            .executor
            .execute::<app::StoreOpen>(&mut shop.client, ROOT_B, in_b, None, &input)
            .await?
            .created
            .ok_or("no store in B")?;
        let mut mirrored: Vec<(u128, &str, Principal)> =
            ids.iter().map(|id| (*id, "norte", seller(15))).collect();
        for n in 6..14 {
            mirrored.push((aprumo_postgres::new_id()?, "sul", seller(n)));
        }
        let tx = begin_root(&mut shop.client, ROOT_B).await?;
        for (id, region, who) in &mirrored {
            let attrs = serde_json::json!({
                "region": region, "channel": "web", "sealed": false,
                "units": "1", "items": "1",
                "total": { "minor": "1000", "currency": "BRL" },
            });
            tx.execute(
                "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                 VALUES ($1::text::uuid, $2::text::uuid, 'Order', $3::text::uuid, $4)",
                &[
                    &common::uuid(ROOT_B.raw()),
                    &common::uuid(*id),
                    &common::uuid(store_b),
                    &attrs,
                ],
            )
            .await?;
            tx.execute(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid, true)",
                &[
                    &common::uuid(ROOT_B.raw()),
                    &common::uuid(aprumo_postgres::new_id()?),
                    &common::uuid(*id),
                    &common::uuid(who.id),
                ],
            )
            .await?;
        }
        for id in &ids {
            tx.execute(
                "INSERT INTO aprumo.dimension_changes (root, object_id, attr, old_value, new_value)
                 VALUES ($1::text::uuid, $2::text::uuid, 'region', '\"leste\"', '\"norte\"')",
                &[&common::uuid(ROOT_B.raw()), &common::uuid(*id)],
            )
            .await?;
        }
        tx.commit().await?;
        // B's own view sees B (the mirror is real).
        let b_answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_B,
                in_b,
                "sales",
                &["region".to_owned()],
                &[],
            )
            .await?;
        assert_eq!(groups_of(&b_answer), vec![("sul".to_owned(), 8)]);

        // The queries name the root themselves: with row-level security
        // opened on the tables they read (this database only), A still
        // counts only A. Without the root in the queries, B's rows count.
        let admin = db.connect_as(Role::Admin).await?;
        for table in ["objects", "links", "dimension_changes"] {
            admin
                .execute(
                    &format!(
                        "ALTER POLICY root_isolation ON aprumo.{table} USING (true) WITH CHECK (true)"
                    ),
                    &[],
                )
                .await?;
        }
        let after = shop.ask(caller(ANA), &["region"], &[]).await?;
        assert_eq!(groups_of(&after), groups_of(&before));
        assert_eq!(shop.total_of("sul").await?, 600);
        // A caller of B never asks in A.
        let crossed = shop.ask(in_b, &["region"], &[]).await;
        assert!(matches!(crossed, Err(ExecError::Denied)), "{crossed:?}");
        db.drop().await
    })
}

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
        // `sul`: 5 sellers, one of whose orders is sealed: 4 left, hidden.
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
        // A sixth seller: 5 count, the sealed row still out (each row
        // weighed by what it is, never by the first row's answer).
        shop.orders(north, "sul", 5..6).await?;
        assert_eq!(
            shop.regions(caller(ANA)).await?,
            vec![("sul".to_owned(), 5)]
        );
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

/// With `policy`, what Ana's agent (`report` delegated) and Ana get by
/// region: the groups, or the refusal.
async fn agent_and_person_groups(
    policy: &str,
) -> Result<(Result<Vec<(String, u64)>, ExecError>, Vec<(String, u64)>), Box<dyn Error>> {
    let db = TestDb::fresh().await?;
    let mut shop = shop(&db, policy).await?;
    let north = shop.north;
    shop.orders(north, "sul", 0..5).await?;
    let for_ana = agent(&mut shop, ANA, &["report"]).await?;
    let agent = shop
        .ask(for_ana, &["region"], &[])
        .await
        .map(|answer| groups_of(&answer));
    let ana = groups_of(&shop.ask(caller(ANA), &["region"], &[]).await?);
    db.drop().await?;
    Ok((agent, ana))
}

#[test]
fn a_root_forbid_holds_for_an_agent_in_an_aggregate() -> TestResult {
    run(async {
        let sul = vec![("sul".to_owned(), 5)];
        // The positive control: no forbid, the agent gets what Ana gets.
        let (agent, ana) = agent_and_person_groups("").await?;
        assert_eq!(agent?, sul);
        assert_eq!(ana, sul);
        // On the report's own action, plainly or failing to evaluate
        // (D-0021): the agent reaches no scope, Ana does.
        for policy in [
            r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"sales.view", resource);"#,
            r#"forbid(principal, action == Aprumo::Action::"sales.view", resource)
               when { principal is Aprumo::Agent && 9223372036854775807 + 1 > 0 };"#,
        ] {
            let (agent, ana) = agent_and_person_groups(policy).await?;
            assert!(
                matches!(agent, Err(ExecError::Denied)),
                "{policy}: {agent:?}"
            );
            assert_eq!(ana, sul, "{policy}");
        }
        // On `order.read`: the rows do not count for the agent, they do for
        // Ana.
        for policy in [
            r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"order.read", resource);"#,
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource)
               when { principal is Aprumo::Agent && 9223372036854775807 + 1 > 0 };"#,
        ] {
            let (agent, ana) = agent_and_person_groups(policy).await?;
            assert_eq!(agent?, Vec::new(), "{policy}");
            assert_eq!(ana, sul, "{policy}");
        }
        Ok(())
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
                    '{\"region\": \"x\", \"channel\": \"web\", \"total\": {\"minor\": \"1\", \"currency\": \"BRL\"}, \"units\": \"1\", \"items\": \"1\", \"sealed\": false}'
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

#[test]
fn a_sum_past_128_bits_is_the_same_422() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        // Sums are exact in `i128`: 20 000 rows each at the most a stored
        // value reaches (`REACHABLE`) pass it, seven sellers in turn.
        let reachable = aprumo::money::REACHABLE.to_string();
        for batch in 0..2 {
            let tx = begin_root(&mut shop.client, ROOT_A).await?;
            tx.execute(
                "WITH made AS (
                     -- Like a UUIDv7 (one month, one group).
                     SELECT n, (lpad(to_hex((extract(epoch FROM now()) * 1000)::bigint), 12, '0')
                                || substr(replace(gen_random_uuid()::text, '-', ''), 13))::uuid AS id
                     FROM generate_series($3::int, $3::int + 9999) AS n
                 ), orders AS (
                     INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                     SELECT $1::text::uuid, id, 'Order', $2::text::uuid,
                            jsonb_build_object(
                                'region', 'r', 'channel', 'web', 'sealed', false,
                                'units', '1', 'items', '1',
                                'total', jsonb_build_object('minor', $4::text, 'currency', 'BRL'))
                     FROM made
                 )
                 INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 SELECT $1::text::uuid, gen_random_uuid(), 'Seller', id,
                        ('00000000-0000-0000-0000-' || lpad(to_hex(1536 + n % 7), 12, '0'))::uuid,
                        true
                 FROM made",
                &[
                    &common::uuid(ROOT_A.raw()),
                    &common::uuid(shop.north),
                    &(batch * 10_000),
                    &reachable,
                ],
            )
            .await?;
            tx.commit().await?;
        }
        let by = vec!["region".to_owned(), "created(month)".to_owned()];
        let answer = shop
            .executor
            .aggregate(&mut shop.client, ROOT_A, caller(ANA), "big_sales", &by, &[])
            .await;
        assert!(
            matches!(answer, Err(ExecError::AggregateTooLarge)),
            "{answer:?}"
        );
        db.drop().await
    })
}

#[test]
fn every_accepted_query_writes_one_event_and_nothing_else() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let north = shop.north;
        shop.orders(north, "sul", 0..5).await?;
        let before = state(&mut shop.client).await?;
        let answer = shop
            .ask(caller(ANA), &["region"], &[("region", "sul")])
            .await?;
        // An answer with a group, so "never the answer" is about one.
        assert_eq!(groups_of(&answer), vec![("sul".to_owned(), 5)]);
        let after = state(&mut shop.client).await?;
        assert_eq!(
            (after.0, after.1, after.2, after.3),
            (before.0, before.1, before.2, before.3 + 1)
        );
        // The Event says what was asked, by whom, and never the answer.
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let rows = tx.query(LAST_EVENT, &[]).await?;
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
                ("filters".to_owned(), r#"{"region":"sul"}"#.to_owned()),
                ("outcome".to_owned(), "ok".to_owned()),
                ("read_model".to_owned(), "sales".to_owned()),
                ("scopes".to_owned(), "root".to_owned()),
            ]
        );
        // JSON: a value with `,` or `=` reads back as itself.
        shop.ask(caller(ANA), &["region"], &[("region", "sul,x=y")])
            .await?;
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        let filters: String = tx
            .query(LAST_EVENT, &[])
            .await?
            .iter()
            .find_map(|r| {
                let field: String = r.try_get(2).ok()?;
                (field == "filters").then(|| r.try_get(3).ok()).flatten()
            })
            .ok_or("no filters field")?;
        tx.commit().await?;
        assert_eq!(filters, r#"{"region":"sul,x=y"}"#);
        // The chain still verifies with the new kind.
        aprumo_postgres::chain::verify(&mut shop.client, ROOT_A, &[]).await?;
        db.drop().await
    })
}

/// The fields of the root's last Event: kind, actor, field, value.
const LAST_EVENT: &str = "SELECT e.kind, e.actor_id::text, v.field, convert_from(v.value, 'UTF8')
     FROM aprumo.events e JOIN aprumo.event_values v ON v.root = e.root AND v.seq = e.seq
     WHERE e.seq = (SELECT max(seq) FROM aprumo.events) ORDER BY v.field";

/// The SQLSTATE a statement failed with (`None` when it did not fail).
fn sqlstate<T>(result: &Result<T, tokio_postgres::Error>) -> Option<String> {
    let error = result.as_ref().err()?;
    error.code().map(|code| code.code().to_owned())
}

/// The `outcome` of the last Event in the root.
async fn last_outcome(client: &mut Client) -> Result<String, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let row = tx
        .query_one(
            "SELECT convert_from(v.value, 'UTF8')
             FROM aprumo.events e JOIN aprumo.event_values v ON v.root = e.root AND v.seq = e.seq
             WHERE e.seq = (SELECT max(seq) FROM aprumo.events) AND v.field = 'outcome'",
            &[],
        )
        .await?;
    tx.commit().await?;
    Ok(row.try_get(0)?)
}

/// The groups of every block of an answer, as (region, count).
fn groups_of(answer: &Aggregated) -> Vec<(String, u64)> {
    answer.scopes.iter().flat_map(shown).collect()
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

// --- Equivalence (plan-leitura L4, R21) --------------------------------------

/// Cases of the equivalence in the `test` job; the `perf` job runs more.
const CASES: u32 = 200;
const FULL_CASES: u32 = 2_000;
/// Regions a case draws from (more than `max_groups`, to truncate).
const REGIONS: [&str; 5] = ["a", "b", "c", "d", "e"];

/// Who sells an order in a case.
#[derive(Clone, Copy, Debug)]
enum Sold {
    /// Seller `n` (0..8).
    By(u128),
    /// Whoever asks (left out of `k`).
    Asker,
    /// Nobody: the row counts for nothing.
    Nobody,
    /// Two sellers from old data (`n` and `n + 1`): counts for nothing.
    Two(u128),
}

/// A random root: two stores, orders, who asks, the forbid on sealed rows,
/// the changes made after the orders and whether their grace has passed.
#[derive(Clone, Debug)]
struct EqCase {
    /// (store, region, sold, total, sealed).
    orders: Vec<(usize, usize, Sold, i64, bool)>,
    /// Ana asks (the root, by her role); else Carla, by grants on these
    /// stores.
    by_role: bool,
    carla_stores: [bool; 2],
    forbid_sealed: bool,
    /// (order, new region) by `relocate`; (order, new seller) by `reassign`.
    relocations: Vec<(usize, usize)>,
    reassignments: Vec<(usize, u128)>,
    /// Orders sealed or unsealed (`sealed` flipped), by `seal`/`unseal`;
    /// (order, new total) by `retotal`; orders whose seller is taken away
    /// by `release` (D-0030). Each order at most once in each.
    flips: Vec<usize>,
    retotals: Vec<(usize, i64)>,
    releases: Vec<usize>,
    /// Every change has left its grace (the record emptied).
    past_grace: bool,
    /// `by`: region, channel or the grand total.
    combo: usize,
}

const CARLA: Principal = person(0x600 + 11);

impl EqCase {
    fn asker(&self) -> Principal {
        if self.by_role { ANA } else { CARLA }
    }

    fn seller_of(&self, sold: Sold) -> Option<u128> {
        match sold {
            Sold::By(n) => Some(seller(n).id),
            Sold::Asker => Some(self.asker().id),
            Sold::Nobody | Sold::Two(_) => None,
        }
    }

    /// The block of `store` (`None`: the root).
    fn block(&self, store: Option<usize>, me: u128) -> (Vec<Group>, bool) {
        let mut groups: BTreeMap<Vec<String>, Tally> = BTreeMap::new();
        // A row sealed within the grace hides the whole block (D-0040).
        let mut sealed_lately = false;
        for (i, (at, region, sold, total, sealed)) in self.orders.iter().enumerate() {
            if store.is_some_and(|s| s != *at) {
                continue;
            }
            // A forbid looks at the row now and as it was then (D-0030).
            let sealed_now = *sealed ^ self.flips.contains(&i);
            let sealed_then = match self.past_grace {
                true => sealed_now,
                false => *sealed,
            };
            if self.forbid_sealed && sealed_then {
                continue;
            }
            let total = match self.past_grace {
                true => self
                    .retotals
                    .iter()
                    .find(|(o, _)| *o == i)
                    .map_or(*total, |(_, t)| *t),
                false => *total,
            };
            // Within the grace, the values before the first change.
            let region = match self.past_grace {
                true => self
                    .relocations
                    .iter()
                    .rev()
                    .find(|(o, _)| *o == i)
                    .map_or(*region, |(_, r)| *r),
                false => *region,
            };
            let subject = match self.past_grace {
                true if self.releases.contains(&i) => None,
                true => self
                    .reassignments
                    .iter()
                    .rev()
                    .find(|(o, _)| *o == i)
                    .map(|(_, n)| seller(*n).id)
                    .or_else(|| self.seller_of(*sold)),
                false => self.seller_of(*sold),
            };
            let Some(subject) = subject else {
                continue;
            };
            if self.forbid_sealed && sealed_now {
                sealed_lately = true;
                continue;
            }
            let key = match self.combo {
                0 => vec![REGIONS[region].to_owned()],
                1 => vec!["web".to_owned()],
                _ => Vec::new(),
            };
            let group = groups.entry(key).or_default();
            group.0 += 1;
            group.1 += i128::from(total);
            let weight = group.2.entry(subject).or_default();
            weight.0 += 1;
            weight.1 += i128::from(total.abs());
        }
        if sealed_lately {
            return (Vec::new(), false);
        }
        let shown: Vec<Group> = groups
            .into_iter()
            .filter(|(_, (_, _, subjects))| {
                // Whoever asks is left out of `k` and of dominance alike.
                let others: Vec<&(u64, i128)> = subjects
                    .iter()
                    .filter(|(s, _)| **s != me)
                    .map(|(_, w)| w)
                    .collect();
                let rows: u64 = others.iter().map(|(n, _)| n).sum();
                let abs: i128 = others.iter().map(|(_, a)| a).sum();
                let dominant = others.iter().any(|(n, a)| {
                    u128::from(*n) * 100 > 80 * u128::from(rows) || (abs > 0 && a * 100 > 80 * abs)
                });
                others.len() >= 5 && !dominant
            })
            .map(|(key, (count, sum, _))| (key, count, sum))
            .collect();
        let truncated = shown.len() > 3;
        (shown.into_iter().take(3).collect(), truncated)
    }
}

/// A group while counting: rows, sum, and per subject (rows, |sum|).
type Tally = (u64, i128, BTreeMap<u128, (u64, i128)>);
/// A group as compared: its dimensions as text, its count, its sum.
type Group = (Vec<String>, u64, i128);
/// A block as compared: its scope, its groups, whether truncated.
type Seen = (AggScope, Vec<Group>, bool);

fn eq_case() -> impl proptest::strategy::Strategy<Value = EqCase> {
    use proptest::prelude::*;
    use proptest::sample::Index;
    let sold = prop_oneof![
        6 => (0..8u128).prop_map(Sold::By),
        1 => Just(Sold::Asker),
        1 => Just(Sold::Nobody),
        1 => (0..7u128).prop_map(Sold::Two),
    ];
    (
        prop::collection::vec(
            (
                0..2usize,
                0..REGIONS.len(),
                sold,
                -300..300i64,
                any::<bool>(),
            ),
            0..=60,
        ),
        any::<bool>(),
        any::<[bool; 2]>(),
        any::<bool>(),
        prop::collection::vec((any::<Index>(), 0..REGIONS.len()), 0..3),
        prop::collection::vec((any::<Index>(), 0..8u128), 0..3),
        (
            prop::collection::vec(any::<Index>(), 0..3),
            prop::collection::vec((any::<Index>(), -300..300i64), 0..3),
            prop::collection::vec(any::<Index>(), 0..3),
        ),
        any::<bool>(),
        0..3usize,
    )
        .prop_map(
            |(
                orders,
                by_role,
                carla_stores,
                forbid_sealed,
                relocations,
                reassignments,
                (flips, retotals, releases),
                past_grace,
                combo,
            )| {
                let n = orders.len();
                let relocations = match n {
                    0 => Vec::new(),
                    // Two sellers from old data: nothing is allowed on the
                    // order until cleaned (D-0019).
                    _ => relocations
                        .into_iter()
                        .map(|(i, r)| (i.index(n), r))
                        .filter(|(i, _)| !matches!(orders[*i].2, Sold::Two(_)))
                        .collect(),
                };
                // A reassignment moves an order with one seller, once.
                let mut moved = BTreeSet::new();
                let reassignments = match n {
                    0 => Vec::new(),
                    _ => reassignments
                        .into_iter()
                        .map(|(i, s)| (i.index(n), s))
                        .filter(|(i, _)| matches!(orders[*i].2, Sold::By(_) | Sold::Asker))
                        .filter(|(i, _)| moved.insert(*i))
                        .collect(),
                };
                // Each order once; a release takes an order with one
                // seller, never one reassigned.
                let mut seen = BTreeSet::new();
                let flips: Vec<usize> = match n {
                    0 => Vec::new(),
                    _ => flips
                        .into_iter()
                        .map(|i| i.index(n))
                        .filter(|i| seen.insert(*i))
                        .collect(),
                };
                let mut seen = BTreeSet::new();
                let retotals: Vec<(usize, i64)> = match n {
                    0 => Vec::new(),
                    _ => retotals
                        .into_iter()
                        .map(|(i, t)| (i.index(n), t))
                        .filter(|(i, _)| !matches!(orders[*i].2, Sold::Two(_)))
                        .filter(|(i, _)| seen.insert(*i))
                        .collect(),
                };
                let flips: Vec<usize> = flips
                    .into_iter()
                    .filter(|i| !matches!(orders[*i].2, Sold::Two(_)))
                    .collect();
                let mut seen = BTreeSet::new();
                let releases: Vec<usize> = match n {
                    0 => Vec::new(),
                    _ => releases
                        .into_iter()
                        .map(|i| i.index(n))
                        .filter(|i| matches!(orders[*i].2, Sold::By(_) | Sold::Asker))
                        .filter(|i| !moved.contains(i))
                        .filter(|i| seen.insert(*i))
                        .collect(),
                };
                EqCase {
                    orders,
                    by_role,
                    carla_stores,
                    forbid_sealed,
                    relocations,
                    reassignments,
                    flips,
                    retotals,
                    releases,
                    past_grace,
                    combo,
                }
            },
        )
}

impl EqCase {
    /// The root's scopes as the executor answers them (Carla: one per
    /// store she manages, by id).
    fn scopes_with(&self, stores: [u128; 2]) -> Vec<(AggScope, Option<usize>)> {
        if self.by_role {
            return vec![(AggScope::Root, None)];
        }
        let mut scopes: Vec<(AggScope, Option<usize>)> = (0..2)
            .filter(|s| self.carla_stores[*s])
            .map(|s| (AggScope::Object(stores[s]), Some(s)))
            .collect();
        scopes.sort_by_key(|(scope, _)| *scope);
        scopes
    }
}

/// The root of a case, built through the executor where a change must be
/// recorded (relocations, reassignments) and straight in storage
/// elsewhere.
async fn build_case(
    executor: &Executor,
    client: &mut Client,
    root: RootId,
    case: &EqCase,
) -> Result<[u128; 2], Box<dyn Error>> {
    let policies = match case.forbid_sealed {
        true => {
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when { resource.sealed };"#
        }
        false => "",
    };
    executor
        .create_root(
            client,
            root,
            policies,
            ANA,
            "owner",
            Identity {
                iss: ISSUER,
                sub: "ana",
            },
        )
        .await?;
    let ana = Caller {
        root,
        ..caller(ANA)
    };
    let root_text = common::uuid(root.raw());
    let tx = begin_root(client, root).await?;
    for n in 0..16 {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
            &[&root_text, &common::uuid(seller(n).id)],
        )
        .await?;
    }
    let mut stores = [0; 2];
    for store in &mut stores {
        *store = aprumo_postgres::new_id()?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Store', '{\"name\": \"s\"}')",
            &[&root_text, &common::uuid(*store)],
        )
        .await?;
    }
    let mut ids = Vec::new();
    for (store, region, sold, total, sealed) in &case.orders {
        let id = aprumo_postgres::new_id()?;
        let attrs = serde_json::json!({
            "region": REGIONS[*region],
            "channel": "web",
            "total": { "minor": total.to_string(), "currency": "BRL" },
            "units": "1",
            "items": "1",
            "sealed": sealed,
        });
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Order', $3::text::uuid, $4)",
            &[
                &root_text,
                &common::uuid(id),
                &common::uuid(stores[*store]),
                &attrs,
            ],
        )
        .await?;
        let sellers: Vec<(u128, bool)> = match sold {
            Sold::By(n) => vec![(seller(*n).id, true)],
            Sold::Asker => vec![(case.asker().id, true)],
            Sold::Nobody => Vec::new(),
            Sold::Two(n) => vec![(seller(*n).id, true), (seller(n + 1).id, false)],
        };
        for (who, slot) in sellers {
            tx.execute(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid, $5)",
                &[&root_text, &common::uuid(aprumo_postgres::new_id()?), &common::uuid(id), &common::uuid(who), &slot],
            )
            .await?;
        }
        ids.push(id);
    }
    for (s, store) in stores.iter().enumerate() {
        if case.by_role || !case.carla_stores[s] {
            continue;
        }
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Manages', $3::text::uuid, $4::text::uuid)",
            &[
                &root_text,
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(*store),
                &common::uuid(CARLA.id),
            ],
        )
        .await?;
    }
    tx.commit().await?;
    executor.give_role(client, root, ana, "clerk", ANA).await?;
    for (order, region) in &case.relocations {
        let input = app::OrderRelocateInput {
            region: REGIONS[*region].into(),
        };
        executor
            .execute::<app::OrderRelocate>(client, root, ana, Some(ids[*order]), &input)
            .await?;
    }
    for (order, to) in &case.reassignments {
        let from = case.seller_of(case.orders[*order].2).ok_or("no seller")?;
        let input = app::OrderReassignInput {
            from: Id(from),
            to: Id(seller(*to).id),
        };
        match executor
            .execute::<app::OrderReassign>(client, root, ana, Some(ids[*order]), &input)
            .await
        {
            Ok(_) => {}
            // To the same seller: the Link exists (the generic conflict),
            // nothing changes.
            Err(ExecError::Conflict) if from == seller(*to).id => {}
            Err(other) => return Err(other.into()),
        }
    }
    for order in &case.flips {
        let id = Some(ids[*order]);
        match case.orders[*order].4 {
            false => executor
                .execute::<app::OrderSeal>(client, root, ana, id, &app::OrderSealInput {})
                .await
                .map(|_| ())?,
            true => executor
                .execute::<app::OrderUnseal>(client, root, ana, id, &app::OrderUnsealInput {})
                .await
                .map(|_| ())?,
        }
    }
    for (order, total) in &case.retotals {
        let input = app::OrderRetotalInput {
            total: aprumo::money::Money {
                minor: i128::from(*total),
                currency: aprumo::money::Currency::from_code("BRL").ok_or("BRL")?,
            },
        };
        executor
            .execute::<app::OrderRetotal>(client, root, ana, Some(ids[*order]), &input)
            .await?;
    }
    for order in &case.releases {
        let from = case.seller_of(case.orders[*order].2).ok_or("no seller")?;
        let input = app::OrderReleaseInput { from: Id(from) };
        executor
            .execute::<app::OrderRelease>(client, root, ana, Some(ids[*order]), &input)
            .await?;
    }
    Ok(stores)
}

#[test]
fn an_aggregate_is_exactly_what_the_rules_show() -> TestResult {
    aggregate_equivalence(CASES)
}

#[test]
#[ignore = "perf job: the full equivalence run"]
fn an_aggregate_is_exactly_what_the_rules_show_in_2000_cases() -> TestResult {
    aggregate_equivalence(FULL_CASES)
}

fn aggregate_equivalence(cases: u32) -> TestResult {
    use proptest::test_runner::{Config, TestCaseError, TestRunner};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let db = runtime.block_on(TestDb::fresh())?;
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let next_root = std::cell::Cell::new(0x30_000u128);
    let mut runner = TestRunner::new(Config::with_cases(cases));
    let outcome = runner.run(&eq_case(), |case| {
        next_root.set(next_root.get() + 1);
        let root = RootId::from_raw(next_root.get());
        let checked: TestResult = runtime.block_on(async {
            let mut client = db.connect_as(Role::App).await?;
            let stores = build_case(&executor, &mut client, root, &case).await?;
            if case.past_grace {
                let admin = db.connect_as(Role::Admin).await?;
                past_the_grace(&admin).await?;
            }
            let asker = Caller {
                root,
                ..caller(case.asker())
            };
            let by: Vec<String> = match case.combo {
                0 => vec!["region".to_owned()],
                1 => vec!["channel".to_owned()],
                _ => Vec::new(),
            };
            let got = executor
                .aggregate(&mut client, root, asker, "sales", &by, &[])
                .await;
            let scopes = case.scopes_with(stores);
            if scopes.is_empty() {
                return match got {
                    Err(ExecError::Denied) => Ok(()),
                    other => Err(format!("expected 403, got {other:?}").into()),
                };
            }
            let expected: Vec<Seen> = scopes
                .into_iter()
                .map(|(scope, store)| {
                    let (groups, truncated) = case.block(store, case.asker().id);
                    (scope, groups, truncated)
                })
                .collect();
            let got: Vec<Seen> = got?
                .scopes
                .iter()
                .map(|block| {
                    let groups = block
                        .groups
                        .iter()
                        .map(|g| {
                            let key = g.dims.iter().map(|(_, v)| canonical(v)).collect();
                            let count = g.measures.iter().find_map(|(_, m)| match m {
                                Measured::Count(n) => Some(*n),
                                _ => None,
                            });
                            let sum = g.measures.iter().find_map(|(_, m)| match m {
                                Measured::Money { minor, .. } => Some(*minor),
                                _ => None,
                            });
                            (key, count.unwrap_or(0), sum.unwrap_or(0))
                        })
                        .collect();
                    (block.scope, groups, block.truncated)
                })
                .collect();
            if got != expected {
                return Err(format!("got {got:?}, expected {expected:?}").into());
            }
            Ok(())
        });
        checked.map_err(|e| TestCaseError::fail(e.to_string()))
    });
    runtime.block_on(db.drop())?;
    outcome.map_err(|e| e.to_string().into())
}

// --- Performance (plan-leitura L4, the `perf` job) --------------------------

/// Rows in the one scope of the perf test: `max_rows` of `big_sales`, the
/// ceiling itself.
const PERF_ROWS: i32 = 50_000;
/// Rows written per transaction while seeding.
const PERF_BATCH: i32 = 10_000;
/// An aggregate over `PERF_ROWS` rows stays under this.
const AGGREGATE_BUDGET: std::time::Duration = std::time::Duration::from_millis(1_500);

#[test]
#[ignore = "perf job: an aggregate over max_rows rows"]
fn an_aggregate_over_max_rows_stays_fast() -> TestResult {
    run(over_max_rows("", "no forbid"))
}

#[test]
#[ignore = "perf job: an aggregate over max_rows rows, each through a forbid"]
fn an_aggregate_whose_rows_pass_a_forbid_stays_fast() -> TestResult {
    // Every row through Cedar, its `cedar_attr` Links read in one query.
    run(over_max_rows(
        r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when { resource.sealed };"#,
        "a forbid on each row",
    ))
}

async fn over_max_rows(policies: &str, what: &str) -> TestResult {
    {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, policies).await?;
        let root_text = common::uuid(ROOT_A.raw());
        // In batches (each transaction well under the app role's 5 s): ten
        // regions, seven sellers in turn (each region has all seven).
        let mut inserted = 0;
        while inserted < PERF_ROWS {
            let count = PERF_BATCH.min(PERF_ROWS - inserted);
            let tx = begin_root(&mut shop.client, ROOT_A).await?;
            tx.execute(
                "WITH made AS (
                     -- Like a UUIDv7: the time in the high 48 bits (`created`).
                     SELECT n, (lpad(to_hex((extract(epoch FROM now()) * 1000)::bigint), 12, '0')
                                || substr(replace(gen_random_uuid()::text, '-', ''), 13))::uuid AS id
                     FROM generate_series($3::int, $4::int) AS n
                 ), orders AS (
                     INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                     SELECT $1::text::uuid, id, 'Order', $2::text::uuid,
                            jsonb_build_object(
                                'region', 'r' || (n % 10), 'channel', 'web', 'sealed', false,
                                'units', '1', 'items', '1',
                                'total', jsonb_build_object('minor', (n % 500)::text, 'currency', 'BRL'))
                     FROM made
                 )
                 INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 SELECT $1::text::uuid, gen_random_uuid(), 'Seller', id,
                        ('00000000-0000-0000-0000-' || lpad(to_hex(1536 + n % 7), 12, '0'))::uuid,
                        true
                 FROM made",
                &[&root_text, &common::uuid(shop.north), &(inserted + 1), &(inserted + count)],
            )
            .await?;
            tx.commit().await?;
            inserted += count;
        }
        let by = vec!["region".to_owned(), "created(month)".to_owned()];
        let started = std::time::Instant::now();
        let answer = shop
            .executor
            .aggregate(&mut shop.client, ROOT_A, caller(ANA), "big_sales", &by, &[])
            .await?;
        let took = started.elapsed();
        let groups: usize = answer.scopes.iter().map(|b| b.groups.len()).sum();
        println!(
            "perf: an aggregate over {PERF_ROWS} rows ({what}), {groups} groups, in {} ms",
            took.as_millis()
        );
        assert_eq!(groups, 10);
        assert!(took < AGGREGATE_BUDGET, "the aggregate took {took:?}");
        db.drop().await
    }
}

/// `rows` orders in `store` (UUIDv7-like ids of now, ten regions, sellers
/// 0..7 in turn), in batches well under the app role's 5 s.
async fn bulk_orders(shop: &mut Shop, store: u128, rows: i32) -> TestResult {
    let mut inserted = 0;
    while inserted < rows {
        let count = PERF_BATCH.min(rows - inserted);
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "WITH made AS (
                 SELECT n, (lpad(to_hex((extract(epoch FROM now()) * 1000)::bigint), 12, '0')
                            || substr(replace(gen_random_uuid()::text, '-', ''), 13))::uuid AS id
                 FROM generate_series($3::int, $4::int) AS n
             ), orders AS (
                 INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                 SELECT $1::text::uuid, id, 'Order', $2::text::uuid,
                        jsonb_build_object(
                            'region', 'r' || (n % 10), 'channel', 'web', 'sealed', false,
                            'units', '1', 'items', '1',
                            'total', jsonb_build_object('minor', (n % 500)::text, 'currency', 'BRL'))
                 FROM made
             )
             INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
             SELECT $1::text::uuid, gen_random_uuid(), 'Seller', id,
                    ('00000000-0000-0000-0000-' || lpad(to_hex(1536 + n % 7), 12, '0'))::uuid,
                    true
             FROM made",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(store),
                &(inserted + 1),
                &(inserted + count),
            ],
        )
        .await?;
        tx.commit().await?;
        inserted += count;
    }
    Ok(())
}

#[test]
#[ignore = "perf job: the most Cedar evaluations a query may make"]
fn the_most_forbid_evaluations_stay_fast() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // A forbid naming an Order: every row its own evaluation, as many
        // as the ceiling allows.
        let mut shop = shop(&db, &naming_one_order()).await?;
        let north = shop.north;
        let rows = i32::try_from(aprumo::decl::MAX_AGG_FORBID_EVALUATIONS)?;
        bulk_orders(&mut shop, north, rows).await?;
        let by = vec!["region".to_owned(), "created(month)".to_owned()];
        let started = std::time::Instant::now();
        shop.executor
            .aggregate(&mut shop.client, ROOT_A, caller(ANA), "big_sales", &by, &[])
            .await?;
        let took = started.elapsed();
        println!(
            "perf: an aggregate weighing {rows} rows apart in Cedar, in {} ms",
            took.as_millis()
        );
        assert!(took < AGGREGATE_BUDGET, "the aggregate took {took:?}");
        db.drop().await
    })
}

#[test]
#[ignore = "perf job: the ceiling of rows holds across scopes"]
fn rows_across_scopes_past_the_ceiling_are_the_same_422() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let (north, south) = (shop.north, shop.south);
        // Two stores, each under `max_rows`, together past
        // `MAX_AGG_ROWS_CEILING`: a manager of both gets the 422.
        let half = i32::try_from(aprumo::decl::MAX_AGG_ROWS_CEILING / 2)? + 1;
        bulk_orders(&mut shop, north, half).await?;
        bulk_orders(&mut shop, south, half).await?;
        let carla = seller(11);
        shop.entrust(north, carla).await?;
        shop.entrust(south, carla).await?;
        let by = vec!["region".to_owned(), "created(month)".to_owned()];
        let started = std::time::Instant::now();
        let answer = shop
            .executor
            .aggregate(
                &mut shop.client,
                ROOT_A,
                caller(carla),
                "big_sales",
                &by,
                &[],
            )
            .await;
        println!(
            "perf: two scopes past the ceiling refused in {} ms",
            started.elapsed().as_millis()
        );
        assert!(
            matches!(answer, Err(ExecError::AggregateTooLarge)),
            "{answer:?}"
        );
        db.drop().await
    })
}
