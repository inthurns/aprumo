//! HTTP API for aprumo (design §11, §12, §13).
//!
//! [`routes::router`] serves one `POST` per Operation exposed over HTTP,
//! under `/r/{root}`, from an app's `DECLARATIONS`. Tokens are checked by
//! [`token::verify`] against an [`config::HttpConfig`] the app writes in
//! code; the identity table maps `(iss, sub)` to a principal. Bodies are
//! read by `aprumo::wire::decode_input`. [`openapi::document`] describes
//! the routes.

pub mod config;
pub mod cursor;
pub mod keys;
pub mod openapi;
pub mod pool;
pub mod routes;
pub mod token;
