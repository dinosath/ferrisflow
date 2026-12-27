# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0](https://github.com/dinosath/ferrisflow/releases/tag/ferrisflow-server-v0.3.0) - 2026-12-27

### Added

- *(mcp)* change and list what is public
- read public pages, workflows and plugins without signing in
- [**breaking**] connections in Settings, and ows-rs database nodes
- *(ui)* use the ows-rs node editor for workflows
- *(secrets)* limit a credential to a plugin, workflow group or workflow
- *(secrets)* encrypted credentials, variables and AI keys, with $secrets in workflows
- *(workflows)* next runs, a tabbed workflow page and a named list
- *(runs)* status beads, run timeline and a Home built on runs
- *(core)* content views, users, plugin packages and preferences
- *(ui)* plugins page, with plugin management moved into the core
- add desktop, web and mobile entry crates on the shared GPUI views
- add backend client with REST and embedded-core implementations

### Fixed

- *(auth)* read roles from the token when introspection omits them
- *(security)* keep workflows away from accounts and secrets
- *(auth)* require a matching role for a scope with OAUTH_REQUIRE_ROLES
- *(api)* only administrators read the users and app_settings tables

### Other

- Merge branch 'main' into feat/mcp-server
- Merge branch 'main' into claude/project-thread-18vul1
- move Docker, CI, release and docs from Dioxus to the GPUI apps
- split workspace into ferrisflow-core and ferrisflow-server
