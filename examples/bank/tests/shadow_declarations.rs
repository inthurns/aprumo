//! A shadow declaration (same name, written on purpose inside a local block)
//! can fool the compile-time listing checks, which compare identities built
//! from `module_path!()`. It cannot fool what runs: authorization is built
//! only from `catalog()`, and `DECLARATIONS.check_links()` (which the
//! executor runs before starting) refuses an Operation that writes through a
//! Link other than the listed one.

use aprumo::authz::Authorizer;
use aprumo::catalog::{CedarAttr, LinkEnd, LinkKind};
use aprumo::decl::ShadowedLink;
use aprumo::principal::PrincipalKind;
use aprumo_postgres::executor::{Executor, StartError};

/// A small app with a shadow `Holder` inside a `const _` block.
mod shadowed {
    use aprumo::{catalog, define_link, define_operation, define_role, define_type};

    define_type! { Account {
        attrs: { balance: Money(BRL) },
        invariants: [balance >= 0],
        actions: { debit: balance -= Money+ },
        permissions: { read: notes, debit: notes },
    }}
    define_type! { Note { attrs: { body: Text }, ops: [poke] } }
    define_link! { Holder: Account -> Person, ref, cedar_attr: owner("holder") }

    const _: () = {
        define_link! { Holder: Note -> Account, ref }
        define_operation! { poke on Note, group: notes,
            uses: { a: self.links(Holder).to => read + account.debit },
        }
    };

    define_role! { writer: [notes] }

    catalog! {
        types: [Account, Note],
        links: [Holder],
        operations: [note.poke],
        roles: [writer],
        role_admin: notes,
    }
}

#[test]
fn the_bank_has_no_shadows() {
    assert_eq!(bank::DECLARATIONS.check_links(), Ok(()));
}

#[test]
fn a_shadow_link_is_refused_before_anything_runs() {
    assert_eq!(
        shadowed::DECLARATIONS.check_links(),
        Err(ShadowedLink {
            operation: "note.poke",
            link: "Holder",
        })
    );
}

#[test]
fn the_executor_refuses_to_start_with_a_shadow() {
    let started = Executor::new(shadowed::DECLARATIONS, shadowed::catalog());
    assert!(
        matches!(
            started,
            Err(StartError::Shadowed(ShadowedLink {
                operation: "note.poke",
                link: "Holder"
            }))
        ),
        "the executor started with a shadow Link"
    );
    assert!(Executor::new(bank::DECLARATIONS, bank::catalog()).is_ok());
}

#[test]
fn authorization_sees_only_the_listed_link() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = shadowed::catalog();
    assert_eq!(catalog.links.len(), 1);
    let holder = &catalog.links[0];
    assert_eq!(holder.from, "Account");
    assert_eq!(holder.to, LinkEnd::Principal(PrincipalKind::Person));
    assert_eq!(holder.kind, LinkKind::Ref);
    assert_eq!(holder.cedar_attr, Some(CedarAttr::Owner("holder")));
    let authz = Authorizer::new(catalog)?;
    assert!(authz.schema_text().contains("holder?: Person"));
    assert!(
        !authz
            .schema_text()
            .contains("entity Note { root: Root, linked_contacts: Set<Contact>, holder")
    );
    Ok(())
}
