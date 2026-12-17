# Releasing aprumo

Releases are published only by `.github/workflows/release.yml`, on a `v*` tag,
with crates.io Trusted Publishing. The GitHub setup it relies on (tag ruleset,
`release` environment) is in the README, under "Releasing".

## Setup (done once, for 0.1.0)

The five crates exist on crates.io, each with a Trusted Publisher for
`release.yml` and environment `release`, "Trusted Publishing only" on, and
`github:inthurns:maintainers` among the owners. The one-time bootstrap that
did it (publishing 0.0.1 by hand) is in this file's history, before 0.2.0.
No token with a publish scope is needed for any release after it.

A new crate added to the workspace would need the same bootstrap; until
then the workflow fails at its publish step.

## If a release stops halfway

Re-run the failed `publish` job from Actions. It skips any crate whose
version is already in the index with the attested checksum, and fails on a
different checksum. It never publishes a crate twice.

## Every release

1. Bump `version` in the workspace `Cargo.toml` and the internal dependency
   versions (`aprumo`, `aprumo-postgres` in `[workspace.dependencies]`,
   `aprumo-macros` in `crates/aprumo/Cargo.toml`), then `cargo update
   --workspace`.
2. Add the version to `CHANGELOG.md`.
   If the release should use a newer Rust, change `RUST_TOOLCHAIN` in
   `.github/workflows/release.yml` in the same PR. Both jobs read it, so the
   publish job's repackaging uses the toolchain that made the attested
   `.crate` files.
3. PR → green CI → merge.
4. Tag the merge commit `vX.Y.Z` (admins only, by the ruleset) and approve
   the `release` deployment.
5. Right after the release, bump `main` to the next version (step 1, in
   its own PR). CI's `cargo package` (job `cli`) verifies each crate
   against the versions it names: at a version already on crates.io it
   builds against the published copies, and the first PR that changes two
   crates together fails there.

Checking the packages locally (`cargo package --workspace --exclude bank
--exclude sales --locked`) at a version you packaged before can verify
against stale copies: cargo keeps the unpacked crates of its temporary
registry (`~/.cargo/registry/src/-*/aprumo-*`) and their build output
(`target/debug/build/aprumo*`, `target/package`) by version, and never
rebuilds them. Remove those first. CI and the release start clean.

The workflow refuses the tag if its commit is not on `main` or the crates'
version differs from the tag. It packages offline after `cargo fetch`, and
attests the `.crate` files. It checks that repackaging gives the attested
bytes, then publishes in dependency order. For each crate, it waits until
the crates.io index's checksum equals the attested one.

## Code owners

`.github/CODEOWNERS` names `@inthurns/maintainers` for the authorization
snapshots, `supply-chain/`, `deny.toml`, the workflows, the migrations, the
macros and the file itself (CI checks those paths stay covered). Turn on
"Require review from Code Owners" in the `main` ruleset only once the team
has a second maintainer: with one, it would block every merge.
