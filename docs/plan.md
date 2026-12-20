# Ferrisflow redesign plan: "Sea glass"

Status: implemented in the GPUI app on `design/sea-glass` (see the status table below) · Date: 2026-12-19. The prompts in §6 and the file names in §5 describe the old Dioxus app and are kept for reference only; the GPUI crates replace `src/` and `assets/`.
Inputs: [`PRODUCT.md`](PRODUCT.md) (product truth), live app screenshots, the `frontend-design`, `ui-ux-pro-max` and `impeccable` skills.

This plan replaces Ferrisflow's visual identity. It also fixes the UX problems that matter most to the confirmed primary user: **low-code builders** who assemble tables, pages and workflows without hand-writing OWS. It covers light and dark themes from one token set.

How to use it: read sections 1 to 4 for the reasoning, then run the prompts in section 6 one phase at a time. Each prompt can be pasted into Claude Code as-is.

### Implementation status (GPUI)

| Phase | State | Where |
|---|---|---|
| 0. Blocking bugs | Done. Counts, content types, plugin datatables and the database-context bug have tests in `local_backend.rs`. | `ferrisflow-client`, `ferrisflow-core` |
| 1. Tokens, fonts, glass | Done. | `ferrisflow-ui/src/theme.rs`, `ferrisflow-client/src/theme_palette.rs` |
| 2. Shell and navigation | Done: rail, bottom tabs under 760 px, Keys and Settings hubs. | `nav.rs`, `app.rs`, `hubs.rs` |
| 3. Runs and Home | Done: beads, timeline, acknowledgement, first run, "Lands in", `j`/`k` on Home and Runs. | `overview.rs`, `executions.rs`, `runs.rs` |
| 4. Workflows | Done: grouped list, tabbed page, next runs, one-row toolbar, problems marked on the failing step, plain step titles, steps list on narrow windows. | `workflows/` |
| 5. Data, Pages, Plugins | Done: friendly names, System group, record inspector, page gallery, grid toggle, install preview with a count of what a plugin adds, then the plugin's own screen. | `data_tables.rs`, `pages.rs`, `plugins.rs` |
| 6. Palette, sign-in, mobile | Done: palette, sign-in, bottom tabs, inspector below the list under 1100 px. | `palette.rs`, `sign_in.rs`, `nav.rs` |
| 7. Audit | Partly done: no raw colours in views, all targets build. Screenshots are not supported by the GPUI test driver on this machine, so `docs/design/after/` is empty. | |

Not done: Keys has no credentials or variables store in the core (the Dioxus app had none), so "which workflows use this credential" has nothing to read. A bundled-plugin card gallery needs a catalogue of bundled packages.

---

## 1. Where Ferrisflow is today

Screenshots were taken from the live fullstack app (`dx serve --fullstack --features fullstack`) against a throwaway SQLite database, after installing the bundled `example.novels` plugin and triggering four runs. All screenshots are in [`docs/design/current/`](docs/design/current/).

| Overview | Workflows |
|---|---|
| ![Overview](docs/design/current/01-overview.png) | ![Workflows](docs/design/current/02-workflows.png) |
| **Workflow editor** | **Executions** |
| ![Editor](docs/design/current/04-workflow-editor.png) | ![Executions](docs/design/current/07-executions.png) |
| **Data tables** | **Plugin detail** |
| ![Data tables](docs/design/current/08-data-tables.png) | ![Plugin](docs/design/current/13-plugin-detail.png) |
| **Workflow detail** | **Mobile (390 px)** |
| ![Detail](docs/design/current/03-workflow-detail.png) | ![Mobile](docs/design/current/m1-overview.png) |

Also captured: login, new workflow, execution detail, content type, pages, page builder, plugins, plugin page, credentials, variables, AI settings, account, mobile workflows and mobile editor.

### 1.1 Design review findings

Severity: P0 blocks the task, P1 is major, P2 is minor, P3 is polish.

| ID | P | Where | What is wrong | Fix |
|---|---|---|---|---|
| F1 | P1 | Overview | All 4 runs had failed, yet the Overview showed "17 Active · Ready to run" and no runs at all. The home screen hides the one thing a builder needs to know. | The home screen leads with runs that need attention, and they stay there until opened (§4.1). |
| F2 | P1 | Everywhere | Names are machine IDs, such as `example.novels · novels-create #14` and `ferrisflow.content-types · content-records-list`. Non-technical builders can't tell workflows apart. | Show OWS `document.title` (or a humanized `name`), with the plugin as a secondary label and the ID only in details. |
| F3 | P1 | Errors | Raw errors reach the UI: "error decoding response body", "Primitive database context expired", "runtime error (status 400): about:blank: …", and a truncated schema URL. | Use one `ErrorPanel` vocabulary: what happened, which step, what to do. Raw detail moves behind "Show details". |
| F4 | P1 | Workflows list | Every row has 6 controls (run, settings, duplicate, download, YAML, more) plus a checkbox, which is 70 small targets across the 10 visible rows. | Show one primary action per row (Run) and move the rest to the row menu. |
| F5 | P1 | Workflow detail | The main content is a 600 px dark JSON dump. A builder can't see what the workflow does, when it runs, or where its data goes. | Lead with a step summary, the trigger and schedule, where results land, and recent runs. Move OWS to a "Definition" tab (§4.3). |
| F6 | P2 | Navigation | "Plugin menu" lists every plugin item with the same plug icon. Executions and run detail are separate places. Settings holds only "AI integration", while Account sits in a dropdown. | Restructure navigation (§4.0). |
| F7 | P2 | Visual system | Four stylesheets stack overrides with three competing palettes: sage green (`#303a35`), zinc (`#18181b`), violet (`#5049ba`, `#f4f3ff`) and coral (`#e66c56`). Type runs from 8 to 11 px in `workspace.css`. | Use one token file and delete the override layers (Phase 1). |
| F8 | P2 | Typography | Inter everywhere (the detector flagged it 5×). Labels are 8–9 px, and table headers are all caps with letter-spacing. | One distinctive family with a fixed rem scale and a 12 px minimum (§3.2). |
| F9 | P2 | Mobile | The sidebar collapses to an unlabeled icon column with three identical plug icons. The editor toolbar wraps into three rows. | Use a bottom tab bar on phones, with labels. Reflow the editor toolbar into one row plus an overflow menu. |
| F10 | P2 | Overview | The stat cards (Total, Active, Paused) all read 17/17/0 and say nothing about outcomes. The workflow status bar is a solid black bar. | Replace them with outcome numbers: failed and OK today, plus what workflows produced. |
| F11 | P2 | Editor | "Run" is the primary button even when the workflow can't be saved. "AI assistant" and "Workflow settings" float above the tabs. The node label is just "record / Call". | Put actions in one toolbar row, disable Run with a reason, and add plain-language step titles. |
| F12 | P3 | Detector | `impeccable detect` found 6 issues: Inter ×5 and one side-stripe accent border (`main.css:6`). | Fixed by Phase 1. |
| F13 | P3 | Login | A generic card with a placeholder "F" mark. There's no brand moment on the one screen everyone sees. | Restyle on the new backdrop with the Ferris mark (§4.9). |

### 1.2 Functional bugs found during the review

These aren't design issues, but they broke screens while the screenshots were being taken. Fix them first, because the redesign can't be verified on top of them. They reproduced on a fresh DB with the current working tree, which has uncommitted changes, so some may come from in-progress work.

1. **The Create page fails** with "error decoding response body" (`/pages/new`). See [`11-page-builder.png`](docs/design/current/11-page-builder.png).
2. **The content type `novels` was "not found"** after installing `example.novels` (`/content-types/novels`), even though the Data tables sidebar lists a `novels` table.
3. **The plugin page data table** shows "Datatable source must return an array or an object containing output/data array" (`/plugins/example.novels/pages/novels`).
4. **Plugin detail counts are wrong.** It shows 0 database schemas and 0 workflows for Novels, while the Workflows list shows 5 `example.novels` workflows.
5. **Runs triggered through `POST /api/executions`** for database-backed workflows fail with "Primitive database context expired".

---

## 2. How the direction was chosen

The `impeccable` new-work process rolled seeded directions. Each direction was sketched as a 1440×900 Overview using the real novels workflows, and you chose between them.

| Round | Options shown | Outcome |
|---|---|---|
| 1 | Chart and tide table · Departure board · The usual | You asked for more |
| 2 | Parcel tracking · Assembly booklet · The usual | You asked for glass themes |
| 3 | Frosted daylight · Night glass · **Sea glass** | You asked for a mix, so the plan uses Sea glass light with Night glass colours for dark ("Deep water") |

<details><summary>Earlier rounds (sketches kept for reference)</summary>

| Chart and tide table | Departure board | The usual |
|---|---|---|
| ![](docs/design/directions/assigned.png) | ![](docs/design/directions/challenger-gate-board.png) | ![](docs/design/directions/canon.png) |
| **Parcel tracking** | **Assembly booklet** | **Frosted daylight** |
| ![](docs/design/directions/assigned-r1.png) | ![](docs/design/directions/pick-r1.png) | ![](docs/design/directions/glass-daylight.png) |
| **Night glass** | | |
| ![](docs/design/directions/glass-night.png) | | |

Ideas that carry into Sea glass from these rounds. Each is a discipline, not a look.
- *Departure board*: a failed run **stays lit until someone opens it**.
- *Parcel tracking* and *Assembly booklet*: every run shows **which step it reached and where its data landed**.
- *Emission-line rail* (declined challenger): **state is never colour alone**. Shape carries it too: filled means done, a ring means running, a dashed outline means skipped, and a struck line means disabled.
- *Botanical folio* (declined): run durations are always compared **on one fixed scale**.
- *Crouwel grid* (declined): the page builder's layout grid is **a real, toggleable state**, not decoration.
- *Factory records catalog* (declined): every object has **one short, stable reference** that looks the same everywhere (`#1,204`, `Novels`).
</details>

---

## 3. The direction: Sea glass (light) and Deep water (dark)

| Light: Sea glass | Dark: Deep water |
|---|---|
| ![Sea glass](docs/design/directions/glass-sea.png) | ![Deep water](docs/design/directions/glass-sea-dark.png) |

The sketches use real workflow names from `plugins/local.novels.json`. Counts, times, the 403 error and the "Bright Novels login" credential are **illustrative** and don't come from your instance.

Source sketches: [`.impeccable/mocks/decision/glass-sea.html`](.impeccable/mocks/decision/glass-sea.html) and [`glass-sea-dark.html`](.impeccable/mocks/decision/glass-sea-dark.html).

**One line:** frosted sea-glass panels over a shallow-water colour field, with Ferris's crab orange as the only warm note, for a tool that tells builders what their automations made.

### 3.1 Colour tokens

Both themes use the same token names. Glass is used for structure (rail, top bar, panels, inspector, popovers). Data surfaces such as table bodies, editors and forms sit on the more opaque `--glass-strong`, so text contrast never depends on the backdrop.

| Token | Light (Sea glass) | Dark (Deep water) | Use |
|---|---|---|---|
| `--backdrop` | radial field: `#7FC8B8`, `#9ED6E0`, `#F4B79A` over `#CFEDE6→#BFE1E6` | radial field: `#0F5C5A`, `#1D3F6E`, `#6A2E3A` over `#08212A→#0B1B2B` | fixed body background |
| `--glass` | `rgba(232,248,244,.58)` | `rgba(10,32,40,.58)` | rail, top bar, panels |
| `--glass-strong` | `rgba(244,253,250,.82)` | `rgba(18,48,58,.82)` | selected rows, tables, forms, menus |
| `--edge` | `rgba(255,255,255,.70)` | `rgba(160,230,220,.16)` | 1 px panel border |
| `--hair` | `rgba(15,42,46,.11)` | `rgba(200,240,235,.10)` | row dividers |
| `--ink` | `#0F2A2E` | `#E8F4F2` | primary text |
| `--ink-2` | `#3F5F63` | `#A3BDBC` | secondary text (≥4.5:1 on `--glass-strong`) |
| `--ink-3` | `#7E9A9C` | `#6F8B8C` | icons, dividers, placeholders **only** (below 4.5:1, never body text) |
| `--accent` | `#0E7C7B` (white text) | `#3CC2B4` (`#04201F` text) | primary actions, selection, focus ring |
| `--crab` | `#E2683C` | `#F07A4C` | brand mark only, never state |
| `--fail` / `--fail-glass` | `#B8432F` / `rgba(255,226,214,.72)` | `#FF8A73` / `rgba(255,138,115,.14)` | failed runs, destructive |
| `--ok` | `#1C7A4E` | `#5ED3A0` | done |
| `--run` | `= --accent` | `= --accent` | running (shown as a ring, not a fill) |
| `--warn` | `#9A6A00` | `#F5C26B` | degraded or retrying |

Glass recipe: `backdrop-filter: blur(20px) saturate(150%)`, a 1 px `--edge` border, a 1 px inner top highlight, and a long soft drop shadow. Radii: 22 px for panels, 14 px for rows and pills, 12 px for buttons and inputs. Radius follows hierarchy; not everything gets the same value.

**Fallbacks (required):**
- `@media (prefers-reduced-transparency: reduce)` and `@supports not (backdrop-filter: blur(1px))`: panels become solid (`#EAF7F3` light, `#10262E` dark) and the backdrop turns flat.
- `@media (prefers-contrast: more)`: solid panels and `--ink-2` falls back to `--ink`.
- `@media (prefers-reduced-motion: reduce)`: no transitions beyond opacity.
- Performance: blur only fixed chrome and the few panels on screen. Never put blur on table rows or canvas nodes; they get a translucent fill without a filter.

### 3.2 Type

- **UI: Bricolage Grotesque** (variable, `opsz` 12–96, weights 400–800). It's distinctive at display sizes and calm at 14 px, and it replaces Inter. Load it from Google Fonts now; self-host it under `assets/fonts/` before release, because the Android and desktop builds can't rely on the network.
- **Code, OWS and IDs: Martian Mono** (400/500), used only in the text editor, definition tab and log lines. Never for labels.
- Scale (fixed rem, ratio about 1.2): 12 / 13 / 14 (body) / 16 / 19 / 23 / 28 / 34 px. Nothing below 12 px.
- Headings use `opsz` 48–72 with `letter-spacing: -0.02em`. Body uses `opsz` 14. Numbers are tabular wherever they line up.
- No all-caps labels and no tracked-out eyebrows. Section headings are sentence case at weight 750.

### 3.3 Layout and components

```
┌rail─┐┌top bar: crumb ······ search ⌘K ······ primary action ┐┌inspector (contextual)┐
│ F   ││                                                        ││ selected item:        │
│Home ││  page heading + one-line status sentence               ││  summary, steps,      │
│Runs②││  ───────────────────────────────────────────           ││  error + fix,         │
│Flows││  primary list (failed first)                           ││  actions,             │
│Data ││   (●) row  ·  title / context  ·  status tag  ·  time  ││  "Lands in"           │
│Pages││   ( ) row …                                            ││                       │
│Plug ││                                                        ││                       │
│Keys ││                                                        ││                       │
│ ⚙   │└────────────────────────────────────────────────────────┘└───────────────────────┘
```

- **Shell:** a 76 px glass icon rail with labels under the icons, a glass top bar, the content panel, and an optional 380 px inspector. Content is left-aligned. Below 1100 px the inspector becomes a sheet. Below 760 px the rail becomes a bottom tab bar with 5 items: Home, Runs, Build, Plugins, More.
- **Signature move:** list plus inspector. Selecting any run, workflow, table or plugin opens its inspector in place, and `j`/`k` moves to the next or previous item. Lists sort failures first by default.
- **Status vocabulary:** one `StatusBead` component. A filled bead means done (`--ok`), a filled bead in `--fail` with an × glyph means failed, a ring means running, a dashed ring means skipped or queued, and a struck bead means disabled. It's always paired with a text tag.
- Every interactive component has default, hover, focus-visible (2 px `--accent` ring, 2 px offset), active, disabled (with a reason in a tooltip), loading (skeleton rows, no centred spinners) and error states.
- Motion: 150–200 ms on state changes only. The inspector slides 8 px and fades. There are no page-load sequences.

### 3.4 Words

- Workflows are named by what they do: "Check Bright Novels for new chapters", not `check-brightnovels`. Machine names appear only in details and the definition tab.
- Runs use one verb per state everywhere: Running, Done, Failed, Skipped, Queued.
- Errors follow a three-part pattern: what happened, then where, then what to do. For example: "Stopped at step 2 · The site returned 403 Forbidden · The credential "Bright Novels login" may have expired. [Check credential] [Run again]".
- Empty screens invite action: "No pages yet. Pages show a table's records to people. [Create page]".

---

## 4. Screens and new UX

### 4.0 Navigation (changed)

| Today | New | Why |
|---|---|---|
| Overview | **Home** | Outcome-first landing |
| Executions + execution detail (separate) | **Runs** (list + inspector, badge = unopened failures) | One place to see and fix runs |
| Workflows | **Flows** (label "Workflows" on desktop) | Same destination |
| Data tables | **Data** | Same |
| Pages | **Pages** | Same |
| Plugins + "Plugin menu" section | **Plugins**; plugin-contributed pages become a "Your pages" group shown under Pages, each with its own icon from the manifest | Removes the identical plug icons |
| Credentials, Variables | **Keys** (one destination, two tabs) | Two rarely visited items become one |
| Settings > AI integration, Account (dropdown) | **Settings** hub: General, Appearance (theme), AI providers, Users, Account | Settings becomes a real section |

All items keep using `SidebarItem` and `SidebarSection` (AGENTS.md). The rail is a new *layout* of those shared components, not new item markup. Add an `icon_only` or `compact` prop rather than a one-off style.

### 4.1 Home (redesign of Overview)
Shown in the §3 sketches. It contains a greeting with a status sentence, outcome counts (failed today, OK today, and the top output metric such as "New chapters"), and "Today's runs" sorted failed first with an inspector for the selected run. The right column holds the inspector plus "Lands in" (the tables and pages the run writes to).
- A failed run stays pinned at the top until opened. This **needs backend work**: add `acknowledged_at` to `executions` and `PUT /api/executions/{id}/acknowledge`.
- **First run (new):** when there are no workflows, Home shows three ways to start: install a plugin (featuring the bundled Novels and Content types), import (`ImportSourceDialog`), or start a blank workflow.

### 4.2 Runs (merges Executions and execution detail)
The same list and inspector pattern, plus filters for status, workflow, plugin and date in the table toolbar (AGENTS.md). The inspector shows a step timeline built from `logs_json`: each step's title, duration and result on one fixed time scale, the error with its fix, input and output behind disclosure, "Run again" and "Open workflow". The `/workflows/:id/executions/:execution_id` route keeps working and opens Runs with that run selected, so deep links survive.

### 4.3 Workflow detail (redesign)
It gets the tabs **Overview · Steps · Runs · Definition**.
- **Overview** shows "When it runs" (schedule, API endpoint, DB trigger, or called by another workflow), "What it does" (the step list), "Where results land" (tables and pages), and the last 14 runs as a fixed-scale bar strip.
- **Definition** holds today's JSON and YAML view, in Martian Mono on `--glass-strong`. It isn't a dark slab.

"Next run at" **needs backend work**: an endpoint that returns upcoming times computed from the OWS `schedule` block (`workflow_schedules.rs` already parses it).

### 4.4 Workflow editor (restyle and clarify)
- There's one toolbar row: mode tabs (Visual · Text · Runs) on the left, and Import, Input, AI assistant and Settings in an overflow on the right next to **Run**.
- Run is disabled with a reason while validation fails. Validation issues show inline on the node that has them; they also appear in the floating toast.
- Nodes show a plain-language title, with the task type as a small tag: "Load tracked novels · Call", not "record / Call".
- Canvas: a backdrop-tinted dot grid. Nodes use `--glass-strong` without blur. Edges use `--ink-3`, and the running or failed path is drawn in `--accent` or `--fail`.

### 4.5 Workflows list
- Each row shows the title, the plugin, a trigger summary ("Hourly", "API POST /novels", "Called by workflow"), the last run's `StatusBead` and time, and a Run button. Everything else moves to the row menu.
- Group by plugin, collapsible, with 53 novels workflows in mind. The `DataTable` toolbar provides search and Import.

### 4.6 Data and Pages
- **Data tables** gets the same list plus inspector. The table list on the left uses friendly names ("Chapters", not `content_entries`). System tables (`app_settings`, `users`, `ai_providers` and so on) move under a collapsed "System" group.
- **Pages** gets a gallery of page cards with a small live preview, each listing its source table.
- **Page builder** gets a grid-visibility toggle as a real state, and inspector styling that matches the shell.

### 4.7 Plugins (redesign) and the new install flow
- The plugin detail reads like a package manifest: "This plugin adds" 53 workflows, 2 tables, 1 page and 1 menu item, then each group as a list with links. It also shows the version, source, "Export plugin" and "New version". Fix the wrong counts (§1.2).
- **New screen, "Add a plugin":** bundled plugins as cards, import from URL, file or text through the shared `ImportSourceDialog`, a preview of contents before install, and a success state that links to the new pages and tables.

### 4.8 Keys (Credentials and Variables)
Two tabs with a shared `DataTable`. A credential row shows which workflows use it. That's the link the Home error ("Check credential") jumps to.

### 4.9 Login
Sea-glass backdrop with one glass card, the Ferris mark in `--crab`, and the same form. Theme follows the system setting.

### 4.10 Command palette (new)
`⌘K` / `Ctrl K` opens a glass dialog. It searches workflows, tables, pages, plugins and runs by title, and offers actions such as "Run …", "New workflow" and "Open settings". It's keyboard-first and announces results to screen readers.

### 4.11 Mobile (390 px)
A bottom tab bar, list screens with the inspector as a full-height sheet, and a read-only editor canvas plus a Steps list for editing.

---

## 5. Implementation constraints (from AGENTS.md and the codebase)

- Keep all four launch modes building: `cargo check --no-default-features --features server|fullstack|api-server|web`.
- Use the shared components: `SidebarSection`, `SidebarItem`, `DataTable`, `DataTableRow`, `DataTableCell`, `ImportSourceDialog`, and `Shell.actions` for the primary create action. Delete obsolete styles when markup goes away.
- Don't add Bash or Python scripts. Use Conventional Commits, validated with `convco`, and agent-specific Git identities.
- Plain CSS in `assets/`. Introduce `assets/theme.css` (tokens plus glass primitives) and fold `workspace.css`, `type-scale.css` and `main.css` into token-based rules, removing the stacked palettes.
- Theme: `data-theme="light|dark"` on `<html>`, defaulting to `prefers-color-scheme`, with the choice saved in `localStorage` under Settings > Appearance.

---

## 6. Phased prompts

Run these in order, one per session or PR. Every prompt assumes the agent reads `AGENTS.md`, `PRODUCT.md` and this `plan.md` first.

### Phase 0: fix the blocking functional bugs
```
Read AGENTS.md and plan.md §1.2. On a fresh SQLite DB (DATABASE_URL=sqlite:///tmp/ff/review.db?mode=rwc, ADMIN_PASSWORD set), install plugins/example.novels.json via POST /api/plugins and reproduce the five bugs listed in §1.2. For each one, find the root cause, fix it, and add a regression test (Rust unit/integration tests, or the e2e crate where it fits). Don't change styling. Verify all four feature builds from AGENTS.md "Cargo launch modes". Commit each fix separately as fix(<scope>): … using convco.
```

### Phase 1: token system, fonts and glass primitives
```
Read AGENTS.md, PRODUCT.md and plan.md §3. Create assets/theme.css with the light and dark tokens from §3.1 (same variable names for both, switched by [data-theme] on <html> with a prefers-color-scheme default), the type scale from §3.2 (Bricolage Grotesque for UI, Martian Mono for code; self-host the woff2 files under assets/fonts/ and load them with @font-face), and glass primitives (.glass, .glass-strong) including the reduced-transparency, @supports-fallback, prefers-contrast and reduced-motion rules. Link it first in src/main.rs. Then migrate assets/workspace.css, assets/type-scale.css and assets/main.css to the tokens: remove the sage, zinc, violet and coral palettes, every font size below 12px, the all-caps tracked labels, and the side-stripe border at main.css:6. Keep the existing class names so markup doesn't change in this phase. Add a theme toggle (Light, Dark, System) stored in localStorage. Verify the four cargo feature checks, then run the app and screenshot Overview, Workflows and the editor in both themes into docs/design/after/phase1/. Re-run `impeccable detect` on src/pages, src/components and assets and confirm zero Inter and side-tab findings. Commit as feat(ui): introduce sea-glass theme tokens.
```

### Phase 2: shell and navigation
```
Read plan.md §3.3 and §4.0. Rebuild Shell in src/pages/shared.rs as a 76px glass icon rail with labels, a glass top bar (breadcrumb, ⌘K search trigger, Shell.actions primary button, account menu), a content panel, and an optional inspector slot (new Shell prop `inspector: Option<Element>`). Keep SidebarSection and SidebarItem as the only nav building blocks, and add a `compact` prop for the rail layout instead of one-off styles. Apply the new IA: Home, Runs (badge = unacknowledged failures; 0 until Phase 3), Flows, Data, Pages (with plugin-contributed pages under "Your pages", using the manifest icon when one exists), Plugins, Keys, and a Settings hub. Below 760px, render a bottom tab bar (Home, Runs, Build, Plugins, More). Remove the sidebar resize script and its styles if the rail makes them obsolete. Add redirects so the old routes (/executions, /settings/ai, /credentials, /variables) still resolve. Verify the cargo feature checks, then screenshot desktop and 390px into docs/design/after/phase2/. Commit as feat(ui): sea-glass shell and navigation.
```

### Phase 3: Runs and Home
```
Read plan.md §4.1, §4.2 and §3.4. Backend: add an acknowledged_at nullable timestamp to executions (SeaORM migration in migration/), PUT /api/executions/{id}/acknowledge, and an unacknowledged_failures count endpoint. Add tests. UI: create a StatusBead component (filled, failed ×, ring, dashed ring, struck) that always renders with a text tag. Build the Runs page as DataTable plus an inspector showing a step timeline parsed from logs_json on one fixed time scale, the error in the three-part pattern (what, where, what to do), input and output behind <details>, and Run again / Open workflow actions. Opening a failed run acknowledges it. The /workflows/:id/executions/:execution_id route opens Runs with that run selected. Rebuild Overview as Home (greeting with status sentence, outcome counts, today's runs sorted failed first with the inspector, "Lands in"), plus a first-run empty state offering install a plugin, Import via ImportSourceDialog, or New workflow. Display names: use OWS document.title, else a humanized document.name, with the plugin as a secondary label. Put this in one helper shared by every list. Verify the cargo checks, add tests for log parsing and display-name humanizing, and screenshot both themes into docs/design/after/phase3/.
```

### Phase 4: workflow list, detail and editor
```
Read plan.md §4.3–§4.5. Workflows list: one Run button per row, all other actions in the row menu, a trigger summary column ("Hourly", "API POST /novels", "Called by workflow"), the last run's StatusBead, and rows grouped by plugin (collapsible). Workflow detail: tabs Overview, Steps, Runs, Definition. Overview shows when it runs, what it does, where results land, and a 14-run fixed-scale bar strip. Definition shows today's JSON/YAML in Martian Mono on --glass-strong. Add GET /api/workflows/{id}/next-runs?count=5, computed from the OWS schedule block (reuse the workflow_schedules.rs parsing), with tests. Editor: one toolbar row (mode tabs left; Import, Input, AI assistant and Settings in an overflow; Run on the right, disabled with a reason while invalid), inline validation on nodes, and node titles from the task's plain-language title with the task type as a tag. Restyle workflow-editor*.css with the tokens; no blur on nodes. Verify the cargo checks and screenshot into docs/design/after/phase4/.
```

### Phase 5: Data, Pages, Plugins, Keys and the Add a plugin flow
```
Read plan.md §4.6–§4.8. Data tables: friendly names, a collapsed "System" group for internal tables, and list plus inspector. Pages: a card gallery with a live mini-preview and the source table; the page builder gets a grid-visibility toggle as a real state. Plugin detail: a "This plugin adds" manifest summary with correct counts and linked lists. New "Add a plugin" screen: bundled plugin cards, ImportSourceDialog for URL/file/text with companion files, a contents preview before install, and a success state linking to the new resources. Add tests for import source parsing and request routing (AGENTS.md). Keys: Credentials and Variables as two tabs over DataTable, with each credential showing the workflows that use it. Verify the cargo checks and screenshot into docs/design/after/phase5/.
```

### Phase 6: command palette, login and mobile polish
```
Read plan.md §4.9–§4.11. Add a ⌘K / Ctrl+K command palette (glass dialog, focus trapped, Esc closes, results announced via aria-live) that searches workflows, tables, pages, plugins and runs by display name and offers actions ("Run …", "New workflow", "Open settings"). Restyle the login screen on the sea-glass backdrop with the Ferris mark in --crab. Mobile at 390px: inspector as a full-height sheet, editor canvas read-only with a Steps list for editing, and the bottom tab bar from Phase 2. Verify keyboard-only use of every screen and visible focus. Verify the cargo checks and screenshot into docs/design/after/phase6/.
```

### Phase 7: audit, document and polish
```
Run the impeccable skill: `/impeccable audit` (accessibility, performance and responsive at 390, 768, 1024 and 1440 in both themes, plus reduced transparency and reduced motion), then `/impeccable critique` on Home, Runs and the workflow editor, then fix every P0 and P1 finding. Then run `/impeccable document` to write DESIGN.md from the shipped CSS, not from this plan. Finish with `/impeccable polish`. Update README screenshots from docs/design/after/. Commit as docs(design): record sea-glass design system.
```

---

## 7. Verification checklist (every phase)

- [ ] `cargo check --no-default-features --features server`, `fullstack`, `api-server` and `web` all pass.
- [ ] `mise run prek run --all-files` passes, and commits pass `convco`.
- [ ] Text contrast is at least 4.5:1 on both themes over the brightest part of the backdrop. `--ink-3` is never used for text.
- [ ] Reduced transparency, missing `backdrop-filter`, high contrast and reduced motion each render solid and legible.
- [ ] Keyboard: every action is reachable, focus is visible, and Esc closes overlays. `j`/`k` works in list and inspector screens.
- [ ] 390 px: no horizontal scroll, the tab bar is labelled, and touch targets are at least 44 px.
- [ ] Screenshots in both themes are saved under `docs/design/after/phaseN/`.

## 8. Open decisions

1. **The Runs acknowledgement model:** acknowledge per user or per workspace? Single-user instances don't care, but OIDC teams will.
2. **Font hosting:** self-host Bricolage Grotesque and Martian Mono (recommended, needed offline on Android and desktop) or keep Google Fonts on web only.
3. **Should "Flows" be the visible label?** The rail is short on space. Desktop can keep "Workflows".
4. **The Novel reader** (`.novel-reader-*`, a dark Georgia reading view) is an Experience surface. Keep it on its own reading theme, or adopt Deep water?

---

### Appendix: how these screenshots were made
The app ran with `DATABASE_URL=sqlite:///tmp/ff-design/review.db?mode=rwc ADMIN_PASSWORD=… dx serve --fullstack --features fullstack`. Chrome for Testing ran headless with a local DevTools port, driven by inline `node -e` commands that logged in, visited each route and captured 1440×900 and 390×844 PNGs. The direction sketches are standalone HTML files in `.impeccable/mocks/decision/`, rendered the same way. Nothing was added to the repository's scripts.
