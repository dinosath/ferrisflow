# Ferrisflow design system

This file describes the design as it ships in the GPUI app (`crates/ferrisflow-ui`). A design is a file in
`crates/ferrisflow-client/themes/`; `crates/ferrisflow-ui/src/theme.rs` puts it on GPUI Kit's theme, and
`Design::check` in `crates/ferrisflow-client/src/design.rs` enforces the contrast rules.

## Designs

**shadcn** is the default. Sea glass, Canon and Gate board can be chosen under Settings → Appearance, and a
plugin can add more. A design someone has chosen is kept; the default only applies until then.

| Design | Look |
| --- | --- |
| shadcn | Flat and neutral: white cards, hairline borders, near-black primary buttons, a soft grey rail |
| Sea glass | Translucent cards over a soft colour field; its dark mode is Deep water |
| Canon | Flat white cards on a light grey page, with a blue accent |
| Gate board | A navy rail, square corners and amber marks |

Every design has a light and a dark palette that share one set of tokens. The stored choice of mode is light,
dark or system. The views are the same for all designs: a view never names a colour, a radius or a font, it
reads them from `cx.theme()` or from the helpers in `theme.rs` (`backdrop`, `glass_card`, `rail`).

## shadcn

| Token | Light | Dark | Use |
| --- | --- | --- | --- |
| page (`backdrop`) | `#FFFFFF` | `#0A0A0A` | Behind everything, one flat colour |
| surface (`glass_strong`) | `#FFFFFF` | `#171717` | Cards, tables, dialogs, outline buttons |
| `ink` | `#0A0A0A` | `#FAFAFA` | Primary text |
| `ink_2` | `#6B6B6B` | `#A3A3A3` | Secondary text |
| `ink_3` | `#A3A3A3` | `#737373` | Icons, dividers, placeholders only |
| `accent` | `#171717` | `#FAFAFA` | Primary buttons |
| `muted`, `hover` | `#F5F5F5` | `#262626` | Quiet fills, and what the pointer is on |
| `border` | `#E5E5E5` | `#262626` | Hairlines |
| `ring` | `#A3A3A3` | `#737373` | Focus |
| `table_head` | `#FAFAFA` | `#171717` | Behind column names |
| `table_active` | `#F0F0F0` | `#2E2E2E` | A selected row |
| rail | `#FAFAFA` | `#171717` | Side navigation |
| `ok`, `warn`, `fail` | `#15803D`, `#B45309`, `#DC2626` | `#4ADE80`, `#FBBF24`, `#F87171` | Status |

The colours follow shadcn/ui's neutral palette, with two departures for WCAG AA. Secondary text is a shade
darker than neutral-500, which reaches only 4.35:1 on the grey of a hovered row or a tab bar. The status
colours are darker in light mode than shadcn's 500 shades, which cannot be read on white.

Surfaces are flat. Depth is a hairline, and only what floats (popovers, menus, dialogs, the sign-in card) has a
shadow. Corners are 8 px on controls and 10 px on large surfaces.

Beyond the required tokens a palette may set the optional ones listed in
`crates/ferrisflow-client/themes/README.md`. shadcn needs them because its primary colour is nearly black
while its hover is light grey; designs that leave them out derive those colours from their accent.

## Record tables

Every list of records is the shared `DataTable` of `crates/gpui-kit-json` (`src/render/table/`), built on
GPUI Kit's virtualized `DataTable`. It looks like one card: a hairline border, a quiet header, hairlines
between rows and none between columns.

- The toolbar has search and filters on the left, and outline buttons and the primary action on the right.
  While rows are selected, the bulk actions take its place. They never cover rows.
- **Columns** shows, hides and reorders columns, and resets them. The layout is remembered per table.
- A row has at most one visible button, and a `…` menu with the rest, which a right click opens too.
- Deleting asks first, names what goes and how many, and keeps what could not be deleted selected.

## Sea glass

Sea glass (light) and Deep water (dark) use a four-stop gradient backdrop at 135°, which sits behind every
screen and the sign-in card.

| Token | Sea glass | Deep water | Use |
| --- | --- | --- | --- |
| `ink` | `#0F2A2E` | `#E8F4F2` | Primary text |
| `ink_2` | `#3F5F63` | `#A3BDBC` | Secondary text |
| `ink_3` | `#7E9A9C` | `#6F8B8C` | Icons, dividers, placeholders only |
| `accent` | `#0E7C7B` | `#3CC2B4` | Links, primary buttons, focus ring |
| `accent_ink` | `#FFFFFF` | `#04201F` | Text on the accent |
| `crab` | `#E2683C` | `#F07A4C` | The Ferris mark colour |
| `ok` | `#1C7A4E` | `#5ED3A0` | Succeeded |
| `warn` | `#855A00` | `#F5C26B` | Needs attention |
| `fail` | `#B8432F` | `#FF8A73` | Failed |

`ink_3` is below 4.5:1 and must not be used for body text. The light `warn` colour is darker than the
plan's `#9A6A00` because that value reached only 4.10:1 on the glass.

Glass is translucent. Text is checked against the glass composited over each backdrop stop, not against
the backdrop alone. The primary and secondary text tokens, and the status text colours, must pass AA in both
modes. Tests in `design.rs` enforce this.

### Glass

- `glass` and `glass_strong` are translucent fills. `glass_strong` is used for cards and the sign-in
  card. Data surfaces use the opaque composite of `glass_strong` over the backdrop, so table text never
  depends on what is behind it.
- Edges are hairlines (`hair`). A glass card also has a large shadow.
- GPUI has no backdrop blur. Glass therefore reads as a translucent fill with an edge, not as a frosted
  surface.

## Type

- shadcn uses **Geist** for the interface and **Geist Mono** for code.
- Every other design uses **Bricolage Grotesque** and **Martian Mono**, unless it names a bundled font with
  `font` or `mono_font`.
- The code face is for OWS, definitions and log lines.

All are variable fonts under the SIL Open Font License, compiled in with `include_bytes!` on every platform, so
they do not depend on the operating system. `Design::check` refuses a font the app does not bundle.

## Layout and navigation

- Wide windows show a 76 px icon rail with labelled items. Each item is a tree item for keyboard and screen
  reader use.
- Below 760 px wide (`TABS_BELOW_WIDTH`), navigation moves to a tab bar.
- Routes: Home, Data, Pages, Workflows, Runs, Keys, Plugins and Settings. Keys and Settings are tabs
  inside their hubs.

## Status

Run status uses a bead and a verb in a hairline pill. The bead is a colour plus a shape, and the verb is always shown.

| Verb | Meaning |
| --- | --- |
| Running | in progress |
| Done | succeeded |
| Failed | failed |
| Skipped | did not run |
| Queued | waiting to run |

Failed runs are listed first on Home.

## Command palette

Cmd+K on macOS and Ctrl+K elsewhere opens a dialog. It searches destinations, actions, workflows,
plugins, non-system tables and recent runs. Enter opens the selected item. Esc closes the dialog.

## Words

Sentences are short and state the outcome, for example "1 run failed today. Open it to see why."
Empty states offer the next action.

## Accessibility

- Every input has an `aria_label`.
- Colour is never the only signal: beads carry a verb, and failures carry text.
- Text that e2e tests assert on is marked with `test_text`, because the harness only reads marked text.

## Not yet done

These items from `docs/plan.md` are not shipped:

- **Reduced transparency, high contrast and reduced motion.** The app has no setting for these. It has
  not been verified in those modes.
- **Mobile at 390 px.** The inspector-as-sheet, the read-only editor canvas with a Steps list, and the
  touch-target sizes (44 px) are not implemented.
- **Keyboard-only and visible-focus audit** across every screen. Not audited beyond the palette's keyboard opening.
- **Screenshots** in `docs/design/after/`. The environment cannot run the app visually.
- **Impeccable audit and critique.** The skill was not available for this work.
- **Variable font weights.** Only the default weights were checked.
