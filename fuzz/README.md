# Fuzz targets

Run with [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) on nightly,
from this directory:

```text
cargo +nightly fuzz run <target> -- -max_total_time=600
```

| Target | Input | Property |
|---|---|---|
| `decode_json` | any bytes | decoding every model never panics; what decodes serialises to JSON that decodes again |
| `responses` | status, headers, body | every kind of endpoint parses any response without panicking |
| `text_parsers` | any string | identifiers, `Timestamp` and vocabularies parse back from their display form; lenient parsers (`PartialDate`, codes) never panic |
| `headers` | `Retry-After`, 503 headers | no panic; a delay in seconds is read exactly |
| `lucene` | any string | a search value is always one literal Lucene phrase |
| `call` | responses, failures, latencies, retry settings | the request state machine always finishes, by its deadline, never sends two requests closer than the limiter's spacing, and leaves no reservation behind |
| `submit_oauth` | submission text, server answers | submission bodies are well-formed XML that reads back the same text; submission and token endpoint answers parse without panicking |

Seeding `decode_json` with the fixtures reaches deep structures much faster:

```text
mkdir -p corpus/decode_json
find ../tests/fixtures -name '*.json' -size -200k -exec cp {} corpus/decode_json/ \;
```

This crate is outside the main workspace. It reaches a few internal parsers
through `musicbrainz_api::__fuzz`, which exists only under `cfg(fuzzing)`
(set by `cargo fuzz`) and is not part of the API. The `Fuzz` workflow runs each
target for 10 minutes twice a week and keeps its corpus in the Actions
cache between runs; the `fuzz-check` CI job keeps the crate
compiling and lint-clean. Unsafe code is forbidden here as in the main
crate.
