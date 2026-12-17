//! Lists of a read model `scope: owner(<Link>)` on Postgres 17
//! (plan-leitura L3): a row shows to its owner (by `own_group`) or to a
//! manager (by `group`, from a role or from a grant on a subtree), never by
//! `<type>.read`'s permits, and any `forbid` on `<type>.read` hides it.

mod common;

use std::error::Error;

use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, IdentityOf, ListFrom};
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
        attrs: { note: Text access init "" },
        parent: Store,
        permissions: { read: reading, create: placing },
        ops: [place, assign, sell, reassign],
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
        input: { note: Text max 50, store: Id },
        uses: { store: input.store => create },
        apply: |order, input, _store| order.set_note(input.note.clone()),
    }
    define_operation! { assign on Order, group: managing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Seller) },
        apply: |_order, _input, who| who.link_seller(),
    }

    // A new order, sold by `me` (the caller, or someone else). It writes
    // no `access` attribute, so an agent may call it too.
    define_operation! { sell on Order, group: placing, creates: true, agents: allow,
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

    define_read_model! { sales on Order, scope: owner(Seller), own_group: own_sales,
    group: sales_view, order: id_asc, callers: [Person], agents: allow,
    fields: [note], filters: [], max_page: 50, max_scan: 200 }

    define_role! { owner: [opening, placing, managing, reading, granting, sales_view, own_sales, admin] }
    define_role! { seller: [own_sales] }
    define_role! { reader: [reading] }
    // Sells (opens orders in any store) and lists what it sold.
    define_role! { vendor: [placing, opening, reading, own_sales] }
    // Calls the owner Operations, with no manager group of its own.
    define_role! { clerk: [managing] }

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
        ],
        roles: [owner, seller, reader, vendor, clerk],
        read_models: [sales],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
const ANA: Principal = person(0x300);
const BRUNO: Principal = person(0x301);
const CARLA: Principal = person(0x302);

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

/// The root: Ana owns it (with `policies`); Bruno and Carla exist.
/// Stores `north` and `south`; orders `a` (north, Bruno's), `b` (north,
/// Carla's), `c` (south, nobody's), `d` (south, Bruno's, note "hidden").
struct Shop {
    executor: Executor,
    client: Client,
    north: u128,
    orders: [u128; 4],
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
    for who in [BRUNO, CARLA] {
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
