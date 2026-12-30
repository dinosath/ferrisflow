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
in `createAction`, `actions`, `rowAction`, `rowActions`, `bulkActions`, `dataTransfer`, `entriesTable`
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
Datatable `config.actions`, `config.rowActions` and `config.bulkActions` expose named
workflows; `inputMapping` maps input property names to dotted paths in the selected row.

## View configuration

The app knows no plugin by name: a screen offers only what its view declares.

A `datatable` view takes `columns`, `createAction`, `actions`, `rowActions`, `bulkActions`,
`rowNavigation.pathTemplate` and `dataTransfer` (`"content-types"` adds import and
export of content types).

`bulkActions` takes entries such as `{"label": "Archive", "workflow": "books-archive"}` and
adds checkboxes to the table. The workflow must be in `config.workflowNames`, and runs once
for all the selected rows. Its input is `{"rows": [...]}`: the rows as the data source sent
them, or with `inputMapping`, an object with the mapped values for each row. The fields of an
`input` in the entry are sent beside `rows`. The person sees the input and confirms it before
the workflow runs. Rows are told apart by `id`, else by `uid`.

A `workflow-list` view with `config.listView.settings.enableBulkActions` lets people run
several of its workflows at once, one after the other and without input.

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

## Pages

`pages` holds pages written as typed JSON. `examples/plugins/reading-log.json` is a whole
plugin to start from: a dashboard, forms, a page about one record, a widget, and a table of its own that
the workflow in `hooks.postInstall` creates. That workflow runs again at every start, so it has
to leave what is there alone, as `createTable` does. Import the example on the Plugins screen. The page builder writes the same format, so the easiest way to make a
page is to build it in the app and copy its JSON.

A page has `schemaVersion: 2`, an `id`, a `name`, `data`, `root` and, when it needs them,
`params`, `state` and `overlays`. It opens at `/plugins/<plugin>/pages/<id>`; the values of
its `params` follow as further parts of the address, in order, so `params: [{"name":"id"}]`
reads `42` from `/plugins/<plugin>/pages/book/42` as `{{ params.id }}`.

- **Nodes** are `{id, component, props, style, children}`. Components and their settings
  have the names of GPUI Kit. `style` takes tokens such as `"gap": 4`, `"text": "text_xl"`
  or `"color": "muted_foreground"`, never a color code or a position.
- **Data** comes from a `workflow`, or is `static` and written in the page. The workflow may
  belong to any plugin. It must be exposed to views (`"exposedTo": ["view"]` in
  `document.metadata`) or answer a `GET` route. Each source loads on its own, and what shows
  it says when it is loading, empty or failed.
- **Expressions** are `{{ data.<source>.<field> }}`, `{{ form.<control> }}`,
  `{{ item.<field> }}`, `{{ params.<name> }}`, `{{ state.<name> }}`, `{{ props.<input> }}`
  and, after a workflow ran, `{{ result.<field> }}`. A filter may follow: `count`,
  `sum: <field>`, `number`, `json` or `default: "text"`. There is no other code in a page.
- **Actions** run a workflow and nothing else changes data. `input` maps values, `confirm`
  asks first, and `then` lists what follows: `refresh`, `notify`, `close`, `navigate`,
  `showOutput`, `setState` or `resetForm`. `open`, `close`, `navigate`, `setState` and
  `refresh` also work without a workflow. An optional number or date that was left empty
  is not sent, so a new record goes without it. Emptying one that started with a value from
  the page's data sends `null`, which clears it: let the workflow's input accept that, as in
  `"type": ["integer", "null"]`. Visitors can look at a public page, but not run its actions.

A page may still name a view with `{"id", "view"}`, and pages in the first format
(`"source": "core.page"`) are converted when they open.

- **Tables** (`DataTable`) let people reorder, hide and resize columns, sort, and select rows. The
  arrangement is remembered per table, by the `id` of its node and the `field` of each column, so keep
  those the same between versions. With one `rowActions` entry, or one whose `look` is `primary`, that one
  is a button in the row; the others are in the row's `…` menu. `bulkActions` takes the same entries for the
  selected rows and adds checkboxes, which `"selectable": true` also does. Its actions read `{{ item.rows }}`,
  the selected rows as they were loaded, and `{{ item.count }}`. A workflow without an `input` is called once with
  `{"rows": [...]}`. `rowKey` names the field that tells rows apart, `id` when it is left out.

## Widgets

`widgets` holds parts that pages can reuse. A widget has an `id`, a `name`, `inputs`
(`{name, label, type, default}`) and a `root` like that of a page. It reads its inputs as
`{{ props.<name> }}`, and a `Slot` node marks where the children it is given go. Widgets of
enabled plugins are in the page builder under Plugin widgets, and any page can use one with
`{"component": "Widget", "props": {"name": "<plugin>/<widget>", "inputs": {...}}}`.

Typed pages and widgets are checked on import, so a mistake is reported with its place.
