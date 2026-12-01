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
MB_CONTACT=<e-mail or URL> cargo xtask record [--only <substring>]
```

The recorder goes through the crate's own rate limiter (1 request / 1.1 s).
Files are pretty-printed with sorted keys, so a re-recording diff shows
exactly what changed on the API side.
