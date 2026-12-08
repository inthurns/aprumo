//! The Event chain in Postgres (design §1.4, B4): append, verify, erase.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use aprumo::event::{ChainError, ChainHash, Draft, DraftField, Origin, SigningKey, seal};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo_postgres::{Error, chain};
use common::{ROOT_A, ROOT_B, Role, TestDb, TestResult, run, sqlstate, uuid};
use tokio_postgres::Client;

const INSUFFICIENT_PRIVILEGE: &str = "42501";
/// Size of the chain whose verification time the plan asks to measure.
const LARGE_CHAIN: u64 = 100_000;
/// Events inserted per transaction when building the large chain (each
/// transaction must stay under the 5 s limit).
const LARGE_CHAIN_BATCH: usize = 5_000;

fn signer() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn draft(n: u64) -> Draft {
    let person = Principal {
        kind: PrincipalKind::Person,
        id: u128::from(n),
    };
    let outsider = Principal {
        kind: PrincipalKind::External,
        id: u128::from(n),
    };
    Draft {
        kind: "account.opened".into(),
        actor: Actor {
            principal: Principal {
                kind: PrincipalKind::Agent,
                id: u128::from(n),
            },
            on_behalf_of: Some(Delegator::Person(u128::from(n) + 1_000)),
        },
        origin: Origin::ByAgent,
        cause: None,
        fields: BTreeMap::from([
            (
                "number".to_string(),
                DraftField {
                    value: format!("{n:08}").into_bytes(),
                    authors: BTreeSet::from([person]),
                },
            ),
            (
                "holder".to_string(),
                DraftField {
                    value: b"Ana".to_vec(),
                    authors: BTreeSet::from([person, outsider]),
                },
            ),
        ]),
    }
}

async fn create_root(app: &mut Client, root: RootId) -> TestResult {
    let tx = aprumo_postgres::begin_root(app, root).await?;
    tx.execute(
        "INSERT INTO aprumo.roots (id, policies) VALUES ($1::text::uuid, '')",
        &[&uuid(root.raw())],
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn append(app: &mut Client, root: RootId, n: u64) -> TestResult {
    let tx = aprumo_postgres::begin_root(app, root).await?;
    chain::append(&tx, root, draft(n)).await?;
    tx.commit().await?;
    Ok(())
}

/// A database with roots A and B, and three Events in A.
async fn three_events() -> Result<(TestDb, Client), Box<dyn std::error::Error>> {
    let db = TestDb::fresh().await?;
    let mut app = db.connect_as(Role::App).await?;
    create_root(&mut app, ROOT_A).await?;
    create_root(&mut app, ROOT_B).await?;
    for n in 1..=3 {
        append(&mut app, ROOT_A, n).await?;
    }
    Ok((db, app))
}

#[test]
fn appended_events_verify() -> TestResult {
    run(async {
        let (db, mut app) = three_events().await?;
        let trusted = [signer().verifying_key()];
        let head = chain::verify(&mut app, ROOT_A, &trusted).await?;
        assert_eq!(head.events, 3);

        // Each root has its own chain; B's is empty.
        let head = chain::verify(&mut app, ROOT_B, &trusted).await?;
        assert_eq!(head.events, 0);
        assert_eq!(head.hash, ChainHash::genesis(ROOT_B));
        db.drop().await
    })
}

#[test]
fn erasure_on_the_signed_list_keeps_the_chain_valid() -> TestResult {
    run(async {
        let (db, mut app) = three_events().await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let entry = chain::erase(&mut shredder, ROOT_A, 2, "holder", &signer()).await?;
        assert_eq!(entry.erasure.seq, 2);

        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let left = tx
            .query_one(
                "SELECT count(*) FROM aprumo.event_values WHERE seq = 2 AND field = 'holder'",
                &[],
            )
            .await?;
        assert_eq!(left.try_get::<_, i64>(0)?, 0, "value and salt are gone");
        tx.rollback().await?;

        let head = chain::verify(&mut app, ROOT_A, &[signer().verifying_key()]).await?;
        assert_eq!(head.events, 3);

        // The same list is refused when its signer is not trusted.
        let refused = chain::verify(&mut app, ROOT_A, &[]).await;
        assert!(matches!(
            refused,
            Err(Error::Chain(ChainError::InvalidErasure { seq: 2, .. }))
        ));
        db.drop().await
    })
}

#[test]
fn deleting_a_value_without_a_list_entry_is_refused() -> TestResult {
    run(async {
        let (db, _) = three_events().await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let tx = aprumo_postgres::begin_root(&mut shredder, ROOT_A).await?;
        let error = tx
            .execute(
                "DELETE FROM aprumo.event_values WHERE seq = 2 AND field = 'holder'",
                &[],
            )
            .await
            .err()
            .ok_or("value deleted without an erasure entry")?;
        assert!(matches!(Error::from(error), Error::ErasureNotListed));
        db.drop().await
    })
}

#[test]
fn value_removed_behind_the_base_is_reported_by_event_and_field() -> TestResult {
    run(async {
        let (db, mut app) = three_events().await?;
        // A privileged attacker switches the guards off and deletes a value.
        let admin = db.connect_as(Role::Admin).await?;
        admin
            .batch_execute(&format!(
                "BEGIN;
                 ALTER TABLE aprumo.event_values DISABLE TRIGGER USER;
                 DELETE FROM aprumo.event_values
                   WHERE root = '{}' AND seq = 2 AND field = 'number';
                 ALTER TABLE aprumo.event_values ENABLE TRIGGER USER;
                 COMMIT;",
                uuid(ROOT_A.raw())
            ))
            .await?;
        let result = chain::verify(&mut app, ROOT_A, &[signer().verifying_key()]).await;
        assert!(
            matches!(
                &result,
                Err(Error::Chain(ChainError::UnlistedErasure { seq: 2, field })) if field == "number"
            ),
            "{result:?}"
        );
        db.drop().await
    })
}

/// How `verify` must report a tampered row.
enum Expect {
    HashMismatch,
    UnsupportedFormat,
    Malformed,
}

#[test]
fn tampered_header_or_field_breaks_the_chain() -> TestResult {
    run(async {
        let root = uuid(ROOT_A.raw());
        let other = "'00000000-0000-0000-0000-0000000000ff'";
        let holder = "WHERE seq = 2 AND field = 'holder'";
        let tampering = [
            (
                "event_commitments",
                "UPDATE aprumo.event_commitments SET commitment = sha256(commitment)
                 WHERE seq = 2 AND field = 'number'"
                    .to_string(),
                Expect::HashMismatch,
            ),
            (
                "event_commitments",
                format!(
                    "UPDATE aprumo.event_commitments SET author_ids = ARRAY[{other}::uuid]
                     WHERE seq = 2 AND field = 'number'"
                ),
                Expect::HashMismatch,
            ),
            (
                "event_commitments",
                "UPDATE aprumo.event_commitments SET author_kinds = ARRAY['contact']
                 WHERE seq = 2 AND field = 'number'"
                    .to_string(),
                Expect::HashMismatch,
            ),
            (
                "event_commitments",
                format!(
                    "UPDATE aprumo.event_commitments
                     SET author_kinds = author_kinds[1:1], author_ids = author_ids[1:1] {holder}"
                ),
                Expect::HashMismatch,
            ),
            // Same set of authors, stored out of order or repeated: a set
            // would hide it, so reading refuses it.
            (
                "event_commitments",
                format!(
                    "UPDATE aprumo.event_commitments
                     SET author_kinds = ARRAY[author_kinds[2], author_kinds[1]],
                         author_ids = ARRAY[author_ids[2], author_ids[1]] {holder}"
                ),
                Expect::Malformed,
            ),
            (
                "event_commitments",
                format!(
                    "UPDATE aprumo.event_commitments
                     SET author_kinds = author_kinds || author_kinds[2],
                         author_ids = author_ids || author_ids[2] {holder}"
                ),
                Expect::Malformed,
            ),
            (
                "events",
                format!("UPDATE aprumo.events SET actor_id = {other} WHERE seq = 2"),
                Expect::HashMismatch,
            ),
            (
                "events",
                format!("UPDATE aprumo.events SET on_behalf_id = {other} WHERE seq = 2"),
                Expect::HashMismatch,
            ),
            (
                "events",
                "UPDATE aprumo.events SET on_behalf_kind = 'role' WHERE seq = 2".to_string(),
                Expect::HashMismatch,
            ),
            (
                "events",
                "UPDATE aprumo.events SET on_behalf_kind = NULL, on_behalf_id = NULL WHERE seq = 2"
                    .to_string(),
                Expect::HashMismatch,
            ),
            (
                "events",
                "UPDATE aprumo.events SET origin = 'direct' WHERE seq = 2".to_string(),
                Expect::HashMismatch,
            ),
            (
                "events",
                "UPDATE aprumo.events SET format_version = 2 WHERE seq = 2".to_string(),
                Expect::UnsupportedFormat,
            ),
        ];
        for (table, sql, expect) in tampering {
            let (db, mut app) = three_events().await?;
            let admin = db.connect_as(Role::Admin).await?;
            admin
                .batch_execute(&format!(
                    "BEGIN;
                     ALTER TABLE aprumo.{table} DISABLE TRIGGER USER;
                     {sql} AND root = '{root}';
                     ALTER TABLE aprumo.{table} ENABLE TRIGGER USER;
                     COMMIT;"
                ))
                .await?;
            let result = chain::verify(&mut app, ROOT_A, &[]).await;
            let caught = match expect {
                Expect::HashMismatch => matches!(
                    result,
                    Err(Error::Chain(ChainError::HashMismatch { seq: 2 }))
                ),
                Expect::UnsupportedFormat => matches!(
                    result,
                    Err(Error::Chain(ChainError::UnsupportedFormat {
                        seq: 2,
                        version: 2
                    }))
                ),
                Expect::Malformed => matches!(result, Err(Error::Malformed { seq: 2 })),
            };
            assert!(caught, "{sql}: {result:?}");
            db.drop().await?;
        }
        Ok(())
    })
}

#[test]
fn the_erasure_list_is_append_only_and_written_only_by_the_shredder() -> TestResult {
    run(async {
        let (db, mut app) = three_events().await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        chain::erase(&mut shredder, ROOT_A, 1, "holder", &signer()).await?;

        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let error = tx
            .execute(
                "INSERT INTO aprumo.erasures (root, seq, field, commitment, public_key, signature)
                 SELECT root, seq, field, commitment, public_key, signature FROM aprumo.erasures",
                &[],
            )
            .await
            .err()
            .ok_or("app wrote to the erasure list")?;
        assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE));
        drop(tx);

        for sql in [
            "UPDATE aprumo.erasures SET field = 'number'",
            "DELETE FROM aprumo.erasures",
        ] {
            let tx = aprumo_postgres::begin_root(&mut shredder, ROOT_A).await?;
            let error = tx.execute(sql, &[]).await.err().ok_or("list changed")?;
            assert_eq!(sqlstate(&error), Some(INSUFFICIENT_PRIVILEGE), "{sql}");
        }

        let mut admin = db.connect_as(Role::Admin).await?;
        for sql in [
            "UPDATE aprumo.erasures SET field = 'number'",
            "DELETE FROM aprumo.erasures",
            "TRUNCATE aprumo.erasures",
            "UPDATE aprumo.event_commitments SET field = 'x'",
            "DELETE FROM aprumo.event_commitments",
        ] {
            let tx = admin.transaction().await?;
            tx.execute(
                "SELECT set_config('app.root', $1, true)",
                &[&uuid(ROOT_A.raw())],
            )
            .await?;
            let error = tx
                .execute(sql, &[])
                .await
                .err()
                .ok_or("superuser changed it")?;
            assert!(
                matches!(Error::from(error), Error::AppendOnly { .. }),
                "{sql}"
            );
        }
        db.drop().await
    })
}

#[test]
fn concurrent_appends_keep_one_chain() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut first = db.connect_as(Role::App).await?;
        let second = db.connect_as(Role::App).await?;
        create_root(&mut first, ROOT_A).await?;

        let writer = |mut client: Client, offset: u64| async move {
            for n in 0..20 {
                append(&mut client, ROOT_A, offset + n).await?;
            }
            Ok::<Client, Box<dyn std::error::Error>>(client)
        };
        let (a, b) = tokio::join!(writer(first, 0), writer(second, 100));
        let mut app = a?;
        b?;

        let head = chain::verify(&mut app, ROOT_A, &[]).await?;
        assert_eq!(head.events, 40);
        db.drop().await
    })
}

/// Builds a chain of `LARGE_CHAIN` Events with bulk inserts (the same rows
/// `chain::append` writes) and measures `chain::verify` over it.
#[test]
fn verifies_a_chain_of_100k_events() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = db.connect_as(Role::App).await?;
        create_root(&mut app, ROOT_A).await?;
        let root = uuid(ROOT_A.raw());

        let mut prev = ChainHash::genesis(ROOT_A);
        let mut seq = 0u64;
        while seq < LARGE_CHAIN {
            let mut sealed = Vec::with_capacity(LARGE_CHAIN_BATCH);
            for _ in 0..LARGE_CHAIN_BATCH {
                seq += 1;
                let event = seal(draft(seq), ROOT_A, seq, &prev)?;
                prev = event.hash;
                sealed.push(event);
            }
            let mut columns: [Vec<String>; 5] = Default::default();
            let mut on_behalf: [Vec<Option<String>>; 2] = Default::default();
            let mut hashes = Vec::new();
            let mut fields = Vec::new();
            let mut field_seqs = Vec::new();
            let mut commitments = Vec::new();
            let mut authors: [Vec<String>; 2] = Default::default();
            let mut salts = Vec::new();
            let mut values = Vec::new();
            for event in &sealed {
                let header = &event.header;
                columns[0].push(header.seq.to_string());
                columns[1].push(header.kind.clone());
                columns[2].push(header.actor.principal.kind.as_str().to_string());
                columns[3].push(uuid(header.actor.principal.id));
                columns[4].push(header.origin.as_str().to_string());
                on_behalf[0].push(header.actor.on_behalf_of.map(|d| d.kind_str().to_string()));
                on_behalf[1].push(header.actor.on_behalf_of.map(|d| uuid(d.id())));
                hashes.push(event.hash.as_bytes().to_vec());
                for (field, entry) in &event.fields {
                    field_seqs.push(header.seq.to_string());
                    fields.push(field.clone());
                    commitments.push(entry.commitment.as_bytes().to_vec());
                    let kinds: Vec<&str> = entry.authors.iter().map(|a| a.kind.as_str()).collect();
                    let ids: Vec<String> = entry.authors.iter().map(|a| uuid(a.id)).collect();
                    authors[0].push(kinds.join(","));
                    authors[1].push(ids.join(","));
                }
                for value in &event.values {
                    salts.push(value.salt.as_bytes().to_vec());
                    values.push(value.value.clone());
                }
            }
            let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
            tx.execute(
                "INSERT INTO aprumo.events
                   (root, seq, format_version, kind, actor_kind, actor_id, on_behalf_kind,
                    on_behalf_id, origin, hash)
                 SELECT $1::text::uuid, s::bigint, 1, k, ak, ai::uuid, ok, oi::uuid, o, h
                 FROM unnest($2::text[], $3::text[], $4::text[], $5::text[], $6::text[],
                             $7::text[], $8::text[], $9::bytea[])
                   AS t(s, k, ak, ai, o, ok, oi, h)",
                &[
                    &root,
                    &columns[0],
                    &columns[1],
                    &columns[2],
                    &columns[3],
                    &columns[4],
                    &on_behalf[0],
                    &on_behalf[1],
                    &hashes,
                ],
            )
            .await?;
            tx.execute(
                "INSERT INTO aprumo.event_commitments
                   (root, seq, field, commitment, author_kinds, author_ids)
                 SELECT $1::text::uuid, s::bigint, f, c,
                        string_to_array(ak, ','), string_to_array(ai, ',')::uuid[]
                 FROM unnest($2::text[], $3::text[], $4::bytea[], $5::text[], $6::text[])
                   AS t(s, f, c, ak, ai)",
                &[
                    &root,
                    &field_seqs,
                    &fields,
                    &commitments,
                    &authors[0],
                    &authors[1],
                ],
            )
            .await?;
            tx.execute(
                "INSERT INTO aprumo.event_values (root, seq, field, salt, value)
                 SELECT $1::text::uuid, s::bigint, f, sa, v
                 FROM unnest($2::text[], $3::text[], $4::bytea[], $5::bytea[]) AS t(s, f, sa, v)",
                &[&root, &field_seqs, &fields, &salts, &values],
            )
            .await?;
            tx.commit().await?;
        }

        let started = Instant::now();
        let head = chain::verify(&mut app, ROOT_A, &[]).await?;
        let elapsed = started.elapsed();
        println!("verify of {LARGE_CHAIN} events: {elapsed:?}");
        assert_eq!(head.events, LARGE_CHAIN);
        assert_eq!(head.hash, prev);
        db.drop().await
    })
}

#[test]
fn an_erased_value_cannot_be_put_back() -> TestResult {
    run(async {
        let (db, mut app) = three_events().await?;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        chain::erase(&mut shredder, ROOT_A, 2, "holder", &signer()).await?;

        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let error = tx
            .execute(
                "INSERT INTO aprumo.event_values (root, seq, field, salt, value)
                 VALUES ($1::text::uuid, 2, 'holder', '\\x000102030405060708090a0b0c0d0e0f', 'forged')",
                &[&uuid(ROOT_A.raw())],
            )
            .await
            .err()
            .ok_or("an erased value was put back")?;
        assert!(
            matches!(Error::from(error), Error::ValueErased),
            "wrong error"
        );
        db.drop().await
    })
}

#[test]
fn appending_outside_read_committed_is_refused() -> TestResult {
    run(async {
        let (db, mut app) = three_events().await?;
        // Under REPEATABLE READ the snapshot predates the chain lock, so the
        // head read after the lock could be stale.
        let tx = app
            .build_transaction()
            .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
            .start()
            .await?;
        tx.execute(
            "SELECT set_config('app.root', $1, true)",
            &[&uuid(ROOT_A.raw())],
        )
        .await?;
        let result = chain::append(&tx, ROOT_A, draft(9)).await;
        assert!(
            matches!(result, Err(Error::UnsupportedIsolation)),
            "{result:?}"
        );
        db.drop().await
    })
}

#[test]
fn verify_holds_while_appends_and_erasures_run() -> TestResult {
    run(async {
        let (db, app) = three_events().await?;
        let mut writer = app;
        let mut shredder = db.connect_as(Role::Shredder).await?;
        let mut checker = db.connect_as(Role::App).await?;
        let trusted = [signer().verifying_key()];

        let appends = async {
            for n in 4..=40 {
                append(&mut writer, ROOT_A, n).await?;
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        };
        let erasures = async {
            for seq in 1..=30 {
                // Events not yet appended are skipped.
                match chain::erase(&mut shredder, ROOT_A, seq, "holder", &signer()).await {
                    Ok(_) | Err(Error::NoSuchField) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        };
        let checks = async {
            for _ in 0..10 {
                chain::verify(&mut checker, ROOT_A, &trusted).await?;
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        };
        let (a, e, c) = tokio::join!(appends, erasures, checks);
        a?;
        e?;
        c?;
        let head = chain::verify(&mut checker, ROOT_A, &trusted).await?;
        assert_eq!(head.events, 40);
        db.drop().await
    })
}

#[test]
fn tampered_cause_breaks_the_chain() -> TestResult {
    run(async {
        let root = uuid(ROOT_A.raw());
        // 1: Operation; 2: caused by 1; 3: Operation; 4: caused by 3.
        let setup = |db: TestDb| async move {
            let mut app = db.connect_as(Role::App).await?;
            create_root(&mut app, ROOT_A).await?;
            for (n, cause) in [(1, None), (2, Some(1)), (3, None), (4, Some(3))] {
                let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
                let mut event = draft(n);
                event.cause = cause;
                chain::append(&tx, ROOT_A, event).await?;
                tx.commit().await?;
            }
            assert_eq!(chain::verify(&mut app, ROOT_A, &[]).await?.events, 4);
            Ok::<(TestDb, Client), Box<dyn std::error::Error>>((db, app))
        };
        for sql in [
            "UPDATE aprumo.events SET cause_seq = NULL WHERE seq = 2",
            "UPDATE aprumo.events SET cause_seq = 3 WHERE seq = 4 AND false",
            "UPDATE aprumo.events SET cause_seq = 1 WHERE seq = 4",
        ] {
            let (db, mut app) = setup(TestDb::fresh().await?).await?;
            let admin = db.connect_as(Role::Admin).await?;
            admin
                .batch_execute(&format!(
                    "BEGIN;
                     ALTER TABLE aprumo.events DISABLE TRIGGER USER;
                     {sql} AND root = '{root}';
                     ALTER TABLE aprumo.events ENABLE TRIGGER USER;
                     COMMIT;"
                ))
                .await?;
            let result = chain::verify(&mut app, ROOT_A, &[]).await;
            if sql.ends_with("AND false") {
                assert!(result.is_ok(), "control case: {result:?}");
            } else {
                assert!(
                    matches!(result, Err(Error::Chain(ChainError::HashMismatch { .. }))),
                    "{sql}: {result:?}"
                );
            }
            db.drop().await?;
        }

        // The database refuses a cause that is not earlier in the chain.
        let (db, _) = setup(TestDb::fresh().await?).await?;
        let admin = db.connect_as(Role::Admin).await?;
        let refused = admin
            .batch_execute(&format!(
                "BEGIN;
                 ALTER TABLE aprumo.events DISABLE TRIGGER USER;
                 UPDATE aprumo.events SET cause_seq = 4 WHERE seq = 2 AND root = '{root}';
                 COMMIT;"
            ))
            .await;
        assert!(refused.is_err(), "a later cause was accepted");
        db.drop().await
    })
}

#[test]
fn events_appended_together_make_the_same_chain() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let mut app = db.connect_as(Role::App).await?;
        create_root(&mut app, ROOT_A).await?;
        append(&mut app, ROOT_A, 1).await?;
        // A batch after a single append, caused by it, with a null
        // on_behalf_of in between, then a single append again.
        let tx = aprumo_postgres::begin_root(&mut app, ROOT_A).await?;
        let mut batch: Vec<Draft> = (2..=5).map(draft).collect();
        for d in &mut batch {
            d.cause = Some(1);
        }
        batch[1].actor.on_behalf_of = None;
        let sealed = chain::append_all(&tx, ROOT_A, batch).await?;
        let seqs: Vec<u64> = sealed.iter().map(|s| s.header.seq).collect();
        assert_eq!(seqs, [2, 3, 4, 5]);
        assert!(chain::append_all(&tx, ROOT_A, Vec::new()).await?.is_empty());
        tx.commit().await?;
        append(&mut app, ROOT_A, 6).await?;
        let head = chain::verify(&mut app, ROOT_A, &[signer().verifying_key()]).await?;
        assert_eq!(head.events, 6);
        db.drop().await
    })
}
