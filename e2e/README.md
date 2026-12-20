# E2E Tests (Rust)

## Status

The Dioxus-era stylesheet tests were removed with the migration to GPUI, which
draws to a canvas and has no stylesheets. Browser-level checks for the new web app
still need to be written; the API tests in `e2e_tests.rs` are unaffected.
