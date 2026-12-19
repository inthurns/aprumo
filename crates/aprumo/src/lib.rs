//! # aprumo
//!
//! A primitives-first framework for business systems. Everything is built from
//! six primitives — Object, Blob, Link, Event, Run and Policy — so that code
//! stays in shape (*aprumado*) as the system grows.
//!
//! Not yet 1.0: see the README for what exists and what does not. This
//! crate ships the building blocks the rest of the framework depends on:
//!
//! - [`id`]: typed identifiers that always carry their root (tenant), so a
//!   reference to another tenant's data cannot be built by accident.
//! - [`commitment`]: salted commitments used by the event chain, so values can
//!   be redacted (e.g. for data-protection requests) without breaking the
//!   chain's integrity.
//! - [`event`]: the per-root Event chain over those commitments, the signed
//!   erasure list and the verifier.
//! - [`principal`]: who acts in a root.
//! - [`catalog`](mod@catalog) and [`authz`]: what an app declares, and authorization in
//!   Cedar built from it (deny by default, base forbids no root policy can
//!   override).
//! - [`decl`]: what the macros declare (types, Links, Operations, roles and
//!   read models: lists by `read` or by owner, and aggregate reports).
//! - [`handler`]: what `define_handler!` declares (reactions to Events).
//! - [`schedule`]: time for handlers: `define_calendar!`, business days and
//!   the cron of a `Tick`.
//!
//! The design document lives in the repository under `docs/`.

pub use aprumo_macros::{
    catalog, define_calendar, define_handler, define_link, define_operation, define_read_model,
    define_role, define_type,
};

pub mod authz;
pub mod catalog;
pub mod commitment;
pub mod confirmation;
pub mod decl;
pub mod event;
pub mod handler;
pub mod id;
pub mod money;
pub mod principal;
pub mod provenance;
pub mod run;
pub mod schedule;
pub mod wire;
