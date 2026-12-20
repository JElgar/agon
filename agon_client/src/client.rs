use std::collections::HashSet;

use agon_core::{cricket, football, netball, tennis};
use chrono::{DateTime, Utc};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};

use crate::{api, generated, models};
use futures_util::StreamExt;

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveEvent {
    pub seq: u32,
    pub recorded_by_user_id: String,
    pub occurred_at: DateTime<Utc>,
    pub recorded_at: DateTime<Utc>,
    pub event: Event,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid bearer token")]
    InvalidToken,
    #[error("invalid request: {0}")]
    Request(String),
    #[error("HTTP request failed")]
    Transport(#[from] reqwest::Error),
    #[error("API returned HTTP {status}: {message}")]
    Api {
        status: u16,
        message: String,
        json: bool,
    },
    #[error("roster conflict: {}", .0.message)]
    Conflict(models::RosterConflict),
    #[error("invalid API response")]
    Decode(#[source] serde_json::Error),
    #[error("repeated live event cursor")]
    RepeatedCursor,
}

#[derive(Debug)]
pub enum Pairing {
    Pending,
    Paired(models::PairDeviceOutput),
}

impl Error {
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Api { status, .. } => Some(*status),
            Self::Conflict(_) => Some(409),
            _ => None,
        }
    }
}

pub(crate) enum ErrorBody {
    Stream(generated::ByteStream),
    Message(String),
}
impl From<generated::ByteStream> for ErrorBody {
    fn from(value: generated::ByteStream) -> Self {
        Self::Stream(value)
    }
}
impl From<models::ErrorMessage> for ErrorBody {
    fn from(value: models::ErrorMessage) -> Self {
        Self::Message(value.message)
    }
}
impl From<()> for ErrorBody {
    fn from(_: ()) -> Self {
        Self::Message(String::new())
    }
}
pub(crate) async fn text(stream: generated::ByteStream) -> Result<String, Error> {
    let mut data = Vec::new();
    let mut stream = stream.into_inner();
    while let Some(chunk) = stream.next().await {
        data.extend_from_slice(&chunk?);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

pub(crate) async fn finish<T, E: Into<ErrorBody>>(
    response: Result<generated::ResponseValue<T>, generated::Error<E>>,
) -> Result<T, Error> {
    use generated::Error::*;
    let err = match response {
        Ok(value) => return Ok(value.into_inner()),
        Err(e) => e,
    };
    Err(match err {
        ErrorResponse(response) => {
            let status = response.status().as_u16();
            let (message, json) = match response.into_inner().into() {
                ErrorBody::Message(m) => (m, true),
                ErrorBody::Stream(stream) => (text(stream).await?, false),
            };
            Error::Api {
                status,
                message,
                json,
            }
        }
        UnexpectedResponse(response) => {
            let status = response.status().as_u16();
            let message = response.text().await?;
            if status == 409
                && let Ok(conflict) = serde_json::from_str(&message)
            {
                return Err(Error::Conflict(conflict));
            }
            if let Ok(body) = serde_json::from_str::<models::ErrorMessage>(&message) {
                return Err(Error::Api {
                    status,
                    message: body.message,
                    json: true,
                });
            }
            Error::Api {
                status,
                message,
                json: false,
            }
        }
        InvalidResponsePayload(_, error) => Error::Decode(error),
        CommunicationError(e) | ResponseBodyError(e) | InvalidUpgrade(e) => Error::Transport(e),
        InvalidRequest(message) | Custom(message) => Error::Request(message),
    })
}

#[derive(Clone)]
pub struct Client(pub(crate) generated::Client);

impl Client {
    pub fn new(base_url: &str, token: &str) -> Result<Self, Error> {
        Self::connect(base_url, Some(token))
    }
    pub fn anonymous(base_url: &str) -> Result<Self, Error> {
        Self::connect(base_url, None)
    }
    fn connect(base_url: &str, token: Option<&str>) -> Result<Self, Error> {
        let url =
            reqwest::Url::parse(base_url).map_err(|_| Error::Request("invalid API root".into()))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(Error::Request("invalid API root".into()));
        }
        let mut headers = HeaderMap::new();
        if let Some(token) = token {
            if token.trim().is_empty() {
                return Err(Error::InvalidToken);
            }
            let mut auth = HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| Error::InvalidToken)?;
            auth.set_sensitive(true);
            headers.insert(AUTHORIZATION, auth);
        }
        let builder = reqwest::Client::builder().default_headers(headers);
        #[cfg(not(target_arch = "wasm32"))]
        let builder = builder
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30));
        Ok(Self(generated::Client::new_with_client(
            base_url.trim_end_matches('/'),
            builder.build()?,
        )))
    }

    /// Fetch the complete log in server order. After an undo, the highest
    /// event seq can be less than the counter needed to append another event.
    pub async fn live_events(&self, match_id: &str) -> Result<Vec<LiveEvent>, Error> {
        let mut events = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor = None;
        loop {
            let page =
                api::matches_match_id_live_events_get(self, match_id, cursor.as_deref(), Some(50))
                    .await?;
            events.extend(page.items.into_iter().map(|item| LiveEvent {
                seq: item.seq,
                occurred_at: item.occurred_at,
                recorded_at: item.recorded_at,
                recorded_by_user_id: item.recorded_by_user_id,
                event: item.event,
            }));
            let Some(next) = page.next_cursor else {
                return Ok(events);
            };
            if !seen.insert(next.clone()) {
                return Err(Error::RepeatedCursor);
            }
            cursor = Some(next);
        }
    }
}

impl Client {
    /// For contract tests that intentionally send out-of-schema bodies.
    /// Never follow an absolute URL or allow a path to escape the API prefix.
    pub fn request(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder, Error> {
        let root = format!("{}/", self.0.baseurl);
        let url = reqwest::Url::parse(&format!("{}{path}", self.0.baseurl))
            .map_err(|_| Error::Request("invalid path".into()))?;
        if !path.starts_with('/') || path.starts_with("//") || !url.as_str().starts_with(&root) {
            return Err(Error::Request("expected a path under the API root".into()));
        }
        Ok(self.0.client.request(method, url))
    }

    /// The counter advances even on deletes. Never infer it from the log.
    pub async fn live_seq(&self, id: &str) -> Result<u32, Error> {
        Ok(api::matches_match_id_live_seq_get(self, id).await?.last_seq)
    }

    pub async fn score(&self, id: &str) -> Result<Option<models::Score>, Error> {
        match api::matches_match_id_score_get(self, id).await {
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
        api::matches_match_id_live_events_post(
            self,
            id,
            models::AppendLiveEventsInput {
                expected_last_seq,
                events,
            },
        )
        .await
    }

    /// A fresh user action can be rebased once after a definite server rejection.
    /// Retain the original time and never retry a timeout or dropped response.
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
    /// Use the physical event selected by the user. A stale selection must fail.
    pub async fn undo(&self, id: &str, seq: u32) -> Result<models::LiveScoreSnapshot, Error> {
        api::matches_match_id_live_events_seq_delete(self, id, seq).await
    }
    pub async fn amend(
        &self,
        id: &str,
        seq: u32,
        event: Event,
    ) -> Result<models::LiveScoreSnapshot, Error> {
        api::matches_match_id_live_events_seq_patch(self, id, seq, event).await
    }
}
