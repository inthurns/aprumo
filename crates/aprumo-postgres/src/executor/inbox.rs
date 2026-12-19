//! Messages of `deliver` and the inbox.
//!
//! A message is an Object of the base (`aprumo.Message`, no parent) with a
//! Link to its person (`aprumo.MessageTo`) and one to the Object it is
//! about (`aprumo.MessageAbout`). It keeps the names of the attributes it
//! shows, never their values: each read shows them as they are then, and
//! only when its person may read the Object then. Only the worker writes
//! one (migration 0016); its person reads it, marks it read and archives
//! it, and nobody else learns it exists.
// Refs: plan 0.3; R3: D9; RV-33.

use std::collections::{BTreeMap, BTreeSet};

use aprumo::authz;
use aprumo::decl::TypeMeta;
use aprumo::handler::{EventAt, INBOX_OWN_GROUP};
use aprumo::id::RootId;
use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::provenance::{Authors, Provenance};
use aprumo::run::{Loaded, Value};
use aprumo::wire::{EncodeError, encode_object};
use serde_json::{Value as Json, json};
use tokio_postgres::{Client, Transaction};

use super::{
    Authority, Caller, ExecError, Executor, ListFrom, Once, Outcome, Scope, ancestors, claim,
    remember, same_root, snake,
};
use crate::{begin_root, begin_root_read_only, chain, new_id, parse_uuid, roles, uuid_text};

/// The type of a message.
pub const MESSAGE_TYPE: &str = "aprumo.Message";
/// The Link from a message to its person.
pub const MESSAGE_TO: &str = "aprumo.MessageTo";
/// The Link from a message to the Object it is about.
pub const MESSAGE_ABOUT: &str = "aprumo.MessageAbout";
/// The read model of one's own messages (`GET /r/{root}/views/aprumo.inbox`).
pub const INBOX: &str = "aprumo.inbox";
/// Most messages one page of the inbox shows. Each is one or two Cedar
/// decisions (what it is about, read again).
pub const INBOX_MAX_PAGE: usize = 50;
/// The Event of a message delivered.
pub const DELIVERED_EVENT: &str = "aprumo.message.delivered";
/// The Event of a message marked read (`aprumo.message.read`).
pub const READ_EVENT: &str = "aprumo.message.read";
/// The Event of a message archived (`aprumo.message.archive`).
pub const ARCHIVE_EVENT: &str = "aprumo.message.archive";
/// The operation a delivery's idempotency key is kept under.
const DELIVER_OPERATION: &str = "aprumo.message.deliver";
/// The operation of a run's key for its `aprumo.message.delivered`.
const DELIVERED_RUN: &str = "aprumo.message.delivered";

/// A message, as its person reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// Its id.
    pub id: u128,
    /// The handler that delivered it.
    pub kind: String,
    /// Marked read by its person.
    pub read: bool,
    /// Archived by its person (out of the inbox, still readable).
    pub archived: bool,
    /// What it is about, as its person may see it now: `None` when the
    /// person may not even reference it any more.
    pub subject: Option<MessageSubject>,
}

/// The Object a message is about, read with its person's authorization.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageSubject {
    /// Its type.
    pub type_name: &'static str,
    /// Its id, and the attributes the message names that the person may
    /// read now (none, when it may only reference the Object).
    pub object: Loaded,
    /// The same, as a read shows it (`id`, `attrs`, `provenance`).
    shown: Json,
}

impl Message {
    /// What a read of the message answers: `id`, `kind`, `read`,
    /// `archived` and `subject` (`null`, or the Object's `id`, `type`, the
    /// attributes the message names, read now, and their provenance, as
    /// any read shows it).
    pub fn to_json(&self) -> Json {
        let subject = match &self.subject {
            None => Json::Null,
            Some(subject) => {
                let mut object = subject.shown.clone();
                if let Some(map) = object.as_object_mut() {
                    map.insert("type".to_owned(), json!(subject.type_name));
                }
                object
            }
        };
        json!({
            "id": uuid_text(self.id),
            "kind": self.kind,
            "read": self.read,
            "archived": self.archived,
            "subject": subject,
        })
    }
}

/// One page of the inbox, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct InboxPage {
    /// The messages.
    pub rows: Vec<Message>,
    /// Where the next page starts (the last message shown), when more
    /// remain.
    pub next: Option<u128>,
}

/// Whether a delivery's person may receive it.
// Refs: plan 0.3; RV-33.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recipient {
    /// A person who may read every Object the handler read and reference
    /// what the message is about.
    Reads,
    /// A person who may not: the run is skipped.
    Unreadable,
    /// Not a person of the root: the run is refused.
    NotAPerson,
}

/// A message the worker writes, in the run's transaction.
pub(crate) struct MessageDraft<'a> {
    /// The handler.
    pub(crate) handler: &'static str,
    /// The attributes it shows.
    pub(crate) fields: &'static [&'static str],
    /// Its person.
    pub(crate) to: u128,
    /// What it is about (the handler's `self`).
    pub(crate) subject: u128,
    /// Who acts (the causer, or the base for the handler's owner).
    pub(crate) actor: Actor,
    /// The authors of what the message holds: who acts and the authors of
    /// everything the handler read.
    // Refs: plan 0.3; D12.
    pub(crate) authors: &'a Authors,
    /// The authors of the Link its person was reached by: who chose whom
    /// it goes to.
    // Refs: review R4-1.
    pub(crate) to_authors: Authors,
    /// The base's idempotency key of this delivery.
    // Refs: D3.
    pub(crate) once: Once<'a>,
}

/// The one Event of a run's deliveries.
// Refs: final review of 0.3, B1.
pub(crate) struct Delivered<'a> {
    /// The handler.
    pub(crate) handler: &'static str,
    /// The Event that woke it.
    pub(crate) at: EventAt,
    /// What the messages are about (the handler's `self`).
    pub(crate) subject: u128,
    /// Who acts.
    pub(crate) actor: Actor,
    /// Each message written: its id, its person, its key.
    pub(crate) written: &'a [(u128, u128, Once<'a>)],
    /// The run's own key: the Event is written once per run, however many
    /// times the run comes back.
    // Refs: round 1 of the review of PR #35; DX 2.
    pub(crate) once: Once<'a>,
}

impl Executor {
    /// Whether `to` is a person of the root who may read each Object in
    /// `read` (what the handler read), reference (or read) `subject`, and
    /// reference every other Object in `taken` (what the handler took only
    /// to reference), by its own roles, grants
    /// and the root policies, now. A person (`aprumo.Principal`) the
    /// handler took has no permissions of a type: none is asked of it.
    pub(crate) async fn recipient_reads(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        to: u128,
        subject: u128,
        read: &BTreeSet<u128>,
        taken: &BTreeSet<u128>,
    ) -> Result<Recipient, ExecError> {
        let Some(row) = self.read_row(tx, root, to, None).await? else {
            return Ok(Recipient::NotAPerson);
        };
        let person = row.type_name == roles::PRINCIPAL_TYPE
            && row.attrs.get("kind")
                == Some(&Value::Text(PrincipalKind::Person.as_str().to_owned()));
        if !person {
            return Ok(Recipient::NotAPerson);
        }
        let person = Principal {
            kind: PrincipalKind::Person,
            id: to,
        };
        let mut scope = self.person_scope(tx, root, person).await?;
        let mut ids: BTreeSet<u128> = read.union(taken).copied().collect();
        ids.insert(subject);
        for id in ids {
            let needs = if read.contains(&id) {
                Sees::Read
            } else {
                Sees::Reference
            };
            let Some(row) = self.read_row(tx, root, id, None).await? else {
                return Ok(Recipient::Unreadable);
            };
            let Some(meta) = self.type_meta(&row.type_name) else {
                // Only a person taken to reference is passed over; any
                // other Object of the base is never shown to a recipient.
                let a_person = row.type_name == roles::PRINCIPAL_TYPE
                    && needs == Sees::Reference
                    && id != subject;
                if a_person {
                    continue;
                }
                return Ok(Recipient::Unreadable);
            };
            let object = Loaded {
                id,
                attrs: row.attrs,
                provenance: row.provenance,
            };
            if !self.sees(&mut scope, person, meta, &object, needs).await? {
                return Ok(Recipient::Unreadable);
            }
        }
        Ok(Recipient::Reads)
    }

    /// Writes one message (its Object and its two Links), once per key: a
    /// second run of the same delivery writes nothing (`None`). No Event:
    /// the worker writes one per run that asked for deliveries
    /// ([`Executor::deliveries_event`]), whoever got a message, so the
    /// count of the root's Events never depends on who may read.
    // Refs: final review of 0.3, B1; M2 (recipient_reads).
    pub(crate) async fn write_message(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        draft: MessageDraft<'_>,
    ) -> Result<Option<u128>, ExecError> {
        let MessageDraft {
            handler,
            fields,
            to,
            subject,
            actor,
            authors,
            to_authors,
            once,
        } = draft;
        if claim(tx, root, actor, DELIVER_OPERATION, Some(to), once)
            .await?
            .is_some()
        {
            return Ok(None);
        }
        let id = new_id()?;
        let origin = roles::origin_of(actor);
        let written = Provenance {
            origin,
            authors: authors.clone(),
            by: Some(actor.principal),
        };
        let meta = written.to_json();
        let attr_meta = json!({ "kind": meta, "fields": meta, "read": meta, "archived": meta });
        let attrs = json!({ "kind": handler, "fields": fields, "read": false, "archived": false });
        let root_text = uuid_text(root.raw());
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, parent, attrs, attr_meta)
             VALUES ($1::text::uuid, $2::text::uuid, $3, NULL, $4, $5)",
            &[
                &root_text,
                &uuid_text(id),
                &MESSAGE_TYPE,
                &attrs,
                &attr_meta,
            ],
        )
        .await?;
        let mut chosen = to_authors;
        chosen.extend(authors);
        let to_meta = Provenance {
            origin,
            authors: chosen,
            by: Some(actor.principal),
        };
        for (link, target, provenance) in [
            (MESSAGE_TO, to, to_meta.to_json()),
            (MESSAGE_ABOUT, subject, meta.clone()),
        ] {
            tx.execute(
                "INSERT INTO aprumo.links (root, id, type, from_id, to_id, provenance)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid, $5::text::uuid, $6)",
                &[
                    &root_text,
                    &uuid_text(new_id()?),
                    &link,
                    &uuid_text(id),
                    &uuid_text(target),
                    &provenance,
                ],
            )
            .await?;
        }
        Ok(Some(id))
    }

    /// The one Event of a run that asked for deliveries
    /// (`aprumo.message.delivered`), written whoever got a message: the
    /// handler, what the messages are about, and the messages written
    /// with their persons (ids, `,`-separated, in the same order; none
    /// when nobody could read). Then each message written keeps this
    /// Event's seq under its key. A run that comes back after its Event
    /// was written (its key already claimed) writes none, and keeps the
    /// messages it wrote now under that Event's seq: whether a run writes
    /// the Event depends on the run's key, never on who got a message.
    /// Returns the Event's seq, if written.
    pub(crate) async fn deliveries_event(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        delivered: Delivered<'_>,
    ) -> Result<Option<u64>, ExecError> {
        let Delivered {
            handler,
            at,
            subject,
            actor,
            written,
            once,
        } = delivered;
        if let Some(first) = claim(tx, root, actor, DELIVERED_RUN, Some(subject), once).await? {
            // The run came back: its Event is written. A message it wrote
            // now (to someone who could not read the first time) is kept
            // under that Event, and no Event is added.
            for (id, _, once) in written {
                remember(
                    tx,
                    root,
                    actor,
                    DELIVER_OPERATION,
                    *once,
                    Outcome {
                        event: first.event,
                        created: Some(*id),
                    },
                )
                .await?;
            }
            return Ok(None);
        }
        let cause = match at {
            EventAt::Seq(seq) => Some(seq),
            EventAt::Tick(_) => None,
        };
        let list = |pick: fn(&(u128, u128, Once<'_>)) -> u128| {
            written
                .iter()
                .map(|w| uuid_text(pick(w)))
                .collect::<Vec<String>>()
                .join(",")
        };
        let fields_text = BTreeMap::from([
            ("handler".to_owned(), handler.as_bytes().to_vec()),
            ("subject".to_owned(), uuid_text(subject).into_bytes()),
            ("messages".to_owned(), list(|w| w.0).into_bytes()),
            ("to".to_owned(), list(|w| w.1).into_bytes()),
        ]);
        let event = chain::append(
            tx,
            root,
            roles::structural_draft(DELIVERED_EVENT, actor, cause, fields_text),
        )
        .await?;
        remember(
            tx,
            root,
            actor,
            DELIVERED_RUN,
            once,
            Outcome {
                event: event.header.seq,
                created: None,
            },
        )
        .await?;
        for (id, _, once) in written {
            remember(
                tx,
                root,
                actor,
                DELIVER_OPERATION,
                *once,
                Outcome {
                    event: event.header.seq,
                    created: Some(*id),
                },
            )
            .await?;
        }
        Ok(Some(event.header.seq))
    }

    /// One page of the caller's own inbox (`aprumo.inbox`): its messages
    /// not archived, newest first, after `from`. Read-only.
    ///
    /// "Newest" is the order of the messages' ids (UUIDv7: the millisecond
    /// they were written, then random bits): two messages of the same
    /// millisecond come in either order, the same on every page. Archived
    /// messages are passed over in the scan (index `message_to`), so a
    /// page costs the person's archived messages newer than it.
    ///
    /// Only a person, not through an agent (agents never read an inbox in
    /// 0.3), with a role that includes `aprumo.inbox_own`: anyone else is
    /// `Denied` before any message is looked at. Nobody lists another's
    /// messages.
    pub async fn inbox(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        from: ListFrom,
    ) -> Result<InboxPage, ExecError> {
        same_root(root, caller)?;
        let tx = begin_root_read_only(client, root).await?;
        roles::lock_memberships(&tx, root, false).await?;
        let person = self.inbox_holder(&tx, root, caller).await?;
        let after = match from {
            ListFrom::Start => None,
            ListFrom::After(id) => Some(uuid_text(id)),
            ListFrom::BadCursor => return Err(ExecError::BadCursor),
        };
        let limit = i64::try_from(INBOX_MAX_PAGE + 1).map_err(|_| ExecError::BadCursor)?;
        let rows = tx
            .query(
                "SELECT o.id::text, o.attrs FROM aprumo.links l
                 JOIN aprumo.objects o ON o.root = l.root AND o.id = l.from_id
                 WHERE l.root = $1::text::uuid AND l.type = $2 AND l.to_id = $3::text::uuid
                   AND o.type = $4 AND o.attrs -> 'archived' = 'false'::jsonb
                   AND ($5::text IS NULL OR l.from_id < $5::text::uuid)
                 ORDER BY l.from_id DESC
                 LIMIT $6",
                &[
                    &uuid_text(root.raw()),
                    &MESSAGE_TO,
                    &uuid_text(person.id),
                    &MESSAGE_TYPE,
                    &after,
                    &limit,
                ],
            )
            .await?;
        let more = rows.len() > INBOX_MAX_PAGE;
        let mut scope = self.person_scope(&tx, root, person).await?;
        let mut page = Vec::with_capacity(rows.len().min(INBOX_MAX_PAGE));
        for row in rows.iter().take(INBOX_MAX_PAGE) {
            let id: String = row.try_get(0)?;
            let id = parse_uuid(&id).ok_or(ExecError::NotFound)?;
            let attrs: Json = row.try_get(1)?;
            page.push(
                self.shown(&tx, root, &mut scope, person, id, &attrs)
                    .await?,
            );
        }
        let next = if more {
            page.last().map(|m| m.id)
        } else {
            None
        };
        drop(scope);
        tx.commit().await?;
        Ok(InboxPage { rows: page, next })
    }

    /// One of the caller's messages, archived or not. Read-only. The same
    /// gate as [`Executor::inbox`] (`Denied` first); a message of another
    /// person, or none: the same `NotFound`.
    pub async fn message(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        id: u128,
    ) -> Result<Message, ExecError> {
        same_root(root, caller)?;
        let tx = begin_root_read_only(client, root).await?;
        roles::lock_memberships(&tx, root, false).await?;
        let person = self.inbox_holder(&tx, root, caller).await?;
        let attrs = own_message(&tx, root, person, id, false).await?;
        let mut scope = self.person_scope(&tx, root, person).await?;
        let message = self
            .shown(&tx, root, &mut scope, person, id, &attrs)
            .await?;
        drop(scope);
        tx.commit().await?;
        Ok(message)
    }

    /// `aprumo.message.read`: the caller marks one of its messages read.
    /// Already read: `Conflict`. Not its own, or none: `NotFound` (after
    /// the gate of [`Executor::inbox`]). Returns the seq of its Event.
    pub async fn read_message(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        id: u128,
    ) -> Result<u64, ExecError> {
        self.mark_message(client, root, caller, id, "read", READ_EVENT)
            .await
    }

    /// `aprumo.message.archive`: the caller archives one of its messages
    /// (out of its inbox, still readable). Already archived: `Conflict`.
    /// Not its own, or none: `NotFound`. Returns the seq of its Event.
    pub async fn archive_message(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        id: u128,
    ) -> Result<u64, ExecError> {
        self.mark_message(client, root, caller, id, "archived", ARCHIVE_EVENT)
            .await
    }

    async fn mark_message(
        &self,
        client: &mut Client,
        root: RootId,
        caller: Caller,
        id: u128,
        attr: &'static str,
        kind: &'static str,
    ) -> Result<u64, ExecError> {
        same_root(root, caller)?;
        let tx = begin_root(client, root).await?;
        roles::lock_memberships(&tx, root, false).await?;
        let person = self.inbox_holder(&tx, root, caller).await?;
        let attrs = own_message(&tx, root, person, id, true).await?;
        if attrs.get(attr) != Some(&Json::Bool(false)) {
            return Err(ExecError::Conflict);
        }
        tx.execute(
            "UPDATE aprumo.objects SET attrs = jsonb_set(attrs, ARRAY[$3::text], 'true'::jsonb)
             WHERE root = $1::text::uuid AND id = $2::text::uuid",
            &[&uuid_text(root.raw()), &uuid_text(id), &attr],
        )
        .await?;
        let fields = BTreeMap::from([("message".to_owned(), uuid_text(id).into_bytes())]);
        let event = chain::append(
            &tx,
            root,
            roles::structural_draft(kind, caller.actor, None, fields),
        )
        .await?;
        tx.commit().await?;
        Ok(event.header.seq)
    }

    /// The person whose inbox the caller reads: itself, a person acting on
    /// its own (no agent), with a role that includes `aprumo.inbox_own`.
    /// Anyone else: `Denied`, whatever message is asked for.
    async fn inbox_holder(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        caller: Caller,
    ) -> Result<Principal, ExecError> {
        let actor = caller.actor;
        // Who calls is authenticated first: an agent with no valid
        // delegation is not authenticated (design §12.1), before the
        // refusal of agents.
        let authority = self.authority(tx, root, caller).await?;
        if actor.principal.kind != PrincipalKind::Person || actor.on_behalf_of.is_some() {
            return Err(ExecError::Denied);
        }
        let holds = authority
            .roles
            .iter()
            .any(|r| self.catalog.groups_of_role(r).contains(&INBOX_OWN_GROUP));
        if !holds {
            return Err(ExecError::Denied);
        }
        Ok(actor.principal)
    }

    /// Authorization as `person` alone, by its own roles and grants, as
    /// in a direct read.
    async fn person_scope<'a, 't>(
        &self,
        tx: &'a Transaction<'t>,
        root: RootId,
        person: Principal,
    ) -> Result<Scope<'a, 't>, ExecError> {
        let authority = Authority {
            holder: person,
            roles: roles::load(tx, root, person).await?,
            delegated: None,
            agent: None,
            grants: None,
        };
        Ok(Scope {
            tx,
            root,
            caller: authz::Caller {
                principal: person,
                root,
                roles: authority.roles,
                delegated: None,
            },
            agent: None,
            policies: self.policies(tx, root).await?,
            held: BTreeMap::new(),
            cedar_links: BTreeMap::new(),
            entry: aprumo::authz::Entry::Direct,
        })
    }

    /// An Object of an app type, with its type; `None` when there is none
    /// (or it is the base's).
    async fn object_of(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        id: u128,
    ) -> Result<Option<(&'static TypeMeta, Loaded)>, ExecError> {
        let Some(row) = self.read_row(tx, root, id, None).await? else {
            return Ok(None);
        };
        let Some(meta) = self.type_meta(&row.type_name) else {
            return Ok(None);
        };
        Ok(Some((
            meta,
            Loaded {
                id,
                attrs: row.attrs,
                provenance: row.provenance,
            },
        )))
    }

    /// Whether `person` (its scope) may read, or at least reference, the
    /// Object.
    async fn sees(
        &self,
        scope: &mut Scope<'_, '_>,
        person: Principal,
        meta: &'static TypeMeta,
        object: &Loaded,
        needs: Sees,
    ) -> Result<bool, ExecError> {
        let ancestry = ancestors(scope.tx, scope.root, object.id).await?;
        let held = self
            .grants_on(scope.tx, scope.root, person, None, &ancestry)
            .await?;
        scope.held.insert(object.id, held);
        let read = format!("{}.read", snake(meta.name));
        let reads = self
            .allows(scope, &read, meta, object, &[], BTreeMap::new())
            .await?;
        if reads || needs == Sees::Read {
            return Ok(reads);
        }
        let reference = format!("{}.reference", snake(meta.name));
        self.allows(scope, &reference, meta, object, &[], BTreeMap::new())
            .await
    }

    /// A message as `person` sees it now: what it is about read again with
    /// its authorization, showing only the attributes the message names.
    async fn shown(
        &self,
        tx: &Transaction<'_>,
        root: RootId,
        scope: &mut Scope<'_, '_>,
        person: Principal,
        id: u128,
        attrs: &Json,
    ) -> Result<Message, ExecError> {
        // What the worker wrote, as migration 0016 holds it: a value that
        // does not read is an error naming the attribute, never a default
        // (R13).
        let flag = |name: &'static str| {
            attrs
                .get(name)
                .and_then(Json::as_bool)
                .ok_or(ExecError::StoredValue { attr: name })
        };
        let kind = attrs
            .get("kind")
            .and_then(Json::as_str)
            .ok_or(ExecError::StoredValue { attr: "kind" })?
            .to_owned();
        let listed = attrs
            .get("fields")
            .and_then(Json::as_array)
            .ok_or(ExecError::StoredValue { attr: "fields" })?;
        let mut fields: BTreeSet<&str> = BTreeSet::new();
        for field in listed {
            fields.insert(
                field
                    .as_str()
                    .ok_or(ExecError::StoredValue { attr: "fields" })?,
            );
        }
        let about = tx
            .query_opt(
                "SELECT to_id::text FROM aprumo.links
                 WHERE root = $1::text::uuid AND type = $2 AND from_id = $3::text::uuid",
                &[&uuid_text(root.raw()), &MESSAGE_ABOUT, &uuid_text(id)],
            )
            .await?
            .ok_or(ExecError::StoredValue { attr: "about" })?;
        let about = parse_uuid(&about.try_get::<_, String>(0)?)
            .ok_or(ExecError::StoredValue { attr: "about" })?;
        let mut subject = None;
        if let Some((meta, object)) = self.object_of(tx, root, about).await? {
            subject = self
                .subject_seen(scope, person, meta, object, &fields)
                .await?;
        }
        Ok(Message {
            id,
            kind,
            read: flag("read")?,
            archived: flag("archived")?,
            subject,
        })
    }

    /// What `person` may see now of the Object a message is about: the
    /// named attributes when it reads it, none when it only references
    /// it, nothing at all otherwise.
    async fn subject_seen(
        &self,
        scope: &mut Scope<'_, '_>,
        person: Principal,
        meta: &'static TypeMeta,
        object: Loaded,
        fields: &BTreeSet<&str>,
    ) -> Result<Option<MessageSubject>, ExecError> {
        let reads = self.sees(scope, person, meta, &object, Sees::Read).await?;
        let references = reads
            || self
                .sees(scope, person, meta, &object, Sees::Reference)
                .await?;
        if !references {
            return Ok(None);
        }
        let shown = |name: &String| reads && fields.contains(name.as_str());
        let object = Loaded {
            id: object.id,
            attrs: object
                .attrs
                .into_iter()
                .filter(|(name, _)| shown(name))
                .collect(),
            provenance: object
                .provenance
                .into_iter()
                .filter(|(name, _)| shown(name))
                .collect(),
        };
        let shown = encode_object(&object, meta.attrs).map_err(|error| match error {
            EncodeError::IntTooLarge { attr } => ExecError::StoredValue { attr },
        })?;
        Ok(Some(MessageSubject {
            type_name: meta.name,
            object,
            shown,
        }))
    }
}

/// What a person must be allowed on an Object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sees {
    Read,
    Reference,
}

/// The attributes of message `id` when it goes to `person` (locked for
/// update when `lock`); otherwise `NotFound`, the same for a message of
/// another person and for none.
async fn own_message(
    tx: &Transaction<'_>,
    root: RootId,
    person: Principal,
    id: u128,
    lock: bool,
) -> Result<Json, ExecError> {
    let sql = format!(
        "SELECT o.attrs FROM aprumo.objects o
         JOIN aprumo.links l ON l.root = o.root AND l.from_id = o.id AND l.type = $3
         WHERE o.root = $1::text::uuid AND o.id = $2::text::uuid AND o.type = $4
           AND l.to_id = $5::text::uuid
         {}",
        if lock { "FOR NO KEY UPDATE OF o" } else { "" }
    );
    let row = tx
        .query_opt(
            &sql,
            &[
                &uuid_text(root.raw()),
                &uuid_text(id),
                &MESSAGE_TO,
                &MESSAGE_TYPE,
                &uuid_text(person.id),
            ],
        )
        .await?;
    let Some(row) = row else {
        return Err(ExecError::NotFound);
    };
    Ok(row.try_get(0)?)
}
