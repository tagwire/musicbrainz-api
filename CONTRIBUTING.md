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

Run these from the repository root before opening a pull request; CI runs
the same checks on Linux, macOS and Windows:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo hack clippy --workspace --feature-powerset --depth 2 --all-targets -- -D warnings
cargo deny check
```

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
