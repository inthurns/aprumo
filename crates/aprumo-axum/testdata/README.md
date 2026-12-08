Test-only TLS material for `aprumo-axum`'s JWKS tests: a throwaway CA and a
`localhost`/`127.0.0.1` leaf, valid from 2020 to 2120 (a runner clock a
little off never matters). Not secret and never used outside tests; it
ships with the crate so that its tests run from the published package.
