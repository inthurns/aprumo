//! # aprumo
//!
//! A primitives-first framework for business systems. Everything is built from
//! six primitives — Object, Blob, Link, Event, Run and Policy — so that code
//! stays in shape (*aprumado*) as the system grows.
//!
//! This is an early release. It currently ships the building blocks that the
//! rest of the framework depends on:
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
//!
//! The design document lives in the repository under `docs/`.

pub use aprumo_macros::{
    catalog, define_link, define_operation, define_read_model, define_role, define_type,
};

pub mod authz;
pub mod catalog;
pub mod commitment;
pub mod decl;
pub mod event;
pub mod id;
pub mod money;
pub mod principal;
pub mod run;
pub mod wire;
