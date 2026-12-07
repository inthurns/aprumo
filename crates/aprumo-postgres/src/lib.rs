//! Postgres storage for aprumo.
//!
//! This crate will own the base schema, its migrations and the per-root
//! transaction (row-level security keyed on `app.root`). It exports nothing
//! yet.
//!
//! Tests in this crate run against a real Postgres 17 server, never a mock.
//! Point them at one with `APRUMO_TEST_DATABASE_URL`, for example:
//!
//! ```text
//! docker run -d --rm -p 5432:5432 -e POSTGRES_PASSWORD=postgres postgres:17
//! export APRUMO_TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres
//! ```
