use crate::{Client, Page, Reply};

use agon_core::{cricket, football, netball, tennis};
use chrono::{DateTime, Utc};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};

use crate::{generated, models};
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

impl Error {
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Api { status, .. } | Self::Service { status, .. } => Some(*status),
            _ => None,
        }
    }
}

pub(crate) enum ErrorBody {
    Stream(generated::ByteStream),
    Message(String),
    Service(models::ApiError),
}
impl From<models::ApiError> for ErrorBody {
    fn from(value: models::ApiError) -> Self {
        Self::Service(value)
    }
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
async fn text(stream: generated::ByteStream) -> Result<String, Error> {
    let mut data = Vec::new();
    let mut stream = stream.into_inner();
    while let Some(chunk) = stream.next().await {
        data.extend_from_slice(&chunk?);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

/// Unwrap the response and normalize HTTP and transport failures on any
/// Progenitor request, without generating a second function per operation.
pub trait ApiCall<T> {
    fn result(self) -> impl Future<Output = Result<T, Error>>;
}
impl<T, E: Into<ErrorBody>, F> ApiCall<T> for F
where
    F: Future<Output = Result<generated::ResponseValue<T>, generated::Error<E>>>,
{
    async fn result(self) -> Result<T, Error> {
        finish(self.await).await
    }
}

async fn finish<T, E: Into<ErrorBody>>(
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
                ErrorBody::Service(error) => return Err(Error::Service { status, error }),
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

pub(crate) type Transport = generated::Client;
pub type NewEvent = models::NewLiveEventInput;
pub type Snapshot = models::LiveScoreSnapshot;

pub(crate) fn event_seq(item: &LiveEvent) -> Result<u32, Error> {
    Ok(item.seq)
}

impl Error {
    pub(crate) fn into_reply(self) -> Result<Reply, Self> {
        match self {
            Self::Service { status, error } => Reply::json(status, &error),
            Self::Api {
                status,
                message,
                json: true,
            } => Reply::json(status, &serde_json::json!({"message": message})),
            Self::Api {
                status, message, ..
            } => Ok(Reply::text(status, message)),
            error => Err(error),
        }
    }

    pub(crate) fn stale_sequence(&self) -> bool {
        matches!(self, Self::Api { status: 409, .. })
    }
}

pub(crate) fn snapshot_reply(snapshot: Snapshot) -> Result<Reply, Error> {
    Reply::json(200, &snapshot)
}

impl Transport {
    /// UniFFI already supplies JSON. Keep the HTTP status and response body
    /// intact, including empty responses and errors outside the schema.
    pub(crate) async fn send(
        &self,
        method: &str,
        template: &str,
        input: &serde_json::Value,
    ) -> Result<Reply, Error> {
        let parts = crate::bridge::Request::new(method, template, input)?;
        let mut url = reqwest::Url::parse(&self.baseurl)
            .map_err(|_| Error::Request("invalid API root".into()))?;
        url.path_segments_mut()
            .map_err(|_| Error::Request("invalid API root".into()))?
            .pop_if_empty()
            .extend(parts.segments);
        if !parts.query.is_empty() {
            url.query_pairs_mut().extend_pairs(parts.query);
        }
        let method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| Error::Request("invalid method".into()))?;
        let mut request = self.client.request(method, url);
        if let Some(body) = parts.body {
            request = request.json(body);
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .unwrap_or_default()
            .to_owned();
        let body = response.text().await?;
        Ok(Reply {
            status,
            content_type,
            body: (!body.is_empty()).then_some(body),
        })
    }
}

impl Client {
    /// The schema-generated operations for this session.
    pub fn api(&self) -> &generated::Client {
        &self.0
    }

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
        let builder = builder
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30));
        Ok(Self(generated::Client::new_with_client(
            base_url.trim_end_matches('/'),
            builder.build()?,
        )))
    }

    pub(crate) async fn event_page(
        &self,
        id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<Page, Error> {
        let page = self
            .api()
            .list_live_events(id, cursor, Some(limit))
            .result()
            .await?;
        Ok(Page {
            items: page
                .items
                .into_iter()
                .map(|item| LiveEvent {
                    seq: item.seq,
                    occurred_at: item.occurred_at,
                    recorded_at: item.recorded_at,
                    recorded_by_user_id: item.recorded_by_user_id,
                    event: item.event,
                })
                .collect(),
            next_cursor: page.next_cursor,
        })
    }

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
}
