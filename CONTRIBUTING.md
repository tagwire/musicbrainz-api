# Contributing

Thank you for your interest in `musicbrainz-api`. Bug reports, fixes,
documentation and new API coverage are welcome.

## Before you start

- **Bugs:** open an issue with the crate version, the features enabled and,
  if possible, the request and the response (MBID, URL) that show it.
- **Small fixes** (typos, documentation, an obvious bug): open a pull
  request directly.
- **Anything larger** (a new endpoint, a public API change, a new
  dependency): open an issue first, so that we can agree on the design
  before you spend time on it.
- **Security problems:** do not open an issue; see [SECURITY.md](SECURITY.md).

Code, comments, documentation, commit messages and discussions are in
English.

## Development

Requirements: stable Rust (the minimum supported version is 1.85, see the
README), plus [`cargo-hack`](https://github.com/taiki-e/cargo-hack) and
[`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) for the full
checks.

Run these from the repository root before opening a pull request:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo hack clippy --workspace --feature-powerset --depth 2 --all-targets -- -D warnings
cargo deny check
```

CI (`.github/workflows/ci.yml`) runs more than that:

| Job | What it checks |
|---|---|
| `fmt`, `clippy` | Formatting; clippy on every combination of up to two features |
| `test` | Every feature combination on Linux (plus the transport crates and xtask); all features on macOS and Windows |
| `ui` | Compile-fail tests (trybuild) on a pinned toolchain, since they compare exact diagnostics |
| `core-no-io`, `throttle-boundary` | The core pulls no network dependency; `throttle/` imports nothing else from the crate |
| `msrv` | Every feature combination builds, and the tests pass, on Rust 1.85 |
| `minimal-versions` | The lowest dependency versions our requirements allow still build |
| `package` | The packages contain the right files and build |
| `semver` | `cargo semver-checks` of the three published crates against their last release |
| `docs` | rustdoc with `-D warnings` on a dated nightly (as docs.rs) |
| `coverage` | Line coverage of the tests, in the run's summary (a report: no threshold) |
| `unused-deps` | No manifest declares a dependency it does not use (`cargo machete`) |
| `fuzz-check` | The fuzz crate builds and passes clippy |
| `deny` | Licences, advisories, sources (`deny.toml`); advisories of the fuzz crate |

Scheduled workflows: `audit.yml` (weekly RustSec check), `fuzz.yml` (twice a
week, 10 minutes per target, corpus kept in the Actions cache), `drift.yml`
(weekly comparison with the live service, reported as an issue). Dependabot
proposes updates weekly.

To reproduce a `ui` failure, use the toolchain pinned in `ci.yml`
(`UI_TOOLCHAIN`), and regenerate the expected output with
`TRYBUILD=overwrite cargo +<version> test --test compile_fail -- --ignored`.

## Design rules

These rules are checked by the compiler, clippy or CI, and reviews hold to
them:

- **The core does no I/O.** Request building, retries, rate limiting and
  parsing are pure code, tested with a simulated clock. Network code lives
  only in the transport crates (`musicbrainz-api-ureq`,
  `musicbrainz-api-reqwest`); `musicbrainz-api` must not depend on any HTTP
  library, whatever its features.
- **The rate limiter is the only way out.** Every request, retries
  included, goes through the process-wide limiter. Nothing may bypass it.
- **No `unsafe`, no panics in library code:** `unwrap`, `expect`, `panic!`
  and unchecked indexing are denied by the lints; return an `Error`.
- **Tolerant models.** A value the crate does not know (a new release type,
  a new format) becomes `Unknown(String)`, never a decoding error.
- **Tokens never leak:** not in logs, `tracing` events, errors or `Debug`
  output, and never sent to another host.
- **Every public item is documented** (`missing_docs`).

## Tests

- The default test suite never contacts musicbrainz.org. Tests use recorded
  responses (fixtures) and in-process transports.
- Tests against the real server are marked `#[ignore]` and run by hand
  (`cargo test --all-features --test live -- --ignored`). They respect the
  rate limit; keep them short.
- Fixtures are recorded with `cargo xtask record`, listed in
  `tests/fixtures/manifest.toml`. Responses containing tags, ratings, genres
  or annotations are under the CC BY-NC-SA licence and are not committed.
- A bug fix comes with a test that fails without it.

## Maintainer tools

- **Mutation testing:** `cargo mutants -p musicbrainz-api --all-features -f
  'src/throttle/*.rs' -f src/auth/oauth.rs -f src/pipeline/call.rs`. No
  mutant may survive in these files; `.cargo/mutants.toml` lists the
  equivalent mutants (no test can see them), each with its reason.
- **Fuzzing:** `cargo +nightly fuzz run <target>` from `fuzz/` (targets in
  `fuzz/fuzz_targets/`).
- **Live tests:** `tests/live.rs`, `tests/oauth_live.rs` and
  `tests/submit_live.rs` are `#[ignore]`d; the last two need `MB_TEST_*`
  variables and run against `test.musicbrainz.org` only.
- **Fixtures:** `cargo xtask record` (see `tests/fixtures/README.md`).

## Releases

1. In a pull request: set the versions in the `Cargo.toml` files (the
   core, and each transport crate that changed; a transport crate requires
   the core version it needs), date the `## [x.y.z]` entry of the
   CHANGELOG and add its compare link, and update the supported versions
   in [SECURITY.md](SECURITY.md) for a new minor version.
2. Merge it once CI is green.
3. Tag the merge commit `vX.Y.Z` (the core version) and push the tag.
   `release.yml` publishes, core first, every crate whose version is not
   on crates.io yet (Trusted Publishing, no token), then creates the GitHub
   release from the CHANGELOG entry. It first checks that the tagged
   commit is on `main` and waits (up to an hour) for its CI run: a tag on
   another commit, or on a commit whose CI failed, publishes nothing.

## Pull requests

- Keep a pull request focused on one change.
- Add an entry under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) for
  any change visible to users.
- Breaking changes are allowed before 1.0, but must be listed in the
  changelog under `### Changed`.

## License

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed under the
[Apache License, Version 2.0](LICENSE-APACHE) and the
[MIT license](LICENSE-MIT), without any additional terms or conditions.
