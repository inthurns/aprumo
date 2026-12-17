//! The bank end to end on Postgres 17: accounts, deposits and transfers run
//! by the executor, with roles, root policies, step-up and Events.

#[path = "../../../crates/aprumo-postgres/tests/common/mod.rs"]
mod common;

use std::error::Error;
use std::time::{Duration, SystemTime};

use aprumo::id::RootId;
use aprumo::money::{Currency, MoneyDelta};
use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo::run::Value;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, IdentityOf, STEP_UP_WINDOW};
use aprumo_postgres::roles::Identity;
use aprumo_postgres::{chain, roles};
use bank::{
    AccountClose, AccountCloseInput, AccountDeposit, AccountDepositInput, AccountFreeze,
    AccountFreezeInput, AccountOpen, AccountOpenInput, TransferAppoint, TransferAppointInput,
    TransferDismiss, TransferDismissInput, TransferMake, TransferMakeInput,
};
use common::{ROOT_A, ROOT_B, Role, TestDb, TestResult, run};
use proptest::prelude::*;
use proptest::test_runner::{Config as ProptestConfig, TestRunner};
use tokio_postgres::Client;

/// The identity provider in tests.
const ISSUER: &str = "https://idp.example";
const MANAGER: Principal = person(0x100);
const TELLER: Principal = person(0x101);
const CASHIER: Principal = person(0x102);
const SUPERVISOR: Principal = person(0x103);

/// Only the holder opens an account: `account.create` is evaluated on the
/// new Account, with the `holder` its `open` links. Only a transfer's
/// approvers approve it.
const POLICIES: &str = r#"forbid(principal, action == Aprumo::Action::"account.create", resource)
  unless { resource has holder && resource.holder == principal };
forbid(principal, action == Aprumo::Action::"transfer.approve", resource)
  unless { resource has approvers && principal in resource.approvers };"#;

const fn person(id: u128) -> Principal {
    Principal {
        kind: PrincipalKind::Person,
        id,
    }
}

fn caller(principal: Principal) -> Caller {
    caller_in(ROOT_A, principal)
}

/// `principal` signed in to `root`.
fn caller_in(root: aprumo::id::RootId, principal: Principal) -> Caller {
    Caller {
        root,
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: None,
    }
}

fn stepped_up(principal: Principal) -> Caller {
    stepped_up_in(ROOT_A, principal)
}

/// `principal` signed in to `root`, just stepped up.
fn stepped_up_in(root: RootId, principal: Principal) -> Caller {
    Caller {
        step_up_at: Some(SystemTime::now()),
        ..caller_in(root, principal)
    }
}

fn brl(minor: i64) -> Result<MoneyDelta, Box<dyn Error>> {
    let currency = Currency::from_code("BRL").ok_or("BRL")?;
    Ok(MoneyDelta::new(minor, currency)?)
}

/// A root with the manager (first), a teller and a cashier.
async fn bank_root(db: &TestDb, root: RootId) -> Result<(Executor, Client), Box<dyn Error>> {
    bank_root_with(db, root, POLICIES).await
}

/// `bank_root` with these root policies.
async fn bank_root_with(
    db: &TestDb,
    root: RootId,
    policies: &str,
) -> Result<(Executor, Client), Box<dyn Error>> {
    let executor = Executor::new(bank::DECLARATIONS, bank::catalog())?;
    let mut client = db.connect_as(Role::App).await?;
    executor
        .create_root(
            &mut client,
            root,
            policies,
            MANAGER,
            "manager",
            Identity {
                iss: ISSUER,
                sub: "manager",
            },
        )
        .await?;
    executor
        .give_role(
            &mut client,
            root,
            stepped_up_in(root, MANAGER),
            "teller",
            TELLER,
        )
        .await?;
    executor
        .give_role(
            &mut client,
            root,
            stepped_up_in(root, MANAGER),
            "cashier",
            CASHIER,
        )
        .await?;
    executor
        .give_role(
            &mut client,
            root,
            stepped_up_in(root, MANAGER),
            "supervisor",
            SUPERVISOR,
        )
        .await?;
    // The supervisor can sign in: it counts as a role admin.
    executor
        .add_identity(
            &mut client,
            root,
            stepped_up_in(root, MANAGER),
            Identity {
                iss: ISSUER,
                sub: "supervisor",
            },
            IdentityOf::Existing(SUPERVISOR),
        )
        .await?;
    Ok((executor, client))
}

/// Opens an account held by the manager, with `balance` deposited.
async fn account(
    executor: &Executor,
    client: &mut Client,
    root: RootId,
    number: &str,
    balance: i64,
) -> Result<u128, Box<dyn Error>> {
    let input = AccountOpenInput {
        number: number.into(),
        holder: Id(MANAGER.id),
    };
    let opened = executor
        .execute::<AccountOpen>(client, root, caller_in(root, MANAGER), None, &input)
        .await?;
    let id = opened.created.ok_or("no account created")?;
    if balance > 0 {
        let input = AccountDepositInput {
            amount: brl(balance)?,
        };
        executor
            .execute::<AccountDeposit>(client, root, caller_in(root, MANAGER), Some(id), &input)
            .await?;
    }
    Ok(id)
}

fn transfer(src: u128, dst: &str, amount: i64) -> Result<TransferMakeInput, Box<dyn Error>> {
    Ok(TransferMakeInput {
        src: Id(src),
        dst: dst.into(),
        amount: brl(amount)?,
    })
}

async fn balance(client: &mut Client, root: RootId, id: u128) -> Result<i128, Box<dyn Error>> {
    let tx = begin_root(client, root).await?;
    let minor: String = tx
        .query_one(
            "SELECT attrs -> 'balance' ->> 'minor' FROM aprumo.objects WHERE id = $1::text::uuid",
            &[&common::uuid(id)],
        )
        .await?
        .try_get(0)?;
    tx.commit().await?;
    Ok(minor.parse()?)
}

/// Every Event of the root: (seq, kind, cause).
async fn events(
    client: &mut Client,
    root: RootId,
) -> Result<Vec<(i64, String, Option<i64>)>, Box<dyn Error>> {
    let tx = begin_root(client, root).await?;
    let rows = tx
        .query(
            "SELECT seq, kind, cause_seq FROM aprumo.events ORDER BY seq",
            &[],
        )
        .await?;
    tx.commit().await?;
    rows.iter()
        .map(|row| Ok((row.try_get(0)?, row.try_get(1)?, row.try_get(2)?)))
        .collect()
}

#[test]
fn transfer_moves_money_and_records_its_events() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let src = account(&executor, &mut client, ROOT_A, "001", 10_000).await?;
        let dst = account(&executor, &mut client, ROOT_A, "002", 0).await?;
        let before = events(&mut client, ROOT_A).await?.len();

        let made = executor
            .execute::<TransferMake>(
                &mut client,
                ROOT_A,
                caller(TELLER),
                None,
                &transfer(src, "002", 2_550)?,
            )
            .await?;
        assert_eq!(balance(&mut client, ROOT_A, src).await?, 7_450);
        assert_eq!(balance(&mut client, ROOT_A, dst).await?, 2_550);
        assert!(made.created.is_some());

        // The Operation's Event, then one per Object and Link written, all
        // caused by it.
        let all = events(&mut client, ROOT_A).await?;
        let new: Vec<(&str, Option<i64>)> = all[before..]
            .iter()
            .map(|(_, kind, cause)| (kind.as_str(), *cause))
            .collect();
        let op = i64::try_from(made.event)?;
        let mut kinds: Vec<&str> = new.iter().map(|(kind, _)| *kind).collect();
        kinds[1..].sort_unstable();
        assert_eq!(
            kinds,
            [
                "transfer.make",
                "Account.credit",
                "Account.debit",
                "Credit.created",
                "Debit.created",
                "Transfer.created"
            ]
        );
        assert_eq!(new[0].1, None);
        assert!(new[1..].iter().all(|(_, cause)| *cause == Some(op)));
        chain::verify(&mut client, ROOT_A, &[]).await?;
        db.drop().await
    })
}

#[test]
fn insufficient_balance_is_an_invariant_error_and_writes_nothing() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let src = account(&executor, &mut client, ROOT_A, "001", 100).await?;
        let dst = account(&executor, &mut client, ROOT_A, "002", 0).await?;
        let before = events(&mut client, ROOT_A).await?;

        let refused = executor
            .execute::<TransferMake>(
                &mut client,
                ROOT_A,
                caller(TELLER),
                None,
                &transfer(src, "002", 101)?,
            )
            .await;
        assert!(
            matches!(
                refused,
                Err(ExecError::InvariantViolated {
                    type_name: "Account",
                    attr: "balance"
                })
            ),
            "{refused:?}"
        );
        assert_eq!(balance(&mut client, ROOT_A, src).await?, 100);
        assert_eq!(balance(&mut client, ROOT_A, dst).await?, 0);
        assert_eq!(events(&mut client, ROOT_A).await?, before);
        db.drop().await
    })
}

#[test]
fn a_repeated_unique_value_is_the_generic_conflict() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let before = events(&mut client, ROOT_A).await?;
        let again = account(&executor, &mut client, ROOT_A, "001", 0).await;
        let error = again.err().ok_or("a second account 001 was opened")?;
        assert!(
            matches!(error.downcast_ref::<ExecError>(), Some(ExecError::Conflict)),
            "{error}"
        );
        assert_eq!(events(&mut client, ROOT_A).await?, before);
        db.drop().await
    })
}

#[test]
fn root_policy_on_create_sees_the_new_account_as_the_input_makes_it() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let open = |holder: Principal| AccountOpenInput {
            number: format!("{:03}", holder.id),
            holder: Id(holder.id),
        };
        let for_other = executor
            .execute::<AccountOpen>(&mut client, ROOT_A, caller(MANAGER), None, &open(TELLER))
            .await;
        assert!(matches!(for_other, Err(ExecError::Denied)), "{for_other:?}");
        executor
            .execute::<AccountOpen>(&mut client, ROOT_A, caller(MANAGER), None, &open(MANAGER))
            .await?;
        db.drop().await
    })
}

#[test]
fn refusing_an_existing_self_looks_like_a_missing_one() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let id = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        // The cashier holds `accounts` nowhere: refused before any Object,
        // the same for an account that exists and one that does not.
        let input = AccountDepositInput { amount: brl(1)? };
        let existing = executor
            .execute::<AccountDeposit>(&mut client, ROOT_A, caller(CASHIER), Some(id), &input)
            .await
            .err()
            .ok_or("the cashier deposited")?;
        let missing = executor
            .execute::<AccountDeposit>(
                &mut client,
                ROOT_A,
                caller(CASHIER),
                Some(id ^ 0xffff),
                &input,
            )
            .await
            .err()
            .ok_or("a missing account took a deposit")?;
        assert!(matches!(existing, ExecError::Denied), "{existing:?}");
        assert_eq!(format!("{existing:?}"), format!("{missing:?}"));
        db.drop().await
    })
}

#[test]
fn a_refused_creation_says_nothing_about_unique_values() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        account(&executor, &mut client, ROOT_A, "001", 0).await?;
        // The root policy forbids the teller to open an account held by
        // the manager: taken or free, the number gets the same answer.
        let mut answers = Vec::new();
        for number in ["001", "999"] {
            let input = AccountOpenInput {
                number: number.into(),
                holder: Id(MANAGER.id),
            };
            let refused = executor
                .execute::<AccountOpen>(&mut client, ROOT_A, caller(TELLER), None, &input)
                .await
                .err()
                .ok_or("the teller opened an account for the manager")?;
            answers.push(format!("{refused:?}"));
        }
        assert_eq!(answers, ["Denied", "Denied"]);
        db.drop().await
    })
}

#[test]
fn only_people_give_roles_and_only_once() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        for kind in [PrincipalKind::Agent, PrincipalKind::Integration] {
            let other = Caller {
                root: ROOT_A,
                actor: Actor {
                    principal: Principal {
                        kind,
                        id: MANAGER.id,
                    },
                    on_behalf_of: None,
                },
                step_up_at: Some(SystemTime::now()),
            };
            let refused = executor
                .give_role(&mut client, ROOT_A, other, "cashier", TELLER)
                .await;
            assert!(
                matches!(refused, Err(ExecError::Denied)),
                "{kind:?}: {refused:?}"
            );
        }
        // The teller already is a teller: nothing is written twice.
        let before = events(&mut client, ROOT_A).await?;
        let again = executor
            .give_role(&mut client, ROOT_A, stepped_up(MANAGER), "teller", TELLER)
            .await;
        assert!(matches!(again, Err(ExecError::Conflict)), "{again:?}");
        assert_eq!(events(&mut client, ROOT_A).await?, before);
        db.drop().await
    })
}

#[test]
fn an_object_event_holds_only_what_changed() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let id = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let made = executor
            .execute::<AccountDeposit>(
                &mut client,
                ROOT_A,
                caller(MANAGER),
                Some(id),
                &AccountDepositInput { amount: brl(5)? },
            )
            .await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        let rows = tx
            .query(
                "SELECT v.field FROM aprumo.event_values v JOIN aprumo.events e USING (root, seq)
                 WHERE e.cause_seq = $1 AND e.kind = 'Account.credit' ORDER BY v.field",
                &[&i64::try_from(made.event)?],
            )
            .await?;
        tx.commit().await?;
        let fields: Vec<String> = rows
            .iter()
            .map(|r| r.try_get(0))
            .collect::<Result<_, _>>()?;
        assert_eq!(fields, ["balance", "id"]);
        db.drop().await
    })
}

/// A transfer made by the teller, for approvals.
async fn a_transfer(executor: &Executor, client: &mut Client) -> Result<u128, Box<dyn Error>> {
    let src = account(executor, client, ROOT_A, "001", 100).await?;
    account(executor, client, ROOT_A, "002", 0).await?;
    let made = executor
        .execute::<TransferMake>(
            client,
            ROOT_A,
            caller(TELLER),
            None,
            &transfer(src, "002", 10)?,
        )
        .await?;
    Ok(made.created.ok_or("no transfer")?)
}

#[test]
fn nobody_names_themself_approver() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let transfer = a_transfer(&executor, &mut client).await?;
        let before = events(&mut client, ROOT_A).await?;
        // `cedar_attr: role(...)` never points at whoever acts, even one
        // holding every group it unlocks.
        for who in [MANAGER, TELLER] {
            let input = TransferAppointInput {
                approver: Id(who.id),
            };
            let refused = executor
                .execute::<TransferAppoint>(
                    &mut client,
                    ROOT_A,
                    caller(who),
                    Some(transfer),
                    &input,
                )
                .await;
            assert!(
                matches!(refused, Err(ExecError::Denied)),
                "{who:?}: {refused:?}"
            );
        }
        assert_eq!(events(&mut client, ROOT_A).await?, before);
        db.drop().await
    })
}

#[test]
fn naming_an_approver_needs_the_groups_it_unlocks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let transfer = a_transfer(&executor, &mut client).await?;
        // `approvers` unlocks `transfer.approve` (group `approving`): the
        // teller lacks it and cannot name the manager; the manager can name
        // the teller.
        let refused = executor
            .execute::<TransferAppoint>(
                &mut client,
                ROOT_A,
                caller(TELLER),
                Some(transfer),
                &TransferAppointInput {
                    approver: Id(MANAGER.id),
                },
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        executor
            .execute::<TransferAppoint>(
                &mut client,
                ROOT_A,
                caller(MANAGER),
                Some(transfer),
                &TransferAppointInput {
                    approver: Id(TELLER.id),
                },
            )
            .await?;
        db.drop().await
    })
}

#[test]
fn writing_an_access_attribute_needs_the_groups_it_unlocks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // `frozen` (an `access` attribute) unlocks the sensitive
        // `account.close` (group `closing`).
        let policies = format!(
            "{POLICIES}\npermit(principal, action == Aprumo::Action::\"account.close\", resource)\n  when {{ resource.frozen }};"
        );
        let (executor, mut client) = bank_root_with(&db, ROOT_A, &policies).await?;
        let id = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let close = AccountCloseInput {};
        let refused = executor
            .execute::<AccountClose>(&mut client, ROOT_A, stepped_up(CASHIER), Some(id), &close)
            .await;
        assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");
        // The teller lacks `closing`: writing `frozen` would give it away.
        let freeze = AccountFreezeInput {};
        let escalating = executor
            .execute::<AccountFreeze>(&mut client, ROOT_A, caller(TELLER), Some(id), &freeze)
            .await;
        assert!(
            matches!(escalating, Err(ExecError::Denied)),
            "{escalating:?}"
        );
        let still = executor
            .execute::<AccountClose>(&mut client, ROOT_A, stepped_up(CASHIER), Some(id), &close)
            .await;
        assert!(matches!(still, Err(ExecError::NotFound)), "{still:?}");
        // The manager holds `closing`, but `frozen` frees a sensitive
        // Operation: only with a recent step-up (401 over HTTP).
        let no_step_up = executor
            .execute::<AccountFreeze>(&mut client, ROOT_A, caller(MANAGER), Some(id), &freeze)
            .await;
        assert!(
            matches!(no_step_up, Err(ExecError::StepUpRequired)),
            "{no_step_up:?}"
        );
        executor
            .execute::<AccountFreeze>(&mut client, ROOT_A, stepped_up(MANAGER), Some(id), &freeze)
            .await?;
        db.drop().await
    })
}

#[test]
fn removing_someone_elses_approver_needs_the_groups_it_unlocks() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let transfer = a_transfer(&executor, &mut client).await?;
        let teller = TransferAppointInput {
            approver: Id(TELLER.id),
        };
        executor
            .execute::<TransferAppoint>(
                &mut client,
                ROOT_A,
                caller(MANAGER),
                Some(transfer),
                &teller,
            )
            .await?;
        // The cashier lacks `approving`: cannot remove the teller as
        // approver. The teller may step down.
        let dismiss = TransferDismissInput {
            approver: Id(TELLER.id),
        };
        let refused = executor
            .execute::<TransferDismiss>(
                &mut client,
                ROOT_A,
                caller(CASHIER),
                Some(transfer),
                &dismiss,
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        executor
            .execute::<TransferDismiss>(
                &mut client,
                ROOT_A,
                caller(TELLER),
                Some(transfer),
                &dismiss,
            )
            .await?;
        db.drop().await
    })
}

#[test]
fn only_the_role_admin_group_gives_and_takes_roles() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        // The cashier would not escalate by giving `cashier`, but is not in
        // `staff`, the bank's `role_admin`.
        let gave = executor
            .give_role(&mut client, ROOT_A, stepped_up(CASHIER), "cashier", TELLER)
            .await;
        assert!(matches!(gave, Err(ExecError::Denied)), "{gave:?}");
        // Nor take one from someone else.
        let took = executor
            .take_role(&mut client, ROOT_A, stepped_up(CASHIER), "teller", TELLER)
            .await;
        assert!(matches!(took, Err(ExecError::Denied)), "{took:?}");
        // Renouncing one's own role needs no role_admin (but a step-up).
        let lazy = executor
            .take_role(&mut client, ROOT_A, caller(TELLER), "teller", TELLER)
            .await;
        assert!(matches!(lazy, Err(ExecError::StepUpRequired)), "{lazy:?}");
        executor
            .take_role(&mut client, ROOT_A, stepped_up(TELLER), "teller", TELLER)
            .await?;
        let events = events(&mut client, ROOT_A).await?;
        assert!(events.iter().any(|(_, kind, _)| kind == "role.give"));
        assert!(events.iter().any(|(_, kind, _)| kind == "role.take"));
        db.drop().await
    })
}

#[test]
fn the_last_role_admin_stays() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        // Manager and supervisor both hold `staff`. The supervisor may go...
        executor
            .take_role(
                &mut client,
                ROOT_A,
                stepped_up(SUPERVISOR),
                "supervisor",
                SUPERVISOR,
            )
            .await?;
        // ...then the last one with `staff` cannot, by renouncing or by
        // being removed.
        let before = events(&mut client, ROOT_A).await?;
        let renounced = executor
            .take_role(&mut client, ROOT_A, stepped_up(MANAGER), "manager", MANAGER)
            .await;
        assert!(
            matches!(renounced, Err(ExecError::Conflict)),
            "{renounced:?}"
        );
        assert_eq!(events(&mut client, ROOT_A).await?, before);
        db.drop().await
    })
}

#[test]
fn crossed_removals_never_leave_the_root_without_a_role_admin() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let mut other = db.connect_as(Role::App).await?;
        // The two people with `staff` renounce at once: the exclusive
        // membership lock serializes them, and the second finds itself the
        // last one.
        let (manager, supervisor) = tokio::join!(
            executor.take_role(&mut client, ROOT_A, stepped_up(MANAGER), "manager", MANAGER),
            executor.take_role(
                &mut other,
                ROOT_A,
                stepped_up(SUPERVISOR),
                "supervisor",
                SUPERVISOR
            ),
        );
        let passed = [manager.is_ok(), supervisor.is_ok()];
        assert_eq!(
            passed.iter().filter(|p| **p).count(),
            1,
            "{manager:?} {supervisor:?}"
        );
        assert!(
            matches!(manager, Err(ExecError::Conflict))
                || matches!(supervisor, Err(ExecError::Conflict)),
            "{manager:?} {supervisor:?}"
        );
        assert_eq!(roles_with_staff(&mut client).await?, 1);
        db.drop().await
    })
}

/// How many people hold a role with `staff`.
async fn roles_with_staff(client: &mut Client) -> Result<i64, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let n = aprumo_postgres::roles::holders(&tx, ROOT_A, &["manager", "supervisor"]).await?;
    tx.commit().await?;
    Ok(n)
}

#[test]
fn an_agent_never_names_an_approver() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let transfer = a_transfer(&executor, &mut client).await?;
        let agent = Principal {
            kind: PrincipalKind::Agent,
            id: 0x900,
        };
        executor
            .give_role(&mut client, ROOT_A, stepped_up(MANAGER), "manager", agent)
            .await?;
        let input = TransferAppointInput {
            approver: Id(TELLER.id),
        };
        // For a role: no human behind it, so never.
        let for_role = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Role(aprumo_postgres::roles::role_id("manager"))),
            },
            step_up_at: None,
        };
        let refused = executor
            .execute::<TransferAppoint>(&mut client, ROOT_A, for_role, Some(transfer), &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        let refused = executor
            .execute::<TransferDismiss>(
                &mut client,
                ROOT_A,
                for_role,
                Some(transfer),
                &TransferDismissInput {
                    approver: Id(TELLER.id),
                },
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        // For a person who delegated `payments` and `approving` to it: no
        // either, until human confirmation exists (design §4.1).
        executor
            .delegate(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                agent,
                &["payments", "approving"],
                SystemTime::now() + Duration::from_secs(3600),
            )
            .await?;
        let for_person = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Person(MANAGER.id)),
            },
            step_up_at: None,
        };
        let refused = executor
            .execute::<TransferAppoint>(&mut client, ROOT_A, for_person, Some(transfer), &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn a_root_permit_on_a_target_does_not_widen_a_delegation() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // A root permit on `account.credit` (group `payments`) for the
        // holder: the manager holds the account.
        let policies = format!(
            "{POLICIES}\npermit(principal, action == Aprumo::Action::\"account.credit\", resource)\n  when {{ resource has holder && resource.holder == principal }};"
        );
        let (executor, mut client) = bank_root_with(&db, ROOT_A, &policies).await?;
        let id = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let (_, agent) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                Identity {
                    iss: ISSUER,
                    sub: "agent-deposit",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        // Only `accounts` is delegated: `deposit` may be called, but its
        // target needs `account.credit` (group `payments`).
        executor
            .delegate(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                agent,
                &["accounts"],
                SystemTime::now() + Duration::from_secs(3600),
            )
            .await?;
        let for_manager = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Person(MANAGER.id)),
            },
            step_up_at: None,
        };
        let deposit = AccountDepositInput { amount: brl(100)? };
        let refused = executor
            .execute::<AccountDeposit>(&mut client, ROOT_A, for_manager, Some(id), &deposit)
            .await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        // The manager itself may (by the policy, as by its role).
        executor
            .execute::<AccountDeposit>(&mut client, ROOT_A, caller(MANAGER), Some(id), &deposit)
            .await?;
        db.drop().await
    })
}

#[test]
fn an_agent_never_links_a_holder_nor_gives_a_role() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let (_, agent) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                Identity {
                    iss: ISSUER,
                    sub: "agent-new",
                },
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        executor
            .delegate(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                agent,
                &["accounts"],
                SystemTime::now() + Duration::from_secs(3600),
            )
            .await?;
        // Opening links the holder (`cedar_attr: owner`), a structural
        // Link: an agent acting for the manager may not, even holding it for
        // the manager (design §4.1, until human confirmation exists).
        let for_manager = Caller {
            root: ROOT_A,
            actor: Actor {
                principal: agent,
                on_behalf_of: Some(Delegator::Person(MANAGER.id)),
            },
            step_up_at: None,
        };
        let input = AccountOpenInput {
            number: "777".into(),
            holder: Id(MANAGER.id),
        };
        let refused = executor
            .execute::<AccountOpen>(&mut client, ROOT_A, for_manager, None, &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        // Nor give a role for it (roles are given by people only).
        let role = executor
            .give_role(&mut client, ROOT_A, for_manager, "teller", CASHIER)
            .await;
        assert!(matches!(role, Err(ExecError::Denied)), "{role:?}");
        db.drop().await
    })
}

#[test]
fn a_link_reaches_only_the_kind_it_declares() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let other = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        // `Holder: Account -> Person`: an Account id is not a holder.
        let input = AccountOpenInput {
            number: "002".into(),
            holder: Id(other),
        };
        let refused = executor
            .execute::<AccountOpen>(&mut client, ROOT_A, caller(MANAGER), None, &input)
            .await;
        assert!(matches!(refused, Err(ExecError::Conflict)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn a_target_without_read_looks_like_a_missing_one() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let src = account(&executor, &mut client, ROOT_A, "001", 1_000).await?;
        account(&executor, &mut client, ROOT_A, "002", 0).await?;
        let missing = src ^ 0xffff;

        // The cashier may make transfers, but not read accounts: the
        // source (`read + account.debit`) fails as if it did not exist.
        let unreadable = executor
            .execute::<TransferMake>(
                &mut client,
                ROOT_A,
                caller(CASHIER),
                None,
                &transfer(src, "002", 10)?,
            )
            .await
            .err()
            .ok_or("the cashier debited without read")?;
        let absent = executor
            .execute::<TransferMake>(
                &mut client,
                ROOT_A,
                caller(TELLER),
                None,
                &transfer(missing, "002", 10)?,
            )
            .await
            .err()
            .ok_or("a missing account was debited")?;
        assert!(matches!(unreadable, ExecError::Conflict));
        assert_eq!(unreadable.to_string(), absent.to_string());
        assert_eq!(format!("{unreadable:?}"), format!("{absent:?}"));
        assert_eq!(unreadable.to_string().len(), absent.to_string().len());
        assert_eq!(balance(&mut client, ROOT_A, src).await?, 1_000);
        db.drop().await
    })
}

#[test]
fn sensitive_operations_need_a_recent_step_up() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let id = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let close = AccountCloseInput {};
        let stale = Caller {
            step_up_at: SystemTime::now().checked_sub(STEP_UP_WINDOW + Duration::from_secs(1)),
            ..caller(MANAGER)
        };
        for who in [caller(MANAGER), stale] {
            let refused = executor
                .execute::<AccountClose>(&mut client, ROOT_A, who, Some(id), &close)
                .await;
            assert!(
                matches!(refused, Err(ExecError::StepUpRequired)),
                "{refused:?}"
            );
        }
        executor
            .execute::<AccountClose>(&mut client, ROOT_A, stepped_up(MANAGER), Some(id), &close)
            .await?;

        // Giving and taking roles is sensitive too.
        let refused = executor
            .give_role(&mut client, ROOT_A, caller(MANAGER), "teller", CASHIER)
            .await;
        assert!(
            matches!(refused, Err(ExecError::StepUpRequired)),
            "{refused:?}"
        );
        db.drop().await
    })
}

#[test]
fn roles_cannot_be_given_beyond_ones_own() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        // The supervisor manages roles but lacks `closing` and `approving`,
        // which the manager role has.
        let refused = executor
            .give_role(
                &mut client,
                ROOT_A,
                stepped_up(SUPERVISOR),
                "manager",
                CASHIER,
            )
            .await;
        assert!(matches!(refused, Err(ExecError::Denied)), "{refused:?}");
        executor
            .give_role(
                &mut client,
                ROOT_A,
                stepped_up(SUPERVISOR),
                "teller",
                CASHIER,
            )
            .await?;
        db.drop().await
    })
}

/// Waits until `count` sessions wait on a lock.
async fn waiting(admin: &Client, count: i64) -> TestResult {
    for _ in 0..500 {
        let row = admin
            .query_one(
                "SELECT count(*) FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'",
                &[],
            )
            .await?;
        if row.try_get::<_, i64>(0)? >= count {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Err(format!("{count} sessions never waited on a lock").into())
}

#[test]
fn a_revoked_role_lets_the_running_operation_finish_and_denies_the_next() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let src = account(&executor, &mut client, ROOT_A, "001", 1_000).await?;
        account(&executor, &mut client, ROOT_A, "002", 0).await?;
        let mut teller_client = db.connect_as(Role::App).await?;
        let mut manager_client = db.connect_as(Role::App).await?;
        let watcher = db.connect_as(Role::Admin).await?;

        // Hold the source account so the teller's transfer stops after it
        // read its roles (step 2) and before it locks the rows (step 4).
        let mut holder = db.connect_as(Role::Admin).await?;
        let hold = holder.transaction().await?;
        hold.execute(
            "SELECT 1 FROM aprumo.objects WHERE id = $1::text::uuid FOR UPDATE",
            &[&common::uuid(src)],
        )
        .await?;

        let input = transfer(src, "002", 100)?;
        let running = executor.execute::<TransferMake>(
            &mut teller_client,
            ROOT_A,
            caller(TELLER),
            None,
            &input,
        );
        let revoke = async {
            waiting(&watcher, 1).await?;
            // The revocation waits for the running transfer's shared lock;
            // then the row is released and both finish.
            let revoking = executor.take_role(
                &mut manager_client,
                ROOT_A,
                stepped_up(MANAGER),
                "teller",
                TELLER,
            );
            let release = async {
                waiting(&watcher, 2).await?;
                hold.commit().await?;
                TestResult::Ok(())
            };
            let (revoked, released) = tokio::join!(revoking, release);
            released?;
            revoked?;
            TestResult::Ok(())
        };
        let (finished, revoked) = tokio::join!(running, revoke);
        revoked?;
        finished?;
        assert_eq!(balance(&mut client, ROOT_A, src).await?, 900);

        let next = executor
            .execute::<TransferMake>(&mut client, ROOT_A, caller(TELLER), None, &input)
            .await;
        assert!(matches!(next, Err(ExecError::Denied)), "{next:?}");
        db.drop().await
    })
}

/// Accounts in the concurrency property.
const ACCOUNTS: usize = 3;
/// Opening balance of each.
const OPENING: i64 = 1_000;
/// Concurrent sessions (as many as `tokio::join!` below drives).
const SESSIONS: usize = 4;

/// One session's transfers, one after the other: (src, dst, amount).
async fn session(
    executor: &Executor,
    mut client: Client,
    root: RootId,
    ids: &[u128],
    plan: &[(usize, usize, i64)],
) -> TestResult {
    for (src, dst, amount) in plan {
        let (Some(src), Some(_)) = (ids.get(*src), ids.get(*dst)) else {
            continue;
        };
        let input = transfer(*src, &format!("{dst:03}"), *amount)?;
        let result = executor
            .execute::<TransferMake>(&mut client, root, caller_in(root, TELLER), None, &input)
            .await;
        match result {
            Ok(_) | Err(ExecError::InvariantViolated { .. }) => {}
            Err(error) => return Err(format!("transfer failed: {error:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn concurrent_transfers_never_overdraw_and_preserve_the_total() -> TestResult {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let db = runtime.block_on(TestDb::fresh())?;
    let next_root = std::cell::Cell::new(0x1000u128);
    let transfer_step = (0..ACCOUNTS, 0..ACCOUNTS, 1..=OPENING);
    let plans = prop::collection::vec(prop::collection::vec(transfer_step, 1..6), SESSIONS);
    let mut runner = TestRunner::new(ProptestConfig::with_cases(6));
    let outcome = runner.run(&plans, |plans| {
        next_root.set(next_root.get() + 1);
        let root = RootId::from_raw(next_root.get());
        let checked: TestResult = runtime.block_on(async {
            let (executor, mut client) = bank_root(&db, root).await?;
            let mut ids = Vec::new();
            for n in 0..ACCOUNTS {
                ids.push(account(&executor, &mut client, root, &format!("{n:03}"), OPENING).await?);
            }
            let [a, b, c, d] = [&plans[0], &plans[1], &plans[2], &plans[3]];
            // Every session at once, on this thread.
            let results = tokio::join!(
                session(&executor, db.connect_as(Role::App).await?, root, &ids, a),
                session(&executor, db.connect_as(Role::App).await?, root, &ids, b),
                session(&executor, db.connect_as(Role::App).await?, root, &ids, c),
                session(&executor, db.connect_as(Role::App).await?, root, &ids, d),
            );
            results.0?;
            results.1?;
            results.2?;
            results.3?;
            let mut total = 0;
            for id in &ids {
                let held = balance(&mut client, root, *id).await?;
                if held < 0 {
                    return Err(format!("account overdrawn: {held}").into());
                }
                total += held;
            }
            if total != i128::from(OPENING) * ACCOUNTS as i128 {
                return Err(format!("total changed: {total}").into());
            }
            chain::verify(&mut client, root, &[]).await?;
            Ok(())
        });
        checked.map_err(|error| TestCaseError::fail(error.to_string()))
    });
    runtime.block_on(db.drop())?;
    outcome.map_err(|error| error.to_string().into())
}

/// Holds root `root`'s chain lock in a transaction of its own, as an
/// Operation writing its Events would.
async fn hold_chain(
    client: &mut Client,
    root: RootId,
) -> Result<tokio_postgres::Transaction<'_>, Box<dyn Error>> {
    let tx = begin_root(client, root).await?;
    tx.execute(
        "SELECT pg_advisory_xact_lock($1, lock_id) FROM aprumo.roots WHERE id = $2::text::uuid",
        &[&chain::CHAIN_LOCK, &uuid(root)],
    )
    .await?;
    Ok(tx)
}

fn uuid(root: RootId) -> String {
    let hex = format!("{:032x}", root.raw());
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// The wait that counts as "blocked" by another root.
const BLOCKED: Duration = Duration::from_millis(1500);

#[test]
fn a_unique_value_being_written_in_one_root_never_holds_another() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, _a) = bank_root(&db, ROOT_A).await?;
        let (_, _b) = bank_root(&db, ROOT_B).await?;
        // Root A's `open("777")` takes its `unique` lock and then waits on
        // its own chain, held here.
        let mut holder = db.connect_as(Role::App).await?;
        let hold = hold_chain(&mut holder, ROOT_A).await?;
        let mut a_client = db.connect_as(Role::App).await?;
        let open = |number: &str| AccountOpenInput {
            number: number.into(),
            holder: Id(MANAGER.id),
        };
        let open_a = open("777");
        let in_a =
            executor.execute::<AccountOpen>(&mut a_client, ROOT_A, caller(MANAGER), None, &open_a);
        let probe = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let mut b_client = db.connect_as(Role::App).await?;
            // The same value in root B does not wait for root A.
            let in_b = tokio::time::timeout(
                BLOCKED,
                executor.execute::<AccountOpen>(
                    &mut b_client,
                    ROOT_B,
                    caller_in(ROOT_B, MANAGER),
                    None,
                    &open("777"),
                ),
            )
            .await;
            hold.commit().await?;
            Ok::<_, Box<dyn Error>>(in_b)
        };
        let (a_done, probed) = tokio::join!(in_a, probe);
        a_done?;
        let in_b = probed?;
        assert!(
            matches!(in_b, Ok(Ok(_))),
            "root B waited on root A: {in_b:?}"
        );
        db.drop().await
    })
}

#[test]
fn roots_that_collide_under_a_32_bit_hash_share_no_lock() -> TestResult {
    run(async {
        // hashtext() maps both ids to the same 32 bits.
        let x = RootId::from_raw(75_695);
        let y = RootId::from_raw(107_886);
        let db = TestDb::fresh().await?;
        let (executor, _x) = bank_root(&db, x).await?;
        let (_, _y) = bank_root(&db, y).await?;
        // Root X: its memberships locked exclusively and its chain held.
        let mut holder = db.connect_as(Role::App).await?;
        let hold = hold_chain(&mut holder, x).await?;
        roles::lock_memberships(&hold, x, true).await?;
        let mut y_client = db.connect_as(Role::App).await?;
        let input = AccountOpenInput {
            number: "1".into(),
            holder: Id(MANAGER.id),
        };
        let in_y = tokio::time::timeout(
            BLOCKED,
            executor.execute::<AccountOpen>(&mut y_client, y, caller_in(y, MANAGER), None, &input),
        )
        .await;
        hold.commit().await?;
        assert!(
            matches!(in_y, Ok(Ok(_))),
            "root Y waited on root X: {in_y:?}"
        );
        db.drop().await
    })
}

fn denied<T>(result: &Result<T, ExecError>) -> bool {
    matches!(result, Err(ExecError::Denied))
}

fn id(sub: &str) -> Identity<'_> {
    Identity { iss: ISSUER, sub }
}

#[test]
fn identities_never_let_an_admin_act_as_someone_else() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        // The supervisor (a role admin with fewer groups) links an identity
        // it controls to the manager: no.
        let up = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(SUPERVISOR),
                id("supervisor-2"),
                IdentityOf::Existing(MANAGER),
            )
            .await;
        assert!(denied(&up), "{up:?}");
        // Nor removes the manager's identity.
        let removed = executor
            .remove_identity(&mut client, ROOT_A, stepped_up(SUPERVISOR), id("manager"))
            .await;
        assert!(denied(&removed), "{removed:?}");
        // The manager holds every group, but the supervisor still signs in:
        // linking another identity to it would impersonate it.
        let twin = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                id("supervisor-twin"),
                IdentityOf::Existing(SUPERVISOR),
            )
            .await;
        assert!(denied(&twin), "{twin:?}");
        // For oneself, always.
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                id("manager-phone"),
                IdentityOf::Existing(MANAGER),
            )
            .await?;
        // Recovery: the supervisor loses its only identity (removed by the
        // manager, who holds its groups); the manager links a new one.
        executor
            .remove_identity(&mut client, ROOT_A, stepped_up(MANAGER), id("supervisor"))
            .await?;
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                id("supervisor-new"),
                IdentityOf::Existing(SUPERVISOR),
            )
            .await?;
        assert_eq!(
            executor
                .principal_for(&mut client, ROOT_A, id("supervisor-new"))
                .await?,
            Some(SUPERVISOR)
        );
        // Recovery still does not escalate: the manager drops both of its
        // identities; the supervisor cannot link one to it.
        executor
            .remove_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                id("manager-phone"),
            )
            .await?;
        executor
            .remove_identity(&mut client, ROOT_A, stepped_up(MANAGER), id("manager"))
            .await?;
        let recover_up = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(SUPERVISOR),
                id("manager-again"),
                IdentityOf::Existing(MANAGER),
            )
            .await;
        assert!(denied(&recover_up), "{recover_up:?}");
        db.drop().await
    })
}

/// An agent with an identity of its own, made by the manager.
async fn managers_agent(
    executor: &Executor,
    client: &mut Client,
) -> Result<Principal, Box<dyn Error>> {
    let (_, agent) = executor
        .add_identity(
            client,
            ROOT_A,
            stepped_up(MANAGER),
            id("mgr-agent"),
            IdentityOf::New(PrincipalKind::Agent),
        )
        .await?;
    Ok(agent)
}

fn agent_for(agent: Principal, person: Principal) -> Caller {
    Caller {
        root: ROOT_A,
        actor: Actor {
            principal: agent,
            on_behalf_of: Some(Delegator::Person(person.id)),
        },
        step_up_at: None,
    }
}

#[test]
fn nobody_takes_over_someone_elses_agent() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let agent = managers_agent(&executor, &mut client).await?;
        let soon = SystemTime::now() + Duration::from_secs(3600);
        executor
            .delegate(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                agent,
                &["approving", "payments"],
                soon,
            )
            .await?;
        // The supervisor (a role admin) neither removes its identity nor
        // links one of its own to it.
        let removed = executor
            .remove_identity(&mut client, ROOT_A, stepped_up(SUPERVISOR), id("mgr-agent"))
            .await;
        assert!(denied(&removed), "{removed:?}");
        let linked = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(SUPERVISOR),
                id("sup-controlled"),
                IdentityOf::Existing(agent),
            )
            .await;
        assert!(denied(&linked), "{linked:?}");
        db.drop().await
    })
}

#[test]
fn changing_an_agents_identity_drops_the_other_peoples_delegations() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let id_account = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let agent = managers_agent(&executor, &mut client).await?;
        let soon = SystemTime::now() + Duration::from_secs(3600);
        // The manager and the supervisor both delegate to it.
        for person in [MANAGER, SUPERVISOR] {
            executor
                .delegate(
                    &mut client,
                    ROOT_A,
                    stepped_up(person),
                    agent,
                    &["accounts", "payments"],
                    soon,
                )
                .await?;
        }
        let deposit = AccountDepositInput { amount: brl(100)? };
        for person in [MANAGER, SUPERVISOR] {
            executor
                .execute::<AccountDeposit>(
                    &mut client,
                    ROOT_A,
                    agent_for(agent, person),
                    Some(id_account),
                    &deposit,
                )
                .await?;
        }
        // The manager swaps the agent's identity.
        executor
            .remove_identity(&mut client, ROOT_A, stepped_up(MANAGER), id("mgr-agent"))
            .await?;
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                id("mgr-agent-2"),
                IdentityOf::Existing(agent),
            )
            .await?;
        // The supervisor's delegation no longer counts; the manager's does.
        let dropped = executor
            .execute::<AccountDeposit>(
                &mut client,
                ROOT_A,
                agent_for(agent, SUPERVISOR),
                Some(id_account),
                &deposit,
            )
            .await;
        assert!(
            matches!(dropped, Err(ExecError::Unauthenticated)),
            "{dropped:?}"
        );
        executor
            .execute::<AccountDeposit>(
                &mut client,
                ROOT_A,
                agent_for(agent, MANAGER),
                Some(id_account),
                &deposit,
            )
            .await?;
        db.drop().await
    })
}

#[test]
fn an_agent_never_writes_an_access_attribute() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let id_account = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let agent = managers_agent(&executor, &mut client).await?;
        let soon = SystemTime::now() + Duration::from_secs(3600);
        executor
            .delegate(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                agent,
                &["accounts", "payments"],
                soon,
            )
            .await?;
        // `frozen` is `access`: writing it is structural (design §42), even
        // with no root policy reading it.
        let frozen = executor
            .execute::<AccountFreeze>(
                &mut client,
                ROOT_A,
                agent_for(agent, MANAGER),
                Some(id_account),
                &AccountFreezeInput {},
            )
            .await;
        assert!(denied(&frozen), "{frozen:?}");
        // A common attribute (`balance`, by `credit`): fine.
        let deposit = AccountDepositInput { amount: brl(100)? };
        executor
            .execute::<AccountDeposit>(
                &mut client,
                ROOT_A,
                agent_for(agent, MANAGER),
                Some(id_account),
                &deposit,
            )
            .await?;
        db.drop().await
    })
}

// --- Reading (plan-leitura L1) ---

/// Rows in every table a request could write, in root A.
async fn written_rows(client: &mut Client) -> Result<Vec<i64>, Box<dyn Error>> {
    let tx = begin_root(client, ROOT_A).await?;
    let mut counts = Vec::new();
    for table in ["objects", "links", "events", "event_values", "idempotency"] {
        let n: i64 = tx
            .query_one(&format!("SELECT count(*) FROM aprumo.{table}"), &[])
            .await?
            .try_get(0)?;
        counts.push(n);
    }
    tx.commit().await?;
    Ok(counts)
}

#[test]
fn reading_an_account_is_the_same_404_for_unreadable_missing_and_elsewhere() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let (_, mut client_b) = bank_root(&db, ROOT_B).await?;
        let here = account(&executor, &mut client, ROOT_A, "100", 0).await?;
        let there = account(&executor, &mut client_b, ROOT_B, "100", 0).await?;
        // Its own accounts "001" and "002".
        let transfer = a_transfer(&executor, &mut client).await?;
        // The teller reads accounts.
        let read = executor
            .read(&mut client, ROOT_A, caller(TELLER), "Account", here)
            .await?;
        assert_eq!(read.id, here);
        assert_eq!(read.attrs.get("number"), Some(&Value::Text("100".into())));
        // The cashier (payments only) does not; nor anyone reads a missing
        // id, another root's Account or a Transfer as an Account. All the
        // same answer.
        let refusals = [
            executor
                .read(&mut client, ROOT_A, caller(CASHIER), "Account", here)
                .await,
            executor
                .read(&mut client, ROOT_A, caller(TELLER), "Account", 0xdead_beef)
                .await,
            executor
                .read(&mut client, ROOT_A, caller(TELLER), "Account", there)
                .await,
            executor
                .read(&mut client, ROOT_A, caller(TELLER), "Account", transfer)
                .await,
            executor
                .read(&mut client, ROOT_A, caller(TELLER), "Nothing", here)
                .await,
        ];
        for refused in &refusals {
            assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");
        }
        db.drop().await
    })
}

#[test]
fn a_taken_role_stops_the_next_read() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let id_account = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        executor
            .give_role(&mut client, ROOT_A, stepped_up(MANAGER), "teller", CASHIER)
            .await?;
        executor
            .read(&mut client, ROOT_A, caller(CASHIER), "Account", id_account)
            .await?;
        executor
            .take_role(&mut client, ROOT_A, stepped_up(MANAGER), "teller", CASHIER)
            .await?;
        let gone = executor
            .read(&mut client, ROOT_A, caller(CASHIER), "Account", id_account)
            .await;
        assert!(matches!(gone, Err(ExecError::NotFound)), "{gone:?}");
        db.drop().await
    })
}

#[test]
fn an_agent_reads_only_within_its_delegation() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        // A root permit lets anyone read a frozen account: the cashier
        // (payments only) reads it by the policy alone.
        let policies = format!(
            "{POLICIES}\npermit(principal, action == Aprumo::Action::\"account.read\", resource)\n  when {{ resource.frozen }};"
        );
        let (executor, mut client) = bank_root_with(&db, ROOT_A, &policies).await?;
        let id_account = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        executor
            .execute::<AccountFreeze>(
                &mut client,
                ROOT_A,
                caller(MANAGER),
                Some(id_account),
                &AccountFreezeInput {},
            )
            .await?;
        executor
            .read(&mut client, ROOT_A, caller(CASHIER), "Account", id_account)
            .await?;
        // Its agent, delegated `payments`: `account.read` is in `accounts`,
        // outside the delegation, whatever the policy allows the person.
        let (_, agent) = executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                id("cashier-agent"),
                IdentityOf::New(PrincipalKind::Agent),
            )
            .await?;
        executor
            .add_identity(
                &mut client,
                ROOT_A,
                stepped_up(MANAGER),
                id("cashier"),
                IdentityOf::Existing(CASHIER),
            )
            .await?;
        let soon = SystemTime::now() + Duration::from_secs(3600);
        executor
            .delegate(
                &mut client,
                ROOT_A,
                stepped_up(CASHIER),
                agent,
                &["payments"],
                soon,
            )
            .await?;
        let outside = executor
            .read(
                &mut client,
                ROOT_A,
                agent_for(agent, CASHIER),
                "Account",
                id_account,
            )
            .await;
        assert!(matches!(outside, Err(ExecError::NotFound)), "{outside:?}");
        db.drop().await
    })
}

#[test]
fn an_account_is_not_read_as_a_transfer() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let here = account(&executor, &mut client, ROOT_A, "100", 0).await?;
        // The cashier reads transfers (payments), not accounts: an
        // account's id read as a Transfer is missing.
        let refused = executor
            .read(&mut client, ROOT_A, caller(CASHIER), "Transfer", here)
            .await;
        assert!(matches!(refused, Err(ExecError::NotFound)), "{refused:?}");
        db.drop().await
    })
}

#[test]
fn reading_never_writes() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let (executor, mut client) = bank_root(&db, ROOT_A).await?;
        let id_account = account(&executor, &mut client, ROOT_A, "001", 0).await?;
        let before = written_rows(&mut client).await?;
        // A thousand reads, half of them refused.
        for _ in 0..500 {
            executor
                .read(&mut client, ROOT_A, caller(TELLER), "Account", id_account)
                .await?;
            let _ = executor
                .read(&mut client, ROOT_A, caller(CASHIER), "Account", id_account)
                .await;
        }
        assert_eq!(written_rows(&mut client).await?, before);
        db.drop().await
    })
}
