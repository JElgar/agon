//! Native transport and Progenitor response handling.
use crate::{ApiCall, Client, Error, Reply, generated, models};
use futures_util::StreamExt;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
pub type Transport = generated::Client;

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
                ErrorBody::Service(error) => return Err((status, error).into()),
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
            Error::unexpected(status, message)
        }
        InvalidResponsePayload(_, error) => Error::Decode(error),
        CommunicationError(e) | ResponseBodyError(e) | InvalidUpgrade(e) => Error::Transport(e),
        InvalidRequest(message) | Custom(message) => Error::Request(message),
    })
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
}

// Type-check all Fetch arguments and success types against the real client.
#[cfg(test)]
#[allow(dead_code)]
mod parity {
    use crate::{ApiCall, Error, generated, models};
    struct Transport(generated::Client);
    include!(concat!(env!("OUT_DIR"), "/fetch.rs"));
}
