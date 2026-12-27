# Themes & Styles How-to

> - **Audience**: game authors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

Declare colors and reusable style sets in `.theme` and `.style` files, skin
the [runner](../reference/glossary.md)'s built-in menus and dialogue boxes, and
reference palette tokens from `.gui` layouts.

Before you start, read [the theme & style syntax
reference](../reference/dsl/theme-style.md) for the syntax and codegen
contract, and [UI Layouts](./ui.md) for screen layout authoring.

## File types and outputs

Themes and styles compile through [Game DSL](../reference/glossary.md) into
JSON consumed by the renderer and runner. `dotzuki check` validates them in
memory without writing intermediate files; build pipelines emit JSON files only
when given an output directory.

| Input | Requirement | Compiled output |
|---|---|---|
| `dark.theme` | At least one `@theme` block | Each `@theme <name>` → `<name>.json` (`{"name", "tokens"}`) |
| `battle.style` | At least one `@style` block | `_auto_styles.json` with resolved inheritance chains |
| Inline `@theme` in a `.scene` | — | `<scene name>_theme_<i>.json` |
| Inline `@style` in a `.scene` | — | `<scene name>_styles.json` |

All disk outputs carry a `// @generated` header followed by JSON.

## Skin built-in screens in a zero-Rust project

In a [zero-Rust project](../reference/glossary.md), dropping a `.theme` file
under any DSL directory (`assets/ui/`, `assets/scenes/`, or `data/maps/`) — or
declaring an inline `@theme` block inside a `.scene` file — skins every
built-in widget without writing `.gui` files. Covered widgets include dialogue
boxes, branching choice lists, the boot title menu, the overworld
pause/party/bag menus, shops, and battle status panels:

```dsl
@theme twilight {
    surface      = "#16213e"
    border       = "#c9a03d"
    text         = "#f2efe9"
    text_muted   = "#9aa5b4"
    accent       = "#ffd166"
}
```

When a project contains multiple `@theme` declarations, select the active theme
in the [manifest](../reference/glossary.md) under `game.theme`:

```json
{
  "game": {
    "entryMap": "Town",
    "scenesDir": "assets/scenes",
    "theme": "twilight"
  }
}
```

When `game.theme` is absent, the runner picks `@theme default`, then `@theme
main`, and otherwise the first compiled `@theme`. If `game.theme` names a theme
that does not exist in the compiled DSL outputs, `dotzuki check` reports an
error. Projects with no `@theme` retain the classic palette.

### Recognized theme tokens

| Token keys (checked in order) | Built-in widget role |
|---|---|
| `panel_bg`, `surface`, `background`, `bg_color` | Interior fill of dialogue boxes, menu lists, and HUD panels |
| `panel_border`, `border`, `primary`, `ink`, `text` | Outer border of dialogue boxes, menu lists, and HUD panels |
| `ink`, `text` | Primary body text inside boxes and panels |
| `text_muted`, `muted` | Secondary stats and detail rows in party and battle panels |
| `cursor_color`, `cursor`, `accent`, `primary` | Selection cursor (`▶`), advance arrow (`▼`), and active headers |
| `text_mode` | `"tile"` (default 8×8 grid) or `"proportional"` for `.gui` screens |

## Reference theme tokens from `.gui` layouts

Custom `.gui` layouts inherit the active project `@theme` automatically, or
bind a named theme on the screen header (`screen PauseMenu: twilight { ... }`).
Inside any `.gui` property, `@theme.<key>` expands to the active theme's token
value:

```dsl
screen PauseMenu: twilight {
    panel {
        rect = {tx: 26, ty: 1, tw: 13, th: 12}
        text(@t("MENU", "菜单")) {
            rect = {tx: 28, ty: 2, tw: 9, th: 1}
            color = "@theme.accent"
        }
        list("{items}") {
            rect = {tx: 28, ty: 4, tw: 10, th: 7}
            selected = "{cursor}"
        }
    }
}
```

## Related pages

- [UI Layouts](./ui.md)
- [Theme & style syntax reference](../reference/dsl/theme-style.md)
- [GUI DSL reference](../reference/dsl/gui.md)
- [DSL codegen contract](../reference/dsl/codegen.md)
