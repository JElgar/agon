//! Browser transport. Only decode fields the shared workflows actually use.
use crate::{Client, Page, Reply};
use serde_json::{Value, json};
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

const ROUTES: &[&str] = include!(concat!(env!("OUT_DIR"), "/routes.rs"));

#[derive(Clone)]
pub(crate) struct Transport {
    root: String,
    token: Option<String>,
    signal: Option<AbortSignal>,
}

fn scalar(value: &Value) -> Result<String, JsValue> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Bool(_) | Value::Number(_) => Ok(value.to_string()),
        _ => Err("missing or invalid parameter".into()),
    }
}

pub type LiveEvent = Value;
pub type NewEvent = Value;
pub type Snapshot = Reply;

#[derive(Debug)]
pub enum Error {
    Http(Reply),
    Fetch(JsValue),
    Request(String),
    Decode(serde_json::Error),
    RepeatedCursor,
}

impl From<JsValue> for Error {
    fn from(value: JsValue) -> Self {
        Self::Fetch(value)
    }
}

impl From<Error> for JsValue {
    fn from(value: Error) -> Self {
        match value {
            Error::Fetch(err) => err,
            Error::Request(message) => message.into(),
            Error::Decode(_) => "invalid JSON".into(),
            Error::RepeatedCursor => "repeated cursor".into(),
            Error::Http(reply) => reply.status.into(),
        }
    }
}

impl Error {
    pub(crate) fn into_reply(self) -> Result<Reply, Self> {
        match self {
            Self::Http(reply) => Ok(reply),
            error => Err(error),
        }
    }

    pub(crate) fn stale_sequence(&self) -> bool {
        matches!(self, Self::Http(reply) if reply.status == 409)
    }
}

pub(crate) fn snapshot_reply(snapshot: Snapshot) -> Result<Reply, Error> {
    Ok(snapshot)
}

pub(crate) fn event_seq(item: &LiveEvent) -> Result<u32, Error> {
    serde_json::from_value(item["seq"].clone()).map_err(Error::Decode)
}

impl Reply {
    fn json_body<T: serde::de::DeserializeOwned>(&self) -> Result<T, Error> {
        serde_json::from_str(self.body.as_deref().unwrap_or("")).map_err(Error::Decode)
    }
    pub fn encode(self) -> String {
        serde_json::to_string(&self).expect("reply contains only a status and strings")
    }
}

impl Transport {
    pub(crate) async fn send(
        &self,
        method: &str,
        template: &str,
        input: &Value,
    ) -> Result<Reply, JsValue> {
        let route = format!("{method} {template}");
        if !ROUTES.contains(&route.as_str()) {
            return Err("unknown Agon operation".into());
        }
        let mut path = String::new();
        for segment in template.split('/').skip(1) {
            path.push('/');
            if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                let s = scalar(&input["path"][name])?;
                if matches!(s.as_str(), "" | "." | "..") {
                    return Err("invalid path parameter".into());
                }
                path.push_str(&encode(&s));
            } else {
                path.push_str(segment)
            }
        }
        let url = Url::new(&format!("{}{path}", self.root))?;
        let params = url.search_params();
        if let Some(query) = input["query"].as_object() {
            for (key, value) in query {
                if value.is_null() {
                    continue;
                }
                if let Some(list) = value.as_array() {
                    for v in list {
                        params.append(key, &scalar(v)?)
                    }
                } else {
                    params.append(key, &scalar(value)?)
                }
            }
        }
        if self.signal.as_ref().is_some_and(AbortSignal::aborted) {
            return Err("aborted".into());
        }
        let init = RequestInit::new();
        init.set_signal(self.signal.as_ref());
        init.set_method(method);
        init.set_redirect(RequestRedirect::Error);
        let body = input.get("body");
        if let Some(body) = body {
            init.set_body(&JsValue::from_str(&body.to_string()))
        }
        let request = Request::new_with_str_and_init(&url.href(), &init)?;
        if body.is_some() {
            request.headers().set("Content-Type", "application/json")?
        }
        if let Some(token) = &self.token {
            request
                .headers()
                .set("Authorization", &format!("Bearer {token}"))?
        }
        let response = browser_fetch(&request).await?;
        let status = response.status();
        let content_type = response
            .headers()
            .get("content-type")?
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .to_owned();
        let body = JsFuture::from(response.text()?)
            .await?
            .as_string()
            .filter(|s| !s.is_empty());
        Ok(Reply {
            status,
            body,
            content_type,
        })
    }

    async fn live_request(&self, method: &str, path: &str, input: Value) -> Result<Reply, Error> {
        let reply = self.send(method, path, &input).await?;
        if reply.status != 200 {
            return Err(Error::Http(reply));
        }
        Ok(reply)
    }
}

const EVENTS: &str = "/matches/{match_id}/live/events";

impl Client {
    pub fn browser(
        root: String,
        token: Option<String>,
        signal: Option<AbortSignal>,
    ) -> Result<Self, JsValue> {
        let url = Url::new(&root)?;
        if !matches!(url.protocol().as_str(), "https:" | "http:")
            || !url.username().is_empty()
            || !url.password().is_empty()
            || root.contains(['?', '#'])
        {
            return Err("invalid root".into());
        }
        Ok(Self(Transport {
            root: root.trim_end_matches('/').into(),
            token,
            signal,
        }))
    }

    pub(crate) async fn event_page(
        &self,
        id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<Page, Error> {
        let reply = self
            .0
            .live_request(
                "GET",
                EVENTS,
                json!({
                    "path":{"match_id":id}, "query":{"limit":limit, "cursor":cursor}
                }),
            )
            .await?;
        reply.json_body()
    }

    pub async fn live_seq(&self, id: &str) -> Result<u32, Error> {
        let reply = self
            .0
            .live_request(
                "GET",
                "/matches/{match_id}/live/seq",
                json!({"path":{"match_id":id}}),
            )
            .await?;
        #[derive(serde::Deserialize)]
        struct Counter {
            last_seq: u32,
        }
        Ok(reply.json_body::<Counter>()?.last_seq)
    }

    pub async fn append(
        &self,
        id: &str,
        expected_last_seq: u32,
        events: Vec<NewEvent>,
    ) -> Result<Snapshot, Error> {
        self.0.live_request("POST", EVENTS, json!({
            "path":{"match_id":id}, "body":{"expected_last_seq":expected_last_seq, "events":events}
        })).await
    }
}
