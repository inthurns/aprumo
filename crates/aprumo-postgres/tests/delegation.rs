//! Delegation on Postgres 17 (plan 0.4, C1): what a person's agent may do,
//! in Operations (on `self`, reading another Object, and through a nested
//! Operation) and reads, is exactly the intersection of design §12.1,
//! checked against a pure model (R21): allowed if, and only if, the person
//! is allowed (its roles and grants now, and the root policies), the
//! delegation names the group, and no `forbid` holds for the agent as an
//! `Agent`. A refusal answers the status of design §12, the same as for a
//! missing Object.

mod common;

use std::collections::BTreeSet;
use std::error::Error;

use aprumo::id::RootId;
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
        ops: [edit, copy, relay, touch, give_edit, give_read, give_touch, take_edit, take_read, take_touch],
    }}
    // `editing`, `reading` and `touching` on a subtree.
    define_link! { Editor: Doc -> Person, grant(editing), requires: [] }
    define_link! { Reader: Doc -> Person, grant(reading), requires: [] }
    define_link! { Toucher: Doc -> Person, grant(touching), requires: [] }
    // The Doc a Doc's `relay` touches.
    define_link! { Tie: Doc -> Doc, ref }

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
    // An Operation on `self` running a nested one (of another group) on
    // another Doc.
    define_operation! { relay on Doc, group: editing, agents: allow,
        uses: { to: self.links(Tie).to => read + doc.touch },
        apply: |_doc, _input, to| {
            for doc in to.iter() {
                doc.touch(DocTouchInput {});
            }
        },
    }
    define_operation! { touch on Doc, group: touching, agents: allow,
        apply: |doc, _input| doc.set_body("touched".to_owned()),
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
    define_operation! { give_touch on Doc, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + link(Toucher) },
        apply: |_doc, _input, who| who.link_toucher(),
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
    define_operation! { take_touch on Doc, group: granting,
        input: { who: Id },
        uses: { who: input.who => reference + unlink(Toucher) },
        apply: |_doc, _input, who| who.unlink_toucher(),
    }

    define_role! { owner: [editing, reading, touching, granting, admin] }
    define_role! { editor: [editing] }
    define_role! { reader: [reading] }
    define_role! { toucher: [touching] }

    catalog! {
        types: [Doc],
        links: [Editor, Reader, Toucher, Tie],
        operations: [
            doc.edit, doc.copy, doc.relay, doc.touch,
            doc.give_edit, doc.give_read, doc.give_touch,
            doc.take_edit, doc.take_read, doc.take_touch,
        ],
        roles: [owner, editor, reader, toucher],
        role_admin: admin,
    }
}

const ISSUER: &str = "https://idp.example";
/// Owns every root.
const ANA: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x300,
};
/// The person whose agent is checked (a fixed id: a root policy names him).
const BRUNO: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x301,
};

/// `principal` signed in to `root`, stepped up.
fn caller_in(root: RootId, principal: Principal) -> Caller {
    Caller {
        root,
        actor: Actor {
            principal,
            on_behalf_of: None,
        },
        step_up_at: Some(std::time::SystemTime::now()),
    }
}

/// Random cases of the equivalence in the `test` job (80, not 200 as in the
/// list equivalences: each case here builds a root and checks about 45
/// calls, about 1 s in a debug build); the `perf` job runs 2000.
const CASES: u32 = 80;
const FULL_CASES: u32 = 2_000;
/// The cases' roots take the raw ids just above this one, one each.
const FIRST_ROOT: u128 = 0x20_000;

/// The groups a delegation may name, by index.
const EDITING: usize = 0;
const READING: usize = 1;
const TOUCHING: usize = 2;
const GROUPS: [&str; 3] = ["editing", "reading", "touching"];
/// Bruno's role for each group.
const ROLES: [&str; 3] = ["editor", "reader", "toucher"];

/// A random root: Docs (each under an earlier one or at the top, open or
/// not, locked or not), the Doc each one's `copy` reads and `relay`
/// touches, Bruno's roles and grants, the root policies, what Bruno asks to
/// delegate, and which of his grants and roles he loses afterwards.
#[derive(Clone, Debug)]
struct Case {
    /// Per Doc: (parent, open, locked).
    docs: Vec<(Option<usize>, bool, bool)>,
    /// Per Doc: the Doc its `copy` reads.
    sources: Vec<usize>,
    /// Per Doc: the Doc its `relay` touches.
    relays: Vec<usize>,
    /// Bruno's roles, per group.
    roles: [bool; 3],
    /// Bruno's grants: (Doc, group).
    grants: BTreeSet<(usize, usize)>,
    /// Root policies, each on or off.
    policies: Policies,
    /// The groups Bruno asks to delegate.
    wanted: [bool; 3],
    /// After the first round: the grants Ana takes back (by index in
    /// `grants`), and the roles Bruno loses.
    lost_grants: BTreeSet<usize>,
    lost_roles: [bool; 3],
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
    /// `forbid` an `Agent` editing a locked Doc.
    forbid_agent_edit_locked: bool,
    /// `forbid` an `Agent` copying into a locked Doc.
    forbid_agent_copy_locked: bool,
    /// `forbid` an `Agent` touching a locked Doc (the nested Operation).
    forbid_agent_touch_locked: bool,
    /// `forbid` Bruno, by his principal, editing and touching: it denies
    /// his agent too (§12.1).
    forbid_bruno: bool,
}

fn case() -> impl proptest::strategy::Strategy<Value = Case> {
    use proptest::prelude::*;
    use proptest::sample::Index;
    let docs = prop::collection::vec(
        (
            any::<Index>(),
            any::<bool>(),
            any::<bool>(),
            any::<Index>(),
            any::<Index>(),
        ),
        1..=3,
    );
    let grants = prop::collection::vec((any::<Index>(), 0..3usize), 0..6);
    // Drawn towards what allows (roles held, groups delegated, few forbids,
    // few losses): an agent's `relay` is allowed only when three groups,
    // two Docs and five policies line up, which uniform draws rarely give.
    let mostly = || prop::array::uniform3(prop::bool::weighted(0.8));
    let seldom = || prop::array::uniform3(prop::bool::weighted(0.2));
    let policies = (
        any::<[bool; 2]>(),
        prop::array::uniform6(prop::bool::weighted(0.3)),
    );
    (
        docs,
        mostly(),
        grants,
        policies,
        mostly(),
        prop::collection::vec(any::<Index>(), 0..3),
        seldom(),
    )
        .prop_map(
            |(raw, roles, grants, (permits, forbids), wanted, lost_grants, lost_roles)| {
                let p = [
                    permits[0], permits[1], forbids[0], forbids[1], forbids[2], forbids[3],
                    forbids[4], forbids[5],
                ];
                let n = raw.len();
                let docs = raw
                    .iter()
                    .enumerate()
                    .map(|(i, (parent, open, locked, _, _))| {
                        let k = parent.index(i + 1);
                        ((k > 0).then(|| k - 1), *open, *locked)
                    })
                    .collect();
                let sources = raw.iter().map(|(_, _, _, s, _)| s.index(n)).collect();
                let relays = raw.iter().map(|(_, _, _, _, r)| r.index(n)).collect();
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
                    relays,
                    roles,
                    grants,
                    policies: Policies {
                        permit_read_open: p[0],
                        permit_edit_open: p[1],
                        forbid_read_locked: p[2],
                        forbid_agent_read_locked: p[3],
                        forbid_agent_edit_locked: p[4],
                        forbid_agent_copy_locked: p[5],
                        forbid_agent_touch_locked: p[6],
                        forbid_bruno: p[7],
                    },
                    wanted,
                    lost_grants,
                    lost_roles,
                }
            },
        )
}

/// Bruno as he is in one round: his roles and grants now.
#[derive(Clone, Debug)]
struct Holdings {
    roles: [bool; 3],
    grants: BTreeSet<(usize, usize)>,
}

/// An answer, as design §12 gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Ok,
    /// 403: the refusal depends on no Object.
    Denied,
    /// 404: `self` refused or missing.
    NotFound,
    /// 409: a target refused or missing.
    Conflict,
}

impl Status {
    fn of(result: &Result<(), ExecError>) -> Option<Self> {
        match result {
            Ok(()) => Some(Self::Ok),
            Err(ExecError::Denied) => Some(Self::Denied),
            Err(ExecError::NotFound) => Some(Self::NotFound),
            Err(ExecError::Conflict) => Some(Self::Conflict),
            Err(_) => None,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Ok => 0,
            Self::Denied => 1,
            Self::NotFound => 2,
            Self::Conflict => 3,
        }
    }

    fn unless(allowed: bool, refused: Self) -> Self {
        if allowed { Self::Ok } else { refused }
    }
}

/// Whom a round checks: Bruno, or his agent with the groups delegated.
#[derive(Clone, Copy, Debug)]
struct Asker {
    /// The groups delegated (all, for Bruno himself).
    delegated: [bool; 3],
    agent: bool,
}

impl Case {
    fn policies_text(&self, root: RootId) -> String {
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
        }
        if p.forbid_agent_copy_locked {
            text.push_str(r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"doc.copy", resource) when { resource.locked };"#);
        }
        if p.forbid_agent_touch_locked {
            text.push_str(r#"forbid(principal is Aprumo::Agent, action == Aprumo::Action::"doc.touch", resource) when { resource.locked };"#);
        }
        if p.forbid_bruno {
            let bruno = format!("{:032x}/{:032x}", root.raw(), BRUNO.id);
            for action in ["doc.edit", "doc.touch"] {
                text.push_str(&format!(
                    r#"forbid(principal, action == Aprumo::Action::"{action}", resource) when {{ principal == Aprumo::Person::"{bruno}" }};"#
                ));
            }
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
        Holdings {
            roles: [0, 1, 2].map(|g| self.roles[g] && !self.lost_roles[g]),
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
        h.roles[group] || h.grants.iter().any(|(_, g)| *g == group)
    }

    /// The group Bruno holds on Doc `i`: a role, or a grant on `i` or above.
    fn holds_on(&self, h: &Holdings, group: usize, i: usize) -> bool {
        let chain = self.chain(i);
        h.roles[group]
            || h.grants
                .iter()
                .any(|(d, g)| *g == group && chain.contains(d))
    }

    /// Whether the asker may call an Operation of `group` at all (else 403,
    /// before any Object): the delegation names the group, and the person
    /// holds it somewhere or a root `permit` names the Operation.
    fn callable(&self, h: &Holdings, who: Asker, group: usize, permitted: bool) -> bool {
        who.delegated[group] && (self.holds(h, group) || permitted)
    }

    /// Reading Doc `i`: the person reads it (its groups, the root
    /// policies), the delegation names `reading`, no `Agent` forbid.
    fn reads(&self, h: &Holdings, who: Asker, i: usize) -> bool {
        let p = self.policies;
        let person = (self.holds_on(h, READING, i) || (p.permit_read_open && self.open(i)))
            && !(p.forbid_read_locked && self.locked(i));
        let agent_forbidden = who.agent && p.forbid_agent_read_locked && self.locked(i);
        who.delegated[READING] && person && !agent_forbidden
    }

    /// Touching Doc `i` (the nested Operation of `relay`).
    fn touches(&self, h: &Holdings, who: Asker, i: usize) -> bool {
        let p = self.policies;
        let person = self.holds_on(h, TOUCHING, i) && !p.forbid_bruno;
        let agent_forbidden = who.agent && p.forbid_agent_touch_locked && self.locked(i);
        who.delegated[TOUCHING] && person && !agent_forbidden
    }

    fn read(&self, h: &Holdings, who: Asker, i: usize) -> Status {
        Status::unless(self.reads(h, who, i), Status::NotFound)
    }

    fn edit(&self, h: &Holdings, who: Asker, i: usize) -> Status {
        let p = self.policies;
        if !self.callable(h, who, EDITING, p.permit_edit_open) {
            return Status::Denied;
        }
        let person = (self.holds_on(h, EDITING, i) || (p.permit_edit_open && self.open(i)))
            && !p.forbid_bruno;
        let agent_forbidden = who.agent && p.forbid_agent_edit_locked && self.locked(i);
        Status::unless(person && !agent_forbidden, Status::NotFound)
    }

    fn copy(&self, h: &Holdings, who: Asker, i: usize) -> Status {
        let p = self.policies;
        if !self.callable(h, who, EDITING, false) {
            return Status::Denied;
        }
        let agent_forbidden = who.agent && p.forbid_agent_copy_locked && self.locked(i);
        if !self.holds_on(h, EDITING, i) || agent_forbidden {
            return Status::NotFound;
        }
        Status::unless(self.reads(h, who, self.sources[i]), Status::Conflict)
    }

    fn relay(&self, h: &Holdings, who: Asker, i: usize) -> Status {
        if !self.callable(h, who, EDITING, false) {
            return Status::Denied;
        }
        if !self.holds_on(h, EDITING, i) {
            return Status::NotFound;
        }
        let to = self.relays[i];
        Status::unless(
            self.reads(h, who, to) && self.touches(h, who, to),
            Status::Conflict,
        )
    }
}

/// Two cases run before the random ones. Everything allowed: Bruno holds
/// every group by a role and delegates them all, no policy. And every
/// refusal: two top Docs, Bruno holds `editing` by a grant on d0 only and
/// delegates just it, then loses the grant. The agent reads nothing (404),
/// edits d0 but not d1 (404), copies and relays from d0 into d1 only
/// through a target it cannot read (409), and after the loss calls nothing
/// of `editing` (403).
fn fixed_cases() -> [Case; 2] {
    let none = Policies {
        permit_read_open: false,
        permit_edit_open: false,
        forbid_read_locked: false,
        forbid_agent_read_locked: false,
        forbid_agent_edit_locked: false,
        forbid_agent_copy_locked: false,
        forbid_agent_touch_locked: false,
        forbid_bruno: false,
    };
    let allowed = Case {
        docs: vec![(None, false, false)],
        sources: vec![0],
        relays: vec![0],
        roles: [true; 3],
        grants: BTreeSet::new(),
        policies: none,
        wanted: [true; 3],
        lost_grants: BTreeSet::new(),
        lost_roles: [false; 3],
    };
    let refused = Case {
        docs: vec![(None, false, false), (None, false, false)],
        sources: vec![1, 0],
        relays: vec![1, 0],
        roles: [false; 3],
        grants: BTreeSet::from([(0, EDITING)]),
        policies: none,
        wanted: [true, false, false],
        lost_grants: BTreeSet::from([0]),
        lost_roles: [false; 3],
    };
    [allowed, refused]
}

/// What every check of a case shares.
struct Ctx<'a> {
    executor: &'a Executor,
    root: RootId,
    case: &'a Case,
    ids: &'a [u128],
    tally: &'a Tally,
}

/// The root of a case: Ana owns it (with the case's policies), Bruno and an
/// agent sign in, the Docs are written straight to storage, Bruno's roles
/// and grants are given by Ana. Returns the Docs' ids and the agent.
async fn build(
    executor: &Executor,
    client: &mut Client,
    root: RootId,
    case: &Case,
) -> Result<(Vec<u128>, Principal), Box<dyn Error>> {
    executor
        .create_root(
            client,
            root,
            &case.policies_text(root),
            ANA,
            "owner",
            Identity {
                iss: ISSUER,
                sub: "ana",
            },
        )
        .await?;
    let ana = caller_in(root, ANA);
    let root_text = common::uuid(root.raw());
    let tx = begin_root(client, root).await?;
    tx.execute(
        "INSERT INTO aprumo.objects (root, id, type, attrs)
         VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
        &[&root_text, &common::uuid(BRUNO.id)],
    )
    .await?;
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
    for (from, to) in case.relays.iter().enumerate() {
        tx.execute(
            "INSERT INTO aprumo.links (root, id, type, from_id, to_id)
             VALUES ($1::text::uuid, $2::text::uuid, 'Tie', $3::text::uuid, $4::text::uuid)",
            &[
                &root_text,
                &common::uuid(aprumo_postgres::new_id()?),
                &common::uuid(ids[from]),
                &common::uuid(ids[*to]),
            ],
        )
        .await?;
    }
    tx.commit().await?;
    // Bruno signs in (his agent needs it).
    executor
        .add_identity(
            client,
            root,
            ana,
            Identity {
                iss: ISSUER,
                sub: "bruno",
            },
            IdentityOf::Existing(BRUNO),
        )
        .await?;
    let (_, agent) = executor
        .add_identity(
            client,
            root,
            ana,
            Identity {
                iss: ISSUER,
                sub: "agent",
            },
            IdentityOf::New(PrincipalKind::Agent),
        )
        .await?;
    for (group, role) in ROLES.iter().enumerate() {
        if case.roles[group] {
            executor.give_role(client, root, ana, role, BRUNO).await?;
        }
    }
    for (doc, group) in &case.grants {
        grant(executor, client, root, ids[*doc], *group, true).await?;
    }
    Ok((ids, agent))
}

/// Ana gives (or takes back) Bruno's grant of `group` on `doc`.
async fn grant(
    executor: &Executor,
    client: &mut Client,
    root: RootId,
    doc: u128,
    group: usize,
    give: bool,
) -> Result<(), ExecError> {
    let ana = caller_in(root, ANA);
    let who = Id(BRUNO.id);
    let this = Some(doc);
    let done = match (group, give) {
        (EDITING, true) => {
            let input = app::DocGiveEditInput { who };
            executor
                .execute::<app::DocGiveEdit>(client, root, ana, this, &input)
                .await
        }
        (READING, true) => {
            let input = app::DocGiveReadInput { who };
            executor
                .execute::<app::DocGiveRead>(client, root, ana, this, &input)
                .await
        }
        (_, true) => {
            let input = app::DocGiveTouchInput { who };
            executor
                .execute::<app::DocGiveTouch>(client, root, ana, this, &input)
                .await
        }
        (EDITING, false) => {
            let input = app::DocTakeEditInput { who };
            executor
                .execute::<app::DocTakeEdit>(client, root, ana, this, &input)
                .await
        }
        (READING, false) => {
            let input = app::DocTakeReadInput { who };
            executor
                .execute::<app::DocTakeRead>(client, root, ana, this, &input)
                .await
        }
        (_, false) => {
            let input = app::DocTakeTouchInput { who };
            executor
                .execute::<app::DocTakeTouch>(client, root, ana, this, &input)
                .await
        }
    };
    done.map(|_| ())
}

/// Ana takes back the grants and roles Bruno loses.
async fn take_back(
    executor: &Executor,
    client: &mut Client,
    root: RootId,
    case: &Case,
    ids: &[u128],
) -> Result<(), Box<dyn Error>> {
    for (i, (doc, group)) in case.grants.iter().enumerate() {
        if case.lost_grants.contains(&i) {
            grant(executor, client, root, ids[*doc], *group, false).await?;
        }
    }
    for (group, role) in ROLES.iter().enumerate() {
        if case.roles[group] && case.lost_roles[group] {
            let ana = caller_in(root, ANA);
            executor.take_role(client, root, ana, role, BRUNO).await?;
        }
    }
    Ok(())
}

/// The statuses each kind of call (read, edit, copy, relay) can answer, in
/// the order of [`Status::index`]: a read is never 403 nor 409, an edit
/// never 409.
const POSSIBLE: [[bool; 4]; 4] = [
    [true, false, true, false],
    [true, true, true, false],
    [true, true, true, true],
    [true, true, true, true],
];

/// How many of the agent's calls the model gave each status, per kind of
/// call, and how many calls each case made: the run must see every status
/// a kind can answer, or it proves nothing. The random cases are also
/// counted apart from the fixed ones (`random`), so a generator that never
/// reaches a permit or a refusal shows even when the fixed cases cover it.
#[derive(Default)]
struct Tally {
    seen: std::cell::Cell<[[u32; 4]; 4]>,
    random_seen: std::cell::Cell<[[u32; 4]; 4]>,
    random: std::cell::Cell<bool>,
    calls: std::cell::Cell<u32>,
    cases: std::cell::Cell<u32>,
}

impl Tally {
    fn count(&self, kind: usize, status: Status) {
        let mut seen = self.seen.get();
        seen[kind][status.index()] += 1;
        self.seen.set(seen);
        if !self.random.get() {
            return;
        }
        let mut random_seen = self.random_seen.get();
        random_seen[kind][status.index()] += 1;
        self.random_seen.set(random_seen);
    }

    /// From here on, the calls counted come from random cases.
    fn random_cases_begin(&self) {
        self.random.set(true);
    }

    /// Whether the random cases alone gave, for each kind of call, at least
    /// one permit (200) and one refusal (403, 404 or 409). Printed always;
    /// required (`require`) only in the long run, where 2000 cases make a
    /// miss a generator fault, not bad luck.
    fn random_mixed(&self, require: bool) -> Result<(), Box<dyn Error>> {
        let random_seen = self.random_seen.get();
        let mixed = random_seen.iter().all(|counts| {
            let permits = counts[Status::Ok.index()];
            permits > 0 && counts.iter().sum::<u32>() > permits
        });
        println!(
            "delegation: the random cases alone, per kind and status: {random_seen:?} (permit and refusal in every kind: {mixed})"
        );
        if mixed || !require {
            return Ok(());
        }
        Err(format!(
            "the random cases miss a permit or a refusal in some kind (read, edit, copy, relay): {random_seen:?}"
        )
        .into())
    }

    fn call(&self) {
        self.calls.set(self.calls.get() + 1);
    }

    fn case(&self) {
        self.cases.set(self.cases.get() + 1);
    }

    fn all_seen(&self) -> Result<(), Box<dyn Error>> {
        let seen = self.seen.get();
        let missing = seen
            .iter()
            .zip(POSSIBLE)
            .any(|(counts, possible)| counts.iter().zip(possible).any(|(n, p)| p && *n == 0));
        if missing {
            return Err(format!(
                "the agent's calls per kind (read, edit, copy, relay) and status (ok, 403, 404, 409): {seen:?}"
            )
            .into());
        }
        println!(
            "delegation: {} cases, {} checked calls ({} per case), the agent's per kind and status: {seen:?}",
            self.cases.get(),
            self.calls.get(),
            self.calls.get() / self.cases.get().max(1),
        );
        Ok(())
    }
}

/// Checks that `got` is the status the model `expected` (by equality).
fn agrees(what: &str, got: &Result<(), ExecError>, expected: Status) -> Result<(), Box<dyn Error>> {
    if Status::of(got) == Some(expected) {
        return Ok(());
    }
    Err(format!("{what}: got {got:?}, the model says {expected:?}").into())
}

/// The four calls on Doc `i`, by `caller`: `self` (or the Doc a target
/// names) may be replaced by a missing id.
#[derive(Clone, Copy)]
enum Call {
    Read,
    Edit,
    Copy,
    Relay,
}

const CALLS: [Call; 4] = [Call::Read, Call::Edit, Call::Copy, Call::Relay];

/// Runs `call` by `caller` on `this`, with `other` as the Doc `copy`
/// reads (`relay` touches the Doc `this` ties to).
async fn call(
    executor: &Executor,
    client: &mut Client,
    root: RootId,
    caller: Caller,
    call: Call,
    this: u128,
    other: u128,
) -> Result<(), ExecError> {
    let done = match call {
        Call::Read => {
            return executor
                .read(client, root, caller, "Doc", this)
                .await
                .map(|_| ());
        }
        Call::Edit => {
            let input = app::DocEditInput {
                body: "edited".to_owned(),
            };
            executor
                .execute::<app::DocEdit>(client, root, caller, Some(this), &input)
                .await
        }
        Call::Copy => {
            let input = app::DocCopyInput { from: Id(other) };
            executor
                .execute::<app::DocCopy>(client, root, caller, Some(this), &input)
                .await
        }
        Call::Relay => {
            let input = app::DocRelayInput {};
            executor
                .execute::<app::DocRelay>(client, root, caller, Some(this), &input)
                .await
        }
    };
    done.map(|_| ())
}

/// Each call by `caller` (Bruno or his agent) on each Doc, against the
/// model; a refused call is repeated on a missing Object (a missing `self`,
/// or a missing target when the target refused it) and must answer the
/// same. The agent's calls are counted.
async fn check_round(
    ctx: &Ctx<'_>,
    client: &mut Client,
    round: &str,
    h: &Holdings,
    who: Asker,
    caller: Caller,
) -> Result<(), Box<dyn Error>> {
    let (executor, root, case) = (ctx.executor, ctx.root, ctx.case);
    let name = if who.agent { "his agent" } else { "Bruno" };
    for (i, id) in ctx.ids.iter().enumerate() {
        for (kind, what) in CALLS.into_iter().enumerate() {
            let (expected, other) = match what {
                Call::Read => (case.read(h, who, i), *id),
                Call::Edit => (case.edit(h, who, i), *id),
                Call::Copy => (case.copy(h, who, i), ctx.ids[case.sources[i]]),
                Call::Relay => (case.relay(h, who, i), ctx.ids[case.relays[i]]),
            };
            if who.agent {
                ctx.tally.count(kind, expected);
            }
            let label = format!("{round}, {name}, call {kind} on d{i}");
            ctx.tally.call();
            let got = call(executor, client, root, caller, what, *id, other).await;
            agrees(&label, &got, expected)?;
            if expected == Status::Ok {
                continue;
            }
            // `relay`'s target is the Doc `self` ties to, not one the
            // caller names: only a missing `self` is asked for.
            if matches!(what, Call::Relay) && expected == Status::Conflict {
                continue;
            }
            let missing = aprumo_postgres::new_id()?;
            let (this, other) = if expected == Status::Conflict {
                (*id, missing)
            } else {
                (missing, other)
            };
            ctx.tally.call();
            let got = call(executor, client, root, caller, what, this, other).await;
            agrees(&format!("{label}, on a missing Object"), &got, expected)?;
        }
    }
    Ok(())
}

/// The groups Bruno delegated to `agent`, as stored.
async fn stored(
    client: &mut Client,
    root: RootId,
    agent: Principal,
) -> Result<Option<BTreeSet<String>>, Box<dyn Error>> {
    let tx = begin_root(client, root).await?;
    let found = aprumo_postgres::roles::delegation(&tx, root, BRUNO, agent).await?;
    tx.commit().await?;
    Ok(found.map(|d| d.groups))
}

/// One case, in its own root.
async fn check_case(
    executor: &Executor,
    client: &mut Client,
    root: RootId,
    case: &Case,
    tally: &Tally,
) -> Result<(), Box<dyn Error>> {
    tally.case();
    let (ids, agent) = build(executor, client, root, case).await?;
    let before = case.before();
    // The delegation Bruno asks for: refused whole if he lacks a group
    // ("do not escalate"), writing nothing; then he delegates what he holds
    // of it.
    let asked: Vec<&str> = (0..3)
        .filter(|g| case.wanted[*g])
        .map(|g| GROUPS[g])
        .collect();
    let held: [bool; 3] = [0, 1, 2].map(|g| case.wanted[g] && case.holds(&before, g));
    let given: Vec<&str> = (0..3).filter(|g| held[*g]).map(|g| GROUPS[g]).collect();
    let soon = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    let bruno = caller_in(root, BRUNO);
    if !asked.is_empty() && asked.len() != given.len() {
        let refused = executor
            .delegate(client, root, bruno, agent, &asked, soon)
            .await;
        if !matches!(refused, Err(ExecError::Denied)) {
            return Err(format!("delegating {asked:?}: got {refused:?}, expected 403").into());
        }
        let left = stored(client, root, agent).await?;
        if left.is_some() {
            return Err(format!("a refused delegation left {left:?}").into());
        }
    }
    let as_agent = Caller {
        root,
        actor: Actor {
            principal: agent,
            on_behalf_of: Some(Delegator::Person(BRUNO.id)),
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
            .delegate(client, root, bruno, agent, &given, soon)
            .await?;
    }
    let ctx = Ctx {
        executor,
        root,
        case,
        ids: &ids,
        tally,
    };
    let himself = Asker {
        delegated: [true; 3],
        agent: false,
    };
    let his_agent = Asker {
        delegated: held,
        agent: true,
    };
    for (round, holdings) in [("before", before), ("after", case.after())] {
        if round == "after" {
            take_back(executor, client, root, case, &ids).await?;
        }
        check_round(&ctx, client, round, &holdings, himself, bruno).await?;
        if !given.is_empty() {
            check_round(&ctx, client, round, &holdings, his_agent, as_agent).await?;
        }
    }
    Ok(())
}

#[test]
fn an_agent_does_exactly_the_intersection() -> TestResult {
    // The random cases' own coverage is printed, not required: 80 cases
    // may miss it by chance (D-0173).
    equivalence(CASES, false)
}

#[test]
#[ignore = "perf job: the full equivalence run"]
fn an_agent_does_exactly_the_intersection_in_2000_cases() -> TestResult {
    equivalence(FULL_CASES, true)
}

/// `require_random`: whether the random cases alone must give a permit and
/// a refusal in every kind of call.
fn equivalence(cases: u32, require_random: bool) -> TestResult {
    use proptest::test_runner::{Config, TestCaseError, TestRunner};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let db = runtime.block_on(TestDb::fresh())?;
    let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
    let next_root = std::cell::Cell::new(FIRST_ROOT);
    let tally = Tally::default();
    // Two fixed cases first: every status of every kind of call is seen,
    // whatever the random ones draw.
    let fixed: TestResult = fixed_cases().iter().try_for_each(|case| {
        next_root.set(next_root.get() + 1);
        let root = RootId::from_raw(next_root.get());
        runtime.block_on(async {
            let mut client = db.connect_as(Role::App).await?;
            check_case(&executor, &mut client, root, case, &tally).await
        })
    });
    if let Err(error) = fixed {
        runtime.block_on(db.drop())?;
        return Err(error);
    }
    tally.random_cases_begin();
    // Nothing is persisted (no source file is known here): a failure
    // prints its minimal case, which a fixed case can then replay.
    let config = Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    };
    let mut runner = TestRunner::new(config);
    let outcome = runner.run(&case(), |case| {
        next_root.set(next_root.get() + 1);
        let root = RootId::from_raw(next_root.get());
        let checked: TestResult = runtime.block_on(async {
            let mut client = db.connect_as(Role::App).await?;
            check_case(&executor, &mut client, root, &case, &tally).await
        });
        checked.map_err(|error| TestCaseError::fail(error.to_string()))
    });
    runtime.block_on(db.drop())?;
    outcome.map_err(|error| error.to_string())?;
    tally.all_seen()?;
    tally.random_mixed(require_random)
}
