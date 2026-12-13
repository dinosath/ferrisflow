# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0](https://github.com/dinosath/ferrisflow/compare/v0.2.0...v0.3.0) - 2026-12-12

### Added

- *(auth)* disable internal auth and user management when OIDC is enabled
- export plugin packages and add fullstack service unit

### Fixed

- *(novels)* download all new Bright Novels chapters per check

## [0.2.0](https://github.com/dinosath/ferrisflow/compare/v0.1.2...v0.2.0) - 2026-11-27

### Added

- duplicate workflows

### Other

- add mise task for prek
- require CLI-based commit validation
- use prek for Git hooks
- remove commit hook shell script
- validate commit messages with convco
- require agent-specific commit identities
- use Rust for commit message checks
- enforce conventional commit messages
- Add OIDC sign-in and ID token validation ([#14](https://github.com/dinosath/ferrisflow/pull/14))

## [0.1.2](https://github.com/dinosath/ferrisflow/compare/v0.1.1...v0.1.2) - 2026-11-27

### Fixed

- validate and package release CLI stylesheets ([#12](https://github.com/dinosath/ferrisflow/pull/12))

### Other

- verify styling in Docker image E2E ([#11](https://github.com/dinosath/ferrisflow/pull/11))

## [0.1.1](https://github.com/dinosath/ferrisflow/compare/v0.1.0...v0.1.1) - 2026-11-09

### Added

- add pages primitive ([#4](https://github.com/dinosath/ferrisflow/pull/4))

## [0.1.0](https://github.com/dinosath/ferrisflow/releases/tag/v0.1.0) - 2026-11-05

### Added

- add release-plz ([#3](https://github.com/dinosath/ferrisflow/pull/3))

### Fixed

- *(fullstack)* gate server feature from wasm build

### Other

- Update ci.yml
- add dist-release and release-plz
- Optimize and build container images
- Expose workflows through REST endpoints
- Replace workflow editor with ows-rs
- add AI provider settings and workflow editor updates
- resize new node modal
- add http trigger
- add support for triggers via document.metadata.triggers
- add support for android
- add executions, text  editor tab and import/export options
- make ui behaviour similar to other editors
- switch frontend implementation in dioxus
- initial commit with backend and frontend generated code
- Initial commit
