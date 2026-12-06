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
//!
//! The design document lives in the repository under `docs/`.

pub mod commitment;
pub mod id;
