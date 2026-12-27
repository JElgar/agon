//! HTTP for the browser. Endpoint names and signatures come from Poem.
use crate::{ApiCall, Client, Error, generated, models};
use serde_json::Value;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, Request, RequestInit, RequestRedirect, Response, Url};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_name=fetch)]
    async fn browser_fetch(request: &Request) -> Result<Response, JsValue>;
    #[wasm_bindgen(js_name=encodeURIComponent)]
    fn encode(value: &str) -> String;
}

#[derive(Clone)]
pub struct Transport {
    root: String,
    token: Option<String>,
    signal: Option<AbortSignal>,
}

impl Client {
    pub fn browser(
        root: String,
        token: Option<String>,
        signal: Option<AbortSignal>,
    ) -> Result<Self, Error> {
        let url = Url::new(&root)?;
        if !matches!(url.protocol().as_str(), "https:" | "http:")
            || !url.username().is_empty()
            || !url.password().is_empty()
            || root.contains(['?', '#'])
        {
            return Err(Error::Request("invalid API root".into()));
        }
        if token
            .as_ref()
            .is_some_and(|t| t.trim().is_empty() || t.contains(['\n', '\r']))
        {
            return Err(Error::InvalidToken);
        }
        Ok(Self(Transport {
            root: root.trim_end_matches('/').into(),
            token,
            signal,
        }))
    }
}

impl From<JsValue> for Error {
    fn from(value: JsValue) -> Self {
        Self::Fetch(value)
    }
}

impl<T, F: Future<Output = Result<T, Error>>> ApiCall<T> for F {
    fn result(self) -> impl Future<Output = Result<T, Error>> {
        self
    }
}

fn segment(value: impl ToString) -> Result<String, Error> {
    let s = value.to_string();
    if matches!(s.as_str(), "" | "." | "..") {
        return Err(Error::Request("invalid path parameter".into()));
    }
    Ok(encode(&s))
}

fn bytes(text: String) -> generated::ByteStream {
    generated::ByteStream::new(Box::pin(futures_util::stream::once(async move {
        Ok(text.into())
    })))
}

fn http_error<T: serde::de::DeserializeOwned>(status: u16, text: &str) -> Error
where
    Error: From<(u16, T)>,
{
    match serde_json::from_str::<T>(text) {
        Ok(data) => (status, data).into(),
        Err(e) => Error::Decode(e),
    }
}

impl Transport {
    async fn send(
        &self,
        method: &str,
        path: String,
        query: Value,
        body: Option<String>,
    ) -> Result<(u16, String), Error> {
        let url = Url::new(&format!("{}{path}", self.root))?;
        let params = url.search_params();
        for (name, value) in query.as_object().unwrap() {
            let values = value
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(value));
            for value in values {
                match value {
                    Value::Null => continue,
                    Value::String(s) => params.append(name, s),
                    _ => params.append(name, &value.to_string()),
                }
            }
        }
        if self.signal.as_ref().is_some_and(AbortSignal::aborted) {
            return Err(Error::Request("aborted".into()));
        }
        let init = RequestInit::new();
        init.set_signal(self.signal.as_ref());
        init.set_method(method);
        init.set_redirect(RequestRedirect::Error);
        if let Some(text) = &body {
            init.set_body(&JsValue::from_str(text));
        }
        let request = Request::new_with_str_and_init(&url.href(), &init)?;
        if body.is_some() {
            request.headers().set("Content-Type", "application/json")?;
        }
        if let Some(token) = &self.token {
            request
                .headers()
                .set("Authorization", &format!("Bearer {token}"))?;
        }
        let response = browser_fetch(&request).await?;
        Ok((
            response.status(),
            JsFuture::from(response.text()?)
                .await?
                .as_string()
                .unwrap_or_default(),
        ))
    }
}

include!(concat!(env!("OUT_DIR"), "/fetch.rs"));
