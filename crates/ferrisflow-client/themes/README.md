# Designs

Each `*.yaml` here is a design that ships inside the app. Add one by adding a file and listing it in
`FILES` in `src/design.rs`. A plugin adds designs the same way without touching the app: it lists them
under `themes` in its manifest, as JSON objects with the same fields (or `{ "$file": "themes/x.json" }`
pointing at a file in the bundle).

```yaml
id: harbour            # letters, numbers, dashes. A plugin's design is offered as "plugin-id/harbour"
name: Harbour
summary: Deep blue.    # optional; shown as the button's tooltip
radius: 6              # optional, 0 to 24
radius_lg: 8           # optional, 0 to 24
font: Geist            # optional: Bricolage Grotesque (the default) or Geist
mono_font: Geist Mono  # optional: Martian Mono (the default) or Geist Mono
light: { ... }         # a palette, see shadcn.yaml for every field
dark: { ... }
```

Colours are `#RRGGBB` or `rgba(r, g, b, a)` with the alpha from 0 to 1. A palette may add a `rail`
(`background`, `ink`, `active`, and optionally `border`) to paint the side rail differently from the page.

A palette may also set these tokens. Each one left out is derived from the others, as listed:

| Token | Used for | Without it |
| --- | --- | --- |
| `muted` | Quiet fills: tab bars, skeletons, group boxes | `glass` over the page |
| `hover` | What the pointer is on | A tint of `accent` |
| `border` | Lines between and around surfaces | `hair` over the surface |
| `input_border` | The edge of fields and outline buttons | A tint of `ink` |
| `ring` | The focus ring | `accent` |
| `primary_hover` | A primary button under the pointer | A lighter `accent` |
| `link` | Links | `accent` |
| `table_head` | Behind a table's column names | `muted` |
| `table_row_border` | The line between rows | `border` |
| `table_active`, `table_active_border` | A selected row and its edge | `hover`, `accent` |
| `selection` | Behind selected text | A tint of `accent` |
| `button`, `button_hover` | A plain button | `muted`, `hover` |

Every design must pass `Design::check` before it is offered: text and status colours need 4.5:1 against
the surface, the accent needs readable text on it, the rail text must be readable, and so must text on any optional token
that carries it. A font must be one the app bundles. A design that fails
is left out and Settings → Appearance says why. A disabled or removed plugin takes its designs with it, and
the stored choice falls back to shadcn, the default, until the plugin returns.
