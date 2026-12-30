# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.0](https://github.com/dinosath/ferrisflow/compare/v0.5.0...v0.6.0) - 2026-12-30

### Added

- *(pages)* load page data from workflows and run page actions

### Other

- *(dist)* build only the server and only for tags
- *(server)* stop rebuilding the server on every cargo command
- *(pages)* [**breaking**] load typed pages from workflows only
- *(plugins)* [**breaking**] build plugin screens from what their manifests declare

## [0.5.0](https://github.com/dinosath/ferrisflow/compare/v0.4.0...v0.5.0) - 2026-12-28

### Added

- *(workflows)* keep a history and recover deleted workflows
- import and export content types and table rows

### Other

- Merge remote-tracking branch 'origin/main' into claude/project-thread-eb0fl3
- Merge remote-tracking branch 'origin/main' into claude/project-thread-a9w8jo

## [0.4.0](https://github.com/dinosath/ferrisflow/compare/v0.3.0...v0.4.0) - 2026-12-28

### Added

- add backend client with REST and embedded-core implementations
- *(ui)* add GPUI views for workflows, executions and AI providers
- add desktop, web and mobile entry crates on the shared GPUI views
- *(ui)* add the AI assistant to the workflow editor
- *(desktop)* open the main window centered with a default and minimum size
- *(ui)* match the Dioxus shell, overview, executions, workflow detail and account
- *(ui)* run with input, import and export workflows from the list
- *(ui)* workflow settings dialog, and visible buttons on form dialogs
- *(ui)* browse database tables on every platform
- *(ui)* plugins page, with plugin management moved into the core
- *(core)* content views, users, plugin packages and preferences
- *(ui)* port the Dioxus screens to GPUI
- *(ui)* introduce sea-glass theme tokens
- *(ui)* sea-glass shell and navigation
- *(runs)* status beads, run timeline and a Home built on runs
- *(workflows)* next runs, a tabbed workflow page and a named list
- *(editor)* one toolbar row with the rare actions in More
- *(data)* friendly table names, a System group, and a plugin summary
- *(ui)* command palette on Cmd+K and Ctrl+K
- *(ui)* restyle sign-in on the sea-glass backdrop
- *(pages)* gallery of page cards with a preview and a readable source
- *(pages)* grid outline toggle in the page builder
- *(workflows)* group the list by plugin with collapsible sections
- *(runs)* j and k move through runs while the table has focus
- *(plugins)* preview what a package adds before installing, then open the plugin
- *(workflows)* say which tables a workflow's results land in, on its page and on Home
- *(editor)* mark the step a failed check names, and title steps in plain words
- *(ui)* plain words for machine errors, and the inspector below the list on a narrow window
- *(home)* j and k move through today's runs
- *(data)* open a record in full beside the table
- *(editor)* list the steps to edit on a narrow window instead of the canvas
- *(ui)* switchable designs, each a theme file
- *(plugins)* plugins can declare designs
- *(ui)* show plugin menu entries in the navigation
- *(ui)* plugin menu entries in the bottom tabs on a narrow window
- *(secrets)* encrypted credentials, variables and AI keys, with $secrets in workflows
- *(secrets)* limit a credential to a plugin, workflow group or workflow
- *(ui)* use the ows-rs node editor for workflows
- *(ui)* import plugins from a folder or a file
- [**breaking**] connections in Settings, and ows-rs database nodes
- *(mcp)* a Model Context Protocol server for every Ferrisflow feature
- *(mcp)* serve over Streamable HTTP with --http
- *(mcp)* authorize every HTTP caller
- read public pages, workflows and plugins without signing in
- *(mcp)* change and list what is public

### Fixed

- *(web)* build the cdylib with trunk without a bin target
- sign-in against servers without a token validator, Enter in the new-workflow dialog
- *(ui)* zoom the canvas with Ctrl+wheel, and keep empty states on screen
- *(ui)* count a plugin's content types and workflows on its screen
- *(ui)* tint tables, lists, tabs and bars from the design
- *(content-types)* start from a valid schema, and say why an input was refused
- *(docker)* tag the target cache mount so cargo chef can clean it
- *(api)* only administrators read the users and app_settings tables
- *(auth)* require a matching role for a scope with OAUTH_REQUIRE_ROLES
- *(security)* keep workflows away from accounts and secrets
- *(auth)* read roles from the token when introspection omits them
- *(security)* run workflows' own SQL as a restricted PostgreSQL role
- *(docker)* give the trunk install its own cargo registry cache
- *(plugins)* show the new version as soon as an update finishes

### Other

- split workspace into ferrisflow-core and ferrisflow-server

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
