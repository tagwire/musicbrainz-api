//! Mistakes the type system must reject. The expected diagnostics depend on
//! the compiler version and on the features: run on the latest stable, with
//! the default features only (see CI).
#![cfg(all(feature = "ureq", not(feature = "async")))]

#[test]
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
    ] {
        t.compile_fail(format!("tests/ui/{case}.rs"));
    }
}
