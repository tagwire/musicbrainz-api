//! Mistakes the type system must reject.
//!
//! The expected diagnostics (`tests/ui/*.stderr`) depend on the exact
//! compiler version — even a patch release can change them — and on the
//! features. So this test is ignored by default and run by the dedicated `ui`
//! CI job, on the pinned toolchain of `UI_TOOLCHAIN` in the workflow:
//!
//! ```text
//! cargo +1.100.1 test --test compile_fail -- --ignored
//! TRYBUILD=overwrite cargo +1.100.1 test --test compile_fail -- --ignored   # to update
//! ```
#![cfg(all(feature = "ureq", not(feature = "async")))]

#[test]
#[ignore = "pinned toolchain only: run by the `ui` CI job"]
fn compile_fail() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/browse_inferred.rs");
    for case in [
        "no_user_agent",
        "mbid_kind_mismatch",
        "browse_not_allowed",
        "browse_twice",
        "limit_zero",
        "limit_101",
        "include_of_another_entity",
    ] {
        t.compile_fail(format!("tests/ui/{case}.rs"));
    }
}
