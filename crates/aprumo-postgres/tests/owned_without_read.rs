//! A read model `scope: owner(<Link>)` on a type that declares no `read`
//! (plan-leitura L3: the scope replaces `<type>.read`, so the type need not
//! declare it). The owner lists its rows and the manager every row.

mod common;

use aprumo::principal::{Actor, Principal, PrincipalKind};
use aprumo::run::Id;
use aprumo_postgres::begin_root;
use aprumo_postgres::executor::{Caller, ExecError, Executor, ListFrom};
use aprumo_postgres::roles::Identity;
use common::{ROOT_A, Role, TestDb, TestResult, run};

mod app {
    use aprumo::{
        catalog, define_link, define_operation, define_read_model, define_role, define_type,
    };

    define_type! { Desk {
        attrs: { name: Text },
        permissions: { reference: opening, create: opening },
        ops: [open],
    }}
    // No `read`: nobody reads a ticket alone, only through the list.
    define_type! { Ticket {
        attrs: { note: Text },
        parent: Desk,
        permissions: { create: filing },
        ops: [file, hand],
    }}
    define_link! { Holder: Ticket -> Person, ref, cedar_attr: owner("holder"), requires: [] }

    define_operation! { open on Desk, group: opening, creates: true,
        input: { name: Text max 50 },
        apply: |desk, input| desk.set_name(input.name.clone()),
    }
    define_operation! { file on Ticket, group: filing, creates: true,
        input: { note: Text max 50, desk: Id },
        uses: { desk: input.desk => create },
        apply: |ticket, input, _desk| ticket.set_note(input.note.clone()),
    }
    define_operation! { hand on Ticket, group: managing,
        input: { who: Id },
        uses: { who: input.who => reference + link(Holder) },
        apply: |_ticket, _input, who| who.link_holder(),
    }

    define_read_model! { tickets on Ticket, scope: owner(Holder), own_group: own_tickets,
    group: tickets_view, order: id_asc, callers: [Person], agents: never,
    fields: [note], filters: [], max_page: 50, max_scan: 200 }

    define_role! { owner: [opening, filing, managing, tickets_view, own_tickets, admin] }
    define_role! { holder: [own_tickets] }

    catalog! {
        types: [Desk, Ticket],
        links: [Holder],
        operations: [desk.open, ticket.file, ticket.hand],
        roles: [owner, holder],
        read_models: [tickets],
        role_admin: admin,
    }
}

const ANA: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x400,
};
const BRUNO: Principal = Principal {
    kind: PrincipalKind::Person,
    id: 0x401,
};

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

async fn listed(
    executor: &Executor,
    client: &mut tokio_postgres::Client,
    who: Principal,
) -> Result<Vec<u128>, ExecError> {
    let page = executor
        .list(client, ROOT_A, caller(who), "tickets", &[], ListFrom::Start)
        .await?;
    let mut ids: Vec<u128> = page.rows.iter().map(|r| r.id).collect();
    ids.sort_unstable();
    Ok(ids)
}

#[test]
fn an_owner_list_needs_no_read_on_its_type() -> TestResult {
    run(async {
        let db = TestDb::fresh().await?;
        let executor = Executor::new(app::DECLARATIONS, app::catalog())?;
        let mut client = db.connect_as(Role::App).await?;
        executor
            .create_root(
                &mut client,
                ROOT_A,
                "",
                ANA,
                "owner",
                Identity {
                    iss: "https://idp.example",
                    sub: "ana",
                },
            )
            .await?;
        let tx = begin_root(&mut client, ROOT_A).await?;
        tx.execute(
            "INSERT INTO aprumo.objects (root, id, type, attrs)
             VALUES ($1::text::uuid, $2::text::uuid, 'aprumo.Principal', '{\"kind\": \"person\"}')",
            &[&common::uuid(ROOT_A.raw()), &common::uuid(BRUNO.id)],
        )
        .await?;
        tx.commit().await?;
        let desk = executor
            .execute::<app::DeskOpen>(
                &mut client,
                ROOT_A,
                caller(ANA),
                None,
                &app::DeskOpenInput {
                    name: "front".into(),
                },
            )
            .await?
            .created
            .ok_or("no desk")?;
        let mut tickets = Vec::new();
        for note in ["first", "second"] {
            let input = app::TicketFileInput {
                note: note.into(),
                desk: Id(desk),
            };
            let made = executor
                .execute::<app::TicketFile>(&mut client, ROOT_A, caller(ANA), None, &input)
                .await?;
            tickets.push(made.created.ok_or("no ticket")?);
        }
        let input = app::TicketHandInput { who: Id(BRUNO.id) };
        executor
            .execute::<app::TicketHand>(&mut client, ROOT_A, caller(ANA), Some(tickets[0]), &input)
            .await?;
        executor
            .give_role(&mut client, ROOT_A, caller(ANA), "holder", BRUNO)
            .await?;
        assert_eq!(
            listed(&executor, &mut client, BRUNO).await?,
            vec![tickets[0]]
        );
        tickets.sort_unstable();
        assert_eq!(listed(&executor, &mut client, ANA).await?, tickets);
        db.drop().await
    })
}
