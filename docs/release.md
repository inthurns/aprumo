# Releasing aprumo

Releases are published only by `.github/workflows/release.yml`, on a `v*` tag,
with crates.io Trusted Publishing. The GitHub setup it relies on (tag ruleset,
`release` environment) is in the README, under "Releasing".

## One-time bootstrap (before 0.1.0)

crates.io configures a Trusted Publisher only on a crate that already exists.
`aprumo` exists (0.0.1). `aprumo-macros`, `aprumo-postgres`, `aprumo-axum` and
`aprumo-cli` do not. So the maintainer publishes them **once, by hand**, at
0.0.1, from `main` (real code, not placeholders). This is the only exception
to "never publish by hand", recorded in `docs/plan.md` (M7). From 0.1.0 on,
only the workflow publishes.

`aprumo 0.0.1` on crates.io is a placeholder, and in 0.0.x a dependency on
`0.0.1` means exactly that version. So `aprumo-postgres`, `aprumo-axum` and
`aprumo-cli` at 0.0.1 cannot build against it. They go up with `--no-verify`
and are yanked once 0.1.0 is out. They only reserve the names.

1. Create a crates.io API token (Account Settings → API Tokens) with the
   scopes `publish-new` and `change-owners` only, restricted to the crates `aprumo-macros`,
   `aprumo-postgres`, `aprumo-axum` and `aprumo-cli`, with a short expiry.
   Keep it only in the shell where you run step 2.

2. From a clean checkout of the `main` commit that still has version 0.0.1
   (before the M7 merge, e.g. `68ad997`), in dependency order:

   ```sh
   git switch --detach 68ad997
   export CARGO_REGISTRY_TOKEN=...   # the token from step 1
   cargo publish -p aprumo-macros --locked
   cargo publish -p aprumo-postgres --locked --no-verify
   cargo publish -p aprumo-axum --locked --no-verify
   cargo publish -p aprumo-cli --locked --no-verify
   unset CARGO_REGISTRY_TOKEN
   git switch main
   ```

3. For **each of the five crates** (`aprumo`, `aprumo-macros`,
   `aprumo-postgres`, `aprumo-axum`, `aprumo-cli`), on crates.io → the crate →
   Settings:
   - **Trusted Publishing** → Add → GitHub: owner `inthurns`, repository
     `aprumo`, workflow filename `release.yml`, environment `release`.
   - **Owners**: add the team `github:inthurns:maintainers`
     (`cargo owner --add github:inthurns:maintainers <crate>`).
   - Turn on **"Trusted Publishing only"** (no token can publish this crate
     any more).

4. Revoke the token from step 1 (Account Settings → API Tokens → Revoke).

5. Release 0.1.0: merge the M7 PR, tag the merge commit
   `git tag -s v0.1.0 <commit> && git push origin v0.1.0` and approve the
   `release` deployment in Actions.

6. After 0.1.0 is on crates.io and docs.rs, yank the 0.0.1 versions:
   `aprumo-macros`, `aprumo-postgres`, `aprumo-axum`, `aprumo-cli`, and the
   `aprumo` placeholder. A yank leaves the version downloadable for existing
   lock files but out of new resolutions.
   Under "Trusted Publishing only", run the yank from the crates.io web
   interface (crate → Versions → Yank).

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

The workflow refuses the tag if its commit is not on `main` or the crates'
version differs from the tag. It packages offline after `cargo fetch`, and
attests the `.crate` files. It checks that repackaging gives the attested
bytes, then publishes in dependency order. For each crate, it waits until
the crates.io index's checksum equals the attested one.
