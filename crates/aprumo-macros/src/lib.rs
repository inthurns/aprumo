//! Declaration macros for aprumo, re-exported by the `aprumo` crate.
//!
//! - `define_type!`: an Object type with attributes, invariants, actions.
//! - `define_link!`: a Link and its kind (`parent`, `member_of`,
//!   `grant(groups)`, `ref`).
//! - `define_operation!`: an Operation, its group, targets and modes.
//! - `define_role!`: a default role, made of permission groups.
//! - `define_read_model!`: a read model of one type: a list (`scope: read`
//!   or `owner(<Link>)`) or an aggregate report (`scope: aggregate(...)`).
//! - `define_handler!`: a reaction to an Event (or to a schedule, `Tick`),
//!   which asks for Operations.
//! - `define_calendar!`: a business-day calendar (weekend, holidays, zone),
//!   read by `after: N business_days(<calendar>)` and `Tick(..., tz: ...)`.
//! - `catalog!`: the explicit list of all of the above.
//!
//! Rules that cross declarations are checked when the app compiles; see each
//! macro's module for the list.
//!
//! # Limits
//!
//! The checks guard against mistakes, not against an app author working
//! around them on purpose. Declarations are identified by `module_path!()`
//! and name, so a second declaration with the same name written inside a
//! local block (a `const _` block or a function body) shares that identity
//! and can mislead the compile-time listing checks. It cannot change what
//! runs: authorization is built only from `catalog()`, and
//! `DECLARATIONS.check_links()`, which the executor runs before starting,
//! refuses an Operation that resolves a Link other than the listed one.

mod catalog;
mod common;
mod define_calendar;
mod define_handler;
mod define_link;
mod define_operation;
mod define_read_model;
mod define_role;
mod define_type;

use proc_macro::TokenStream;

fn output(result: syn::Result<proc_macro2::TokenStream>) -> TokenStream {
    match result {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

#[doc = include_str!("../docs/define_type.md")]
#[proc_macro]
pub fn define_type(input: TokenStream) -> TokenStream {
    output(define_type::expand(input.into()))
}

#[doc = include_str!("../docs/define_handler.md")]
#[proc_macro]
pub fn define_handler(input: TokenStream) -> TokenStream {
    output(define_handler::expand(input.into()))
}

#[doc = include_str!("../docs/define_link.md")]
#[proc_macro]
pub fn define_link(input: TokenStream) -> TokenStream {
    output(define_link::expand(input.into()))
}

#[doc = include_str!("../docs/define_operation.md")]
#[proc_macro]
pub fn define_operation(input: TokenStream) -> TokenStream {
    output(define_operation::expand(input.into()))
}

#[doc = include_str!("../docs/define_role.md")]
#[proc_macro]
pub fn define_role(input: TokenStream) -> TokenStream {
    output(define_role::expand(input.into()))
}

#[doc = include_str!("../docs/define_read_model.md")]
#[proc_macro]
pub fn define_read_model(input: TokenStream) -> TokenStream {
    output(define_read_model::expand(input.into()))
}

#[doc = include_str!("../docs/define_calendar.md")]
#[proc_macro]
pub fn define_calendar(input: TokenStream) -> TokenStream {
    output(define_calendar::expand(input.into()))
}

#[doc = include_str!("../docs/catalog.md")]
#[proc_macro]
pub fn catalog(input: TokenStream) -> TokenStream {
    output(catalog::expand(input.into()))
}
