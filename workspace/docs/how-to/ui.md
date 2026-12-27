# UI Layouts

Author `.gui` layouts on the 8×8 tile grid: panels and text, template bindings,
bilingual labels, system screen overrides, custom components, and the
preview-check loop.

> - **Audience**: game authors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

Before you start, read [the GUI DSL reference](../reference/dsl/gui.md) for the
complete component and property catalog. Layouts pair with
[themes](./themes.md) and [bilingual text](./i18n.md); file discovery rules
live in [the project manifest](../reference/project-manifest.md).

## Where layouts live

A `.gui` file holds one `screen` — the top-level layout — plus any number of
`component` declarations before it. Layout files live under the
[manifest](../reference/glossary.md)'s `ui` [activity](../reference/glossary.md):
its `config.guiRoot` (project-root-relative) names the layouts directory, and
`dotzuki check` compiles every `.gui` file inside it:

```json
{ "id": "ui", "type": "ui", "config": { "guiRoot": "assets/ui", "extension": ".gui" } }
```

A file may also hold only `component` declarations — the shared prelude
pattern, conventionally `components.gui` in the same directory. In addition, a
`ui { }` block inside a `.scene` file declares an inline layout that compiles
to `<SceneName>_ui.json` alongside the scene (see
[Authoring Scenes](./scenes.md)). Every form compiles to the schema-v2 JSON
consumed by the renderer.

## The tile grid

Positioning uses 8×8 pixel tiles. On a 160×144 viewport the grid spans 20×18
tiles; on the [runner](../reference/glossary.md)'s default 320×240 viewport the
grid spans 40×30 tiles. Every component carries a `rect`:

```dsl
screen Box {
    panel {
        rect = {tx: 0, ty: 12, tw: 20, th: 6}
    }
}
```

- `tx` / `ty` — tile column / row of the top-left corner (0-based).
- `tw` / `th` — width / height in tiles.

## A dialog box

A bottom-of-screen text box combines a bordered `panel`, a `text` child, and a
cursor `tile`:

```dsl
screen Dialog {
    panel {
        rect = {tx: 0, ty: 12, tw: 20, th: 6}
        style = "default"
        text("{text}") {
            rect = {tx: 1, ty: 13, tw: 18, th: 4}
            wrap = "word"
        }
        tile(31) {
            rect = {tx: 18, ty: 16, tw: 1, th: 1}
        }
    }
}
```

`style` picks the border (`"default"`, `"single"`, `"double"`, or a custom
object of tile ids); `wrap = "word"` wraps text inside its `rect`. The compiler
emits schema-v2 JSON:

```json
{
    "schema_version": 2,
    "screen": "Dialog",
    "elements": [
        {"type": "border", "rect": {"tx": 0, "ty": 12, "tw": 20, "th": 6}, "style": "default", "children": [
            {"type": "text", "rect": {"tx": 1, "ty": 13, "tw": 18, "th": 4}, "value": "{text}", "wrap": "word"},
            {"type": "tile", "rect": {"tx": 18, "ty": 16, "tw": 1, "th": 1}, "tile_id": 31}
        ]}
    ]
}
```

## Template variables

`{name}` inside a string passes through the compiler and resolves at draw time
against the runtime data context. Bindings work in text values, `rect`
coordinates, and `visible` conditions:

```dsl
screen StatusCard {
    text("{player_name}") {
        rect = {tx: 1, ty: 1, tw: 7, th: 1}
    }
    tile("{sprite_index}") {
        rect = {tx: 15, ty: 2, tw: 2, th: 2}
        visible = "{has_sprite}"
    }
    text("L{level}") {
        rect = {tx: 14, ty: 1, tw: 3, th: 1}
        color = "DarkGray"
    }
}
```

Menus follow the same pattern: `list("{items}")` or `flex_list("{members}")`
binds a row list, and `selected = "{cursor}"` (or a separate `cursor` element)
tracks the active row.

## Override built-in system screens

In a [zero-Rust project](../reference/glossary.md), the runner provides default
widgets for title, dialogue, menu, shop, and battle screens. To replace any
built-in screen's visual layout while keeping the runner's input handling,
audio cues, and game state logic, place a `.gui` file under `guiRoot` matching
one of the eight standard screen names (or snake_case file stems):

| Screen name / file stem | Replaced runner screen | Key runtime bindings |
|---|---|---|
| `Title` (`title.gui`) | Boot title overlay drawn over `gfx/title.png` | `{title}`, `{items}`, `{cursor}`, `{view}`, `{note}`, `{has_note}` |
| `DialogBox` (`dialog_box.gui`) | Dialogue, whiteout, and menu notes | `{text}`, `{line1}`, `{line2}`, `{portrait}`, `{has_portrait}` |
| `ChoiceBox` (`choice_box.gui`) | `@choice` prompt and option list | `{prompt}`, `{has_prompt}`, `{options}`, `{items}`, `{cursor}` |
| `PauseMenu` (`pause_menu.gui`) | Start root menu and save-slot picker | `{view}`, `{header}`, `{prompt}`, `{items}`, `{cursor}`, `{money}`, `{map_name}` |
| `PartyMenu` (`party_menu.gui`) | Party inspection, item target, and equipment | `{view}`, `{items}`, `{detail_lines}`, `{members}`, `{cursor}`, `{selected_name}`, `{selected_hp}`, `{selected_max_hp}` |
| `BagMenu` (`bag_menu.gui`) | Overworld inventory bag | `{items}`, `{bag_table}`, `{cursor}`, `{money}`, `{money_label}` |
| `ShopMenu` (`shop_menu.gui`) | `openShop` root, buy, and sell views | `{mode}`, `{prompt}`, `{note}`, `{has_note}`, `{items}`, `{cursor}`, `{money}` |
| `BattleHud` (`battle_hud.gui`) | Battle status panels, prompt, and command menu | `{phase}`, `{in_menu}`, `{message}`, `{menu_items}`, `{cursor}`, `{player_name}`, `{player_hp}`, `{player_max_hp}`, `{player_mp}`, `{enemy_name}`, `{enemy_hp}`, `{enemy_max_hp}` |

Override behavior notes:

- `Title` draws over `gfx/title.png`. A visible `list` or `flex_list` replaces
  the built-in menu box, and binding `{note}` suppresses the built-in bottom
  note box.
- `PartyMenu` binds one summary row per party member to `{items}` (matching
  `{cursor}` 1:1), wrapped stat breakdown lines to `{detail_lines}`, and a 2D
  table to `{members}` for multi-column `flex_list` layouts (`BagMenu` exposes
  `{bag_table}` in the same 2D form).
- System `.gui` overrides target standard gamepad and keyboard framebuffer
  views; touch-screen host panels (`touch_ui` and external mobile shells) keep
  their dedicated touch hit-target controls.

Scenes can also mount arbitrary custom HUD overlays at runtime with
`showScene("QuestTracker")`, `updateUI("QuestTracker", ...)`, and
`hideScene("QuestTracker")`.

## Bilingual labels

Wrap any `text(...)` or `button(...)` argument in
[`@t("en", "中文")`](../reference/glossary.md) to emit a per-locale object; the
renderer selects the active language and falls back to `en`:

```dsl
screen Options {
    text(@t("TEXT SPEED", "文字速度")) {
        rect = {tx: 1, ty: 1, tw: 16, th: 1}
    }
    button(@t("CANCEL", "取消")) {
        rect = {tx: 2, ty: 16, tw: 8, th: 1}
    }
}
```

`@t` composes with bindings — `@t("MONEY {money}", "金钱 {money}")`. Runtime
rules live in [Bilingual Text (i18n)](./i18n.md).

## Custom components

The built-in elements cover panels, text, images, pixel rectangles, tiles,
lists, and cursors. Rust SDK games can also declare game-specific widgets (such
as a custom gauge) in a shared prelude file so the compiler validates every use
site:

```dsl
// components.gui — prop schema shared by layouts
component hp_bar {
    current: expr required
    max: expr required
}
```

```dsl
// custom_hud.gui
screen CustomHud {
    hp_bar {
        rect = {tx: 13, ty: 3, tw: 6, th: 1}
        current = "{hp}"
        max = "{max_hp}"
    }
}
```

The compiled element type is `custom:hp_bar`. A missing required prop, a prop
kind mismatch, or an undeclared prop produces a compile error, and the Rust
host registers its `custom:*` renderer on `ElementRegistry`.

## The preview-check loop

1. **Edit** the layout in **dotzuki-editor > UI** (or **Title Screen** for
   `title.gui`). The preview compiles the source, applies the theme, binds mock
   data, and rasterizes the frame immediately.
2. **Check** with `dotzuki check` — it compiles every layout under `guiRoot`
   and every inline `ui { }` block, reporting any syntax or schema errors.
3. **Play** in **dotzuki-editor > Play** or `dotzuki run` — `dotzuki run
   --watch` hot-reloads `.gui`, `.theme`, and `.style` edits on disk while the
   game runs, whereas **dotzuki-editor > Play** picks up changes when you
   restart the playtest session.
