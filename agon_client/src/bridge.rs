//! Single binding boundary. Only the cross-language arguments use JSON.

#[cfg(not(target_arch = "wasm32"))]
use crate::{ApiCall, Pairing};
use crate::{Client, Error, backend};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize)]
pub struct Reply {
    pub status: u16,
    pub body: Option<String>,
    pub content_type: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl Pairing {
    fn into_reply(self) -> Result<Reply, Error> {
        match self {
            Self::Pending => Ok(Reply::empty(202)),
            Self::Paired(token) => Reply::json(200, &token),
        }
    }
}

impl Reply {
    #[cfg(not(target_arch = "wasm32"))]
    fn empty(status: u16) -> Self {
        Self {
            status,
            body: None,
            content_type: "".into(),
        }
    }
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
    #[cfg(target_arch = "wasm32")]
    return Ok(client.0.send(method, path, input).await?);
    #[cfg(not(target_arch = "wasm32"))]
    include!(concat!(env!("OUT_DIR"), "/dispatch.rs"))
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
