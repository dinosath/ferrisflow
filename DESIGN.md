# Ferrisflow design system: Sea glass

This file describes the design as it ships in the GPUI app (`crates/ferrisflow-ui`). The values come from
`crates/ferrisflow-client/src/theme_palette.rs` and `crates/ferrisflow-ui/src/theme.rs`, and the
contrast rules are enforced by tests in `theme_palette.rs`.

## Themes

Two modes share one set of tokens. The stored choice is light, dark or system.

- **Sea glass** (light) and **Deep water** (dark). Both use a four-stop gradient backdrop at 135°.
- The app never paints a solid page. The backdrop sits behind every screen and the sign-in card.

## Colour tokens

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
modes. Tests in `theme_palette.rs` enforce this.

## Glass

- `glass` and `glass_strong` are translucent fills. `glass_strong` is used for cards and the sign-in
  card. Data surfaces use the opaque composite of `glass_strong` over the backdrop, so table text never
  depends on what is behind it.
- Edges are hairlines (`hair`). A glass card also has a large shadow.
- GPUI has no backdrop blur. Glass therefore reads as a translucent fill with an edge, not as a frosted
  surface.

## Type

- UI face: **Bricolage Grotesque**, bundled in the binary.
- Code face: **Martian Mono**, bundled, used for OWS, definitions and log lines.

Both are compiled in with `include_bytes!`, so they do not depend on the operating system.

## Layout and navigation

- Wide windows show a 76 px icon rail with labelled items. Each item is a tree item for keyboard and screen
  reader use.
- Below 760 px wide (`TABS_BELOW_WIDTH`), navigation moves to a tab bar.
- Routes: Home, Data, Pages, Workflows, Runs, Keys, Plugins and Settings. Keys and Settings are tabs
  inside their hubs.

## Status

Run status uses a bead and a verb. The bead is a colour plus a shape, and the verb is always shown.

| Verb | Meaning |
| --- | --- |
| Running | in progress |
| Done | succeeded |
| Failed | failed |
| Skipped | did not run |
| Queued | waiting to run |

Failed runs are listed first on Home.

## Command palette

Cmd+K on macOS and Ctrl+K elsewhere opens a glass dialog. It searches destinations, actions, workflows,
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
