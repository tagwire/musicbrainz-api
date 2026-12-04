# Security policy

## Supported versions

Until 1.0, only the latest minor release (`0.x`) receives security fixes.
A fix is published as a new patch release of that minor version.

| Version | Supported |
|---|:-:|
| 0.3.x | ✅ |
| < 0.3 | ❌ |

## Reporting a vulnerability

Please **do not open a public issue** for a security problem.

Report it privately through GitHub:
[Security → Report a vulnerability](https://github.com/tagwire/musicbrainz-api/security/advisories/new).
Only the maintainers can read the report.

Please include:

- the version of the crate and the features enabled;
- what an attacker can do, and under which conditions;
- a minimal reproduction (code, or the HTTP response that triggers it).

## What to expect

This project is maintained on a volunteer basis. We aim to:

- acknowledge the report within **7 days**;
- tell you whether it is accepted, and the planned fix, within **30 days**;
- publish the fix, then a GitHub security advisory and a
  [RustSec](https://rustsec.org) advisory, crediting you unless you prefer
  otherwise.

Please keep the issue private until the fix is published.

## Scope

In scope, for example:

- an OAuth token exposed: written to logs or `tracing` events, sent to
  another host (redirects), or kept in an error message;
- a search value that changes the meaning of a query despite escaping;
- a panic, unbounded memory use or hang caused by a response body;
- a way to make the client exceed the MusicBrainz rate limit, which could
  get the user's IP address blocked.

Out of scope:

- vulnerabilities of the MusicBrainz servers or website: report them to the
  MetaBrainz Foundation;
- the accuracy of the data returned by MusicBrainz;
- vulnerabilities in dependencies with no impact on this crate: report them
  upstream (`cargo deny` checks the RustSec database in CI).
