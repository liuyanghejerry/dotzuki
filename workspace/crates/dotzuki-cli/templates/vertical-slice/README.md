# Moonvale Vertical Slice (Flagship Zero-Rust Showcase)

A complete, polish-ready zero-Rust JRPG starter kit exercising the full `dotzuki` presentation, audio, overworld, and battle runtime:

- **Boot Title Screen & Settings (`game.titleScreen: true`)**: custom pixel-art title backdrop (`gfx/title.png`), chiptune title BGM, `New Game`, 3-slot `Continue`, and `Options` (BGM/SFX volume & bilingual `en`/`zh` toggle).
- **Rich Pixel-Art Presentation (`gfx/`)**: 16×16 multi-tile RPG tilesets with Tiled tile animations (shimmering water & swaying wildflowers), 4-direction character walk sheets (`player`, `guide`, `villager`, `scout`), front/back hero battle sprites, animated 2-frame horizontal strip enemy sprites (`slime`, `shadow_knight`), dialogue portraits (`@speaker("Guide", portrait = "guide")`), and persistent `QuestHud` icon (`quest_scroll.png`).
- **Declarative Audio (`data/audio/`)**: automatic map BGM switching & deduplication (`hometown`, `clearing`), battle & victory fanfare BGM (`battle`, `victory`) with seamless overworld BGM resume, and UI/combat SFX cues (`cursor`, `confirm`, `cancel`, `hit`, `heal`, `level_up`).
- **Living Overworld & `.scene` Expressiveness**: wandering villager (`"movement": "wander"`), coordinate step trigger (`@trigger(map = "Hometown", coords = [15, 7])`), line-of-sight rival trainer (`"sightRange": 4`), cross-`@storyline` subroutine calls (including `@import "common.scene"`), `"{var}"` persistent variable fallback, and atmospheric weather/ambient tint (`setAmbientTint`, `setWeather`).
- **Deep Tactical Combat (`data/rules.ron` & `battle.levels`)**: EXP curve & level-up skill `learnset` unlocks (`Guard Stance`, `Ember`, `Heal`, `Bubble`), RON status/stance/passive/boss-phase hooks (`poison`, `burn`, `guard-stance`, `moon-blessing`, `dark-resolve`), equipment passive bonuses (`moon_charm`), net stat delta previews, and multi-party battle item target selection.

## Validate & Play

```bash
cd workspace
cargo run -p dotzuki-cli -- check examples/vertical-slice
cargo run -p dotzuki-cli -- run examples/vertical-slice
```

Or scaffold a fresh copy anywhere with:

```bash
dotzuki new my-jrpg --template vertical-slice
```
