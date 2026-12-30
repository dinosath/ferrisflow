# Ferris Workflow

Ferris Workflow is a Rust/axum service for storing and editing workflows that
use the Open Workflow Specification (OWS) / Open Workflow DSL.

## Apps

The UI is written once with [GPUI](https://crates.io/crates/gpui) and
[GPUI Kit](https://github.com/longbridge/gpui-kit) in `crates/ferrisflow-ui`, and
ships as three apps:

| App | Crate | Data |
| --- | --- | --- |
| Desktop (macOS, Windows, Linux) | `ferrisflow-desktop` | Embedded SQLite on the device, works offline |
| Mobile (iOS, experimental) | `ferrisflow-mobile` | Embedded SQLite on the device, works offline |
| Web | `ferrisflow-web` | The REST API of a Ferrisflow server |

Desktop and mobile call the `ferrisflow-core` library directly, so they need no
server. The web app calls the REST API, which is a thin layer over the same core.
GPUI has no Android backend yet, so Android is not supported.

## Run locally

### Linux development dependencies

Install the native libraries needed to build and run the GPUI desktop app. The
development packages provide linker files (such as `libxkbcommon-x11.so`) as
well as the runtime libraries.

On Fedora, Universal Blue, and other rpm-ostree systems:

```sh
sudo rpm-ostree install gcc gcc-c++ pkg-config fontconfig-devel freetype-devel \
  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libxkbcommon-x11 \
  libxcb-devel alsa-lib-devel vulkan-loader-devel libstdc++-devel
systemctl reboot
```

On Fedora Workstation or another DNF-based system:

```sh
sudo dnf install gcc gcc-c++ pkgconf-pkg-config fontconfig-devel freetype-devel \
  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libxcb-devel \
  alsa-lib-devel vulkan-loader-devel
```

On Debian or Ubuntu:

```sh
sudo apt install build-essential pkg-config libfontconfig1-dev libfreetype-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev \
  libasound2-dev libvulkan-dev
```

These are needed for desktop builds and desktop end-to-end tests. Server and
core-only builds do not need the GPUI desktop libraries. On Linux, if the
fontconfig development package is unavailable, set `RUST_FONTCONFIG_DLOPEN=1`
when building; installing the development packages above is the recommended
setup.

Start the REST API with the default local SQLite database
(`ferris-workflow.db` in the project root):

```sh
mise run backend-dev
```

Run the offline desktop app. On Linux it needs GPUI's system libraries
(fontconfig, freetype, xkbcommon, wayland, xcb, alsa and Vulkan):

```sh
mise run desktop
```

Its data lives in `$XDG_DATA_HOME/ferrisflow` (or the platform equivalent);
set `FERRISFLOW_DATA_DIR` to change it.

Serve the web app with live reload, proxying `/api` to the server above:

```sh
rustup target add wasm32-unknown-unknown
mise run web-dev
```

To serve the web app and the API from one process, build the web app and point
the server at it:

```sh
mise run frontend-build
FERRISFLOW_WEB_DIR=crates/ferrisflow-web/dist cargo run -p ferrisflow-server --bin ferrisflow
```

Open `http://localhost:8080`. Set `DATABASE_URL` to use a different database,
including PostgreSQL.

Configure the workflow editor's AI chat overlay in **Settings → AI integration**.
Add an OpenAI, OpenRouter, Ollama, or custom OpenAI-compatible provider, then
set its model and API key. Provider records are stored in the configured app
database; API responses expose only whether a key is saved, never the key. The
key is currently stored unencrypted at rest in that database.

## MCP server

`ferrisflow-mcp` lets an AI assistant use Ferrisflow over the
[Model Context Protocol](https://modelcontextprotocol.io) (stdio or HTTP): workflows and
runs, content types and records, database tables, views, plugins, connections,
credentials, variables, encryption, AI providers, users and appearance.

```sh
cargo build --release -p ferrisflow-mcp
claude mcp add ferrisflow -- "$PWD/target/release/ferrisflow-mcp"
```

By default it opens the desktop app's on-device store. Use `--data-dir DIR` for
another one, or `--url http://localhost:8080` (or `FERRISFLOW_URL`) for a running
server. Over stdio, sign in to a server with `FERRISFLOW_TOKEN`, or
`FERRISFLOW_USERNAME` and `FERRISFLOW_PASSWORD`; the server's usual permissions apply. Appearance settings
exist only in the on-device store.

### Over HTTP

`--http` serves the Streamable HTTP transport instead of stdio. Every request has
to be authorized.

**For several users**, put it in front of a Ferrisflow server:

```sh
target/release/ferrisflow-mcp --url http://localhost:8080 --http 127.0.0.1:8765
claude mcp add --transport http ferrisflow http://127.0.0.1:8765/mcp \
  --header "Authorization: Bearer $ACCESS_TOKEN"
```

Each caller signs in as themselves, with an OAuth access token or
`Authorization: Basic …` for a built-in account. The Ferrisflow server checks it
on every request and applies its own rules, so a disabled user or revoked token
stops working at once. A changed role applies to tokens issued afterwards. A caller is offered only the tools their access covers:

| Access | Tools |
| --- | --- |
| `ferrisflow:read` | Reading workflows, runs, data, views, plugins and settings |
| `ferrisflow:write` | Changing and running them |
| `ferrisflow:admin` | Credentials, variables, the encryption key and users |

A missing or invalid sign-in gets `401`; a sign-in without the access the server
requires to identify it (`ferrisflow:read`) gets `403`. Built-in users have read and write, and `admin` has all three. If your
provider names the scopes differently, set `OAUTH_READ_SCOPE`, `OAUTH_WRITE_SCOPE`
and `OAUTH_ADMIN_SCOPE` here as on the server.

Browsing the rows of those tables needs `ferrisflow:admin`, through the API as
well.

Workflows can use the server's own database, except the `users`, `app_settings`,
`credentials`, `variables`, `ai_providers`, `database_events`,
`database_trigger_registry`, `workflow_revisions` and `seaql_migrations` tables: a statement that names
one is refused, and so are database triggers on them.

On SQLite that check is complete. On PostgreSQL it can't be, because functions
such as `ts_stat` run SQL that arrives as a string. There, the node's `select`,
`insert`, `update`, `upsert` and `deleteTable` operations run as before, but SQL a
workflow writes itself (`executeQuery`) logs in as a second role that has no
rights on those tables.

Ferrisflow creates that role itself when the role in `DATABASE_URL` may create
roles and a master key is set. Otherwise, create it and name it:

```sql
CREATE ROLE ferrisflow_workflow LOGIN PASSWORD '...';
```

```sh
FERRISFLOW_WORKFLOW_DATABASE_URL=postgres://ferrisflow_workflow:...@host:5432/ferrisflow
```

Without a role, or with one that is a superuser or can reach a protected table,
hand-written SQL is refused. It runs on its own connection, so it is not part of
a plugin install's transaction and cannot create tables (use `createTable`).

A workflow can also open a connection to any server it names, so **give every
database a password** (no `trust` or password-less `peer` access from the
Ferrisflow host), and don't run Ferrisflow as a database superuser.
`docker-compose.yml` does neither, for local use. Add the hardened settings,
which need four variables from `.env.example`, to do both:

```sh
docker compose -f docker-compose.yml -f docker-compose.secure.yml --profile runtime up -d
```

It only creates the roles in a new data directory: for a PostgreSQL container
from before, remove it and its volume, or create the roles and the `ferrisflow`
database by hand.

**For your own on-device store** there is one user, so set a token:

```sh
export FERRISFLOW_MCP_TOKEN="$(openssl rand -hex 32)"
target/release/ferrisflow-mcp --http 127.0.0.1:8765
```

The server speaks plain HTTP, so put a TLS proxy in front of it before using it
across a network. Browser requests are only accepted from pages on the same
machine.

Other options:

- `--read-only` offers only tools that change nothing.
- `--schedules` also fires workflow schedules from this process. It is off so
  that schedules do not fire twice while the desktop app is open.

On the on-device store there is no sign-in: the assistant can do anything you can,
including running workflows and deleting data. Secrets are never returned, but a
secret you ask the assistant to save passes through it.

## API

The service exposes the existing CRUD contract:

```text
GET    /api/workflows
POST   /api/workflows
GET    /api/workflows/:id
PUT    /api/workflows/:id
DELETE /api/workflows/:id
GET    /api/workflows/:id/revisions
GET    /api/workflows/:id/revisions/:revision
POST   /api/workflows/:id/revisions/:revision/restore
GET    /api/workflows/deleted
POST   /api/workflows/deleted/:id/recover
DELETE /api/workflows/deleted/:id
```

### OAuth 2.0 API authentication

The API can validate OAuth 2.0 bearer access tokens with an RFC 7662 token
introspection endpoint. API authentication is required by default. Configure
`OAUTH_INTROSPECTION_URL`, `OAUTH_CLIENT_ID`, and
`OAUTH_CLIENT_SECRET`. The introspection client authenticates with HTTP Basic
and sends each access token in the request body. Remote introspection URLs must
use HTTPS; HTTP is accepted only for loopback development. Redirects are not
followed. `/api/health` remains public.

When authentication is enabled, requests without an active bearer token receive
`401`; if the identity provider cannot be reached, requests receive `503`.
Authenticated requests carry the provider's `sub`, optional `username`, and
space-delimited `scope` values as an authorization principal. The
`GET /api/auth/me` endpoint returns that principal. When authentication is
required, GET-like requests require `ferrisflow:read`, while POST, PUT, PATCH,
and DELETE require `ferrisflow:write`. Set `OAUTH_READ_SCOPE` or
`OAUTH_WRITE_SCOPE` to match the names issued by your provider. Set
`AUTH_REQUIRED=false` only for trusted local development or isolated tests;
user administration remains admin-only in every mode.

### Public content

Everything needs a sign-in unless it is marked public. Public content can be read
by anyone who can reach the server; creating, changing, deleting and running
things still need `ferrisflow:write`, and user administration
`ferrisflow:admin`.

| What | How it is marked public |
| --- | --- |
| Plugin | **Make public…** on the plugin's screen, or `"visibility": "public"` in its manifest |
| One page or view of a plugin | `"visibility": "public"` on that entry of the manifest |
| Page or data view | **Public** in the page's properties (`"visibility": "public"` in its document) |
| Workflow | **Public** in the workflow's settings (`document.metadata.visibility`) |

The choice made on a plugin's screen wins over its manifest and is kept when the
plugin is updated. A plugin that is private by that choice, or disabled, shows
nothing to visitors, whatever its parts declare. Built-in plugins cannot be made
public. A public plugin opens its pages and the data its `GET` workflows answer,
not the definitions of those workflows. A public workflow opens its definition
and, if it has a `GET` route, what that route answers.

`GET /api/public` lists what is public and never needs a sign-in. For the rest, a
request without a sign-in gets the same reply whether the content is private or
does not exist. Runs started by visitors are not added to the run history.

### OIDC browser sign-in

Set `OIDC_ENABLED=true` to show the single sign-on button and enable the
authorization-code callback. Ferrisflow uses the WebGates Axum OAuth2 gate for
authorization code, PKCE, state cookies, and signed session cookies. It requests
the `openid`, `profile`, and `email` scopes. Ferrisflow validates the returned ID
token's signature, issuer, audience, expiry, and per-login nonce against the
provider's JWKS, then introspects the access token and requires its subject to
match before mapping Ferrisflow scopes into a local session. Set
`OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, and the exact callback URI in
`OIDC_REDIRECT_URI` (default `http://localhost:8080/auth/oidc/callback`). The
authorization and token endpoints default to the standard
`{OIDC_ISSUER}/protocol/openid-connect/{auth,token}` paths; set `OIDC_AUTH_URL`
and `OIDC_TOKEN_URL` for providers that use different paths. The signing-key
endpoint defaults to `{OIDC_ISSUER}/protocol/openid-connect/jwks.json`; set
`OIDC_JWKS_URL` for providers that use a different JWKS path. API requests verify
the signed local session cookie without contacting the identity provider.
`OIDC_ENABLED` defaults to false, which keeps the built-in password login.

When `OIDC_ENABLED=true`, the identity provider is the only sign-in path.
Built-in authentication is turned off: HTTP Basic credentials (the local
`admin` account and database users) are rejected with `401`, the user
administration endpoints under `/api/users` return `404`, no admin password is
generated at startup, and the sign-in page shows only the single sign-on
button. `GET /api/auth/config` reports this as `internal_auth_enabled: false`.
Bearer tokens validated through OAuth introspection keep working.

WebGates requires a Ferrisflow session signing key pair when OIDC is enabled.
Generate one for local development and keep both files private:

```sh
openssl ecparam -name secp384r1 -genkey -noout -out oidc-session-private.pem
openssl pkey -in oidc-session-private.pem -pubout -out oidc-session-public.pem
```

The generated key files are ignored by Git. Use persistent keys in deployments
so sessions remain verifiable across restarts and app instances.

For a local FerrisKey provider, copy `.env.example` to `.env`, set the client
secret after creating a client, then start FerrisKey and its PostgreSQL database:

```sh
docker compose --profile oidc up -d postgres ferriskey-postgres ferriskey-migrate ferriskey ferriskey-webapp
```

Podman users can run the same profile with `podman compose`. Open
`http://localhost:5555` (admin/admin, unless `FERRISKEY_ADMIN_PASSWORD` is set), create a `ferrisflow` realm, and create
an enabled confidential OpenID Connect client with PKCE required and redirect
URI `http://localhost:8080/auth/oidc/callback`. Assign the `openid`, `profile`,
and `email` scopes, create the Ferrisflow API scopes (`ferrisflow:read`,
`ferrisflow:write`, and `ferrisflow:admin`) and add them to the client as
default scopes. Then create realm roles with the same three names, give each
user the roles they should have, and set `OAUTH_REQUIRE_ROLES=true`.

Ferrisflow reads the roles from the introspection reply, or from the access token
the provider has just confirmed as active when the reply has none.

**Set `OAUTH_REQUIRE_ROLES=true` with FerrisKey.** It hands a client's scopes to
any user who asks for them, including `ferrisflow:admin`, so without the role
check every user of the realm can be an administrator. Copy the client secret into both OIDC and OAuth
client-secret variables in `.env` and set `OIDC_ENABLED=true`. Run the
Ferrisflow web app on the host with the `.env` values exported:

```sh
set -a
. ./.env
set +a
FERRISFLOW_WEB_DIR=crates/ferrisflow-web/dist cargo run -p ferrisflow-server --bin ferrisflow
```

The provider issuer is `http://localhost:3333/realms/ferrisflow`; its introspection URL is
`http://localhost:3333/realms/ferrisflow/protocol/openid-connect/token/introspect`.
The default compose profile is unchanged and does not start FerrisKey.

### User administration

User administration is only available while OIDC is disabled; with OIDC
enabled, manage users in the identity provider. The service includes admin-only
user CRUD endpoints: `GET` and `POST
/api/users`, plus `GET`, `PUT`, and `DELETE /api/users/:id`. OAuth access tokens
must include `ferrisflow:admin` (or the configured `OAUTH_ADMIN_SCOPE`). The
local admin can use HTTP Basic authentication with username `admin` and the
generated password. On first startup, Ferrisflow creates a 256-bit random
password, saves an Argon2 verifier in the `app_settings` config table, and
prints the password once as a warning. Legacy SHA-256 verifiers are upgraded
to Argon2 after a successful login. Set `ADMIN_PASSWORD` to configure or
rotate it explicitly; use a long random value for this override. The browser UI
prompts for a username and password. Admin-created users can sign in when a
password of at least 12 characters is supplied in the user create or update
request; passwords are stored as Argon2 hashes. Existing profile-only users can
be given a password through `PUT /api/users/:id`. User objects have `username`,
optional `email`, and `display_name` fields. Use HTTPS when sending credentials
over a network.

### Credentials, variables and secrets at rest

Settings holds three kinds of secret: credentials (API key, bearer token,
basic auth, OAuth 2, SMTP and database connections), workspace variables
(secret or plain) and AI provider keys. Secret values are encrypted at rest with
envelope encryption: each value gets its own random data key and is sealed with
XChaCha20-Poly1305, and the data key is sealed with a master key. Every value records the id of its key (an HMAC
of the key, which reveals nothing about it) and is bound to its table, column and row id, so a
value copied to another row fails to open. The master key is never stored in the
database, and the API never returns a secret.

Give the server its master key with `FERRISFLOW_MASTER_KEY` (32 bytes as base64
or hex, for example `openssl rand -base64 32`) or `FERRISFLOW_MASTER_KEY_FILE`.
A SQLite store (the desktop app, or a server on SQLite) creates a key file
next to the database when none is set; keep it with the backups. A server on
PostgreSQL has no default, so set the key, otherwise saving a secret fails with a
message that says so. A value sealed with another key is reported as such, not as
corrupt data. Back the key up: without it the secrets cannot be read. Keys that
an earlier version stored as plain text are encrypted the next time the store opens.

Settings shows the id of the key in use. When the key is a file (the desktop app, or a
SQLite server with a key file), "Replace key…" makes a new one, moves the old one to
`<key file>.old` and seals everything, including stored runs, under the new key. Stored
run history (input, output, error and step log) is encrypted the same way, and runs
from before are sealed in the background on start. The credentials, variables and key
endpoints (`/api/credentials`, `/api/variables`, `/api/encryption`) need the admin
scope, even when `AUTH_REQUIRED` is off.

To rotate a key that comes from the environment, keep the old key as `FERRISFLOW_PREVIOUS_MASTER_KEY`
(comma separated for several) or as `<key file>.old`, put the new key in place, and restart.
Every value is sealed again under the new key on start; keep the old key until
no backup made with it is needed.

A workflow reads a secret by declaring it under `use.secrets` and writing
`${ $secrets.name }`. A name resolves to a variable, or to a credential: the bare
name gives its main field (a token, a password, a database URL) and
`name_field` gives any other field, such as `name_host` or `name_authorization`.
OAuth 2 access tokens are renewed before they expire. A credential is usable by the
whole workspace unless its "Used by" setting limits it to one plugin, one workflow
group (an OWS namespace) or one workflow (`namespace/name`); other workflows are
refused with a message naming where it is allowed. Only declared names are
opened, a name nothing defines fails the run with a message that names it, and
every secret value is replaced with `***` in the run's output, error and step log.

### Connections

Settings → Connections holds databases (SQLite, PostgreSQL, MySQL), SMTP servers, Redis, Kafka and
MongoDB. They are credentials, so passwords are encrypted and scopes apply. A connection (and a
variable) can carry tags, MIME types and schemas, and can be the default for one or more slots:
`database`, an engine (`sqlite`, `postgres`, `mysql`), a kind (`redis`, `kafka`, `mongodb`, `smtp`),
or one of its own labels. Each slot has one holder; giving it to another takes it from the first.

`core.postgres`, `core.mysql`, `core.sqlite`, `core.redis`, `core.mongodb` and `core.database`
nodes take `with.connection`:

```json
"connection": "reporting"                 // by name
"connection": "default"                   // the default for the node's engine
"connection": { "tag": "audit" }          // or "mimeType", "schema"
```

A selector that matches several connections takes the one that is a default, and fails if none is.
Without `connection`, a node with no settings of its own uses the default for its engine, and
`core.database` keeps working on Ferrisflow's own database. Elsewhere in a workflow,
`${ $secrets.default_<slot> }` reads the holder of a slot. There is no Kafka node yet, so Kafka
connections can only be read through `$secrets`.

### Plugin-defined content types

Content type screens, REST routes, and CRUD workflow definitions are declared
by the built-in Content types plugin in
`plugins/content-types/ferrisflow.content-types.json`. Its OWS workflows expose the schema
registry at `/api/content-type-registry` and records at `/api/content/{uid}`.
The plugin view lists its declared workflows and opens the standard workflow
runner; its UI and API declarations do not require a dedicated page or route
controller.

### Import and export data

The Content types page exports every content type to one JSON file, with or
without its entries, and imports such a file elsewhere. Types that are missing
are created; a type that exists with different fields stops the import. On the
page of one content type, and for a selected table under Data, the rows are
exported and imported as JSON (a list of objects) or CSV (the first line names
the columns). An empty CSV cell means no value, and `""` an empty text.

A row whose `id` is already stored is skipped unless you choose to replace it.
The rows of one table are written together: when one is refused, none is kept.
Tables that Ferrisflow manages itself, such as users, credentials and
workflows, cannot be imported or exported this way.

```text
GET  /api/database/tables/{table}/records?all=true
POST /api/database/tables/{table}/records   {"rows":[{"title":"Dune"}],"replace":false}
DELETE /api/database/tables/{table}/records?id=7
```

An import over the API takes up to 32 MB at a time and needs write access.

### Plugins and workspace primitives

Plugins are declarative packages. A manifest can include database content
types, workflow definitions, menu items, saved views, and references to other
plugins. Plugin files are JSON; resource arrays can include `{"$file":"..."}`
entries that point into the package's `files` map. File references are relative
to the package and cannot traverse parent folders. URL dependencies are fetched
over HTTPS, checked against private/reserved network addresses, and composed
into the parent package.

Every inline or expanded plugin workflow is validated as an OWS workflow when
the package is created, updated, or imported. The built-in Content types plugin
ships real OWS CRUD workflows; their `call` tasks execute database operations
through Ferrisflow's content database functions.

The same package can be stored as one manifest:

```json
{
  "schemaVersion": 1,
  "id": "acme.inventory",
  "name": "Inventory",
  "version": "1.0.0",
  "plugins": [{"file": "plugins/audit.json"}],
  "database": {"contentTypes": [{"$file": "database/products.json"}]},
  "workflows": [{"$file": "workflows/reorder.json"}],
  "menuItems": [{"label": "Products", "path": "/content-types", "icon": "table"}],
  "views": [{"$file": "views/products.json"}]
}
```

Or as a bundle with a manifest file and resource files:

```json
{
  "entry": "plugin.json",
  "files": {
    "plugin.json": "{\"id\":\"acme.inventory\",\"name\":\"Inventory\",\"version\":\"1.0.0\",\"database\":{\"contentTypes\":[{\"$file\":\"database/products.json\"}]},\"workflows\":[],\"menuItems\":[],\"views\":[]}",
    "database/products.json": "[{\"uid\":\"products\",\"display_name\":\"Products\",\"schema\":{\"fields\":[{\"name\":\"name\",\"label\":\"Name\",\"type\":\"text\",\"required\":true}]}}]"
  }
}
```

Manage packages through **Plugins** or the REST API:

```text
GET/POST       /api/plugins
GET/PUT/DELETE /api/plugins/:id
PUT            /api/plugins/:id/enabled
PUT            /api/plugins/:id/visibility  {"visibility":"public"}  (or "private")
POST           /api/plugins/import      {"url":"https://…/plugin.json"}
GET            /api/plugins/menu-items
```

Enabled plugin menu items open the view declared by that plugin. Plugin
packages are stored as declarative bundles; their content types, workflows,
and views remain available in the package manifest for inspection and
composition.

### Workflow history and recovery

Every change to a workflow is kept as a numbered revision, including changes made
by plugins, the API and the MCP server. Workflows saved before this existed start
their history with what was stored at the upgrade. Each workflow keeps its newest
100 revisions.

- **History** on a workflow's page lists what changed and when. **View** shows a
  revision's definition and **Restore…** puts it back as a new revision, so a
  restore can itself be undone. Whether the workflow is active stays as it is.
- **Deleted workflows**, in the workflow list, brings a deleted workflow back with
  its id, runs and history. It comes back switched off, so review it before you
  switch it on. A plugin's workflow can't be recovered once the plugin has put it
  back by itself.
- **Delete permanently** there erases the workflow and its history. Until then a
  deleted definition stays in the database, with anything written into it.

### Duplicate workflows

Use the copy button beside a workflow in the workflow list to create a
`Copy of …` workflow from its definition. The copy starts inactive, so any
scheduled or database triggers must be reviewed before enabling it.

### Expose a workflow as a REST endpoint

Open the workflow's **REST API settings**, enable **Expose via REST API**, and
choose an HTTP method and path under `/api/` (for example, `POST /api/orders`).
Save the workflow and make sure it is active. Requests to the endpoint execute
the workflow synchronously and return a JSON execution result.

The request is passed to the workflow as `request`, with `method`, `path`, the
raw `query` string, `headers`, and parsed JSON `body` fields. For example:

```sh
curl -X POST http://localhost:8080/api/orders \
  -H 'Content-Type: application/json' \
  -d '{"customer_id":42,"items":[{"sku":"A-1","quantity":2}]}'
```

Custom endpoints use the same `/api/` namespace as the service API. Built-in
API paths are reserved. The workflow's OWS metadata stores the exposure under
`document.metadata.rest_api`.

The same operations are available over ConnectRPC at
`/entities.v1.EntityService/Execute` using `entity: "Workflow"`. ConnectRPC
dispatches in-process to these handlers, so OWS validation and persistence are
identical across both protocols.

### Container images

CI builds three images and publishes them to GitHub Container Registry on
`main` and version tags:

```text
ghcr.io/dinosath/ferrisflow           # API server only
ghcr.io/dinosath/ferrisflow-frontend  # Static web app with /api proxy
ghcr.io/dinosath/ferrisflow-fullstack # Web app and API in one server
```

The server and fullstack images use `/data` for the default SQLite database;
mount persistent storage there or set `DATABASE_URL` for an external database.
The frontend image proxies `/api/` to `FERRIS_WORKFLOW_API_URL`, which defaults
to `http://server:8080` for a Docker Compose service named `server`.

CI checks every pull request and every push to `main` with debug builds: it lints
and tests the Rust workspace, type-checks the web app and packages the Helm chart as
a downloadable workflow artifact. Optimized builds run only for `v*` version tags
and when the CI workflow is started by hand. Those runs build all three images at
once from `docker-bake.hcl`, publish them to GitHub Container Registry, and keep the
compiled dependencies there as `ferrisflow-buildcache` for the next release. The chart defaults to the versioned server
image `ghcr.io/dinosath/ferrisflow:v<appVersion>`; override `image.repository`
and/or `image.tag` when using another registry or image version. CI renders the
packaged chart to verify this default and explicit overrides.

Tagged releases also include a cargo-dist Linux archive and shell installer.
The archive contains the `ferrisflow` server executable and the built web app
files; set `FERRISFLOW_WEB_DIR` to that folder to serve both the UI and API. The release build targets
`x86_64-unknown-linux-gnu`.

The cargo-dist workflow at `.github/workflows/release.yml` is generated from
`dist-workspace.toml`. After changing the distribution configuration, run
`dist generate --mode ci` to update it, then `dist generate --mode ci --check`
to verify it is current. It runs the release plan on pull requests and builds,
hosts, and announces artifacts when a version tag is pushed.

The moving image tags are `edge` for the last run started by hand on `main`, `stable` and `latest` for stable
version tags, and `beta` for prerelease tags such as `v0.2.0-rc.1`. GitHub
prereleases older than 30 days are removed weekly along with their tags.

Build an individual image locally with BuildKit:

```sh
docker build --target server -t ferrisflow .
docker build --target frontend -t ferrisflow-frontend .
docker build --target fullstack -t ferrisflow-fullstack .
```

`docker buildx bake -f docker-bake.hcl` builds all three and compiles the server and the web app once.

The server and fullstack targets use Docker Hardened Images when credentials are
available. Authenticate with `docker login dhi.io` before building locally.
Configure the repository secrets `DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN` for
CI to use DHI; otherwise CI uses the distroless static runtime.

### Releases

Pull request commits must follow Conventional Commits, for example
`feat: add a node editor` or `fix(api): handle empty input`. Commits that start
with `feat`, `fix`, `perf`, `refactor`, or `revert` prepare a version and
changelog update through release-plz. The generated release pull request runs
the same CI checks as other pull requests. Release-plz updates Cargo manifests,
not Helm metadata, so the Release-plz workflow then sets `version` and `appVersion`
in `helm/Chart.yaml` on the release PR. If you change the version by hand, for
example to add a prerelease suffix, change the chart too; the chart check prevents
stale images.
After the PR is merged, release-plz creates a version tag and GitHub release.
Releases are git-only; no Cargo registry publishing is configured.

To publish a temporary prerelease, set the version in the release PR to include
a SemVer suffix such as `-alpha.1`, `-beta.1`, or `-rc.1`. release-plz marks
that GitHub release as a prerelease. Temporary prereleases are retained for 30
days before scheduled cleanup removes them.

The release workflow needs a repository secret named `RELEASE_PLZ_TOKEN`. It
must be a token with permission to create and update pull requests and push
release tags. A personal access token or GitHub App token is needed so the
release pull request and tags trigger their normal CI workflows. Configure the
`main` branch ruleset to require the `Conventional Commits`, `Rust checks`,
`Package Helm chart`, and `plan` checks before merging.

`definition_json` must contain a canonical OWS document. The service accepts
JSON (and YAML input for normalization), parses it with the official
`serverless_workflow_core` model, and stores normalized JSON. A non-persisting
validation endpoint is also available:

```text
POST /api/workflows/validate
{ "definition_json": "{ ... }" }
```

An OWS definition has `document` metadata and an ordered `do` task list. For
example:

```json
{
  "document": {
    "dsl": "1.0.3",
    "namespace": "default",
    "name": "hello",
    "version": "1.0.0"
  },
  "do": [
    { "greet": { "set": { "message": "hello" } } }
  ]
}
```

The editor currently supports adding and editing common OWS task forms such
as `set`, `call`, `wait`, `emit`, `switch`, `for`, `do`, and `try`, while the
JSON view remains available for the full specification surface.

## Verification

Authorization is tested end to end against
[FerrisKey](https://github.com/ferriskey/ferriskey) 0.12.1: access tokens through
the MCP server, and browser sign-in. The tests start FerrisKey and its database in
containers, so they need Docker or Podman, and `openssl`:

```sh
cargo test -p ferrisflow-mcp --test ferriskey --test ferriskey_browser -- --ignored
cargo test -p ferrisflow-core --test postgres -- --ignored
# rootless Podman
DOCKER_HOST=unix://$XDG_RUNTIME_DIR/podman/podman.sock \
  cargo test -p ferrisflow-mcp --test ferriskey --test ferriskey_browser -- --ignored
```

```sh
cargo check --offline
cargo test --offline --lib ows
mise run dev
```
