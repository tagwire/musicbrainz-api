# musicbrainz-api-reqwest

Async transport for [`musicbrainz-api`](https://crates.io/crates/musicbrainz-api),
based on [`reqwest`](https://crates.io/crates/reqwest) 0.13 (rustls, gzip).
It needs a tokio runtime.

```toml
[dependencies]
musicbrainz-api = { version = "0.5", features = ["async"] }
musicbrainz-api-reqwest = "0.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust,no_run
use musicbrainz_api::prelude::*;

#[tokio::main]
async fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_reqwest::builder()?
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;
    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    println!("{}", client.lookup(nirvana).send().await?.name);
    Ok(())
}
```

To reuse the settings of your application (proxy, certificates), build the
transport with `ReqwestTransport::from_builder(builder)` and pass it to
`musicbrainz_api::ClientBuilder::new_async().transport(…)`: it disables
redirects before building the client, since reqwest fixes the redirect
policy per client and the crate applies its own. To reuse a client already
built, use `ReqwestTransport::from_client(client)`, and build that client
with `redirect(Policy::none())`: a response reached through a redirect the
client followed itself is refused, but only after the redirected request
was sent. The crate re-exports `reqwest`, so the client comes from the same
version.

## TLS

TLS is rustls with the *aws-lc-rs* crypto provider, which needs a C
compiler and `cmake` to build. Certificates are checked against the system
store (`rustls-platform-verifier`), so a certificate authority added to the
system (a company proxy, for instance) is trusted. To add another one,
build a client with `add_root_certificate` and pass it to
`ReqwestTransport::from_client`. The blocking transport,
[`musicbrainz-api-ureq`](https://crates.io/crates/musicbrainz-api-ureq),
trusts bundled Mozilla roots instead.

## Versions

This crate follows the breaking versions of `reqwest` (0.13, 0.14…, then
major versions): moving to a new one is a new major version of this crate,
never of `musicbrainz-api`. A new major version of `musicbrainz-api` is
also a new major version of this crate (0.2 goes with `musicbrainz-api`
0.5).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
