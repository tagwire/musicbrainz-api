# Test fixtures

Real responses of the MusicBrainz web service (`https://musicbrainz.org/ws/2/`),
recorded with `cargo xtask record` from [`manifest.toml`](manifest.toml).
They are **not** part of the published crate (ADR-015).

## Licence and attribution

These files contain MusicBrainz data, which is **not** covered by the code's
`MIT OR Apache-2.0` licence:

- core data (names, aliases, MBIDs, dates, types, areas…) is in the public
  domain under [CC0](https://creativecommons.org/publicdomain/zero/1.0/);
- supplementary data (tags, genre votes, ratings, annotations) is licensed
  under [CC BY-NC-SA 3.0](https://creativecommons.org/licenses/by-nc-sa/3.0/).

Data © MusicBrainz contributors, provided by the
[MetaBrainz Foundation](https://metabrainz.org).
See <https://musicbrainz.org/doc/About/Data_License>.

## Recording

```text
cargo xtask record [--only <substring>] [--missing] [--committed-only]
```

`--missing` records only the cases without a file yet; `--committed-only`
skips the `local` cases (CC BY-NC-SA data, editor names).

The recorder goes through the crate's own rate limiter (1 request / 1.1 s).
Its User-Agent carries the repository's contact, never a personal one.
Files are pretty-printed with sorted keys, so a re-recording diff shows
exactly what changed on the API side.

## Drift detection

The weekly `API drift` workflow re-records the committed cases, decodes
them (ignored fields, `Unknown` values, failures), and runs

```text
cargo xtask check-schema <musicbrainz_mmd-2.0.rng>
```

which compares the entities of the XML schema
([mmd-schema](https://github.com/metabrainz/mmd-schema)) with the fields of
our models. Gaps left on purpose are listed, with their reason, in
`xtask/src/schema.rs`. The workflow opens or updates an issue labelled
`api-drift`, and closes it once the drift is gone; it never fails the main
CI.
