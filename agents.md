# Ferrisflow contributor guide

This repository contains Ferrisflow, a Rust workflow application. Its UI is written once with GPUI and GPUI Kit and runs on the web, desktop and mobile.

## Commit messages

- Write every commit subject in Conventional Commits format: `<type>[optional scope][!]: <description>`.
- Use a lowercase type such as `feat`, `fix`, `docs`, `refactor`, `test`, `build`, `ci`, or `chore`, followed by a concise description.
- Use `feat`, `fix`, `perf`, `refactor`, or `revert` for changes that should trigger release-plz.
- Use the Git identity for the agent doing the work when creating commits: Codex commits as Codex, Claude as Claude, and so on. Do not use the repository owner's identity for agent-authored commits.
- Validate Conventional Commit messages only with the Rust-based `convco` CLI; do not implement a custom checker. Install the tools with `mise install`, then install Git hook shims with [`prek`](https://github.com/j178/prek) using `mise run prek install`.
- Run the configured hooks manually with `mise run prek run --all-files`.
- Do not create Bash or Python scripts. Use existing CLI tools or inline commands instead.

## Crate layout

- `ferrisflow-core`: SeaORM models, migrations and CRUD services (`core.workflows()`, `core.ai()`). No HTTP and no UI. Put new data logic here, not in controllers.
- `ferrisflow-server`: the axum REST API. Controllers stay thin wrappers over core services. `FERRISFLOW_WEB_DIR` makes it also serve the built web app.
- `ferrisflow-client`: the `Backend` trait the UI talks to. `HttpBackend` calls the REST API (web); `LocalBackend` (feature `local`) calls the core directly (desktop, mobile, offline). Add every new operation to the trait, both backends and the integration tests.
- `ferrisflow-ui`: GPUI views, shared by every app. It only knows `Backend`; never import `ferrisflow-core` or `reqwest` there.
- `ferrisflow-local`: opens the on-device SQLite store and a runtime for `LocalBackend`.
- `ferrisflow-desktop`, `ferrisflow-mobile`, `ferrisflow-web`: thin entry points. The web crate must stay wasm-only and must not depend on the core.

## UI conventions

- Follow the `gpui-kit` and `gpui-kit-design-guides` skills in `.claude/skills/`. Check real APIs in the dependency source instead of guessing.
- Colors, radii and spacing come from `cx.theme()` and the rem scale; no raw hex, rgb or px values in views.
- `shadcn` is the default design; `DESIGN.md` documents it and the designs people can choose instead.
- Record tables use the shared `DataTable` component: `RecordTable` in `gpui-kit-json` (`render::table`), built on `gpui_kit::component::table::DataTable`, with the helpers in `crates/ferrisflow-ui/src/records.rs`. Do not build one by hand with `Table::new()`. Offer an action only to someone who can run it, and give each table its own layout ID, so that its columns are remembered.
- Use `Button` for commands, stable domain-based `ElementId`s (never list indexes), sentence-case copy, and an `…` on commands that open a dialog.
- Confirm destructive actions with an alert dialog whose button names the action ("Delete"). Error messages say what happened and how to recover.
- Hold view state in `Entity<T>`; load data with `cx.spawn` and `Remote<T>` so stale replies are ignored and old data stays visible while refreshing.
- Keep logic that does not need GPUI (formatting, load state) in `ferrisflow-client` so it can be unit-tested without a window.
- Give every control a name a test can find: `aria_label` on inputs and textareas, a visible label or tooltip on buttons (`Button` has no `aria_label`).

## Testing

Anything checked by hand in the running app must also exist as a test, in the same change. Do not leave a flow verified only by an ad-hoc driver session.

- Unit tests sit next to the code (`#[cfg(test)]`). Pure logic (manifest and view mapping, form parsing, routes, versions) is tested there, without a window.
- Core and offline behavior is tested through `LocalBackend` in `crates/ferrisflow-client/tests/local_backend.rs`. Server routes are tested in `ferrisflow-server`.
- End to end tests live in `crates/ferrisflow-desktop/tests/e2e/` (`harness.rs`, then one module per area: `shell`, `plugins`, `workflows`, `data_tables`, `data_transfer`). Each test opens the real app in a headless window on a fresh offline database and walks a flow with `#[gpui_kit::test]`. Add a test to the matching module, or a new module listed in `main.rs`.
  - Use the `Ui` helper: `click`, `fill`, `press`, `wait_for_label`, `has`, `value_of`. It finds controls by accessible label and waits for the database's replies.
  - Test the failure case too (blank name, invalid input), not only the happy path.
  - After writing a test, break the code under test once and confirm the test fails.
  - Text without an accessible label cannot be asserted; add a label to the control instead of testing pixels.
- Pages are typed JSON (`schemaVersion: 2`). `crates/gpui-kit-json` holds the format, the renderer (feature `render`) and the Rust export, and must not depend on a Ferrisflow crate. `page_screen` shows a page, `page_builder` edits one, `page_editor` edits the older views of a content type. After a change to the export run `UPDATE_EXPORTED=1 cargo test -p gpui-kit-json --features render --test export` and read the difference.
- The real binary can be driven with the `driver` feature. Run `crates/ferrisflow-desktop/e2e/smoke.txt` with `FERRISFLOW_DATA_DIR=$(mktemp -d) GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=1300x800 cargo run -q -p ferrisflow-desktop --features driver < crates/ferrisflow-desktop/e2e/smoke.txt`. It needs a display and starts with `wait 6000` because a cold build races start-up. Screenshots are not supported on every platform; `click label:zzz` lists the visible labels.

## Building and checking

- Server and core: `cargo check -p ferrisflow-core -p ferrisflow-server`.
- Offline path: `cargo test -p ferrisflow-client --features local` and `cargo test -p ferrisflow-local`.
- UI and end to end: `cargo test -p ferrisflow-ui` and `cargo test -p ferrisflow-desktop --test e2e`. Everything: `cargo test --workspace --all-features`.
- Web: `cargo check -p ferrisflow-web --target wasm32-unknown-unknown`; bundle with `mise run frontend-build` (trunk).
- Desktop on Linux needs system libraries for GPUI (fontconfig, freetype, xkbcommon, wayland, xcb, alsa, vulkan). Without the fontconfig and xkbcommon development packages, build with `RUST_FONTCONFIG_DLOPEN=1` and a `LIBRARY_PATH` that holds `libxkbcommon.so` and `libxkbcommon-x11.so` symlinks. The mobile crate targets iOS only: GPUI has no Android backend.

## CI

- Pull requests and `main` use debug builds only. `--release`, `dist build` and the container images run for `v*` tags and manual runs of the CI workflow.
- In the `Rust checks` job, select the whole workspace (`--workspace --all-targets`) in every step that builds or runs tests. `-p <crate>` selects other dependency features and compiles most dependencies again.
- Mark a test that starts containers `#[ignore]`; CI runs ignored tests too. Tests run with cargo-nextest, each in its own process.
- The versions of trunk, wasm-bindgen and wasm-opt are pinned with checksums in the `Dockerfile`. When `wasm-bindgen` changes in `Cargo.lock`, change it there too.
- Do not add `paths-ignore` to a workflow with required checks: a check that never starts blocks the pull request.

## cargo-dist release workflow

- `.github/workflows/release.yml` is generated from `dist-workspace.toml`; regenerate it with `dist generate --mode ci` after changing dist configuration.
- The steps before the build are in `.github/dist-build-setup.yml`. dist silently drops keys it does not know from them, such as `working-directory`; read the generated workflow after a change.
- Verify generated CI with `dist generate --mode ci --check`. Do not set `allow-dirty = ["ci"]` unless intentionally maintaining a hand-edited workflow; it disables this check and can leave a custom release workflow in place instead of the plan/build/host/announce pipeline.
- Keep release-plz version/tag preparation separate from cargo-dist artifact build and GitHub Release hosting. Avoid duplicate custom workflows that build and publish the same tags.
