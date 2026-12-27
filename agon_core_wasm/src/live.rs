//! Only workflows cross this boundary. Their inputs and outputs refer to
//! the same OpenAPI document as the Rust models.
use agon_client::{Client, Error};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str =
    "import type { NewScoringEvent, ScoringEvent, Snapshot } from '../../types/live';";

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "NewScoringEvent")]
    pub type NewEvent;
    #[wasm_bindgen(typescript_type = "Snapshot")]
    pub type Score;
    #[wasm_bindgen(typescript_type = "ScoringEvent[]")]
    pub type Events;
}

fn js_error(err: Error) -> JsValue {
    match err {
        Error::Fetch(value) => value,
        other => JsError::new(&other.to_string()).into(),
    }
}

fn as_js<T: serde::Serialize, J: JsCast>(value: &T) -> Result<J, JsValue> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map(JsCast::unchecked_into)
        .map_err(Into::into)
}

#[wasm_bindgen]
pub struct Live(Client);

#[wasm_bindgen]
impl Live {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: String,
        token: Option<String>,
        signal: Option<web_sys::AbortSignal>,
    ) -> Result<Live, JsValue> {
        Client::browser(root, token, signal)
            .map(Self)
            .map_err(js_error)
    }

    pub async fn record(&self, id: String, seq: u32, event: NewEvent) -> Result<Score, JsValue> {
        let input = serde_wasm_bindgen::from_value(event.into())?;
        as_js(&self.0.record(&id, seq, input).await.map_err(js_error)?)
    }

    pub async fn events(&self, id: String) -> Result<Events, JsValue> {
        match self.0.live_events(&id).await {
            Ok(events) => as_js(&events),
            Err(e) if e.status() == Some(404) => as_js(&Vec::<agon_client::LiveEvent>::new()),
            Err(e) => Err(js_error(e)),
        }
    }

    #[wasm_bindgen(js_name=undoTarget)]
    pub async fn undo_target(&self, id: String) -> Result<u32, JsValue> {
        match self.0.undo_target(&id).await {
            Err(e) if e.status() == Some(404) => Ok(0),
            result => result.map_err(js_error),
        }
    }
}
