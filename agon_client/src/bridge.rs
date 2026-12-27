//! Single binding boundary. Only the cross-language arguments use JSON.

use crate::{Client, Error, backend};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize)]
pub struct Reply {
    pub status: u16,
    pub body: Option<String>,
    pub content_type: String,
}

impl Reply {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn text(status: u16, body: String) -> Self {
        Self {
            status,
            body: Some(body),
            content_type: "text/plain".into(),
        }
    }
    pub(crate) fn json(status: u16, data: &impl Serialize) -> Result<Self, Error> {
        Ok(Self {
            status,
            body: Some(serde_json::to_string(data).map_err(Error::Decode)?),
            content_type: "application/json".into(),
        })
    }
}

const ROUTES: &str = include_str!(concat!(env!("OUT_DIR"), "/routes.txt"));

/// Both transports validate templates and expand the same JSON input.
/// Each URL implementation handles escaping individual segments and query pairs.
pub(crate) struct Request<'a> {
    pub segments: Vec<String>,
    pub query: Vec<(&'a str, String)>,
    pub body: Option<&'a Value>,
}

fn scalar(value: &Value) -> Result<String, Error> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Bool(_) | Value::Number(_) => Ok(value.to_string()),
        _ => Err(Error::Request("missing or invalid parameter".into())),
    }
}

impl<'a> Request<'a> {
    pub fn new(method: &str, template: &str, input: &'a Value) -> Result<Self, Error> {
        let route = format!("{method} {template}");
        if !ROUTES.lines().any(|r| r == route) {
            return Err(Error::Request("unknown Agon operation".into()));
        }
        let mut segments = Vec::new();
        for segment in template.split('/').skip(1) {
            let value = match segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                Some(key) => scalar(&input["path"][key])?,
                None => segment.to_owned(),
            };
            if matches!(value.as_str(), "" | "." | "..") {
                return Err(Error::Request("invalid path parameter".into()));
            }
            segments.push(value);
        }
        let mut query = Vec::new();
        if let Some(params) = input["query"].as_object() {
            for (key, value) in params {
                match value {
                    Value::Null => continue,
                    Value::Array(items) => {
                        for item in items {
                            query.push((key.as_str(), scalar(item)?));
                        }
                    }
                    _ => query.push((key.as_str(), scalar(value)?)),
                }
            }
        }
        Ok(Self {
            segments,
            query,
            body: input.get("body"),
        })
    }
}

fn arg<'a, T: Deserialize<'a>>(value: &'a Value) -> Result<T, Error> {
    T::deserialize(value).map_err(|e| Error::Request(e.to_string()))
}
fn string(value: &Value) -> Result<&str, Error> {
    value
        .as_str()
        .ok_or_else(|| Error::Request("missing string parameter".into()))
}

async fn run(client: &Client, method: &str, path: &str, input: &Value) -> Result<Reply, Error> {
    if method == "LIVE" {
        let id = string(&input["match_id"])?;
        return match path {
            "events" => Reply::json(200, &client.live_events(id).await?),
            "undoTarget" => Reply::json(200, &client.undo_target(id).await?),
            "record" => backend::snapshot_reply(
                client
                    .record(id, arg(&input["expected_last_seq"])?, arg(&input["event"])?)
                    .await?,
            ),
            _ => Err(Error::Request("unknown live scoring operation".into())),
        };
    }
    client.0.send(method, path, input).await
}

impl Client {
    /// Execute a schema operation or a shared live workflow. HTTP errors
    /// cross the boundary with their status, unlike network or decoding errors.
    pub async fn execute(&self, method: &str, path: &str, input: &str) -> Result<Reply, Error> {
        let input: Value = serde_json::from_str(input).map_err(Error::Decode)?;
        run(self, method, path, &input)
            .await
            .or_else(Error::into_reply)
    }
}
