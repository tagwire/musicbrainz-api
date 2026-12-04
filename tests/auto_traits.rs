//! Auto traits the public API promises: clients, errors, requests and
//! results can be shared across threads. Losing one of them is a breaking
//! change; this test makes it a compile error.

#![allow(dead_code, reason = "compile-time checks only")]

use musicbrainz_api::Error;
use musicbrainz_api::config::{RateLimitInfo, Throttle, ThrottleStats, UserAgent};
use musicbrainz_api::ids::{AnyMbid, Mbid};
use musicbrainz_api::model::{Artist, Recording, Release};
use musicbrainz_api::query::{Browse, Lookup, Page, Scored, Search};

fn shareable<T: Send + Sync + Unpin + 'static>() {}

#[test]
fn core_types_are_send_sync_unpin() {
    shareable::<Error>();
    shareable::<UserAgent>();
    shareable::<Throttle>();
    shareable::<ThrottleStats>();
    shareable::<RateLimitInfo>();
    shareable::<Mbid<Artist>>();
    shareable::<AnyMbid>();
    shareable::<Artist>();
    shareable::<Release>();
    shareable::<Lookup<Artist>>();
    shareable::<Browse<Release>>();
    shareable::<Search<Recording>>();
    shareable::<Page<Release>>();
    shareable::<Scored<Artist>>();
}

#[cfg(feature = "ureq")]
#[test]
fn blocking_client_is_send_sync() {
    shareable::<musicbrainz_api::BlockingClient>();
}

#[cfg(feature = "reqwest")]
#[test]
fn async_client_is_send_sync() {
    shareable::<musicbrainz_api::Client>();
}
