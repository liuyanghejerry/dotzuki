# Scene DSL Reference (`.scene`)

The authoritative syntax of `.scene` story files — scene structure, variables,
storylines, dialogue, choices, control flow, and trigger bindings — as parsed
and compiled by `dotzuki-engine-dsl`.

> - **Audience**: DSL authors
> - **Type**: reference
> - **Status**: active
> - **Last verified**: v0.14.0

This page describes the [Game DSL](../glossary.md) `.scene` file as the code
implements it; where code and older documents disagree, the code wins.
File:line or file (symbol) citations are relative to
`crates/dotzuki-engine-dsl/src/` in the repository. For what each construct compiles to, see the
[codegen contract](./codegen.md); for the `ui { }` block inside a scene, see
[the GUI DSL reference](./gui.md); for `@theme` / `@style` / `@atlas`, see
[the theme & style reference](./theme-style.md). For a step-by-step
walkthrough, see [the quickstart](../../tutorials/quickstart.md).

## File structure

A `.scene` file holds one `game_scene <Name> { ... }` document
(parser/expr_scene.rs:459-523):

```dsl
game_scene StartTown {
    @storylines {
        @speaker("Guide") { "Welcome to StartTown!" }
    }
}
```

Inside the braces, these blocks may appear in any order:

- `@variables { ... }` — scene variables
- `@storylines { ... }` — the unnamed storyline (one `main` function)
- `@storyline("name") { ... }` — a named storyline with `@trigger` bindings
- `@load { ... }` — the scene-entry handler (at most one)
- `ui { ... }` — an inline UI layout
- `@theme` / `@style` / `@atlas` blocks

Zero or more `@import "<relative-path>.scene"` directives may appear at top
level outside `game_scene` (`compiler/pipeline_compile.rs`,
`strip_scene_imports`); see [`@import`](#import) below. The compiler discovers
files by extension across the project's configured DSL directories
(`compiler/discover.rs`, `DSL_EXTENSIONS` / `discover_dsl_files`). The
top-level `screen` and `component` forms belong to `.gui` files, not scenes
(parser/expr_scene.rs:362-390); see [the GUI DSL reference](./gui.md).

### `@import`

`@import "<relative-path>.scene"` brings another scene's `@variables` and
callable `@storyline` definitions into the importing scene
(`compiler/pipeline_resolve.rs`, `resolve_scene_recursive`):

```dsl
// assets/scenes/TownHelpers.scene
game_scene TownHelpers {
    @variables {
        welcome_bonus = 50
    }
    @storyline("greetVisitor") {
        @speaker("Guide") { "Welcome to StartTown!" }
    }
}
```

```dsl
// data/maps/StartTown/script.scene
@import "../../../assets/scenes/TownHelpers.scene"

game_scene StartTown {
    @storylines {
        greetVisitor()
        giveMoney(welcome_bonus)
    }
}
```

Resolution and merge rules:

- **Relative paths** — the compiler resolves each path relative to the
  importing `.scene` file within the project's configured DSL directories
  (`compiler/pipeline_compile.rs`, `resolve_import_path`;
  `compiler/discover.rs`). Missing targets, absolute paths, `..` segments
  escaping above the root, and import cycles fail compilation
  (`compiler/pipeline_resolve.rs`, `resolve_scene_recursive`).
- **Diamond deduplication and conflicts** — repeated imports of the same
  canonical file deduplicate in post-order (`compiler/pipeline_resolve.rs`,
  `resolve_scene_recursive`). Two distinct imported files that declare the same
  `@variables` or `@storyline` name fail compilation
  (`compiler/pipeline_resolve.rs`, `resolve_scene_recursive`).
- **Local precedence** — local `@variables` and `@storyline` declarations in
  the importing scene override imported declarations of the same name
  (`compiler/pipeline_resolve.rs`, `resolve_scene_recursive`).
- **Trigger ownership** — `@trigger` bindings stay on the scene that declares
  the storyline. The compiler strips `@trigger` blocks from imported storyline
  copies so routes do not duplicate, and records
  `(importing_scene, storyline, declaring_scene)` provenance in
  `CompileReport.imported_storylines` (`compiler/pipeline_compile.rs`,
  `CompileReport`; `compiler/pipeline_resolve.rs`, `resolve_scene_recursive`).

## Lexical rules

- **Comments** — `//` to end of line, `/* ... */` across lines
  (lexer.rs:348-374).
- **Blocks and indentation** — braces delimit every block. The lexer still
  enforces indentation hygiene: 2 or 4 spaces per level, the unit must stay
  consistent across the file, and tabs are rejected (lexer.rs:168-178,
  328-346). Indent tokens never change what a brace block means; the parser
  skips them (parser/types.rs:172-179).
- **Strings** — `"..."` or `'...'` with escapes `\n`, `\t`, `\r`, `\\`,
  `\"`, `\'` (lexer.rs:376-400).
- **Numbers** — decimal with optional fraction, plus `0x` hex; a leading `-`
  lexes into the literal (lexer.rs:402-436).
- **Identifiers** — letters, digits, `_`, `.`, `-`
  (lexer.rs:438-447). `true` / `false` are boolean literals, and
  `game_scene` / `screen` / `ui` are reserved words (lexer.rs:449-458).
- **Directives** — `@name` tokens (lexer.rs:460-489). Top-level `@import`
  directives resolve before tokenization (`compiler/pipeline_compile.rs`,
  `strip_scene_imports`). Recognized lexer directive names: `variables`,
  `theme`, `style`, `atlas`, `storylines`,
  `storyline`, `load`, `speaker`, `say`, `choice`, `option`, `run`, `if`,
  `else`, `each`, `command`, `trigger`, and `t`. Any other `@name` lexes as an
  identifier token whose text is `@name`, so it parses as a bare command with
  that literal name (lexer.rs:487; parser/ui_stmt.rs:200-227) — see
  [Bare commands and storyline calls](#bare-commands-and-storyline-calls).

## Expressions

Expressions appear as `@variables` initializers, `@if` conditions,
assignment values, command arguments, `@speaker` / `@say` names, `@each`
sources, and `@trigger` values.

- **Literals** — strings, numbers, `true`, `false` (parser/expr_scene.rs:171-178).
- **Arrays** — `[a, b, c]` (parser/expr_scene.rs:193-217).
- **Objects** — `{ key: value, ... }` parses as an object literal
  (parser/expr_scene.rs:218-245). The JS codegen emits them verbatim
  (js_storyline.rs:132-138); the native interpreter rejects them with an
  error, so avoid them on the interpreter path (interpreter.rs:670-674).
- **Variables and calls** — `name` and `name(arg, ...)` (parser/expr_scene.rs:179-187,
  464-488). Expression calls compile with a `game.` prefix for synchronous
  queries; the DSL has no member access, so write `getFlag("X")`, not
  `game.getFlag("X")` (codegen/js_storyline.rs:99-109). Calling a sibling or
  imported `@storyline` inside an expression (such as `@if (greetVisitor())`,
  a `@variables` initializer, or another call's argument) fails compilation
  because storylines run asynchronously (`compiler/pipeline_compile.rs`,
  `validate_scene_storyline_calls` / `validate_merged_scene_semantics`).
- **Parentheses** group subexpressions (parser/expr_scene.rs:188-192).

Operator precedence, tightest first:

| Precedence | Operators | Parser |
|---|---|---|
| unary | `!` `-` | parser/expr_scene.rs:151-169 |
| multiplication | `*` `/` | parser/expr_scene.rs:123-141 |
| addition | `+` `-` | parser/expr_scene.rs:103-121 |
| comparison | `<` `>` `<=` `>=` | parser/expr_scene.rs:73-101 |
| equality | `==` `!=` | parser/expr_scene.rs:53-71 |
| bitwise and | `&` | parser/expr_scene.rs:43-51 |
| logical and | `&&` | parser/expr_scene.rs:33-41 |
| bitwise or | `\|` | parser/expr_scene.rs:23-31 |
| logical or | `\|\|` | parser/expr_scene.rs:13-21 |
| ternary | `cond ? a : b` | parser/types.rs:203-parser/expr_scene.rs:11 |

Runtime semantics mirror JavaScript:

- `==` / `!=` compare strictly, never across kinds (interpreter.rs:111-119).
- `&&` / `||` short-circuit and return one of the operands
  (interpreter.rs:718-733).
- `&` / `|` coerce both sides through JS `ToInt32`
  (interpreter.rs:121-129, 817-818).
- `<` `>` `<=` `>=` coerce to numbers (interpreter.rs:811-814).
- `+` concatenates when either side is text, otherwise adds numbers
  (interpreter.rs:799-805).
- Conditions use JS truthiness: `false`, `0`, `NaN`, `""`, and `undefined`
  are falsy (interpreter.rs:96-106).

## Top-level blocks

### `@variables`

`@variables { name = expr }` declares scene variables. Initializers may be
any expression — numbers, strings, booleans, arrays, arithmetic over other
declared variables (parser/expr_scene.rs:551-572):

```dsl
game_scene StartTown {
    @variables {
        gold = 500
        name = "RED"
        has_potion = true
        discount = 10 + 5
    }
    @storylines {
        @speaker("Guide") { "Welcome!" }
    }
}
```

The declarations compile to module-scoped `let` statements emitted before
the storyline functions (js_variables.rs:21-46). A call initializer compiles
to a bare call without the `game.` prefix (js_variables.rs:93-96), so keep
initializers to literals, arrays, and expressions over declared variables.
Storyline assignments to a `@variables` name mutate the module-scoped
binding instead of shadowing it (js_storyline.rs:543-548). An initializer
that references an undefined variable is a semantic error
(parser/ui_stmt.rs:723-733).

### `@storylines` — the unnamed storyline

`@storylines { ... }` holds statements; the compiler names this storyline
`main` (parser/expr_scene.rs:478-486) and emits `export async function
storyline_main()` (`compiler/disk.rs`, `emit_scene_js`; js_storyline.rs:483-513).

### `@storyline("name")` — named storylines

A named storyline declares `@trigger` bindings, then statements. The name
must be a quoted string (parser/expr_scene.rs:601-634):

```dsl
game_scene ProfLab {
    @storyline("talkProf") {
        @trigger(map = "ProfLab", npc = 1)
        @speaker("Prof") { "Hello!" }
    }
}
```

`@trigger` declarations must come before statements (parser/expr_scene.rs:609-627). A
storyline may carry more than one `@trigger` so several map objects route to
one handler (ast.rs:203-207). Each named storyline compiles to
`export async function storyline_<name>()` (js_storyline.rs:494-513).

### `@load` — scene entry

`@load { ... }` runs when the scene loads. A scene allows one `@load` block;
a second is a parse error (parser/expr_scene.rs:491-501):

```dsl
game_scene ProfLab {
    @load {
        setFlag("LAB_ENTERED")
    }
}
```

It compiles to `export async function <SceneName>OnLoad()`
(js_storyline.rs:504-511) and is wired into the generated map config's
`onLoad` field (config_gen.rs:81-83).

### `ui { }`, `@theme`, `@style`, `@atlas`

- `ui { ... }` — an inline UI layout (parser/expr_scene.rs:505, 1306-1320), compiled to
  `<SceneName>_ui.json` (`compiler/pipeline_resolve.rs`,
  `emit_compiled_scene_output`). Component syntax lives in
  [the GUI DSL reference](./gui.md).
- `@theme` / `@style` / `@atlas` — color themes, reusable styles, and
  texture atlases (parser/expr_scene.rs:502-504). Syntax and output in
  [the theme & style reference](./theme-style.md).

## Story statements

A storyline is a sequence of statements, run in order, awaiting each async
effect. Statements nest inside `@choice` option bodies, `@if` branches, and
`@each` bodies (parser/expr_scene.rs:805-parser/ui_stmt.rs:16).

### `@t` — bilingual text

[`@t("en", "中文")`](../glossary.md) is a localized string literal. Arguments
are positional: first is `en`, second is `zh` (parser/expr_scene.rs:286-289, 501-526).
Use it where text is authored — `@speaker` / `@say` lines
(parser/ui_stmt.rs:48-51) and `@option` labels (parser/ui_stmt.rs:78-83) — and in
any expression position, where it parses as a localized literal and compiles
to `game.t("en", "zh")` (parser/expr_scene.rs:175-177; js_storyline.rs:79). Extra
arguments parse but codegen ignores them (parser/expr_scene.rs:286-289; i18n.rs:10-18).
The host's current language selects the variant at runtime, falling back to
`en`, then the first pair (i18n.rs:10-18; interpreter.rs:613-625). See
[the i18n guide](../../how-to/i18n.md).

### `@speaker` — player-initiated dialogue

`@speaker(name) { "line" ... }` marks dialogue the player initiates by
talking to an NPC (ast.rs:221-225). The name is any expression; the lines
are one or more plain strings or `@t` literals (parser/ui_stmt.rs:18-59):

```dsl
game_scene ProfLab {
    @storylines {
        @speaker("Prof") {
            "Hello!"
            "Welcome to the lab."
        }
        @speaker("") { "The machine hums." }
    }
}
```

Name behavior (js_storyline.rs:197-259):

- `""` — narrator form: the lines render verbatim, with no prefix.
- a non-empty string — rendered with a `"Name: "` prefix.
- any other expression — a template literal, `${name}: text`.

The lines join with `\n` into one `await game.showText(...)` call
(js_storyline.rs:211-256).

### `@say` — cutscene speech

`@say(name) { "line" ... }` has the same syntax and compiles to the same
`game.showText` output as `@speaker` (js_storyline.rs:149-158). It marks
scripted dialogue inside an auto-triggered storyline, where NPCs talk in
sequence; the two statements differ in meaning, not output (lexer.rs:16-21;
ast.rs:226-230):

```dsl
game_scene ProfLab {
    @storyline("labIntro") {
        @trigger(map = "ProfLab", on_enter = true)
        @say("Prof") { "Hey! Wait!" }
        @say("") { "The professor hands you a device." }
    }
}
```

Use `@speaker` for player-initiated talk and `@say` for cutscene lines.

### `@choice` / `@option`

`@choice { @option(label) { ... } ... }` presents a menu. The label is a
plain string or `@t` literal; each option body holds statements
(parser/ui_stmt.rs:61-95):

```dsl
game_scene StartTown {
    @storylines {
        @choice {
            @option(@t("Ember", "炎")) {
                @speaker("Guide") { @t("A fire type!", "火系！") }
            }
            @option(@t("Dew", "水")) {
                @speaker("Guide") { @t("A water type!", "水系！") }
            }
        }
    }
}
```

A choice compiles to `const choice = await game.showChoice([...]);` plus an
if/else chain; the last option is the `else` branch (js_storyline.rs:266-319).
An out-of-range result index runs the last option (interpreter.rs:364-370).
A `@choice` with no `@option` is a semantic error (parser/ui_stmt.rs:813-831).

### `@if` / `@else`

`@if (cond) { ... } @else { ... }` branches on an expression. `@else @if
(cond) { ... }` chains work (parser/ui_stmt.rs:97-169):

```dsl
game_scene StartTown {
    @variables { gold = 500 }
    @storylines {
        @if (gold >= 1000) {
            @speaker("Clerk") { "You are wealthy!" }
        } @else @if (gold >= 100) {
            @speaker("Clerk") { "A modest purse." }
        } @else {
            @speaker("Clerk") { "Short on coins." }
        }
    }
}
```

Conditions may call sync queries such as `getFlag("X")`; an async command in
the condition is a runtime error in the native interpreter
(interpreter.rs:464-483).

### `@each`

`@each item in expr { ... }` runs the body once per array element. The `in`
keyword is optional (parser/ui_stmt.rs:171-190):

```dsl
game_scene StartTown {
    @variables { items = ["POTION", "ETHER"] }
    @storylines {
        @each item in items {
            @speaker("") { @t("Found an item!", "发现了道具！") }
        }
    }
}
```

The source must evaluate to an array in the native interpreter
(interpreter.rs:484-523). The JS codegen emits `for (const item of ...)`
(js_storyline.rs:366-396). The legacy two-variable form `@each (item,
index)` does not exist.

### Assignment

`name = expr` assigns a local or module variable (parser/ui_stmt.rs:192-198):

```dsl
game_scene StartTown {
    @variables { gold = 500 }
    @storylines {
        gold = gold - 100
        setFlag("BOUGHT_POTION")
    }
}
```

Plain assignments (whose value is not a call) hoist to the top of the
storyline function, in source order, so their order relative to dialogue
does not matter (js_storyline.rs:525-571; the interpreter mirrors this at
interpreter.rs:264-300). Call-valued assignments stay in place and are
awaited, so `result = startBattle(...)` binds the battle outcome
(js_storyline.rs:398-428). Every assigned name is pre-declared, so
assignments inside `@if` / `@choice` branches stay visible after the branch
(js_storyline.rs:557-571). Assigning a `@variables` name mutates the
module-scoped variable (js_storyline.rs:543-548).

### Bare commands and storyline calls

`name(args)` — or `name` with no arguments — invokes a sibling or imported
`@storyline("name")` when the scene defines one, or calls a `game` API function
otherwise. Any identifier statement that is not `name = ...` parses as a
command statement (parser/expr_scene.rs:805-parser/ui_stmt.rs:16, 1218-1245).

When `name` matches a `@storyline("name")` in the current scene (declared
locally or inherited via [`@import`](#import)), the call runs that storyline as
an awaited subroutine (`await storyline_name(...)` in JS at
codegen/js_storyline.rs:675-745; a nested call frame on the native interpreter
at interpreter.rs:754-821):

```dsl
game_scene StartTown {
    @storyline("grantStarterPack") {
        giveItem("POTION", 3)
        heal()
    }
    @storylines {
        grantStarterPack()
        @speaker("Guide") { "Your party is ready." }
    }
}
```

Storyline subroutine rules:

- **Statement or assignment position only** — a storyline call is valid as a
  bare statement (`grantStarterPack()`) or as the direct right-hand side of an
  assignment (`outcome = grantStarterPack()`, which binds `undefined` when the
  subroutine finishes). Calling a storyline inside an `@if` condition, `@each`
  source, `@variables` initializer, `@speaker` header, or argument expression
  fails compilation (`compiler/pipeline_compile.rs`, `validate_merged_scene_semantics`).
- **Early exit and recursion guard** — `return` inside a subroutine exits that
  subroutine and resumes the caller storyline (interpreter.rs:766-783). The
  native interpreter caps nested storyline calls at depth `32`
  (interpreter.rs:791-796).
- **Completion tracking** — when a subroutine returns without error (including
  an early `return`), both execution backends record its authored storyline
  name in `GameSave::completed_storylines`, unlocking `@trigger(after = ...)`
  routes; failed calls are excluded (codegen/js_storyline.rs:688-785;
  interpreter.rs:577-588, 766-783).

When `name` does not match a storyline in the scene, the statement compiles to
`await game["name"](args...)` (codegen/js_storyline.rs:718-745):

```dsl
game_scene StartTown {
    @storylines {
        giveItem("POTION", 3)
        heal()
    }
}
```

In a zero-Rust project, `heal()` restores the party and records the player's
[heal point](../glossary.md#battle-gameplay).

A sync query's return value in bare-command position is discarded
(interpreter.rs:543-566); assign the call when the result matters.
Unrecognized `@name(...)` forms (for example legacy `@goto(...)`) also land
here as commands whose name includes the `@` (lexer.rs:487), which the game
API does not register.

### `@command`

`@command("name", args...)` is the directive escape hatch: the first
argument must be a string literal giving the command or storyline name, and
the remaining arguments pass through (parser/ui_stmt.rs:234-286):

```dsl
game_scene StartTown {
    @storylines {
        @command("giveItem", "POTION", 3)
    }
}
```

It compiles through the same dispatch rule as a bare command
(codegen/js_storyline.rs:718-745).

### Device requests

The zero-Rust runner accepts `@command("device", "text:name")` in a storyline.
The [window host](../glossary.md#scenes--ui) owns input method composition.
The scene waits for the result. A commit writes up to 256 Unicode scalar values to the
save variable `name`. Cancellation, focus loss, and missing support leave the variable
unchanged and let the scene continue.

```dsl
game_scene Welcome {
    @storylines {
        @command("device", "text:name")
        @speaker("Guide") { "Welcome!" }
    }
}
```

[Download `welcome.scene`](../../assets/mobile-touch/welcome.scene).

Use `haptic:20` to request touch feedback (1–500 ms) or `orientation:portrait`,
`orientation:landscape`, or `orientation:auto` to request a window orientation.
The host can approximate feedback or decline the request. A game must remain playable
when the platform skips the request. [Responsive screens](gui.md#responsive-screens)
accept the same commands as gesture bindings.

### `@run` — raw JavaScript

`@run { ... }` embeds raw JavaScript. The lexer captures the block verbatim,
tracking brace nesting (lexer.rs:497-543), and the codegen inlines the lines
into the generated JS (js_storyline.rs:60-74):

```dsl
game_scene StartTown {
    @storylines {
        @run {
            game.heal();
        }
    }
}
```

The zero-Rust runner selects a backend for each scene when it compiles the
project. Structured dialogue, choices, flags and battle results run on the
native AST interpreter. A scene containing a raw `@run` block uses Boa for all
its storylines and `@load` block, including when the block is inside an unselected
choice. Scenes that use JavaScript objects, unknown host calls or core commands
whose argument types need JavaScript evaluation also use Boa. Both backends share
the runner's command handling, language, player position and saved flags.

The `script-boa` Cargo feature is enabled by default in `dotzuki-runner` and
`dotzuki-runner-web`. For a WASM project whose scenes all run in the native
interpreter, build `dotzuki-runner-web` with `--no-default-features` to omit
the JavaScript runtime. Loading or reloading a project that requires Boa then
returns an error naming the scene file. Headless builds that also need JavaScript
can select `--no-default-features --features script-boa`.

A successful script reload affects the next activation. A suspended conversation
or battle resumes with the program that started it. A compile error leaves the
previous scenes available.

## `@trigger` bindings

`@trigger` declares how a named storyline binds to map objects. It must
appear before statements in a `@storyline` block (parser/expr_scene.rs:609-627).
Syntax: `@trigger(key = value, ...)`; commas between pairs are optional
(parser/expr_scene.rs:755-758). Values are expressions. A key given a value of the
wrong kind is ignored, and unknown keys are ignored (parser/expr_scene.rs:676-753).

| Key | Accepted value | Consumed as |
|---|---|---|
| `map` | string | route map id (`compiler/pipeline_resolve.rs`, `emit_compiled_scene_output`) |
| `npc` | number or numeric string | NPC object/text id in `script_config.json` (config_gen.rs:28-43) |
| `npc` | non-numeric string | legacy NPC key in `storyline_routes.json` (`compiler/pipeline_resolve.rs`, `emit_compiled_scene_output`); conflict detection groups on it (conflict.rs:38-44) |
| `sign` | number or numeric string | sign entry in `script_config.json` (config_gen.rs:45-47) |
| `coord` | `[x, y]` | one coord event (config_gen.rs:49-72) |
| `coords` | `[[x, y], ...]` | several coord events (config_gen.rs:49-72) |
| `name` | string | names the coord events (config_gen.rs:50-70) |
| `toggle` / `toggleId` | string | NPC `toggleId` (config_gen.rs:34-36) |
| `script` / `scriptId` | string | NPC `scriptId` (config_gen.rs:37-39) |
| `hidden` / `defaultHidden` | bool | NPC `defaultHidden` (config_gen.rs:40-42) |
| `no_talk` / `noTalk` | bool | omits the NPC talk handler (config_gen.rs:31-33) |
| `on_enter` / `onEnter` | bool | `onEnter` route flag (`compiler/pipeline_resolve.rs`, `emit_compiled_scene_output`) |
| `after` | string (storyline or flag name) | `after` prerequisite on the route (`compiler/pipeline_resolve.rs`, `emit_compiled_scene_output`); two same-(`map`, `npc`) storylines without an `after` chain warn as a conflict (`conflict.rs`:26-33). `dotzuki-runner` unlocks the route once the named storyline completes (persisted in `GameSave::completed_storylines`) or the named story flag is set, and prefers later links in an `after` chain at equal `priority` |
| `priority` | number | `priority` field on the route (`ast.rs`:176; `compiler/pipeline_resolve.rs`, `emit_compiled_scene_output`). `dotzuki-runner` dispatches `on_enter`, `npc`, and `coord`/`coords` routes in descending `priority` order (default `0`), breaking ties by `after`-chain depth and compilation order |

```dsl
game_scene ProfLab {
    @storyline("talkProf") {
        @trigger(
            map = "ProfLab",
            npc = 1,
            toggle = "PROFLAB_PROF",
            script = "PROFLAB_PROF_ID",
            hidden = true
        )
        @speaker("Prof") { "Welcome!" }
    }
    @storyline("readSign") {
        @trigger(map = "ProfLab", sign = 1)
        @speaker("") { "MONSTER LAB" }
    }
    @storyline("northExit") {
        @trigger(map = "ProfLab", coords = [[10, 1], [11, 1]], name = "northExit1")
        @speaker("") { "Wait!" }
    }
}
```

Compile-time conflict warnings (`CONFLICT: ...`) surface through
`compile_files` (`compiler/pipeline_resolve.rs`).

## Compiled output

Compiling a scene produces:

- `<SceneName>.js` — module-scoped variable declarations, one exported
  async function per storyline plus the on-load function, and a sourcemap
  footer (`compiler/disk.rs`, `emit_scene_js`).
- `storyline_routes.json` — the routing table serialized by the build
  pipeline (`compiler/codegen_emit.rs`, `generate_routing_table`).
- `<SceneName>_ui.json` — when the scene has a `ui { }` block
  (`compiler/pipeline_resolve.rs`, `emit_compiled_scene_output`).
- `script_config.json` — the map binding contract regenerated from
  `@trigger` / `@load` by the `gen_map_config` bin
  (gen_map_config.rs:14-67; config_gen.rs:102-137).

Exact JS and JSON shapes are in [the codegen contract](./codegen.md).

## Divergence from legacy documents

The vision document [`archive/full-dsl.md`](../../archive/full-dsl.md)
describes constructs the parser does not have. This page documents what the
code parses. Not part of `.scene`:

- `@characters`, `@keyframes`, `@audio`, `@resources`, `map_layout`, and
  `i18n { }` blocks.
- Speaker extras `@mood`, `@avatar`, `@pause`, `@play_sound`.
- `@each (item, index) in ...` — only `@each item in ...` exists.
- The legacy two-argument form `@speaker(name, mode)` — rejected
  (parser tests at parser/ui_stmt.rs:1163-1179).
- Directive-style game commands such as `@add_item`, `@give_item`,
  `@change_scene`, `@show_menu`, `@goto`, `@play_bgm`. Unknown `@name`
  tokens parse as bare commands with the `@` in the name (lexer.rs:487),
  which the game API does not register; write `giveItem(...)` or
  `@command("giveItem", ...)`.
- `"{binding}"` template interpolation in dialogue text — quoted text is a
  plain string. Template strings exist as GUI property values, resolved by
  the renderer; see [the GUI DSL reference](./gui.md).
- Button state blocks `@hover` / `@pressed` / `@disabled` and responsive
  `@media` / `@rtl` / `@ltr` blocks — not parsed anywhere.

## See also

- [GUI DSL reference](./gui.md)
- [Theme & style reference](./theme-style.md)
- [DSL codegen contract](./codegen.md)
- [i18n guide](../../how-to/i18n.md)
- [Quickstart](../../tutorials/quickstart.md)
- [Documentation index](../../index.md)
