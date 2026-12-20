//! wasm-bindgen bindings for `agon_core`, consumed by `agon_ui`.
//!
//! The types crossing the boundary are `agon_core`'s own: its `wasm`
//! feature derives a TypeScript type for each (via `tsify`) into this
//! package's generated `.d.ts`, and passes them as plain JS objects (via
//! `serde-wasm-bindgen`). So `agon_ui` imports the generated types and never
//! hand-copies a Rust struct, and a mismatch is a type error at build time.

use agon_core::fold::{FoldInput, FoldOutput};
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

/// Every scope an app can be approved for, with the wording a consent screen
/// shows, from the same table the API enforces.
#[wasm_bindgen(js_name = scopes)]
pub fn scopes() -> Vec<agon_core::scope::ScopeInfo> {
    agon_core::scope::all_scopes()
}

/// The host resolves the active session immediately before each operation.
#[wasm_bindgen(js_name = apiRequest)]
pub async fn api_request(
    root: String,
    token: Option<String>,
    method: String,
    path: String,
    input: String,
    signal: Option<web_sys::AbortSignal>,
) -> Result<String, JsError> {
    let client = match token {
        Some(token) => agon_client::Client::new(&root, &token)?,
        None => agon_client::Client::anonymous(&root)?,
    };
    // Dropping the reqwest future aborts its browser fetch. It also stops
    // pagination or conflict recovery from starting another request.
    let (request, handle) = futures_util::future::abortable(client.execute(&method, &path, &input));
    let cancel = Closure::<dyn FnMut()>::new(move || handle.abort());
    if let Some(signal) = &signal {
        if signal.aborted() {
            return Err(JsError::new("request aborted"));
        }
        signal
            .add_event_listener_with_callback("abort", cancel.as_ref().unchecked_ref())
            .map_err(|_| JsError::new("cannot attach abort signal"))?;
    }
    let reply = request.await;
    if let Some(signal) = &signal {
        let _ =
            signal.remove_event_listener_with_callback("abort", cancel.as_ref().unchecked_ref());
    }
    let reply = reply??;
    Ok(serde_json::to_string(&reply)?)
}
