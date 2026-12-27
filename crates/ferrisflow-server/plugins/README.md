# Plugin resources and hooks

A plugin declares its installed prerequisites with `dependencies`, for example
`[{"id":"ferrisflow.content-types","version":"^1.0.0"}]`. Imports check the
installed, enabled version. Dependency downloading and installation are separate.

Plugins extend manifests through `resourceTypes`. A type declares its `name`, a
`create` workflow, and optionally a `postInstall` workflow. Other plugins supply
`resources: [{"type":"content-type","definition":{...}}]`. A provider may also
specify a `source` path such as `database.contentTypes` for an existing manifest
collection. Consumers explicitly depend on the provider. Unknown types fail.

Import saves the plugin and its workflows, runs each resource's create workflow,
then its post-install workflow. Finally it runs the importing plugin's optional
`hooks.postInstall` workflow. Resource hooks receive `definition`, `resource`, and
`plugin`. All database and workflow changes share one transaction; a failing hook
rolls back the import. Reapplying a package updates workflows by document identity.

`ferrisflow.content-types.json` implements content types using OWS workflows. Its
create handler validates the schema, creates the physical table, and registers the
schema. Its post-install handler generates CRUD workflows from JSON templates.
`local.novels.json` supplies novels and chapters definitions and the existing
crawler workflows. `example.novels.json` is a smaller package for experimentation.
Neither consumer supplies CRUD implementations.

`"visibility": "public"` in a manifest lets people view the plugin's pages, views
and the data its `GET` workflows answer without signing in. Without it a plugin is
private. A page, a view or a workflow (in `document.metadata`) may set its own
`visibility`, `public` or `private`. Visitors never see the actions a view declares
in `createAction`, `actions`, `rowAction` and `rowActions`. An administrator can
override the manifest on the plugin's screen.

Workflows reach Ferrisflow's own database with the `core.database` node of
`ows-core-nodes`. It needs no connection settings, works on SQLite and PostgreSQL,
and inside an install hook it belongs to the install transaction. `operation` is
`select`, `insert`, `update`, `upsert`, `deleteTable`, `executeQuery`,
`listColumns`, `createTable` or `transaction` (its `statements` are written all
together or not at all). `requireRows` fails when no row matches, and an upsert
takes `keepColumns` and `greatestColumns`. `select` returns 50 rows unless
`returnAll` or `limit` says otherwise.

For everything else, workflows call `ferrisflow.primitive` with a `primitive` argument:

- `clock.now`: the current time.
- `workflow.save`: validate and save an OWS `definition`.
- `workflow.instantiate`: load a named `template` from an installed `plugin`'s
  `workflowTemplates`, substitute `parameters`, then validate and save each
  definition. `{{name}}` substitutes string parameters; `{"$parameter":"name"}`
  substitutes any JSON value. Template expressions remain workflow expressions.

Data tables lists actual database tables and displays their records using the
shared DataTable component. Plugin datatable views can use the generated REST
routes at `/api/collections/<content-type-uid>` and the generated workflow names.
Browsing a table shows at most 1,000 records.

## Novels plugin

Novels and chapters are public by default: anyone who can reach the server can read
them, including the downloaded chapter text. Importing, refreshing, editing and
deleting need a sign-in. Choose **Make private…** on the plugin's screen to close it.

`local.novels.json` version 0.2.0 requires the enabled content-types provider at
version 1.1.x or later within major version 1. Starting the updated server
registers the bundled provider automatically. Then update the existing
`local.novels` package through Plugins, or import it for a fresh installation. `example.novels.json` remains a small independent
example with its own `novels` collection; installing both packages is supported.

The Novels page provides **Import novel**, **Refresh**, **Edit**, and **Delete**
actions. Only Novels is in the navigation; chapters are read from their novel.
The Chapters page provides **Read**, **Edit**, and **Delete**. Read displays
sanitized chapter HTML in the workflow dialog. Record creation and editing use
forms generated from the collection schema; rich text uses a multiline input.
Workflow results and failures stay visible until the dialog is closed.

Import accepts a Brightnovels series URL and optional integer `chapter_from` and
`chapter_to` bounds, defaulting to chapters 1–5. `auto_update` defaults to false
for a new novel. Refresh loads the saved checkpoint and starts at the following
chapter unless an explicit `chapter_from` is supplied. Both workflows exclude
premium chapters and validate URLs and chapter ranges before network requests.
The parser expects Brightnovels' embedded `data-page` payload and chapter-list
response; tests use fixtures for those formats, without contacting the live site.

Each successful crawl saves the novel and all downloaded chapters in one
transaction. Unique indexes on novel `source` and chapter `source_url` make
reimports update existing records. Checkpoints cannot move backwards, and a
refresh that did not explicitly change `auto_update` preserves the current
stored preference. Failed downloads or failed writes leave the checkpoint and
records unchanged. Successful runs populate `source_site`, `last_checked_at`,
and chapter `downloaded_at` in UTC. Chapter numbers and checkpoints are integers.

The `refresh-auto-novels` OWS workflow runs every 30 minutes while the server is
running, refreshing only opted-in novels. A failure for one novel does not stop
the others. The server discovers schedule changes within five seconds and stops
future runs when the owning plugin is disabled or removed. Schedules run in the
server process; missed intervals while the server is offline are not replayed.
Run one scheduler instance per database to avoid duplicate network requests.
The existing list primitive's 1,000-record limit also bounds the auto-refresh
selection. Existing tables receive the new unique indexes on package update;
pre-existing duplicate source URLs must be resolved before that update succeeds.

The two crawl workflows are also exposed as `POST /api/novels/import` and
`POST /api/novels/refresh`. For example, import with this JSON body:

```json
{
  "novel_url": "https://brightnovels.com/series/your-series-slug",
  "chapter_from": 1,
  "chapter_to": 5,
  "auto_update": true
}
```

Additional reusable primitives used by the package:

- `database.batch`: run an array of database `operations` in one transaction;
  `returnInput` returns the supplied `input` after commit.
- `database` upserts accept a unique `conflictKey`, `maxFields` for values that
  may only increase, and `preserveFields` to leave stored values unchanged on
  conflict. `ensure` columns can request a `unique` index, including on an
  existing table.
- `clock.now`: return the current UTC timestamp in RFC 3339 format.

Native OWS `run.workflow` tasks can call other active, installed workflows.
Datatable `config.actions` and `config.rowActions` expose named workflows;
`inputMapping` maps input property names to dotted paths in the selected row.
