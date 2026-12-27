//! The models and workflows are shared. Only HTTP execution is target-specific.
use agon_core::{cricket, football, netball, tennis};
use serde::{Deserialize, Serialize};

mod generated {
    progenitor::generate_api!(
        spec = "../schema.json",
        replace = { LiveEventInput = crate::Event },
    );
}
pub mod models {
    pub use crate::Event as LiveEventInput;
    pub use crate::generated::types::*;
}
pub use models::LiveEvent;

#[cfg(not(target_arch = "wasm32"))]
#[path = "client.rs"]
mod backend;
#[cfg(target_arch = "wasm32")]
#[path = "fetch.rs"]
mod backend;

#[cfg(not(target_arch = "wasm32"))]
mod bridge;
#[cfg(not(target_arch = "wasm32"))]
pub use bridge::Reply;

/// Both tags are on the same JSON object. Each shared sport enum consumes
/// its own "kind" after Serde has selected the sport.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "sport")]
pub enum Event {
    #[serde(serialize_with = "event_fields")]
    Football(football::LiveEvent),
    #[serde(serialize_with = "event_fields")]
    Cricket(cricket::CricketLiveEvent),
    #[serde(serialize_with = "event_fields")]
    Netball(netball::NetballLiveEvent),
    #[serde(serialize_with = "event_fields")]
    Tennis(tennis::TennisLiveEvent),
}

// The core also serializes events for storage, where absent fields use null.
// Poem and the TypeScript contract omit those optional properties on the wire.
fn event_fields<T: Serialize, S: serde::Serializer>(
    event: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    fn omit_nulls(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                fields.retain(|_, v| !v.is_null());
                fields.values_mut().for_each(omit_nulls);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(omit_nulls),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(event).map_err(serde::ser::Error::custom)?;
    omit_nulls(&mut value);
    value.serialize(serializer)
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid bearer token")]
    InvalidToken,
    #[error("invalid request: {0}")]
    Request(String),
    #[cfg(not(target_arch = "wasm32"))]
    #[error("HTTP request failed")]
    Transport(#[from] reqwest::Error),
    #[cfg(target_arch = "wasm32")]
    #[error("Fetch failed")]
    Fetch(wasm_bindgen::JsValue),
    #[error("API returned HTTP {status}: {message}")]
    Api {
        status: u16,
        message: String,
        json: bool,
    },
    #[error("API returned HTTP {status}: {}", .error.message)]
    Service {
        status: u16,
        error: models::ApiError,
    },
    #[error("invalid API response")]
    Decode(#[source] serde_json::Error),
    #[error("repeated live event cursor")]
    RepeatedCursor,
}

impl From<(u16, models::ApiError)> for Error {
    fn from((status, error): (u16, models::ApiError)) -> Self {
        Self::Service { status, error }
    }
}
impl From<(u16, models::ErrorMessage)> for Error {
    fn from((status, error): (u16, models::ErrorMessage)) -> Self {
        Self::Api {
            status,
            message: error.message,
            json: true,
        }
    }
}

impl Error {
    fn unexpected(status: u16, message: String) -> Error {
        if let Ok(error) = serde_json::from_str::<models::ErrorMessage>(&message) {
            return (status, error).into();
        }
        Error::Api {
            status,
            message,
            json: false,
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Api { status, .. } | Self::Service { status, .. } => Some(*status),
            _ => None,
        }
    }
}

/// Shared call site for Progenitor responses and browser Fetch results.
pub trait ApiCall<T> {
    fn result(self) -> impl Future<Output = Result<T, Error>>;
}

#[derive(Clone)]
pub struct Client(backend::Transport);

impl Client {
    pub fn api(&self) -> &backend::Transport {
        &self.0
    }

    /// The counter advances even on deletes. Never infer it from the log.
    pub async fn live_seq(&self, id: &str) -> Result<u32, Error> {
        Ok(self.api().get_live_seq(id).result().await?.last_seq)
    }

    pub async fn score(&self, id: &str) -> Result<Option<models::Score>, Error> {
        match self.api().get_match_score(id).result().await {
            Err(Error::Api { status: 404, .. }) => Ok(None),
            result => result.map(Some),
        }
    }

    /// A strict, single attempt. Suitable for a queued batch whose order matters.
    pub async fn append(
        &self,
        id: &str,
        expected_last_seq: u32,
        events: Vec<models::NewLiveEventInput>,
    ) -> Result<models::LiveScoreSnapshot, Error> {
        self.api()
            .append_live_events(
                id,
                &models::AppendLiveEventsInput {
                    expected_last_seq,
                    events,
                },
            )
            .result()
            .await
    }

    /// Use the physical event selected by the user. A stale selection must fail.
    pub async fn undo(&self, id: &str, seq: u32) -> Result<models::LiveScoreSnapshot, Error> {
        self.api().delete_live_event(id, seq).result().await
    }

    pub async fn amend(
        &self,
        id: &str,
        seq: u32,
        event: Event,
    ) -> Result<models::LiveScoreSnapshot, Error> {
        self.api().amend_live_event(id, seq, &event).result().await
    }

    async fn pages(&self, id: &str, mut visit: impl FnMut(Vec<LiveEvent>)) -> Result<(), Error> {
        let mut seen = std::collections::BTreeSet::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = self
                .api()
                .list_live_events(id, cursor.as_deref(), Some(50))
                .result()
                .await?;
            visit(page.items);
            let Some(next) = page.next_cursor else {
                return Ok(());
            };
            if !seen.insert(next.clone()) {
                return Err(Error::RepeatedCursor);
            }
            cursor = Some(next);
        }
    }

    pub async fn live_events(&self, id: &str) -> Result<Vec<LiveEvent>, Error> {
        let mut events = Vec::new();
        self.pages(id, |page| events.extend(page)).await?;
        Ok(events)
    }

    /// Deletions advance the append counter. Undo needs the last surviving
    /// event instead. Keep only the tip, even for a long log.
    pub async fn undo_target(&self, id: &str) -> Result<u32, Error> {
        let mut last = None;
        self.pages(id, |mut page| {
            if let Some(event) = page.pop() {
                last = Some(event);
            }
        })
        .await?;
        Ok(last.map_or(0, |event| event.seq))
    }

    /// Only a definite stale-sequence rejection permits one more attempt.
    /// Never replay a dropped response or change the event's original time.
    pub async fn record(
        &self,
        id: &str,
        expected: u32,
        event: models::NewLiveEventInput,
    ) -> Result<models::LiveScoreSnapshot, Error> {
        match self.append(id, expected, vec![event.clone()]).await {
            Err(Error::Api { status: 409, .. }) => {
                let actual = self.live_seq(id).await?;
                self.append(id, actual, vec![event]).await
            }
            result => result,
        }
    }
}
