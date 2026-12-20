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
light: { ... }         # a palette, see sea-glass.yaml for every field
dark: { ... }
```

Colours are `#RRGGBB` or `rgba(r, g, b, a)` with the alpha from 0 to 1. A palette may add a `rail`
(`background`, `ink`, `active`) to paint the side rail differently from the page.

Every design must pass `Design::check` before it is offered: text and status colours need 4.5:1 against
the surface, the accent needs readable text on it, and the rail text must be readable. A design that fails
is left out and Settings → Appearance says why. A disabled or removed plugin takes its designs with it, and
the stored choice falls back to Sea glass until the plugin returns.
