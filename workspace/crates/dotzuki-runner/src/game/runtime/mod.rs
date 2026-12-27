// Fragment manifest included into `game.rs` module scope (not a standalone Rust submodule).
include!("init.rs");
include!("save_load.rs");
include!("scenes_dispatch.rs");
include!("scenes_pump.rs");
include!("watch_reload.rs");
include!("update.rs");
include!("render.rs");
include!("introspection.rs");
include!("../navigation.rs");
