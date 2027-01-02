//! wasm-bindgen bindings for `agon_core`, consumed by `agon_ui`.
//!
//! The types crossing the boundary are `agon_core`'s own: its `wasm`
//! feature derives a TypeScript type for each (via `tsify`) into this
//! package's generated `.d.ts`, and passes them as plain JS objects (via
//! `serde-wasm-bindgen`). So `agon_ui` imports the generated types and never
//! hand-copies a Rust struct, and a mismatch is a type error at build time.

use agon_core::fold::{FoldInput, FoldOutput};
use agon_core::reconcile::Overlapping;
use agon_core::team_builder::{PlanInput, PlanOutput};
use wasm_bindgen::prelude::*;

/// Preview an auto-assigned split. Throws a JS error with a readable
/// message for a pool that doesn't fit the sides (or a bad pin).
#[wasm_bindgen(js_name = autoAssign)]
pub fn auto_assign(input: PlanInput) -> Result<PlanOutput, JsError> {
    agon_core::team_builder::plan(&input).map_err(|e| JsError::new(&e.to_string()))
}

/// Fold a sport's ordered live-event log into its score and winner, with the
/// same code the API runs.
#[wasm_bindgen(js_name = foldEvents)]
pub fn fold_events(input: FoldInput, side_ids: Vec<String>) -> FoldOutput {
    agon_core::fold::fold(input, &side_ids)
}

/// The score after each event of a sport's ordered live-event log.
#[wasm_bindgen(js_name = foldEach)]
pub fn fold_each(input: FoldInput, side_ids: Vec<String>) -> Vec<FoldOutput> {
    agon_core::fold::fold_each(input, &side_ids)
}

/// What two scorers both recorded before either saw the other's.
#[wasm_bindgen(js_name = reconcileEvents)]
pub fn reconcile_events(ours: FoldInput, theirs: FoldInput) -> Vec<Overlapping> {
    agon_core::reconcile::reconcile(&ours, &theirs)
}

/// Every scope an app can be approved for, with the wording a consent screen
/// shows, from the same table the API enforces.
#[wasm_bindgen(js_name = scopes)]
pub fn scopes() -> Vec<agon_core::scope::ScopeInfo> {
    agon_core::scope::all_scopes()
}
