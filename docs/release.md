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

0. Do the GitHub setup first (README, "Releasing": tag ruleset, `release`
   environment, `main` ruleset, SHA pinning). The workflow refuses to run
   without it, and a Trusted Publisher pointing at a missing environment
   would let GitHub create it unprotected.

1. Check the packages with **no token in the environment** (verifying builds
   every dependency's build script and proc-macro, none of which may see a
   token):

   ```sh
   git switch --detach 68ad997    # main, still at 0.0.1
   cargo package -p aprumo-macros --locked
   ```

2. Create a crates.io API token (Account Settings → API Tokens) with the
   scope `publish-new` **only**, restricted to `aprumo-macros`,
   `aprumo-postgres`, `aprumo-axum` and `aprumo-cli`, expiring within the
   hour. Publish with `--no-verify` (no build runs) and the token given to
   each command alone, never exported:

   ```sh
   read -rs CRATES_TOKEN          # paste the token; not echoed, not in history
   for crate in aprumo-macros aprumo-postgres aprumo-axum aprumo-cli; do
     CARGO_REGISTRY_TOKEN="$CRATES_TOKEN" cargo publish -p "$crate" --locked --no-verify
   done
   unset CRATES_TOKEN
   git switch main
   ```

   Revoke the token right after (Account Settings → API Tokens → Revoke).

3. For **each of the five crates** (`aprumo`, `aprumo-macros`,
   `aprumo-postgres`, `aprumo-axum`, `aprumo-cli`), on crates.io → the crate →
   Settings → **Trusted Publishing** → Add → GitHub: owner `inthurns`,
   repository `aprumo`, workflow filename `release.yml`, environment
   `release`.

4. Owners: a second token with the scope `change-owners` **only**,
   restricted to the five crates, expiring within the hour (`cargo owner`
   builds nothing):

   ```sh
   read -rs CRATES_TOKEN
   for crate in aprumo aprumo-macros aprumo-postgres aprumo-axum aprumo-cli; do
     CARGO_REGISTRY_TOKEN="$CRATES_TOKEN" cargo owner --add github:inthurns:maintainers "$crate"
   done
   unset CRATES_TOKEN
   ```

   Revoke it right after.

   Then turn on **"Trusted Publishing only"** on each of the five crates (no
   token can publish them any more), and check Account Settings → API
   Tokens: no token with a publish scope is left.

5. Release 0.1.0: once the final review is merged, tag that merge commit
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
5. Right after the release, bump `main` to the next version (step 1, in
   its own PR). CI's `cargo package` (job `cli`) verifies each crate
   against the versions it names: at a version already on crates.io it
   builds against the published copies, and the first PR that changes two
   crates together fails there.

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
