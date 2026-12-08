//! The executor on Postgres 17, with a small stock app: creation, the write
//! ceiling and Operations written through another.

mod common;

use std::error::Error;

use aprumo::id::RootId;
use aprumo::money::{Qty, QtyDelta};
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, MAX_WRITES};
use common::{ROOT_A, Role, TestDb, TestResult, run};
use tokio_postgres::Client;

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Item {
        attrs: { code: Text unique(lookup), stock: Qty, closed: Bool init false },
        invariants: [stock >= 0],
        actions: { restock: stock += Qty+ },
        permissions: { read: stock, reference: stock, create: stock, restock: stock },
        ops: [add, close],
    }}
    define_type! { Batch {
        attrs: { note: Text },
        permissions: { read: stock, create: stock },
        ops: [fill, seal],
    }}
    define_link! { Contains: Batch -> Item, ref }

    define_operation! { add on Item, group: stock, creates: true,
        input: { code: Text max 20, stock: Qty },
    }
    define_operation! { close on Item, group: stock,
        apply: |item, _input| item.set("closed", true),
    }
    define_operation! { fill on Batch, group: stock, creates: true,
        input: { note: Text max 100, items: [Id] max 600, qty: Qty+ },
        uses: { items: input.items[] in root.Item max 600 => item.restock + link(Contains) },
        apply: |_batch, input, items| {
            for item in items.iter() {
                item.restock(input.qty);
                item.link_contains();
            }
        },
    }
    define_operation! { seal on Batch, group: stock,
        uses: { items: self.links(Contains).to => read + item.close },
        apply: |_batch, _input, items| {
            for item in items.iter() {
                item.close(ItemCloseInput {});
            }
        },
    }
    define_role! { keeper: [stock] }

    catalog! {
        types: [Item, Batch],
        links: [Contains],
        operations: [item.add, item.close, batch.fill, batch.seal],
        roles: [keeper],
    }
}

const KEEPER: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x200,
};

fn keeper() -> Caller {
    Caller {
        actor: Actor {
            principal: KEEPER,
            on_behalf_of: None,
        },
        step_up_at: None,
    }
}

async fn stock_root(db: &TestDb) -> Result<(Executor, Client), Box<dyn Error>> {
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(&mut client, ROOT_A, "", KEEPER, "keeper")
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
        assert!(matches!(as_self, Err(ExecError::Conflict)), "{as_self:?}");
        db.drop().await
    })
}
