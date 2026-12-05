# musicbrainz-api-ureq

Blocking transport for [`musicbrainz-api`](https://crates.io/crates/musicbrainz-api),
based on [`ureq`](https://crates.io/crates/ureq) 3 (rustls, gzip).

```toml
[dependencies]
musicbrainz-api = "0.5"
musicbrainz-api-ureq = "0.2"
```

```rust,no_run
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;
    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    println!("{}", client.lookup(nirvana).send()?.name);
    Ok(())
}
```

To reuse an agent of your application (proxy, certificates), build the
transport with `UreqTransport::from_agent(agent)` and pass it to
`musicbrainz_api::ClientBuilder::blocking().transport(…)`. The crate
re-exports `ureq`, so the agent comes from the same version.

## Versions

This crate follows the major versions of `ureq`: moving to a new major
version of `ureq` is a new major version of this crate, never of
`musicbrainz-api`. A new major version of `musicbrainz-api` is also a new
major version of this crate (0.2 goes with `musicbrainz-api` 0.5).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
