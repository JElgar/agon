//! Single binding boundary. Only the cross-language arguments use JSON.
//! All HTTP operations pass through the typed Rust API.
use crate::{Client, Error, Pairing, api};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Debug, Serialize)]
pub struct Reply {
    pub status: u16,
    pub body: Option<String>,
    pub content_type: &'static str,
}

impl Reply {
    fn empty(status: u16) -> Self {
        Self {
            status,
            body: None,
            content_type: "",
        }
    }
    fn text(status: u16, body: String) -> Self {
        Self {
            status,
            body: Some(body),
            content_type: "text/plain",
        }
    }
    fn json(status: u16, data: &impl Serialize) -> Result<Self, Error> {
        Ok(Self {
            status,
            body: Some(serde_json::to_string(data).map_err(Error::Decode)?),
            content_type: "application/json",
        })
    }
}

fn arg<T: DeserializeOwned>(value: &Value) -> Result<T, Error> {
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
            "undoTarget" => Reply::json(
                200,
                &client.live_events(id).await?.last().map_or(0, |e| e.seq),
            ),
            "record" => Reply::json(
                200,
                &client
                    .record(id, arg(&input["expected_last_seq"])?, arg(&input["event"])?)
                    .await?,
            ),
            _ => Err(Error::Request("unknown live scoring operation".into())),
        };
    }
    include!(concat!(env!("OUT_DIR"), "/dispatch.rs"))
}

impl Client {
    /// Execute a schema operation or a shared live workflow. HTTP errors
    /// cross the boundary with their status, unlike network or decoding errors.
    pub async fn execute(&self, method: &str, path: &str, input: &str) -> Result<Reply, Error> {
        let input: Value = serde_json::from_str(input).map_err(Error::Decode)?;
        match run(self, method, path, &input).await {
            Err(Error::Conflict(c)) => Reply::json(409, &c),
            Err(Error::Api {
                status,
                message,
                json: true,
            }) => Reply::json(status, &json!({"message":message})),
            Err(Error::Api {
                status, message, ..
            }) => Ok(Reply::text(status, message)),
            result => result,
        }
    }
}
