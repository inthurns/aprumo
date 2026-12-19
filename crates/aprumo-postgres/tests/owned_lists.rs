//! Lists of a read model `scope: owner(<Link>)` on Postgres 17
//! (plan-leitura L3): a row shows to its owner (by `own_group`) or to a
//! manager (by `group`, from a role or from a grant on a subtree), never by
//! `<type>.read`'s permits, and any `forbid` on `<type>.read` hides it.

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Call, Caller, ExecError, Executor, IdentityOf, ListFrom};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run};
use tokio_postgres::Client;

mod app {
    use aprumo::{
        catalog, define_link, define_operation, define_read_model, define_role, define_type,
    };

    define_type! { Store {
        attrs: { name: Text display },
        permissions: { read: reading, reference: reading, create: opening },
        ops: [open, entrust],
    }}
    define_type! { Order {
        attrs: { note: Text access init "" },
        parent: Store,
        permissions: { read: reading, create: placing },
        ops: [place, assign, sell, reassign, unassign],
    }}
    // No `requires`: who may write it is the owner rule alone.
    define_link! { Seller: Order -> Person, ref, cedar_attr: owner("seller"), requires: [] }
    // A manager of a store lists its orders (a grant of the manager's group).
    define_link! { Manages: Store -> Person, grant(sales_view), requires: [] }

    define_operation! { open on Store, group: opening, creates: true,
        input: { name: Text max 50 },
        apply: |store, input| store.set_name(input.name.clone()),
    }
    define_operation! { entrust on Store, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + link(Manages) },
        apply: |_store, _input, who| who.link_manages(),
    }
    define_operation! { place on Order, group: placing, creates: true,
        writes_access: [note],
        input: { note: Text max 50, store: Id },
        uses: { store: input.store => create },
        apply: |order, input, _store| order.set_note(input.note.clone()),
    }
    define_operation! { assign on Order, group: managing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Seller) },
        apply: |_order, _input, who| who.link_seller(),
    }

    // A new order, sold by `me` (the caller, or someone else). It creates
    // an owner Link, structural: an agent's call waits for its person
    // (`agents: confirm`; plan 0.4), and `execute` refuses it.
    define_operation! { sell on Order, group: placing, creates: true, agents: confirm,
        input: { store: Id, me: Id },
        uses: { store: input.store => create, me: input.me => reference + link(Seller) },
        apply: |_order, _input, _store, me| me.link_seller(),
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
    // Takes the seller away, and gives no other.
    define_operation! { unassign on Order, group: managing,
        input: { who: Id },
        uses: { who: input.who => reference + unlink(Seller) },
        apply: |_order, _input, who| who.unlink_seller(),
    }

    define_read_model! { sales on Order, scope: owner(Seller), own_group: own_sales,
    group: sales_view, order: id_asc, callers: [Person], agents: allow,
    fields: [note], filters: [], max_page: 50, max_scan: 200 }

    define_role! { owner: [opening, placing, managing, reading, granting, sales_view, own_sales, admin, aprumo.confirmations_own] }
    define_role! { seller: [own_sales] }
    define_role! { reader: [reading] }
    // Sells (opens orders in any store) and lists what it sold.
    define_role! { vendor: [placing, opening, reading, own_sales, aprumo.confirmations_own] }
    // Calls the owner Operations, with no manager group of its own.
    define_role! { clerk: [managing] }
    // The manager group alone (the equivalence cases).
    define_role! { head: [sales_view] }

    catalog! {
        types: [Store, Order],
        links: [Seller, Manages],
        operations: [
            store.open,
            store.entrust,
            order.place,
            order.assign,
            order.sell,
            order.reassign,
            order.unassign,
        ],
        roles: [owner, seller, reader, vendor, clerk, head],
        read_models: [sales],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
const ANA: Principal = person(0x300);
const BRUNO: Principal = person(0x301);
const CARLA: Principal = person(0x302);
const DORA: Principal = person(0x303);

const fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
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

/// The root: Ana owns it (with `policies`); Bruno, Carla and Dora exist.
/// Stores `north` and `south`; orders `a` (north, Bruno's), `b` (north,
/// Carla's), `c` (south, nobody's), `d` (south, Bruno's, note "hidden").
struct Shop {
    executor: Executor,
    client: Client,
    north: u128,
    orders: [u128; 4],
}

async fn shop(db: &TestDb, policies: &str) -> Result<Shop, Box<dyn Error>> {
    shop_on(db, policies, app::catalog()).await
}

/// Like [`shop`], on a catalog given by hand.
async fn shop_on(
    db: &TestDb,
    policies: &str,
    catalog: aprumo::catalog::Catalog,
) -> Result<Shop, Box<dyn Error>> {
    let executor = Executor::new(app::DECLARATIONS, catalog)?;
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
    for who in [BRUNO, CARLA, DORA] {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(who.id)],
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
    let plan = [
        (stores[0], "a", Some(BRUNO)),
        (stores[0], "b", Some(CARLA)),
        (stores[1], "c", None),
        (stores[1], "hidden", Some(BRUNO)),
    ];
    let mut orders = [0; 4];
    for (i, (store, note, seller)) in plan.into_iter().enumerate() {
        let input = app::OrderPlaceInput {
            note: note.into(),
            store: Id(store),
        };
        let made = executor
            .execute::<app::OrderPlace>(&mut client, ROOT_A, caller(ANA), None, &input)
            .await?;
        orders[i] = made.created.ok_or("no order")?;
        let Some(seller) = seller else {
            continue;
        };
        let input = app::OrderAssignInput { who: Id(seller.id) };
        executor
            .execute::<app::OrderAssign>(&mut client, ROOT_A, caller(ANA), Some(orders[i]), &input)
            .await?;
    }
    Ok(Shop {
        executor,
        client,
        north: stores[0],
        orders,
    })
}

impl Shop {
    async fn give(&mut self, role: &str, who: Principal) -> TestResult {
        self.executor
            .give_role(&mut self.client, ROOT_A, caller(ANA), role, who)
            .await?;
        Ok(())
    }

    /// Every row of the list for `who` (all pages), sorted, or the refusal.
    async fn listed(&mut self, who: Caller) -> Result<Vec<u128>, ExecError> {
        let mut ids = Vec::new();
        let mut after = None;
        loop {
            let from = after.map_or(ListFrom::Start, ListFrom::After);
            let page = self
                .executor
                .list(&mut self.client, ROOT_A, who, "sales", &[], from)
                .await?;
            ids.extend(page.rows.iter().map(|r| r.id));
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    /// The orders at `indexes`, sorted.
    fn orders(&self, indexes: &[usize]) -> Vec<u128> {
        let mut ids: Vec<u128> = indexes.iter().map(|i| self.orders[*i]).collect();
        ids.sort_unstable();
        ids
    }

    /// `who`'s agent, delegated `groups`.
    async fn agent(&mut self, who: Principal, groups: &[&str]) -> Result<Caller, Box<dyn Error>> {
        let sub = format!("{:x}", who.id);
        self.executor
            .add_identity(
                &mut self.client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: &sub,
                },
                IdentityOf::Existing(who),
            )
            .await?;
        let agent_sub = format!("{sub}-agent");
        let (_, agent) = self
            .executor
            .add_identity(
                &mut self.client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: &agent_sub,
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        self.executor
            .delegate(&mut self.client, ROOT_A, caller(who), agent, groups, soon)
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
}

#[test]
fn the_owner_lists_what_it_owns_and_a_manager_everything() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[0, 3]));
        // Owning is not enough: Carla owns `b` but has no `own_sales`.
        let carla = shop.listed(caller(CARLA)).await;
        assert!(matches!(carla, Err(ExecError::Denied)), "{carla:?}");
        // The manager's group, by a role: every row, owned or not.
        assert_eq!(shop.listed(caller(ANA)).await?, shop.orders(&[0, 1, 2, 3]));
        db.drop().await
    })
}

#[test]
fn a_read_permit_lists_nothing_here() -> TestResult {
    run(async {
        // Everyone reads every order; nobody lists by that.
        let db = TestDb::fresh().await?;
        let mut shop = shop(
            &db,
            r#"permit(principal, action == Aprumo::Action::"order.read", resource);"#,
        )
        .await?;
        shop.give("reader", CARLA).await?;
        let carla = shop.listed(caller(CARLA)).await;
        assert!(matches!(carla, Err(ExecError::Denied)), "{carla:?}");
        shop.give("seller", BRUNO).await?;
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[0, 3]));
        db.drop().await
    })
}

#[test]
fn a_root_permit_on_the_owned_views_is_refused() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
        let mut client = db.connect_as(Role::App).await?;
        for policy in [
            r#"permit(principal, action == Aprumo::Action::"sales.view_own", resource);"#,
            r#"permit(principal, action == Aprumo::Action::"sales.view", resource);"#,
        ] {
            let made = executor
                .create_root(
                    &mut client,
                    ROOT_A,
                    policy,
                    ANA,
                    "owner",
                    Identity {
                        iss: ISSUER,
                        sub: "ana",
                    },
                )
                .await;
            assert!(made.is_err(), "{policy}: {made:?}");
        }
        // Naming both actions, it is still a permit on an owned view.
        let both = aprumo::authz::Authorizer::new(app::catalog())?.root_policies(
            ROOT_A,
            r#"permit(principal, action in [Aprumo::Action::"sales.view_own", Aprumo::Action::"sales.view"], resource);"#,
        );
        assert!(
            matches!(
                both,
                Err(aprumo::authz::PolicyError::PermitOnOwnedView { .. })
            ),
            "{both:?}"
        );
        db.drop().await
    })
}

#[test]
fn a_read_forbid_hides_an_owned_row_from_everyone() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(
            &db,
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when { resource.note == "hidden" };"#,
        )
        .await?;
        shop.give("seller", BRUNO).await?;
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[0]));
        assert_eq!(shop.listed(caller(ANA)).await?, shop.orders(&[0, 1, 2]));
        db.drop().await
    })
}

#[test]
fn a_store_manager_lists_its_store_only() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let input = app::StoreEntrustInput { who: Id(CARLA.id) };
        let north = shop.north;
        shop.executor
            .execute::<app::StoreEntrust>(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Some(north),
                &input,
            )
            .await?;
        // The north orders, whoever owns them; none of the south.
        assert_eq!(shop.listed(caller(CARLA)).await?, shop.orders(&[0, 1]));
        db.drop().await
    })
}

#[test]
fn two_owners_from_old_data_list_for_neither() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        shop.give("seller", CARLA).await?;
        // A second Seller on `a`, from before the one-owner rule.
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(shop.orders[0]),
                &common::uuid(CARLA.id),
            ],
        )
        .await?;
        tx.commit().await?;
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[3]));
        assert_eq!(shop.listed(caller(CARLA)).await?, shop.orders(&[1]));
        db.drop().await
    })
}

#[test]
fn an_agent_lists_its_persons_rows_only_with_the_group_delegated() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        shop.give("reader", BRUNO).await?;
        let owning = shop.agent(BRUNO, &["own_sales"]).await?;
        assert_eq!(shop.listed(owning).await?, shop.orders(&[0, 3]));
        db.drop().await
    })
}

#[test]
fn an_agent_without_the_own_group_lists_nothing() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        shop.give("reader", BRUNO).await?;
        let reading = shop.agent(BRUNO, &["reading"]).await?;
        let listed = shop.listed(reading).await;
        assert!(matches!(listed, Err(ExecError::Denied)), "{listed:?}");
        db.drop().await
    })
}

#[test]
fn a_root_forbid_hides_rows_from_an_agent_in_an_owner_list() -> TestResult {
    run(async {
        // The positive control, then a forbid on `order.read` for agents,
        // plainly or failing to evaluate (D-0021): the owner list keeps
        // `<type>.read`'s forbids, so the rows hide from the agent alone.
        for (policy, shown) in [
            ("", vec![0, 3]),
            (
                r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"order.read", resource);"#,
                vec![],
            ),
            (
                r#"forbid(principal, action == Aprumo::Action::"order.read", resource)
                   when { principal is Aprumo::Agent && 9223372036854775807 + 1 > 0 };"#,
                vec![],
            ),
        ] {
            let db = TestDb::fresh().await?;
            let mut shop = shop(&db, policy).await?;
            shop.give("seller", BRUNO).await?;
            let agent = shop.agent(BRUNO, &["own_sales"]).await?;
            assert_eq!(shop.listed(agent).await?, shop.orders(&shown), "{policy}");
            assert_eq!(
                shop.listed(caller(BRUNO)).await?,
                shop.orders(&[0, 3]),
                "{policy}"
            );
            db.drop().await?;
        }
        Ok(())
    })
}

// --- Who may change the owner (plan-leitura L3) -----------------------------

impl Shop {
    async fn assign(
        &mut self,
        who: Principal,
        order: usize,
        to: Principal,
    ) -> Result<(), ExecError> {
        let input = app::OrderAssignInput { who: Id(to.id) };
        let order = self.orders[order];
        self.executor
            .execute::<app::OrderAssign>(&mut self.client, ROOT_A, caller(who), Some(order), &input)
            .await
            .map(|_| ())
    }

    async fn reassign(
        &mut self,
        who: Principal,
        order: usize,
        from: Principal,
        to: Principal,
    ) -> Result<(), ExecError> {
        let input = app::OrderReassignInput {
            from: Id(from.id),
            to: Id(to.id),
        };
        let order = self.orders[order];
        self.executor
            .execute::<app::OrderReassign>(
                &mut self.client,
                ROOT_A,
                caller(who),
                Some(order),
                &input,
            )
            .await
            .map(|_| ())
    }

    async fn unassign(
        &mut self,
        who: Principal,
        order: usize,
        seller: Principal,
    ) -> Result<(), ExecError> {
        let input = app::OrderUnassignInput { who: Id(seller.id) };
        let order = self.orders[order];
        self.executor
            .execute::<app::OrderUnassign>(
                &mut self.client,
                ROOT_A,
                caller(who),
                Some(order),
                &input,
            )
            .await
            .map(|_| ())
    }

    async fn sell(&mut self, who: Caller, seller: Principal) -> Result<u128, ExecError> {
        let input = app::OrderSellInput {
            store: Id(self.north),
            me: Id(seller.id),
        };
        let made = self
            .executor
            .execute::<app::OrderSell>(&mut self.client, ROOT_A, who, None, &input)
            .await?;
        made.created.ok_or(ExecError::NotFound)
    }

    async fn entrust(&mut self, who: Principal) -> TestResult {
        let input = app::StoreEntrustInput { who: Id(who.id) };
        let north = self.north;
        self.executor
            .execute::<app::StoreEntrust>(
                &mut self.client,
                ROOT_A,
                caller(ANA),
                Some(north),
                &input,
            )
            .await?;
        Ok(())
    }
}

#[test]
fn a_seller_never_takes_or_gives_an_existing_order() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        shop.give("clerk", BRUNO).await?;
        // `c` has no seller: Bruno may call `assign`, not become its owner.
        let taken = shop.assign(BRUNO, 2, BRUNO).await;
        assert!(matches!(taken, Err(ExecError::Denied)), "{taken:?}");
        let given = shop.assign(BRUNO, 2, CARLA).await;
        assert!(matches!(given, Err(ExecError::Denied)), "{given:?}");
        // Nor hand his own order to a colleague.
        let handed = shop.reassign(BRUNO, 0, BRUNO, CARLA).await;
        assert!(matches!(handed, Err(ExecError::Denied)), "{handed:?}");
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[0, 3]));
        db.drop().await
    })
}

#[test]
fn a_seller_owns_what_it_sells_and_only_that() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("vendor", BRUNO).await?;
        let sold = shop.sell(caller(BRUNO), BRUNO).await?;
        let mut mine = vec![shop.orders[0], shop.orders[3], sold];
        mine.sort_unstable();
        assert_eq!(shop.listed(caller(BRUNO)).await?, mine);
        // A new order sold "by" a colleague is giving it away.
        let for_carla = shop.sell(caller(BRUNO), CARLA).await;
        assert!(matches!(for_carla, Err(ExecError::Denied)), "{for_carla:?}");
        // An owner Link is structural (design §4.1): Bruno's agent, with
        // every group of the sale delegated, never writes one, even for him.
        let agent = shop
            .agent(BRUNO, &["placing", "opening", "reading", "own_sales"])
            .await?;
        let by_agent = shop.sell(agent, BRUNO).await;
        assert!(matches!(by_agent, Err(ExecError::Denied)), "{by_agent:?}");
        // It still lists Bruno's rows.
        assert_eq!(shop.listed(agent).await?, mine);
        db.drop().await
    })
}

/// How many orders and how many `Seller` Links the root holds.
async fn sales_made(client: &mut Client) -> Result<(i64, i64), Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let orders = tx
        .query_one(
            "SELECT count(*) FROM aprumo.objects WHERE type = 'Order'",
            &[],
        )
        .await?
        .try_get(0)?;
    let sellers = tx
        .query_one(
            "SELECT count(*) FROM aprumo.links WHERE type = 'Seller'",
            &[],
        )
        .await?
        .try_get(0)?;
    tx.commit().await?;
    Ok((orders, sellers))
}

#[test]
fn an_agent_never_writes_an_owner_link_even_where_the_catalog_opens_it() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // `agents: allow` on an Operation creating a `cedar_attr` Link does
        // not compile (plan 0.4), so `callable` refuses `sell` first. A
        // catalog written by hand opens it: the executor's barrier
        // (`structural_allowed`) alone must refuse it.
        let mut catalog = app::catalog();
        for op in &mut catalog.operations {
            if op.name == "order.sell" {
                op.agents = aprumo::catalog::Agents::Allow;
            }
        }
        let mut shop = shop_on(&db, "", catalog).await?;
        shop.give("vendor", BRUNO).await?;
        let for_person = shop
            .agent(BRUNO, &["placing", "opening", "reading", "own_sales"])
            .await?;
        // An agent of role `owner` (it holds the manager groups the owner
        // rule asks to give a row to Bruno).
        let (_, agent) = shop
            .executor
            .add_identity(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "vendor-agent",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        shop.give("owner", agent).await?;
        let for_role = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Role(aprumo_postgres::roles::role_id("owner"))),
            },
            step_up_at: None,
        };
        let before = sales_made(&mut shop.client).await?;
        // Every call is made, then every answer checked: each one, alone,
        // proves the barrier.
        let mut answers = Vec::new();
        for (kind, who) in [("person", for_person), ("role", for_role)] {
            answers.push((kind, shop.sell(who, BRUNO).await));
        }
        let let_through = answers
            .iter()
            .filter(|a| !matches!(a.1, Err(ExecError::Denied)))
            .count();
        assert_eq!(let_through, 0, "{answers:?}");
        assert_eq!(sales_made(&mut shop.client).await?, before, "no effect");
        db.drop().await
    })
}

#[test]
fn a_store_manager_moves_owners_inside_its_store_only() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        shop.give("seller", CARLA).await?;
        shop.give("clerk", CARLA).await?;
        shop.entrust(CARLA).await?;
        // `a` is in the north store: Carla moves it from Bruno to herself.
        shop.reassign(CARLA, 0, BRUNO, CARLA).await?;
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[3]));
        // `d` is in the south store: not hers to move.
        let south = shop.reassign(CARLA, 3, BRUNO, CARLA).await;
        assert!(matches!(south, Err(ExecError::Denied)), "{south:?}");
        let unowned = shop.assign(CARLA, 2, CARLA).await;
        assert!(matches!(unowned, Err(ExecError::Denied)), "{unowned:?}");
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[3]));
        db.drop().await
    })
}

#[test]
fn a_seller_never_drops_its_own_order() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        shop.give("clerk", BRUNO).await?;
        // Renouncing the owner Link of an existing order needs the manager.
        let dropped = shop.unassign(BRUNO, 0, BRUNO).await;
        assert!(matches!(dropped, Err(ExecError::Denied)), "{dropped:?}");
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[0, 3]));
        // The north store's manager takes it away.
        shop.give("clerk", CARLA).await?;
        shop.entrust(CARLA).await?;
        shop.unassign(CARLA, 0, BRUNO).await?;
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[3]));
        db.drop().await
    })
}

#[test]
fn a_new_owner_lists_the_row_it_was_given() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", DORA).await?;
        shop.give("clerk", CARLA).await?;
        shop.entrust(CARLA).await?;
        // Dora has no grant: she sees `a` only as its new owner.
        assert_eq!(shop.listed(caller(DORA)).await?, Vec::<u128>::new());
        shop.reassign(CARLA, 0, BRUNO, DORA).await?;
        assert_eq!(shop.listed(caller(DORA)).await?, shop.orders(&[0]));
        db.drop().await
    })
}

#[test]
fn two_owners_from_old_data_never_switch_a_forbid_off() -> TestResult {
    run(async {
        // A seller never reads its own order.
        let db = TestDb::fresh().await?;
        let mut shop = shop(
            &db,
            r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when { resource has seller && resource.seller == principal };"#,
        )
        .await?;
        shop.give("reader", BRUNO).await?;
        let order = shop.orders[0];
        let mine = shop
            .executor
            .read(&mut shop.client, ROOT_A, caller(BRUNO), "Order", order)
            .await;
        assert!(matches!(mine, Err(ExecError::NotFound)), "{mine:?}");
        // A second Seller on `a`, from before the one-owner rule: the
        // forbid still holds (two owners deny everything on the Object).
        let tx = begin_root(&mut shop.client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(order),
                &common::uuid(CARLA.id),
            ],
        )
        .await?;
        tx.commit().await?;
        let still = shop
            .executor
            .read(&mut shop.client, ROOT_A, caller(BRUNO), "Order", order)
            .await;
        assert!(matches!(still, Err(ExecError::NotFound)), "{still:?}");
        // Nor does Ana, who owns the root, read it.
        let ana = shop
            .executor
            .read(&mut shop.client, ROOT_A, caller(ANA), "Order", order)
            .await;
        assert!(matches!(ana, Err(ExecError::NotFound)), "{ana:?}");
        db.drop().await
    })
}

// --- The root a caller signed in to (plan-leitura L3) -----------------------

#[test]
fn a_caller_signed_in_to_another_root_acts_nowhere_here() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        // Ana's id exists here, with every group; signed in to another root,
        // she is a stranger.
        let elsewhere = Caller {
            root: common::ROOT_B,
            ..caller(ANA)
        };
        let listed = shop.listed(elsewhere).await;
        assert!(matches!(listed, Err(ExecError::Denied)), "{listed:?}");
        let order = shop.orders[0];
        let read = shop
            .executor
            .read(&mut shop.client, ROOT_A, elsewhere, "Order", order)
            .await;
        assert!(matches!(read, Err(ExecError::Denied)), "{read:?}");
        let input = app::OrderAssignInput { who: Id(CARLA.id) };
        let assigned = shop
            .executor
            .execute::<app::OrderAssign>(&mut shop.client, ROOT_A, elsewhere, Some(order), &input)
            .await;
        assert!(matches!(assigned, Err(ExecError::Denied)), "{assigned:?}");
        let given = shop
            .executor
            .give_role(&mut shop.client, ROOT_A, elsewhere, "seller", CARLA)
            .await;
        assert!(matches!(given, Err(ExecError::Denied)), "{given:?}");
        let added = shop
            .executor
            .add_identity(
                &mut shop.client,
                ROOT_A,
                elsewhere,
                Identity {
                    iss: ISSUER,
                    sub: "intruder",
                },
                IdentityOf::New(PrincipalKind::Person),
            )
            .await;
        assert!(matches!(added, Err(ExecError::Denied)), "{added:?}");
        // The transport's entry refuses before any lock: another session
        // holds the root's membership lock, and the refusal does not wait.
        let mut holder = db.connect_as(Role::App).await?;
        let held = begin_root(&mut holder, ROOT_A).await?;
        held.execute(
            "SELECT pg_advisory_xact_lock($1, lock_id) FROM aprumo.roots WHERE id = $2::text::uuid",
            &[
                &aprumo_postgres::roles::MEMBERSHIP_LOCK,
                &common::uuid(ROOT_A.raw()),
            ],
        )
        .await?;
        let call = Call {
            root: ROOT_A,
            caller: elsewhere,
            this: Some(order),
            run: &<app::OrderAssign as aprumo::run::Operation>::RUN,
            input: aprumo::run::Input::values(&input)?,
            once: None,
        };
        let called = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            shop.executor.execute_call(&mut shop.client, call),
        )
        .await;
        assert!(matches!(called, Ok(Err(ExecError::Denied))), "{called:?}");
        held.rollback().await?;
        db.drop().await
    })
}

// --- More of who calls and who sees (plan-leitura L3) ------------------------

#[test]
fn a_root_forbid_on_the_views_beats_the_owner_and_the_manager() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(
            &db,
            r#"forbid(principal, action in [Aprumo::Action::"sales.view_own", Aprumo::Action::"sales.view"], resource) when { resource.note == "a" };"#,
        )
        .await?;
        shop.give("seller", BRUNO).await?;
        assert_eq!(shop.listed(caller(BRUNO)).await?, shop.orders(&[3]));
        assert_eq!(shop.listed(caller(ANA)).await?, shop.orders(&[1, 2, 3]));
        db.drop().await
    })
}

#[test]
fn a_contact_never_calls_a_person_list() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let (_, contact) = shop
            .executor
            .add_identity(
                &mut shop.client,
                ROOT_A,
                caller(ANA),
                Identity {
                    iss: ISSUER,
                    sub: "contact",
                },
                IdentityOf::New(PrincipalKind::Contact),
            )
            .await?;
        // Even holding both groups, and owning a row.
        shop.give("owner", contact).await?;
        let listed = shop.listed(caller(contact)).await;
        assert!(matches!(listed, Err(ExecError::Denied)), "{listed:?}");
        db.drop().await
    })
}

#[test]
fn an_agent_for_a_role_never_calls_an_owner_list() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        let (_, agent) = shop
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
        // The role with both groups: no person behind it, no list.
        shop.give("owner", agent).await?;
        let for_role = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Role(aprumo_postgres::roles::role_id("owner"))),
            },
            step_up_at: None,
        };
        let listed = shop.listed(for_role).await;
        assert!(matches!(listed, Err(ExecError::Denied)), "{listed:?}");
        db.drop().await
    })
}

// --- Equivalence (plan-leitura L3, R21) --------------------------------------

/// Cases of the equivalence in the `test` job; the `perf` job runs more.
const CASES: u32 = 200;
const FULL_CASES: u32 = 2_000;

/// A random root: stores, orders (store, seller, hidden), what Bruno and
/// Carla hold, what each delegates to an agent, and the root policies.
#[derive(Clone, Debug)]
struct Case {
    stores: usize,
    /// (store, seller among Bruno and Carla, note "hidden").
    orders: Vec<(usize, Option<usize>, bool)>,
    /// Per person: roles `seller` (own_sales) and `head` (sales_view).
    roles: [(bool, bool); 2],
    /// `Manages` grants: (store, person).
    manages: Vec<(usize, usize)>,
    /// Per person: what its agent gets (own_sales, sales_view), of what it
    /// holds by a role; none, no agent.
    delegations: [(bool, bool); 2],
    /// Root policies: a forbid of `order.read` on hidden rows, a forbid of
    /// both views on hidden rows, a permit of `order.read` to everyone.
    policies: (bool, bool, bool),
}

impl Case {
    fn policies_text(&self) -> String {
        let (forbid_read, forbid_views, permit_read) = self.policies;
        let mut text = String::new();
        if forbid_read {
            text.push_str(r#"forbid(principal, action == Aprumo::Action::"order.read", resource) when { resource.note == "hidden" };"#);
        }
        if forbid_views {
            text.push_str(r#"forbid(principal, action in [Aprumo::Action::"sales.view_own", Aprumo::Action::"sales.view"], resource) when { resource.note == "hidden" };"#);
        }
        if permit_read {
            text.push_str(
                r#"permit(principal, action == Aprumo::Action::"order.read", resource);"#,
            );
        }
        text
    }

    fn forbidden(&self, order: usize) -> bool {
        let (forbid_read, forbid_views, _) = self.policies;
        self.orders[order].2 && (forbid_read || forbid_views)
    }

    fn manages(&self, person: usize, store: usize) -> bool {
        self.manages.contains(&(store, person))
    }

    /// With every group usable (a person) or only `(own, view)` (an agent).
    fn sees(&self, person: usize, order: usize, own: bool, view: bool) -> bool {
        let (store, seller, _) = self.orders[order];
        let (role_own, role_view) = self.roles[person];
        let as_owner = own && role_own && seller == Some(person);
        let as_manager = view && (role_view || self.manages(person, store));
        (as_owner || as_manager) && !self.forbidden(order)
    }

    fn may_call(&self, person: usize, own: bool, view: bool) -> bool {
        let (role_own, role_view) = self.roles[person];
        let granted = self.manages.iter().any(|(_, p)| *p == person);
        (own && role_own) || (view && (role_view || granted))
    }

    fn has_agent(&self, person: usize) -> bool {
        let (own, view) = self.delegations[person];
        own || view
    }
}

fn case() -> impl proptest::strategy::Strategy<Value = Case> {
    use proptest::prelude::*;
    use proptest::sample::Index;
    (
        1..=3usize,
        prop::collection::vec((any::<Index>(), 0..3usize, any::<bool>()), 0..=8),
        any::<[(bool, bool); 2]>(),
        prop::collection::vec((any::<Index>(), 0..2usize), 0..3),
        any::<[(bool, bool); 2]>(),
        any::<(bool, bool, bool)>(),
    )
        .prop_map(|(stores, raw, roles, manages, wanted, policies)| {
            let orders = raw
                .into_iter()
                .map(|(store, seller, hidden)| {
                    (store.index(stores), (seller < 2).then_some(seller), hidden)
                })
                .collect();
            // Only groups the person holds by a role can be delegated.
            let delegations =
                [0, 1].map(|p| (wanted[p].0 && roles[p].0, wanted[p].1 && roles[p].1));
            let mut manages: Vec<(usize, usize)> = manages
                .into_iter()
                .map(|(s, p)| (s.index(stores), p))
                .collect();
            manages.sort_unstable();
            manages.dedup();
            Case {
                stores,
                orders,
                roles,
                manages,
                delegations,
                policies,
            }
        })
}

/// The root of a case: built straight in storage, roles, grants and agents
/// through the executor. Returns the orders' ids and each person's agent.
async fn build(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    case: &Case,
) -> Result<(Vec<u128>, [Option<Caller>; 2]), Box<dyn Error>> {
    executor
        .create_root(
            client,
            root,
            &case.policies_text(),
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
    let people = [BRUNO, CARLA];
    let tx = begin_root(client, root).await?;
    let root_text = common::uuid(root.raw());
    for who in people {
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
            &[&root_text, &common::uuid(who.id)],
        )
        .await?;
    }
    let mut stores = Vec::new();
    for i in 0..case.stores {
        let id = aprumo_postgres::new_id()?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Store', $3)",
            &[
                &root_text,
                &common::uuid(id),
                &serde_json::json!({ "name": format!("s{i}") }),
            ],
        )
        .await?;
        stores.push(id);
    }
    let mut orders = Vec::new();
    for (store, seller, hidden) in &case.orders {
        let id = aprumo_postgres::new_id()?;
        let note = if *hidden { "hidden" } else { "shown" };
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Order', $3::text::uuid, $4)",
            &[
                &root_text,
                &common::uuid(id),
                &common::uuid(stores[*store]),
                &serde_json::json!({ "note": note }),
            ],
        )
        .await?;
        if let Some(seller) = seller {
            tx.execute(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 VALUES ($1::text::uuid, $2::text::uuid, 'Seller', $3::text::uuid, $4::text::uuid, true)",
                &[
                    &root_text,
                    &common::uuid(aprumo_postgres::new_id()?),
                    &common::uuid(id),
                    &common::uuid(people[*seller].id),
                ],
            )
            .await?;
        }
        orders.push(id);
    }
    for (store, person) in &case.manages {
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Manages', $3::text::uuid, $4::text::uuid)",
            &[
                &root_text,
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(stores[*store]),
                &common::uuid(people[*person].id),
            ],
        )
        .await?;
    }
    tx.commit().await?;
    for (person, (own, view)) in case.roles.iter().enumerate() {
        for (holds, role) in [(*own, "seller"), (*view, "head")] {
            if holds {
                executor
                    .give_role(client, root, ana, role, people[person])
                    .await?;
            }
        }
    }
    let mut agents = [None, None];
    for (person, who) in people.into_iter().enumerate() {
        if !case.has_agent(person) {
            continue;
        }
        let sub = format!("{:x}-{person}", root.raw());
        executor
            .add_identity(
                client,
                root,
                ana,
                Identity {
                    iss: ISSUER,
                    sub: &sub,
                },
                IdentityOf::Existing(who),
            )
            .await?;
        let agent_sub = format!("{sub}-agent");
        let (_, agent) = executor
            .add_identity(
                client,
                root,
                ana,
                Identity {
                    iss: ISSUER,
                    sub: &agent_sub,
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        let (own, view) = case.delegations[person];
        let groups: Vec<&str> = [(own, "own_sales"), (view, "sales_view")]
            .into_iter()
            .filter_map(|(on, g)| on.then_some(g))
            .collect();
        let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        let person_caller = Caller {
            root,
            ..caller(who)
        };
        executor
            .delegate(client, root, person_caller, agent, &groups, soon)
            .await?;
        agents[person] = Some(Caller {
            root,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Person(who.id)),
            },
            step_up_at: None,
        });
    }
    Ok((orders, agents))
}

/// Every row `who` lists in `root` (all pages), sorted, or the refusal.
async fn listed_in(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    who: Caller,
) -> Result<Vec<u128>, ExecError> {
    let mut ids = Vec::new();
    let mut after = None;
    loop {
        let from = after.map_or(ListFrom::Start, ListFrom::After);
        let page = executor.list(client, root, who, "sales", &[], from).await?;
        ids.extend(page.rows.iter().map(|r| r.id));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

#[test]
fn an_owner_list_is_exactly_what_the_rules_allow() -> TestResult {
    equivalence(CASES)
}

#[test]
#[ignore = "perf job: the full equivalence run"]
fn an_owner_list_is_exactly_what_the_rules_allow_in_2000_cases() -> TestResult {
    equivalence(FULL_CASES)
}

fn equivalence(cases: u32) -> TestResult {
    use proptest::test_runner::{Config, TestCaseError, TestRunner};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let db = runtime.block_on(TestDb::fresh())?;
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let next_root = std::cell::Cell::new(0x20_000u128);
    let mut runner = TestRunner::new(Config::with_cases(cases));
    let outcome = runner.run(&case(), |case| {
        next_root.set(next_root.get() + 1);
        let root = aprumo::id::RootId::from_raw(next_root.get());
        let checked: TestResult = runtime.block_on(async {
            let mut client = db.connect_as(Role::App).await?;
            let client = &mut client;
            let (ids, agents) = build(&executor, client, root, &case).await?;
            for (person, who) in [BRUNO, CARLA].into_iter().enumerate() {
                // The person (every group it holds), then its agent (only
                // the delegated ones).
                let mut askers = vec![(
                    "person",
                    Caller {
                        root,
                        ..caller(who)
                    },
                    (true, true),
                )];
                if let Some(agent) = agents[person] {
                    askers.push(("agent", agent, case.delegations[person]));
                }
                for (kind, asker, (own, view)) in askers {
                    let got = listed_in(&executor, client, root, asker).await;
                    if !case.may_call(person, own, view) {
                        if !matches!(got, Err(ExecError::Denied)) {
                            return Err(
                                format!("{kind} of {person}: expected 403, got {got:?}").into()
                            );
                        }
                        continue;
                    }
                    let mut expected: Vec<u128> = (0..ids.len())
                        .filter(|i| case.sees(person, *i, own, view))
                        .map(|i| ids[i])
                        .collect();
                    expected.sort_unstable();
                    let got = got?;
                    if got != expected {
                        return Err(format!(
                            "{kind} of {person}: listed {got:?}, expected {expected:?}"
                        )
                        .into());
                    }
                }
            }
            Ok(())
        });
        checked.map_err(|e| TestCaseError::fail(e.to_string()))
    });
    runtime.block_on(db.drop())?;
    outcome.map_err(|e| e.to_string().into())
}

// --- Performance (plan-leitura L3, the `perf` job) --------------------------

/// Orders in the root of the perf test, of which the seller owns `OWNED`.
const PERF_ORDERS: i32 = 100_000;
const OWNED: i32 = 10;
/// Rows written per transaction while seeding.
const PERF_BATCH: i32 = 10_000;
/// The seller's list, among every order, stays under this.
const OWNER_BUDGET: std::time::Duration = std::time::Duration::from_millis(1_500);

#[test]
#[ignore = "perf job: an owner list among 100 000 orders"]
fn a_sellers_list_among_100_000_orders_stays_fast() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut shop = shop(&db, "").await?;
        shop.give("seller", BRUNO).await?;
        let root_text = common::uuid(ROOT_A.raw());
        // In batches: each transaction of the app's role stays well under
        // its `transaction_timeout` (5 s), even on a slow runner. Each order
        // comes with its seller: Bruno for the first few, Carla for the rest.
        let mut inserted = 0;
        while inserted < PERF_ORDERS {
            let count = PERF_BATCH.min(PERF_ORDERS - inserted);
            let tx = begin_root(&mut shop.client, ROOT_A).await?;
            tx.execute(
                "WITH made AS (
                     SELECT n, gen_random_uuid() AS id FROM generate_series($3::int, $4::int) AS n
                 ), orders AS (
                     INSERT INTO aprumo.objects (root, id, type, parent, attrs)
                     SELECT $1::text::uuid, id, 'Order', $2::text::uuid,
                            jsonb_build_object('note', 'n' || n)
                     FROM made
                 )
                 INSERT INTO aprumo.links (root, id, type, from_id, to_id, owner_slot)
                 SELECT $1::text::uuid, gen_random_uuid(), 'Seller', id,
                        CASE WHEN n <= $5::int THEN $6::text::uuid ELSE $7::text::uuid END,
                        true
                 FROM made",
                &[
                    &root_text,
                    &common::uuid(shop.north),
                    &(inserted + 1),
                    &(inserted + count),
                    &OWNED,
                    &common::uuid(BRUNO.id),
                    &common::uuid(CARLA.id),
                ],
            )
            .await?;
            tx.commit().await?;
            inserted += count;
        }
        let started = std::time::Instant::now();
        let listed = shop.listed(caller(BRUNO)).await?;
        let took = started.elapsed();
        println!(
            "perf: a seller's list among {PERF_ORDERS} orders, {} shown, in {} ms",
            listed.len(),
            took.as_millis()
        );
        // The ten new ones, and the two of the shop she sold.
        assert_eq!(listed.len(), usize::try_from(OWNED)? + 2);
        assert!(took < OWNER_BUDGET, "the list took {took:?}");
        db.drop().await
    })
}
