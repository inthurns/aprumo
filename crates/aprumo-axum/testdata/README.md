Test-only TLS material for `aprumo-axum`'s JWKS tests (a throwaway CA and a
`localhost`/`127.0.0.1` leaf, valid for 100 years). Not secret, never used
outside tests, and not shipped in the published crate.
