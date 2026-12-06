# Moonvale Vertical Slice (Zero-Rust Showcase)

A complete zero-Rust JRPG vertical slice exercising the full `dotzuki` runtime:

- **Modular `.scene` DSL**: cross-file `@import "common.scene"`, `"{var}"` variable interpolation, bilingual `@t("en", "中文")`, and native AST execution
- **Dynamic Party & Equipment**: starts solo with Aria (`party.starting`), recruits Bryn via `joinParty`, equips `iron_sword` / `oak_shield` with stat bonuses and bag comparison UI
- **Full Recovery & Shop Loop**: HP heal (`potion`), MP restore (`ether`), status cure (`antidote`), revive (`phoenix_feather`), and `openShop`
- **Custom `.gui` Overlay**: `showScene("QuestHud")` / `updateUI` / `hideScene`
- **Persistent Variables & 3-Slot Saves**: `setVar` / `addVar` + Start menu 3-slot save/load
- **Multi-Stage Boss Encounter & Tactical AI**: `shrine_boss` encounter with `rules.ron` hooks

## Validate & Run

```bash
cd workspace
cargo run -p dotzuki-cli -- check examples/vertical-slice
cargo run -p dotzuki-cli -- run examples/vertical-slice
```
