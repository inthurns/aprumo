//! Delegation on Postgres 17 (plan 0.4, C1): what a person's agent may do,
//! in Operations and reads, is exactly the intersection of design §12.1,
//! checked against a pure model (R21): allowed if, and only if, the person
//! is allowed (its roles and grants now, and the root policies), the
//! delegation names the group, and no `forbid` holds for the agent as an
//! `Agent`.

mod common;

use std::collections::BTreeSet;
use std::error::Error;

use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, IdentityOf};
use aprumo_postgres::roles::Identity;
use common::{Role, TestDb, TestResult};
use tokio_postgres::Client;

mod app {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Doc {
        attrs: {
            name: Text,
            body: Text init "",
            open: Bool access init false,
            locked: Bool access init false,
        },
        parent: Doc,
        permissions: { read: reading, reference: reading, create: admin },
        ops: [edit, copy, give_edit, give_read, take_edit, take_read],
    }}
    // `editing` and `reading` on a subtree.
    define_link! { Editor: Doc -> Person, grant(editing), requires: [] }
    define_link! { Reader: Doc -> Person, grant(reading), requires: [] }

    // An Operation on `self`.
    define_operation! { edit on Doc, group: editing, agents: allow,
        input: { body: Text max 50 },
        apply: |doc, input| doc.set_body(input.body.clone()),
    }
    // An Operation on `self` reading another Doc.
    define_operation! { copy on Doc, group: editing, agents: allow,
        input: { from: Id },
        uses: { from: input.from => read },
    }
    // The owner gives and takes the grants.
    define_operation! { give_edit on Doc, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + link(Editor) },
        apply: |_doc, _input, who| who.link_editor(),
    }
    define_operation! { give_read on Doc, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + link(Reader) },
        apply: |_doc, _input, who| who.link_reader(),
    }
    define_operation! { take_edit on Doc, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + unlink(Editor) },
        apply: |_doc, _input, who| who.unlink_editor(),
    }
    define_operation! { take_read on Doc, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + unlink(Reader) },
        apply: |_doc, _input, who| who.unlink_reader(),
    }

    define_role! { owner: [editing, reading, granting, admin] }
    define_role! { editor: [editing] }
    define_role! { reader: [reading] }

    catalog! {
        types: [Doc],
        links: [Editor, Reader],
        operations: [doc.edit, doc.copy, doc.give_edit, doc.give_read, doc.take_edit, doc.take_read],
        roles: [owner, editor, reader],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
/// Owns every root.
const ANA: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x300,
};

/// `principal` signed in to `root`, stepped up.
fn caller_in(root: aprumo::id::RootId, principal: Principal) -> Caller {
    Caller {
        root,
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: Some(std::time::SystemTime::now()),
    }
}

/// Cases of the equivalence in the `test` job; the `perf` job runs more.
const CASES: u32 = 200;
const FULL_CASES: u32 = 2_000;

/// The two groups a delegation may name.
const EDITING: usize = 0;
const READING: usize = 1;
const GROUPS: [&str; 2] = ["editing", "reading"];

/// A random root: Docs (each under an earlier one or at the top, open or
/// not, locked or not), the Doc each one's `copy` reads, Bruno's roles and
/// grants, the root policies, what Bruno asks to delegate, and which of his
/// grants and roles he loses afterwards.
#[derive(Clone, Debug)]
struct Case {
    /// Per Doc: (parent, open, locked).
    docs: Vec<(Option<usize>, bool, bool)>,
    /// Per Doc: the Doc its `copy` reads.
    sources: Vec<usize>,
    /// Bruno's roles: (editor, reader).
    roles: (bool, bool),
    /// Bruno's grants: (Doc, group).
    grants: BTreeSet<(usize, usize)>,
    /// Root policies, each on or off.
    policies: Policies,
    /// The groups Bruno asks to delegate: (editing, reading).
    wanted: (bool, bool),
    /// After the first round: the grants Ana takes back (by index in
    /// `grants`), and whether Bruno loses each role.
    lost_grants: BTreeSet<usize>,
    lost_roles: (bool, bool),
}

#[derive(Clone, Copy, Debug)]
struct Policies {
    /// `permit` reading an open Doc, to anyone.
    permit_read_open: bool,
    /// `permit` editing an open Doc, to anyone.
    permit_edit_open: bool,
    /// `forbid` reading a locked Doc, to anyone.
    forbid_read_locked: bool,
    /// `forbid` an `Agent` reading a locked Doc.
    forbid_agent_read_locked: bool,
    /// `forbid` an `Agent` editing (or copying into) a locked Doc.
    forbid_agent_edit_locked: bool,
}

fn case() -> impl proptest::strategy::Strategy<Value = Case> {
    use proptest::prelude::*;
    use proptest::sample::Index;
    let docs = prop::collection::vec(
        (any::<Index>(), any::<bool>(), any::<bool>(), any::<Index>()),
        1..=4,
    );
    let grants = prop::collection::vec((any::<Index>(), 0..2usize), 0..4);
    (
        docs,
        any::<(bool, bool)>(),
        grants,
        any::<[bool; 5]>(),
        any::<(bool, bool)>(),
        prop::collection::vec(any::<Index>(), 0..3),
        any::<(bool, bool)>(),
    )
        .prop_map(|(raw, roles, grants, p, wanted, lost_grants, lost_roles)| {
            let n = raw.len();
            let docs = raw
                .iter()
                .enumerate()
                .map(|(i, (parent, open, locked, _))| {
                    let k = parent.index(i + 1);
                    ((k > 0).then(|| k - 1), *open, *locked)
                })
                .collect();
            let sources = raw.iter().map(|(_, _, _, s)| s.index(n)).collect();
            let grants: BTreeSet<(usize, usize)> =
                grants.into_iter().map(|(d, g)| (d.index(n), g)).collect();
            let lost_grants = if grants.is_empty() {
                BTreeSet::new()
            } else {
                lost_grants.iter().map(|i| i.index(grants.len())).collect()
            };
            Case {
                docs,
                sources,
                roles,
                grants,
                policies: Policies {
                    permit_read_open: p[0],
                    permit_edit_open: p[1],
                    forbid_read_locked: p[2],
                    forbid_agent_read_locked: p[3],
                    forbid_agent_edit_locked: p[4],
                },
                wanted,
                lost_grants,
                lost_roles,
            }
        })
}

/// Bruno as he is in one round: his roles and grants now.
#[derive(Clone, Debug)]
struct Holdings {
    roles: (bool, bool),
    grants: BTreeSet<(usize, usize)>,
}

impl Case {
    fn policies_text(&self) -> String {
        let p = self.policies;
        let mut text = String::new();
        if p.permit_read_open {
            text.push_str(r#"permit(principal, action == Aprumo::Action::"doc.read", resource) when { resource.open };"#);
        }
        if p.permit_edit_open {
            text.push_str(r#"permit(principal, action == Aprumo::Action::"doc.edit", resource) when { resource.open };"#);
        }
        if p.forbid_read_locked {
            text.push_str(r#"forbid(principal, action == Aprumo::Action::"doc.read", resource) when { resource.locked };"#);
        }
        if p.forbid_agent_read_locked {
            text.push_str(r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"doc.read", resource) when { resource.locked };"#);
        }
        if p.forbid_agent_edit_locked {
            text.push_str(r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"doc.edit", resource) when { resource.locked };"#);
            text.push_str(r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"doc.copy", resource) when { resource.locked };"#);
        }
        text
    }

    /// Doc `i` and its ancestors.
    fn chain(&self, mut i: usize) -> Vec<usize> {
        let mut out = vec![i];
        while let Some(parent) = self.docs[i].0 {
            out.push(parent);
            i = parent;
        }
        out
    }

    fn open(&self, i: usize) -> bool {
        self.docs[i].1
    }

    fn locked(&self, i: usize) -> bool {
        self.docs[i].2
    }

    /// Bruno before he loses anything.
    fn before(&self) -> Holdings {
        Holdings {
            roles: self.roles,
            grants: self.grants.clone(),
        }
    }

    /// Bruno after Ana takes back `lost_grants` and the lost roles.
    fn after(&self) -> Holdings {
        let (editor, reader) = self.roles;
        let (lose_editor, lose_reader) = self.lost_roles;
        Holdings {
            roles: (editor && !lose_editor, reader && !lose_reader),
            grants: self
                .grants
                .iter()
                .enumerate()
                .filter(|(i, _)| !self.lost_grants.contains(i))
                .map(|(_, g)| *g)
                .collect(),
        }
    }

    /// The group Bruno holds by a role, or by some grant anywhere.
    fn holds(&self, h: &Holdings, group: usize) -> bool {
        let by_role = if group == EDITING {
            h.roles.0
        } else {
            h.roles.1
        };
        by_role || h.grants.iter().any(|(_, g)| *g == group)
    }

    /// The group Bruno holds on Doc `i`: a role, or a grant on `i` or above.
    fn holds_on(&self, h: &Holdings, group: usize, i: usize) -> bool {
        let by_role = if group == EDITING {
            h.roles.0
        } else {
            h.roles.1
        };
        let chain = self.chain(i);
        by_role
            || h.grants
                .iter()
                .any(|(d, g)| *g == group && chain.contains(d))
    }

    // --- The person: its roles and grants now, and the root policies. ---

    fn person_reads(&self, h: &Holdings, i: usize) -> bool {
        let p = self.policies;
        let allowed = self.holds_on(h, READING, i) || (p.permit_read_open && self.open(i));
        allowed && !(p.forbid_read_locked && self.locked(i))
    }

    fn person_edits(&self, h: &Holdings, i: usize) -> bool {
        let p = self.policies;
        self.holds_on(h, EDITING, i) || (p.permit_edit_open && self.open(i))
    }

    fn person_copies(&self, h: &Holdings, i: usize) -> bool {
        self.holds_on(h, EDITING, i) && self.person_reads(h, self.sources[i])
    }

    // --- The agent: the person, ∩ the delegation, ∩ no `Agent` forbid. ---

    fn agent_reads(&self, h: &Holdings, delegated: [bool; 2], i: usize) -> bool {
        let forbidden = self.policies.forbid_agent_read_locked && self.locked(i);
        delegated[READING] && self.person_reads(h, i) && !forbidden
    }

    fn agent_edits(&self, h: &Holdings, delegated: [bool; 2], i: usize) -> bool {
        let forbidden = self.policies.forbid_agent_edit_locked && self.locked(i);
        delegated[EDITING] && self.person_edits(h, i) && !forbidden
    }

    fn agent_copies(&self, h: &Holdings, delegated: [bool; 2], i: usize) -> bool {
        let forbidden = self.policies.forbid_agent_edit_locked && self.locked(i);
        delegated[EDITING]
            && self.holds_on(h, EDITING, i)
            && !forbidden
            && self.agent_reads(h, delegated, self.sources[i])
    }
}

/// The root of a case: Ana owns it, Bruno and an agent sign in, the Docs
/// are written straight to storage, Bruno's roles and grants are given by
/// Ana. Returns the Docs' ids, Bruno and the agent.
async fn build(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    case: &Case,
) -> Result<(Vec<u128>, Principal, Principal), Box<dyn Error>> {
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
    let ana = caller_in(root, ANA);
    let bruno_sub = format!("{:x}-bruno", root.raw());
    let (_, bruno) = executor
        .add_identity(
            client,
            root,
            ana,
            Identity {
                iss: ISSUER,
                sub: &bruno_sub,
            },
            IdentityOf::New(PrincipalKind::Person),
        )
        .await?;
    let agent_sub = format!("{:x}-agent", root.raw());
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
    let tx = begin_root(client, root).await?;
    let root_text = common::uuid(root.raw());
    let mut ids: Vec<u128> = Vec::new();
    for (i, (parent, open, locked)) in case.docs.iter().enumerate() {
        let id = aprumo_postgres::new_id()?;
        let attrs = serde_json::json!({
            "name": format!("d{i}"), "body": "", "open": open, "locked": locked,
        });
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, parent, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'Doc', $3::text::uuid, $4)",
            &[
                &root_text,
                &common::uuid(id),
                &parent.map(|p| common::uuid(ids[p])),
                &attrs,
            ],
        )
        .await?;
        ids.push(id);
    }
    tx.commit().await?;
    let (editor, reader) = case.roles;
    for (holds, role) in [(editor, "editor"), (reader, "reader")] {
        if holds {
            executor.give_role(client, root, ana, role, bruno).await?;
        }
    }
    for (doc, group) in &case.grants {
        let who = Id(bruno.id);
        if *group == EDITING {
            let input = app::DocGiveEditInput { who };
            executor
                .execute::<app::DocGiveEdit>(client, root, ana, Some(ids[*doc]), &input)
                .await?;
        } else {
            let input = app::DocGiveReadInput { who };
            executor
                .execute::<app::DocGiveRead>(client, root, ana, Some(ids[*doc]), &input)
                .await?;
        }
    }
    Ok((ids, bruno, agent))
}

/// Ana takes back the grants and roles Bruno loses.
async fn take_back(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    case: &Case,
    ids: &[u128],
    bruno: Principal,
) -> Result<(), Box<dyn Error>> {
    let ana = caller_in(root, ANA);
    for (i, (doc, group)) in case.grants.iter().enumerate() {
        if !case.lost_grants.contains(&i) {
            continue;
        }
        let who = Id(bruno.id);
        if *group == EDITING {
            let input = app::DocTakeEditInput { who };
            executor
                .execute::<app::DocTakeEdit>(client, root, ana, Some(ids[*doc]), &input)
                .await?;
        } else {
            let input = app::DocTakeReadInput { who };
            executor
                .execute::<app::DocTakeRead>(client, root, ana, Some(ids[*doc]), &input)
                .await?;
        }
    }
    let (editor, reader) = case.roles;
    let (lose_editor, lose_reader) = case.lost_roles;
    for (lose, role) in [
        (editor && lose_editor, "editor"),
        (reader && lose_reader, "reader"),
    ] {
        if lose {
            executor.take_role(client, root, ana, role, bruno).await?;
        }
    }
    Ok(())
}

/// What a refusal may look like: never "not authenticated" for a valid
/// delegation, never an internal error.
fn refusal(result: &Result<(), ExecError>) -> bool {
    matches!(
        result,
        Err(ExecError::Denied | ExecError::NotFound | ExecError::Conflict)
    )
}

/// How many of the agent's calls the model allowed and refused, per kind
/// (read, edit, copy): the run must see both of each, or it proves nothing.
#[derive(Default)]
struct Tally(std::cell::Cell<[[u32; 2]; 3]>);

impl Tally {
    fn count(&self, kind: usize, allowed: bool) {
        let mut seen = self.0.get();
        seen[kind][usize::from(allowed)] += 1;
        self.0.set(seen);
    }

    fn both_seen(&self) -> Result<(), Box<dyn Error>> {
        let seen = self.0.get();
        if seen.iter().flatten().any(|n| *n == 0) {
            return Err(format!("the agent's calls (refused, allowed) per kind: {seen:?}").into());
        }
        Ok(())
    }
}

/// One kind of call, by `who`, on Doc `i`: what it got against what the
/// model says.
fn agrees(what: &str, got: &Result<(), ExecError>, expected: bool) -> Result<(), Box<dyn Error>> {
    if expected && got.is_ok() {
        return Ok(());
    }
    if !expected && refusal(got) {
        return Ok(());
    }
    Err(format!("{what}: got {got:?}, the model says allowed = {expected}").into())
}

/// What every check of a case shares.
struct Ctx<'a> {
    executor: &'a Executor,
    root: aprumo::id::RootId,
    case: &'a Case,
    ids: &'a [u128],
    tally: &'a Tally,
}

/// Each kind of call by `who` (Bruno or his agent) on each Doc, against the
/// model; the agent's are counted.
async fn check_round(
    ctx: &Ctx<'_>,
    client: &mut Client,
    round: &str,
    who: (&str, Caller),
    expected: impl Fn(usize) -> [bool; 3],
) -> Result<(), Box<dyn Error>> {
    let (name, caller) = who;
    let agent = caller.actor.on_behalf_of.is_some();
    let (executor, root) = (ctx.executor, ctx.root);
    for (i, id) in ctx.ids.iter().enumerate() {
        let allowed = expected(i);
        if agent {
            for (kind, allowed) in allowed.iter().enumerate() {
                ctx.tally.count(kind, *allowed);
            }
        }
        let [reads, edits, copies] = allowed;
        let read = executor
            .read(client, root, caller, "Doc", *id)
            .await
            .map(|_| ());
        agrees(&format!("{round}, {name} reads d{i}"), &read, reads)?;
        let input = app::DocEditInput {
            body: format!("by {name}"),
        };
        let edit = executor
            .execute::<app::DocEdit>(client, root, caller, Some(*id), &input)
            .await
            .map(|_| ());
        agrees(&format!("{round}, {name} edits d{i}"), &edit, edits)?;
        let from = ctx.case.sources[i];
        let input = app::DocCopyInput {
            from: Id(ctx.ids[from]),
        };
        let copy = executor
            .execute::<app::DocCopy>(client, root, caller, Some(*id), &input)
            .await
            .map(|_| ());
        agrees(
            &format!("{round}, {name} copies d{from} into d{i}"),
            &copy,
            copies,
        )?;
    }
    Ok(())
}

/// One case, in its own root.
async fn check_case(
    executor: &Executor,
    client: &mut Client,
    root: aprumo::id::RootId,
    case: &Case,
    tally: &Tally,
) -> Result<(), Box<dyn Error>> {
    let (ids, bruno, agent) = build(executor, client, root, case).await?;
    let before = case.before();
    // The delegation Bruno asks for: refused whole if he lacks a group
    // ("do not escalate"); then he delegates what he holds of it.
    let (wants_editing, wants_reading) = case.wanted;
    let wanted = [wants_editing, wants_reading];
    let asked: Vec<&str> = (0..2).filter(|g| wanted[*g]).map(|g| GROUPS[g]).collect();
    let held: [bool; 2] = [0, 1].map(|g| wanted[g] && case.holds(&before, g));
    let given: Vec<&str> = (0..2).filter(|g| held[*g]).map(|g| GROUPS[g]).collect();
    let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    let bruno_caller = caller_in(root, bruno);
    if !asked.is_empty() && asked.len() != given.len() {
        let refused = executor
            .delegate(client, root, bruno_caller, agent, &asked, soon)
            .await;
        if !matches!(refused, Err(ExecError::Denied)) {
            return Err(format!("delegating {asked:?}: got {refused:?}, expected 403").into());
        }
    }
    let as_agent = Caller {
        root,
        actor: Actor {
            principal: agent,
            on_behalf_of: Some(Delegator::Person(bruno.id)),
        },
        step_up_at: None,
    };
    if given.is_empty() {
        // No delegation: the agent does not sign in, whatever it asks.
        let read = executor.read(client, root, as_agent, "Doc", ids[0]).await;
        if !matches!(read, Err(ExecError::Unauthenticated)) {
            return Err(format!("no delegation, the agent reads: {read:?}").into());
        }
    } else {
        executor
            .delegate(client, root, bruno_caller, agent, &given, soon)
            .await?;
    }
    let ctx = Ctx {
        executor,
        root,
        case,
        ids: &ids,
        tally,
    };
    for (round, holdings) in [("before", before), ("after", case.after())] {
        if round == "after" {
            take_back(executor, client, root, case, &ids, bruno).await?;
        }
        let h = &holdings;
        let person = |i| {
            [
                case.person_reads(h, i),
                case.person_edits(h, i),
                case.person_copies(h, i),
            ]
        };
        check_round(&ctx, client, round, ("Bruno", bruno_caller), person).await?;
        if given.is_empty() {
            continue;
        }
        let agent = |i| {
            [
                case.agent_reads(h, held, i),
                case.agent_edits(h, held, i),
                case.agent_copies(h, held, i),
            ]
        };
        check_round(&ctx, client, round, ("his agent", as_agent), agent).await?;
    }
    Ok(())
}

#[test]
fn an_agent_does_exactly_the_intersection() -> TestResult {
    equivalence(CASES)
}

#[test]
#[ignore = "perf job: the full equivalence run"]
fn an_agent_does_exactly_the_intersection_in_2000_cases() -> TestResult {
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
    let tally = Tally::default();
    let mut runner = TestRunner::new(Config::with_cases(cases));
    let outcome = runner.run(&case(), |case| {
        next_root.set(next_root.get() + 1);
        let root = aprumo::id::RootId::from_raw(next_root.get());
        let checked: TestResult = runtime.block_on(async {
            let mut client = db.connect_as(Role::App).await?;
            check_case(&executor, &mut client, root, &case, &tally).await
        });
        checked.map_err(|error| TestCaseError::fail(error.to_string()))
    });
    runtime.block_on(db.drop())?;
    outcome.map_err(|error| error.to_string())?;
    tally.both_seen()
}
