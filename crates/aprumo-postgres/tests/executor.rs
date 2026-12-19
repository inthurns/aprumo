//! The executor on Postgres 17, with a small stock app: creation, the write
//! ceiling and Operations written through another.

mod common;

use std::error::Error;

use aprumo::id::RootId;
use aprumo::money::{Qty, QtyDelta};
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::{Delta, Effect, Id, Value};
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, MAX_READS, MAX_WRITES, Once};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run};
use tokio_postgres::Client;

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Item {
        attrs: { code: Text unique(lookup) display, stock: Qty, closed: Bool init false },
        invariants: [stock >= 0],
        actions: { restock: stock += Qty+ },
        permissions: { read: stock, reference: stock, create: stock, restock: stock },
        ops: [add, close, peek, drain, shelve, retire],
    }}
    define_type! { Batch {
        attrs: { note: Text display },
        permissions: { read: stock, create: stock },
        ops: [fill, seal, clear],
    }}
    define_link! { Contains: Batch -> Item, ref }
    // `open` is an `access` attribute: root policies may read it.
    define_type! { Gate {
        attrs: { name: Text, open: Bool access },
        permissions: { read: stock, create: stock },
        ops: [build, pass, shut],
    }}
    // Gives `open` from the input, at creation.
    define_operation! { build on Gate, group: stock, creates: true,
        writes_access: [open],
        input: { name: Text max 20, open: Bool },
    }
    define_operation! { pass on Gate, group: passing }
    // Declares the `access` attribute it sets (plan 0.4, RV4-1).
    define_operation! { shut on Gate, group: stock, callers: [Person, System], agents: allow,
        writes_access: [open],
        apply: |gate, _input| gate.set_open(false),
    }
    // `agents: confirm` by choice (no structural write): an agent's
    // `execute` is refused before any Object; `propose` comes in C2a3.
    define_operation! { shelve on Item, group: stock, agents: confirm,
        apply: |item, _input| item.set_closed(true),
    }
    // Closed to agents unless a person confirms; written through by
    // `batch.clear`.
    define_operation! { retire on Item, group: stock, agents: confirm,
        apply: |item, _input| item.set_closed(true),
    }
    // Closed to agents as declared (`agents: never` over `agents: confirm`
    // compiles); the test of the base set opens it in a catalog edited by
    // hand.
    define_operation! { clear on Batch, group: stock,
        uses: { items: self.links(Contains).to => read + item.retire },
        apply: |_batch, _input, items| {
            for item in items.iter() {
                item.retire(ItemRetireInput {});
            }
        },
    }

    define_operation! { add on Item, group: stock, creates: true,
        input: { code: Text max 20, stock: Qty },
    }
    define_operation! { close on Item, group: stock,
        apply: |item, _input| item.set_closed(true),
    }
    // Breaks `stock >= 0` on `self`, which it does not read.
    define_operation! { drain on Item, group: stock,
        apply: |item, _input| item.set_stock(aprumo::money::Qty(-1)),
    }
    // A check that tries to write: refused.
    define_operation! { peek on Item, group: stock,
        check: |item, _input| { item.set_closed(true); true },
    }
    define_operation! { fill on Batch, group: stock, creates: true,
        input: { note: Text max 100, items: [Id] max 600, qty: Qty+ },
        uses: { items: input.items[] in root.Item max 600 => reference + item.restock + link(Contains) },
        apply: |_batch, input, items| {
            for item in items.iter() {
                item.restock(input.qty);
                item.link_contains();
            }
        },
    }
    // Closed to agents as declared: `agents: allow` writing through
    // `item.close` (`agents: never`) does not compile (plan 0.4). The test
    // of the second barrier opens it in a catalog edited by hand.
    define_operation! { seal on Batch, group: stock,
        uses: { items: self.links(Contains).to => read + item.close },
        apply: |_batch, _input, items| {
            for item in items.iter() {
                item.close(ItemCloseInput {});
            }
        },
    }
    define_role! { keeper: [stock, aprumo.confirmations_own] }
    define_role! { warden: [stock, passing, aprumo.confirmations_own] }

    catalog! {
        types: [Item, Batch, Gate],
        links: [Contains],
        operations: [item.add, item.close, item.peek, item.drain, item.shelve, item.retire, batch.fill, batch.seal, batch.clear, gate.build, gate.pass, gate.shut],
        roles: [keeper, warden],
        role_admin: stock,
    }
}

/// The identity provider in tests.
const ISSUER: &str = "https://idp.example";
const KEEPER: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x200,
};

fn keeper() -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal: KEEPER,
            on_behalf_of: None,
        },
        step_up_at: None,
    }
}

async fn stock_root(db: &TestDb) -> Result<(Executor, Client), Box<dyn Error>> {
    stock_root_with(db, app::catalog()).await
}

/// [`stock_root`], with `catalog` (edited by hand) in place of the app's.
async fn stock_root_with(
    db: &TestDb,
    catalog: aprumo::catalog::Catalog,
) -> Result<(Executor, Client), Box<dyn Error>> {
    stock_root_on(db, app::DECLARATIONS, catalog).await
}

/// [`stock_root_with`], with `declarations` edited by hand too.
async fn stock_root_on(
    db: &TestDb,
    declarations: aprumo::decl::Declarations,
    catalog: aprumo::catalog::Catalog,
) -> Result<(Executor, Client), Box<dyn Error>> {
    let executor = Executor::new(declarations, catalog)?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut client,
            ROOT_A,
            "",
            KEEPER,
            "keeper",
            Identity {
                iss: ISSUER,
                sub: "keeper",
            },
        )
        .await?;
    Ok((executor, client))
}

async fn add(
    executor: &Executor,
    client: &mut Client,
    code: &str,
    stock: i128,
) -> Result<u128, ExecError> {
    let input = app::ItemAddInput {
        code: code.into(),
        stock: Qty(stock),
    };
    let added = executor
        .execute::<app::ItemAdd>(client, ROOT_A, keeper(), None, &input)
        .await?;
    added.created.ok_or(ExecError::Conflict)
}

async fn count(client: &mut Client, root: RootId, table: &str) -> Result<i64, Box<dyn Error>> {
    let tx = begin_root(client, root).await?;
    let n: i64 = tx
        .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
        .await?
        .try_get(0)?;
    tx.commit().await?;
    Ok(n)
}

/// Rows in every table an execution writes.
async fn footprint(client: &mut Client) -> Result<[i64; 3], Box<dyn Error>> {
    Ok([
        count(client, ROOT_A, "objects").await?,
        count(client, ROOT_A, "links").await?,
        count(client, ROOT_A, "events").await?,
    ])
}

#[test]
fn a_new_object_breaking_an_invariant_is_not_written() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let before = footprint(&mut client).await?;
        let refused = add(&executor, &mut client, "A-1", -1).await;
        assert!(
            matches!(
                refused,
                Err(ExecError::InvariantViolated {
                    type_name: "Item",
                    attr: "stock"
                })
            ),
            "{refused:?}"
        );
        assert_eq!(footprint(&mut client).await?, before);

        add(&executor, &mut client, "A-1", 0).await?;
        let after = footprint(&mut client).await?;
        let repeated = add(&executor, &mut client, "A-1", 5).await;
        assert!(matches!(repeated, Err(ExecError::Conflict)), "{repeated:?}");
        assert_eq!(footprint(&mut client).await?, after);
        db.drop().await
    })
}

#[test]
fn more_than_500_writes_are_refused() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        // Each item filled is one Object and one Link written, plus the
        // new Batch: 249 items make 499 writes, 250 make 501.
        let mut items = Vec::new();
        for n in 0..250 {
            items.push(Id(add(&executor, &mut client, &format!("I-{n}"), 0).await?));
        }
        let fill = |items: &[Id]| -> Result<app::BatchFillInput, Box<dyn Error>> {
            Ok(app::BatchFillInput {
                note: "restock".into(),
                items: items.to_vec(),
                qty: QtyDelta::new(1)?,
            })
        };
        assert_eq!(MAX_WRITES, 500);
        let before = footprint(&mut client).await?;
        let refused = executor
            .execute::<app::BatchFill>(&mut client, ROOT_A, keeper(), None, &fill(&items)?)
            .await;
        assert!(
            matches!(refused, Err(ExecError::TooManyWrites)),
            "{refused:?}"
        );
        assert_eq!(footprint(&mut client).await?, before);

        executor
            .execute::<app::BatchFill>(&mut client, ROOT_A, keeper(), None, &fill(&items[..249])?)
            .await?;
        db.drop().await
    })
}

#[test]
fn an_operation_written_through_runs_on_its_own_object() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let a = Id(add(&executor, &mut client, "A", 0).await?);
        let b = Id(add(&executor, &mut client, "B", 0).await?);
        let input = app::BatchFillInput {
            note: "two".into(),
            items: vec![a, b],
            qty: QtyDelta::new(3)?,
        };
        let batch = executor
            .execute::<app::BatchFill>(&mut client, ROOT_A, keeper(), None, &input)
            .await?
            .created
            .ok_or("no batch")?;
        let sealed = executor
            .execute::<app::BatchSeal>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(batch),
                &app::BatchSealInput {},
            )
            .await?;

        let tx = begin_root(&mut client, ROOT_A).await?;
        let closed = tx
            .query(
                "SELECT attrs -> 'closed' = 'true', attrs ->> 'stock' FROM aprumo.objects
                 WHERE type = 'Item' ORDER BY attrs ->> 'code'",
                &[],
            )
            .await?;
        let kinds = tx
            .query(
                "SELECT kind FROM aprumo.events WHERE cause_seq = $1 ORDER BY kind",
                &[&i64::try_from(sealed.event)?],
            )
            .await?;
        tx.commit().await?;
        for row in &closed {
            assert!(row.try_get::<_, bool>(0)?);
            assert_eq!(row.try_get::<_, String>(1)?, "3");
        }
        let kinds: Vec<String> = kinds
            .iter()
            .map(|r| r.try_get(0))
            .collect::<Result<_, _>>()?;
        assert_eq!(kinds, ["Item.close", "Item.close"]);
        db.drop().await
    })
}

#[test]
fn an_id_of_another_type_is_the_generic_conflict() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let item = Id(add(&executor, &mut client, "A", 0).await?);
        let batch = executor
            .execute::<app::BatchFill>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &app::BatchFillInput {
                    note: "one".into(),
                    items: vec![item],
                    qty: QtyDelta::new(1)?,
                },
            )
            .await?
            .created
            .ok_or("no batch")?;
        // A Batch where an Item is expected, as a target and as `self`.
        let as_target = executor
            .execute::<app::BatchFill>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &app::BatchFillInput {
                    note: "wrong".into(),
                    items: vec![Id(batch)],
                    qty: QtyDelta::new(1)?,
                },
            )
            .await;
        assert!(
            matches!(as_target, Err(ExecError::Conflict)),
            "{as_target:?}"
        );
        let as_self = executor
            .execute::<app::ItemClose>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(batch),
                &app::ItemCloseInput {},
            )
            .await;
        assert!(matches!(as_self, Err(ExecError::NotFound)), "{as_self:?}");
        db.drop().await
    })
}

#[test]
fn check_only_decides() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let item = add(&executor, &mut client, "A", 0).await?;
        let before = footprint(&mut client).await?;
        let refused = executor
            .execute::<app::ItemPeek>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(item),
                &app::ItemPeekInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::CheckWrote)), "{refused:?}");
        assert_eq!(footprint(&mut client).await?, before);
        db.drop().await
    })
}

#[test]
fn a_repeated_id_in_a_list_is_an_input_error() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let a = Id(add(&executor, &mut client, "A", 0).await?);
        let input = app::BatchFillInput {
            note: "twice".into(),
            items: vec![a, a],
            qty: QtyDelta::new(1)?,
        };
        let refused = executor
            .execute::<app::BatchFill>(&mut client, ROOT_A, keeper(), None, &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Input(_))), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn paths_reaching_more_than_the_read_ceiling_are_refused() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let item = Id(add(&executor, &mut client, "A", 0).await?);
        let input = app::BatchFillInput {
            note: "big".into(),
            items: vec![item],
            qty: QtyDelta::new(1)?,
        };
        let batch = executor
            .execute::<app::BatchFill>(&mut client, ROOT_A, keeper(), None, &input)
            .await?
            .created
            .ok_or("no batch")?;
        // MAX_READS more items, linked straight in storage.
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "WITH items AS (
               INSERT INTO aprumo.objects (root, id, type, attrs)
               SELECT $1::text::uuid, gen_random_uuid(), 'Item',
                      jsonb_build_object('code', 'B-' || n, 'stock', '0', 'closed', false)
               FROM generate_series(1, $3::int) n
               RETURNING id)
             INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             SELECT $1::text::uuid, gen_random_uuid(), 'Contains', $2::text::uuid, id FROM items",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(batch),
                &i32::try_from(MAX_READS)?,
            ],
        )
        .await?;
        tx.commit().await?;
        let refused = executor
            .execute::<app::BatchSeal>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(batch),
                &app::BatchSealInput {},
            )
            .await;
        assert!(
            matches!(refused, Err(ExecError::TooManyReads)),
            "{refused:?}"
        );
        db.drop().await
    })
}

#[test]
fn a_path_that_changes_before_the_locks_is_the_generic_conflict() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let a = add(&executor, &mut client, "A", 0).await?;
        let b = add(&executor, &mut client, "B", 0).await?;
        let input = app::BatchFillInput {
            note: "two".into(),
            items: vec![Id(a), Id(b)],
            qty: QtyDelta::new(1)?,
        };
        let batch = executor
            .execute::<app::BatchFill>(&mut client, ROOT_A, keeper(), None, &input)
            .await?
            .created
            .ok_or("no batch")?;

        // Hold item A, so `seal` stops after resolving `self.links(Contains)`
        // and while locking; meanwhile the Link to B goes away.
        let watcher = db.connect_as(Role::Admin).await?;
        let mut holder = db.connect_as(Role::App).await?;
        let hold = begin_root(&mut holder, ROOT_A).await?;
        hold.execute(
            "SELECT 1 FROM aprumo.objects WHERE id = $1::text::uuid FOR UPDATE",
            &[&common::uuid(a)],
        )
        .await?;
        let sealing = executor.execute::<app::BatchSeal>(
            &mut client,
            ROOT_A,
            keeper(),
            Some(batch),
            &app::BatchSealInput {},
        );
        let change = async {
            for _ in 0..500 {
                let row = watcher
                    .query_one(
                        "SELECT count(*) FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'",
                        &[],
                    )
                    .await?;
                if row.try_get::<_, i64>(0)? >= 1 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            hold.execute(
                "DELETE FROM aprumo.links WHERE type = 'Contains' AND to_id = $1::text::uuid",
                &[&common::uuid(b)],
            )
            .await?;
            hold.commit().await?;
            TestResult::Ok(())
        };
        let (sealed, changed) = tokio::join!(sealing, change);
        changed?;
        assert!(matches!(sealed, Err(ExecError::Conflict)), "{sealed:?}");
        db.drop().await
    })
}

/// A hand-written Operation reusing `item.close`'s declarations, whose
/// `apply` records effects those declarations do not allow.
macro_rules! forged {
    ($name:ident, $apply:expr) => {
        struct $name;
        impl aprumo::run::Operation for $name {
            type Input = app::ItemCloseInput;
            const RUN: aprumo::run::Runnable = aprumo::run::Runnable {
                apply: $apply,
                ..<app::ItemClose as aprumo::run::Operation>::RUN
            };
        }
    };
}

forged!(SetsUndeclared, |cx| cx.recorder.push(Effect::Set {
    attr: "bogus",
    value: Value::Bool(true),
    source: aprumo::provenance::Source::derived(),
}));
forged!(SetsWrongType, |cx| cx.recorder.push(Effect::Set {
    attr: "closed",
    value: Value::Text("yes".into()),
    source: aprumo::provenance::Source::derived(),
}));
forged!(WritesAnother, |cx| {
    if let Ok(one) = QtyDelta::new(1) {
        cx.recorder.push(Effect::Action {
            object: cx.this.id ^ 1,
            action: "restock",
            delta: Delta::Qty(one),
            source: aprumo::provenance::Source::derived(),
        });
    }
});

#[test]
fn effects_the_declarations_do_not_allow_are_refused() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let item = add(&executor, &mut client, "A", 0).await?;
        let before = footprint(&mut client).await?;
        let input = app::ItemCloseInput {};
        let results = [
            executor
                .execute::<SetsUndeclared>(&mut client, ROOT_A, keeper(), Some(item), &input)
                .await,
            executor
                .execute::<SetsWrongType>(&mut client, ROOT_A, keeper(), Some(item), &input)
                .await,
            executor
                .execute::<WritesAnother>(&mut client, ROOT_A, keeper(), Some(item), &input)
                .await,
        ];
        for result in results {
            assert!(
                matches!(result, Err(ExecError::UndeclaredEffect)),
                "{result:?}"
            );
        }
        assert_eq!(footprint(&mut client).await?, before);
        db.drop().await
    })
}

#[test]
fn an_invariant_of_an_unread_self_is_the_generic_conflict() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let item = add(&executor, &mut client, "A", 0).await?;
        // `drain` does not read its `self`: the broken invariant is not
        // named to the actor.
        let refused = executor
            .execute::<app::ItemDrain>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(item),
                &app::ItemDrainInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        db.drop().await
    })
}

fn once(key: &str, body: u8) -> Once<'_> {
    Once {
        key,
        body_hash: [body; 32],
    }
}

#[test]
fn a_call_with_a_known_key_answers_the_same_without_running_again() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let input = app::ItemAddInput {
            code: "A".into(),
            stock: Qty(1),
        };
        let first = executor
            .execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &input,
                once("k-1", 1),
            )
            .await?;
        let after_first = footprint(&mut client).await?;
        // A retry (the answer was lost after the commit): same answer, no
        // second Item, no new Event.
        let again = executor
            .execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &input,
                once("k-1", 1),
            )
            .await?;
        assert_eq!(again, first);
        assert_eq!(footprint(&mut client).await?, after_first);
        // The same key with another body is refused.
        let other_body = executor
            .execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &input,
                once("k-1", 2),
            )
            .await;
        assert!(
            matches!(other_body, Err(ExecError::IdempotencyMismatch)),
            "{other_body:?}"
        );
        // Keys out of format are refused.
        let long = "k".repeat(256);
        for key in ["", long.as_str(), "tab\tkey", "é"] {
            let bad = executor
                .execute_once::<app::ItemAdd>(
                    &mut client,
                    ROOT_A,
                    keeper(),
                    None,
                    &input,
                    once(key, 1),
                )
                .await;
            assert!(
                matches!(bad, Err(ExecError::BadIdempotencyKey)),
                "{key:?}: {bad:?}"
            );
        }
        db.drop().await
    })
}

#[test]
fn a_failed_call_is_not_remembered() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let bad = app::ItemAddInput {
            code: "A".into(),
            stock: Qty(-1),
        };
        let refused = executor
            .execute_once::<app::ItemAdd>(&mut client, ROOT_A, keeper(), None, &bad, once("k-2", 1))
            .await;
        assert!(
            matches!(refused, Err(ExecError::InvariantViolated { .. })),
            "{refused:?}"
        );
        // The same key runs again (nothing was kept), now with a valid body.
        let good = app::ItemAddInput {
            code: "A".into(),
            stock: Qty(0),
        };
        executor
            .execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &good,
                once("k-2", 3),
            )
            .await?;
        db.drop().await
    })
}

#[test]
fn concurrent_calls_with_one_key_run_once() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let mut other = db.connect_as(Role::App).await?;
        let input = app::ItemAddInput {
            code: "A".into(),
            stock: Qty(1),
        };
        let (a, b) = tokio::join!(
            executor.execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &input,
                once("k-3", 1)
            ),
            executor.execute_once::<app::ItemAdd>(
                &mut other,
                ROOT_A,
                keeper(),
                None,
                &input,
                once("k-3", 1)
            ),
        );
        let (a, b) = (a?, b?);
        assert_eq!(a, b);
        let items = count(&mut client, ROOT_A, "objects").await?;
        // The roles and the keeper's principal, plus one Item.
        let tx = begin_root(&mut client, ROOT_A).await?;
        let added: i64 = tx
            .query_one(
                "SELECT count(*) FROM aprumo.objects WHERE type = 'Item'",
                &[],
            )
            .await?
            .try_get(0)?;
        tx.commit().await?;
        assert_eq!(added, 1, "{items} objects");
        db.drop().await
    })
}

#[test]
fn keys_of_another_actor_do_not_collide() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let other = Principal {
            kind: PrincipalKind::Person,
            id: 0x201,
        };
        executor
            .give_role(
                &mut client,
                ROOT_A,
                Caller {
                    step_up_at: Some(std::time::SystemTime::now()),
                    ..keeper()
                },
                "keeper",
                other,
            )
            .await?;
        let input = |code: &str| app::ItemAddInput {
            code: code.into(),
            stock: Qty(0),
        };
        let mine = executor
            .execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &input("A"),
                once("k-4", 1),
            )
            .await?;
        let theirs = executor
            .execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                Caller {
                    root: ROOT_A,
                    actor: Actor {
                        principal: other,
                        on_behalf_of: None,
                    },
                    step_up_at: None,
                },
                None,
                &input("B"),
                once("k-4", 1),
            )
            .await?;
        assert_ne!(mine.created, theirs.created);
        db.drop().await
    })
}

#[test]
fn only_the_shredder_sweeps_expired_keys() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let input = app::ItemAddInput {
            code: "A".into(),
            stock: Qty(0),
        };
        executor
            .execute_once::<app::ItemAdd>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &input,
                once("new", 1),
            )
            .await?;
        // A key from more than a window ago.
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.idempotency (root, actor_kind, actor, on_behalf_of, operation, key, body_hash, at)
             VALUES ($1::text::uuid, 'person', $2::text::uuid, '', 'item.add', 'old', $3,
                     now() - interval '25 hours')",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(KEEPER.id), &vec![1u8; 32]],
        )
        .await?;
        tx.commit().await?;
        // The app cannot delete keys.
        let tx = begin_root(&mut client, ROOT_A).await?;
        let refused = tx.execute("DELETE FROM aprumo.idempotency", &[]).await;
        assert!(refused.is_err(), "the app deleted idempotency keys");
        drop(tx);
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let swept = aprumo_postgres::executor::sweep_idempotency(&mut shredder, ROOT_A).await?;
        assert_eq!(swept, 1);
        db.drop().await
    })
}

#[test]
fn the_same_key_on_another_self_is_refused() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let x = add(&executor, &mut client, "X", 0).await?;
        let y = add(&executor, &mut client, "Y", 0).await?;
        let close = app::ItemCloseInput {};
        executor
            .execute_once::<app::ItemClose>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(x),
                &close,
                once("k-5", 1),
            )
            .await?;
        let other = executor
            .execute_once::<app::ItemClose>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(y),
                &close,
                once("k-5", 1),
            )
            .await;
        assert!(
            matches!(other, Err(ExecError::IdempotencyMismatch)),
            "{other:?}"
        );
        db.drop().await
    })
}

#[test]
fn an_agent_cannot_reach_through_an_operation_closed_to_agents() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // `catalog!` refuses `agents: allow` over `agents: never` (plan 0.4):
        // a catalog written by hand opens `batch.seal`, and the base forbid
        // of the nested `item.close` still holds (the second barrier).
        let mut catalog = app::catalog();
        for op in &mut catalog.operations {
            if op.name == "batch.seal" {
                op.agents = aprumo::catalog::Agents::Allow;
            }
        }
        let (executor, mut client) = stock_root_with(&db, catalog).await?;
        let item = Id(add(&executor, &mut client, "A", 0).await?);
        let batch = executor
            .execute::<app::BatchFill>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &app::BatchFillInput {
                    note: "one".into(),
                    items: vec![item],
                    qty: QtyDelta::new(1)?,
                },
            )
            .await?
            .created
            .ok_or("no batch")?;
        let stepped = Caller {
            step_up_at: Some(std::time::SystemTime::now()),
            ..keeper()
        };
        let (_, agent) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped,
                Identity {
                    iss: ISSUER,
                    sub: "agent",
                },
                aprumo_postgres::executor::IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                stepped,
                agent,
                &["stock"],
                std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
            )
            .await?;
        // `seal` allows agents; the `item.close` it writes through does not:
        // checked as the agent, the nested Operation hits the base forbid.
        let for_keeper = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(aprumo::principal::Delegator::Person(KEEPER.id)),
            },
            step_up_at: None,
        };
        let refused = executor
            .execute::<app::BatchSeal>(
                &mut client,
                ROOT_A,
                for_keeper,
                Some(batch),
                &app::BatchSealInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        // The keeper, in person, may.
        executor
            .execute::<app::BatchSeal>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(batch),
                &app::BatchSealInput {},
            )
            .await?;
        db.drop().await
    })
}

#[test]
fn an_access_attribute_given_at_creation_needs_the_groups_it_unlocks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
        let mut client = db.connect_as(Role::App).await?;
        // `open` unlocks `gate.pass` (group `passing`).
        executor
            .create_root(
                &mut client,
                ROOT_A,
                r#"permit(principal, action == Aprumo::Action::"gate.pass", resource) when { resource.open };"#,
                KEEPER,
                "warden",
                Identity {
                    iss: ISSUER,
                    sub: "keeper",
                },
            )
            .await?;
        let clerk = Principal {
            kind: PrincipalKind::Person,
            id: 0x201,
        };
        let stepped = Caller {
            step_up_at: Some(std::time::SystemTime::now()),
            ..keeper()
        };
        executor
            .give_role(&mut client, ROOT_A, stepped, "keeper", clerk)
            .await?;
        let as_clerk = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: clerk,
                on_behalf_of: None,
            },
            step_up_at: None,
        };
        // The clerk lacks `passing`: creating a Gate with `open` from the
        // input would give it away, true or false.
        for open in [true, false] {
            let input = app::GateBuildInput {
                name: "g".into(),
                open,
            };
            let refused = executor
                .execute::<app::GateBuild>(&mut client, ROOT_A, as_clerk, None, &input)
                .await;
            assert!(
                matches!(refused, Err(ExecError::Denied)),
                "{open}: {refused:?}"
            );
        }
        // The warden holds it.
        let input = app::GateBuildInput {
            name: "g".into(),
            open: true,
        };
        executor
            .execute::<app::GateBuild>(&mut client, ROOT_A, keeper(), None, &input)
            .await?;
        db.drop().await
    })
}

/// An agent acting for the keeper, with `stock` delegated (an identity of
/// its own, added by the keeper stepped up).
/// A `System` principal of the root holding role `keeper`, as a caller.
async fn system_keeper(executor: &Executor, client: &mut Client) -> Result<Caller, Box<dyn Error>> {
    let system = Principal {
        kind: PrincipalKind::System,
        id: 0x5_0001,
    };
    let tx = begin_root(client, ROOT_A).await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"system\"}')",
        &[&common::uuid(ROOT_A.raw()), &common::uuid(system.id)],
    )
    .await?;
    tx.commit().await?;
    let stepped = Caller {
        step_up_at: Some(std::time::SystemTime::now()),
        ..keeper()
    };
    executor
        .give_role(client, ROOT_A, stepped, "keeper", system)
        .await?;
    Ok(Caller {
        root: ROOT_A,
        actor: Actor {
            principal: system,
            on_behalf_of: None,
        },
        step_up_at: None,
    })
}

async fn keepers_agent(executor: &Executor, client: &mut Client) -> Result<Caller, Box<dyn Error>> {
    let stepped = Caller {
        step_up_at: Some(std::time::SystemTime::now()),
        ..keeper()
    };
    let (_, agent) = executor
        .add_identity(
            client,
            ROOT_A,
            stepped,
            Identity {
                iss: ISSUER,
                sub: "keepers-agent",
            },
            aprumo_postgres::executor::IdentityOf::New(PrincipalKind::Agent),
        )
        .await?;
    executor
        .delegate(
            client,
            ROOT_A,
            stepped,
            agent,
            &["stock"],
            std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
        )
        .await?;
    Ok(Caller {
        root: ROOT_A,
        actor: Actor {
            principal: agent,
            on_behalf_of: Some(aprumo::principal::Delegator::Person(KEEPER.id)),
        },
        step_up_at: None,
    })
}

// Refs: plan 0.4 (C2a2), RV3-16, S-N1.
#[test]
fn an_agent_does_not_execute_an_agents_confirm_operation() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let item = add(&executor, &mut client, "A", 0).await?;
        let agent = keepers_agent(&executor, &mut client).await?;
        // Refused before any Object (`Denied`, not the `NotFound` a base
        // forbid on `self` would give): `execute` is no confirmation.
        let refused = executor
            .execute::<app::ItemShelve>(
                &mut client,
                ROOT_A,
                agent,
                Some(item),
                &app::ItemShelveInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        // The keeper, in person, may.
        executor
            .execute::<app::ItemShelve>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(item),
                &app::ItemShelveInput {},
            )
            .await?;
        db.drop().await
    })
}

// Refs: plan 0.4 (C2a2), S-N1, U-I6: nested Operations run under the entry
// of the outer one, with its base set.
#[test]
fn an_agent_cannot_reach_through_an_agents_confirm_operation_by_execute() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // `catalog!` refuses `agents: allow` over `agents: confirm`: a
        // catalog written by hand opens `batch.clear`; the base forbid of
        // the nested `item.retire` (an execute's base set) still holds.
        let mut catalog = app::catalog();
        for op in &mut catalog.operations {
            if op.name == "batch.clear" {
                op.agents = aprumo::catalog::Agents::Allow;
            }
        }
        let (executor, mut client) = stock_root_with(&db, catalog).await?;
        let item = Id(add(&executor, &mut client, "A", 0).await?);
        let batch = executor
            .execute::<app::BatchFill>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &app::BatchFillInput {
                    note: "one".into(),
                    items: vec![item],
                    qty: QtyDelta::new(1)?,
                },
            )
            .await?
            .created
            .ok_or("no batch")?;
        let agent = keepers_agent(&executor, &mut client).await?;
        let refused = executor
            .execute::<app::BatchClear>(
                &mut client,
                ROOT_A,
                agent,
                Some(batch),
                &app::BatchClearInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        // An agent acting for a role is the principal of the whole set.
        let stepped = Caller {
            step_up_at: Some(std::time::SystemTime::now()),
            ..keeper()
        };
        executor
            .give_role(
                &mut client,
                ROOT_A,
                stepped,
                "keeper",
                agent.actor.principal,
            )
            .await?;
        let for_role = Caller {
            actor: Actor {
                principal: agent.actor.principal,
                on_behalf_of: Some(aprumo::principal::Delegator::Role(
                    aprumo_postgres::roles::role_id("keeper"),
                )),
            },
            ..agent
        };
        let refused = executor
            .execute::<app::BatchClear>(
                &mut client,
                ROOT_A,
                for_role,
                Some(batch),
                &app::BatchClearInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        executor
            .execute::<app::BatchClear>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(batch),
                &app::BatchClearInput {},
            )
            .await?;
        db.drop().await
    })
}

/// `gate.shut` as written by hand, without its `writes_access`: what
/// `define_operation!` would not compile.
struct ShutsUndeclared;
impl aprumo::run::Operation for ShutsUndeclared {
    type Input = app::GateShutInput;
    const RUN: aprumo::run::Runnable = aprumo::run::Runnable {
        meta: aprumo::decl::OperationMeta {
            writes_access: &[],
            agent_structural: None,
            structural: None,
            ..<app::GateShut as aprumo::run::Operation>::RUN.meta
        },
        ..<app::GateShut as aprumo::run::Operation>::RUN
    };
}

/// `gate.build` as written by hand, without its `writes_access`: it gives
/// `open` from the input.
struct BuildsUndeclared;
impl aprumo::run::Operation for BuildsUndeclared {
    type Input = app::GateBuildInput;
    const RUN: aprumo::run::Runnable = aprumo::run::Runnable {
        meta: aprumo::decl::OperationMeta {
            writes_access: &[],
            agent_structural: None,
            structural: None,
            ..<app::GateBuild as aprumo::run::Operation>::RUN.meta
        },
        ..<app::GateBuild as aprumo::run::Operation>::RUN
    };
}

/// A new gate, open.
async fn open_gate(executor: &Executor, client: &mut Client) -> Result<u128, Box<dyn Error>> {
    let built = executor
        .execute::<app::GateBuild>(
            client,
            ROOT_A,
            keeper(),
            None,
            &app::GateBuildInput {
                name: "north".into(),
                open: true,
            },
        )
        .await?;
    Ok(built.created.ok_or("no gate")?)
}

// Refs: plan 0.4 (C2a2), RV4-1: the second barrier, for a hand-written
// `Runnable`. A `system` handler's call dies `call_structural` before
// running (tests/worker.rs).
#[test]
fn an_access_write_writes_access_does_not_cover_is_refused_for_every_caller() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = stock_root(&db).await?;
        let gate = open_gate(&executor, &mut client).await?;
        let agent = keepers_agent(&executor, &mut client).await?;
        let system = system_keeper(&executor, &mut client).await?;
        let before = footprint(&mut client).await?;
        // The agent was already refused by the older rule (no agent writes
        // `access`): here only the keeper and `System` prove the new guard.
        // Every call is made, then every answer checked: each one, alone,
        // proves the guard.
        let mut answers = Vec::new();
        for (kind, who) in [("keeper", keeper()), ("system", system), ("agent", agent)] {
            let refused = executor
                .execute::<ShutsUndeclared>(
                    &mut client,
                    ROOT_A,
                    who,
                    Some(gate),
                    &app::GateShutInput {},
                )
                .await;
            answers.push((kind, refused.map(|_| ())));
        }
        let let_through = answers
            .iter()
            .filter(|a| !matches!(a.1, Err(ExecError::Denied)))
            .count();
        assert_eq!(let_through, 0, "{answers:?}");
        // Nor at creation, from the input.
        let built = executor
            .execute::<BuildsUndeclared>(
                &mut client,
                ROOT_A,
                keeper(),
                None,
                &app::GateBuildInput {
                    name: "south".into(),
                    open: true,
                },
            )
            .await;
        assert!(matches!(built, Err(ExecError::Denied)), "{built:?}");
        assert_eq!(footprint(&mut client).await?, before);
        // The declared one, by `System`: written.
        executor
            .execute::<app::GateShut>(
                &mut client,
                ROOT_A,
                system,
                Some(gate),
                &app::GateShutInput {},
            )
            .await?;
        // The declared one, in person: written.
        executor
            .execute::<app::GateShut>(
                &mut client,
                ROOT_A,
                keeper(),
                Some(gate),
                &app::GateShutInput {},
            )
            .await?;
        // An agent never writes an `access` attribute in 0.4, declared or not.
        let by_agent = executor
            .execute::<app::GateShut>(
                &mut client,
                ROOT_A,
                agent,
                Some(gate),
                &app::GateShutInput {},
            )
            .await;
        assert!(matches!(by_agent, Err(ExecError::Denied)), "{by_agent:?}");
        db.drop().await
    })
}

/// `Item` as edited by hand: `closed` is an `access` attribute.
const ITEM_ACCESS_ATTRS: [aprumo::decl::AttrMeta; 3] = {
    let attrs = <app::Item as aprumo::decl::Type>::META.attrs;
    [
        attrs[0],
        attrs[1],
        aprumo::decl::AttrMeta {
            access: true,
            ..attrs[2]
        },
    ]
};
const ITEM_ACCESS: aprumo::decl::TypeMeta = aprumo::decl::TypeMeta {
    attrs: &ITEM_ACCESS_ATTRS,
    ..<app::Item as aprumo::decl::Type>::META
};

/// `item.close` written by hand: on the edited `Item`, it claims
/// `writes_access: [closed]`, which the catalog's `item.close` does not.
const CLOSE_CLAIMING: aprumo::run::Runnable = aprumo::run::Runnable {
    meta: aprumo::decl::OperationMeta {
        writes_access: &["closed"],
        ..<app::ItemClose as aprumo::run::Operation>::RUN.meta
    },
    self_type: &ITEM_ACCESS,
    ..<app::ItemClose as aprumo::run::Operation>::RUN
};

/// `batch.seal` written by hand: it writes through [`CLOSE_CLAIMING`].
fn seal_through_claiming(cx: &aprumo::run::ApplyContext<'_>) {
    for item in cx.targets.iter().flatten() {
        cx.recorder.push(Effect::Nested {
            object: item.id,
            run: &CLOSE_CLAIMING,
            input: aprumo::run::InputValues::new(),
        });
    }
}

// Refs: plan 0.4 (C2a2), D-0240: a nested Operation covers only the
// `access` writes its catalog entry declares, whatever the `Runnable` it
// arrives as claims.
#[test]
fn a_nested_operation_covers_only_what_its_catalog_entry_declares() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let types: Vec<aprumo::decl::TypeMeta> = app::DECLARATIONS
            .types
            .iter()
            .map(|t| if t.name == "Item" { ITEM_ACCESS } else { *t })
            .collect();
        let declarations = aprumo::decl::Declarations {
            types: Box::leak(types.into_boxed_slice()),
            ..app::DECLARATIONS
        };
        let mut catalog = app::catalog();
        for ty in &mut catalog.types {
            if ty.name == "Item" {
                ty.access.push(aprumo::catalog::Attr {
                    name: "closed",
                    ty: aprumo::catalog::AttrType::Bool,
                });
            }
        }
        let (executor, mut client) = stock_root_on(&db, declarations, catalog).await?;
        // Seeded: the app's own Operations run on the unedited `Item`.
        let (batch, item) = (aprumo_postgres::new_id()?, aprumo_postgres::new_id()?);
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs) VALUES
               ($1::text::uuid, $2::text::uuid, 'Batch', '{\"note\": \"n\"}'),
               ($1::text::uuid, $3::text::uuid, 'Item',
                '{\"code\": \"A\", \"stock\": \"0\", \"closed\": false}')",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(batch),
                &common::uuid(item),
            ],
        )
        .await?;
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, gen_random_uuid(), 'Contains', $2::text::uuid, $3::text::uuid)",
            &[
                &common::uuid(ROOT_A.raw()),
                &common::uuid(batch),
                &common::uuid(item),
            ],
        )
        .await?;
        tx.commit().await?;
        let seal: &'static aprumo::run::Runnable = Box::leak(Box::new(aprumo::run::Runnable {
            apply: seal_through_claiming,
            ..<app::BatchSeal as aprumo::run::Operation>::RUN
        }));
        let before = footprint(&mut client).await?;
        let call = aprumo_postgres::executor::Call {
            root: ROOT_A,
            caller: keeper(),
            this: Some(batch),
            run: seal,
            input: aprumo::run::InputValues::new(),
            once: None,
        };
        let refused = executor.execute_call(&mut client, call).await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        assert_eq!(footprint(&mut client).await?, before);
        db.drop().await
    })
}

// Refs: plan 0.4 (C2a2). A control, not S-M6: in `Direct`, `callable`
// already refuses any `agents: confirm` to an agent, so this does not prove
// the `writes_access` refusal. S-M6 proper (the same catalog, by
// `Proposal` and `Confirmed`) blocks `propose` in C2a3 (D-0236).
#[test]
fn control_a_hand_written_confirm_that_writes_access_is_refused_in_direct() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut catalog = app::catalog();
        for op in &mut catalog.operations {
            if op.name == "gate.shut" {
                op.agents = aprumo::catalog::Agents::Confirm;
            }
        }
        let (executor, mut client) = stock_root_with(&db, catalog).await?;
        let gate = open_gate(&executor, &mut client).await?;
        let agent = keepers_agent(&executor, &mut client).await?;
        let refused = executor
            .execute::<app::GateShut>(
                &mut client,
                ROOT_A,
                agent,
                Some(gate),
                &app::GateShutInput {},
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        db.drop().await
    })
}
