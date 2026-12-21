//! One client with a compile-time choice of HTTP transport.
#[cfg(not(target_arch = "wasm32"))]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/api.rs"));
}
#[cfg(not(target_arch = "wasm32"))]
pub mod models {
    pub use crate::generated::types::*;
    include!(concat!(env!("OUT_DIR"), "/unions.rs"));
}
#[cfg(not(target_arch = "wasm32"))]
#[path = "client.rs"]
mod backend;
#[cfg(target_arch = "wasm32")]
#[path = "fetch.rs"]
mod backend;
pub use backend::{Error, LiveEvent};
#[cfg(not(target_arch = "wasm32"))]
pub use backend::{Event, Pairing};

/// Typed HTTP operations for the full service contract.
#[cfg(not(target_arch = "wasm32"))]
pub mod api {
    use crate::{Client, Error, backend::finish, models as types};
    include!(concat!(env!("OUT_DIR"), "/endpoints.rs"));
}

mod bridge;
pub use bridge::Reply;

/// The transport handles one request at a time. Multi-request decisions
/// live here so every platform observes the same ordering and retry rules.
#[derive(Clone)]
pub struct Client(backend::Transport);

#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
struct Page {
    items: Vec<LiveEvent>,
    next_cursor: Option<String>,
}

impl Client {
    async fn pages(&self, id: &str, mut visit: impl FnMut(Vec<LiveEvent>)) -> Result<(), Error> {
        let mut seen = std::collections::BTreeSet::new();
        let mut cursor = None;
        loop {
            let page = self.event_page(id, cursor.as_deref(), 50).await?;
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
        last.as_ref().map_or(Ok(0), backend::event_seq)
    }

    /// Only a definite stale-sequence rejection permits one more attempt.
    /// Never replay a dropped response or change the event's original time.
    pub async fn record(
        &self,
        id: &str,
        expected: u32,
        event: backend::NewEvent,
    ) -> Result<backend::Snapshot, Error> {
        match self.append(id, expected, vec![event.clone()]).await {
            Err(error) if error.stale_sequence() => {
                let actual = self.live_seq(id).await?;
                self.append(id, actual, vec![event]).await
            }
            result => result,
        }
    }
}
