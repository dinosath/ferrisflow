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

`content-types/ferrisflow.content-types.json` implements content types using OWS workflows. Its
create handler validates the schema, creates the physical table, and registers the
schema. Its post-install handler generates CRUD workflows from JSON templates.
Its consumers supply no CRUD implementations.

`ferrisflow-core` bundles every `.json` package in a folder here as a built-in plugin.

`"visibility": "public"` in a manifest lets people view the plugin's pages, views
and the data its `GET` workflows answer without signing in. Without it a plugin is
private. A page, a view or a workflow (in `document.metadata`) may set its own
`visibility`, `public` or `private`. Visitors never see the actions a view declares
in `createAction`, `actions`, `rowAction`, `rowActions`, `dataTransfer`, `entriesTable`
and `exportPlugin`. An administrator can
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

Additional reusable primitives for plugins:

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

## View configuration

The app knows no plugin by name: a screen offers only what its view declares.

A `datatable` view takes `columns`, `createAction`, `actions`, `rowActions`,
`rowNavigation.pathTemplate` and `dataTransfer` (`"content-types"` adds import and
export of content types).

A `record` view shows one record at `/plugins/<plugin>/views/<view>/<id>`. Its
`dataSource.api.path` either holds `{id}` or lists records, with `config.key` naming
the field that holds the id. `title`, `image` and `text` are paths into the record;
`subtitle` and `facts` are templates such as `Updated {latest.downloaded_at|day}`,
left out when a value is empty. `back` is `{label, path}`. `exportRecord` copies the
record and its list, `entriesTable` names the field holding a table whose rows can be
imported and exported, and `exportPlugin: "content-type"` packages a content type.

`list` shows what belongs to the record: `items` (a field of the record) or `source`
(a REST path) with `match: {field, equals}`. `label` and `detail` are templates,
`order` a number field, `search` adds a filter, and `body` opens an item in a reader,
titled by `heading`, with `first` and `latest` buttons.
