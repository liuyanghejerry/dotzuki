//! Headless Monte Carlo battle simulator and scripted playtest state oracle.
//!
//! Powers `dotzuki simulate battle`, `dotzuki simulate playtest`, `dotzuki mcp`,
//! and the in-editor AI Co-Pilot verification loop without modifying the live
//! game/battle state machines.

// Fragment manifest included into the `sim` module scope.
include!("sim/battle_sim.rs");
include!("sim/playtest.rs");
include!("sim/tests.rs");
