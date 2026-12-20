//! Async UniFFI entry point for authenticated and public Agon operations.
//! The host supplies its current session. No credential is stored globally.
use std::sync::OnceLock;
use tokio::runtime::Runtime;

#[derive(uniffi::Record)]
pub struct ApiReply {
    pub status: u16,
    pub body: Option<String>,
    pub content_type: String,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ApiError {
    #[error("invalid API request")]
    InvalidRequest,
    #[error("unable to reach Agon")]
    Transport,
    #[error("invalid API response")]
    InvalidResponse,
    #[error("API task unavailable")]
    Runtime,
}

impl From<agon_client::Error> for ApiError {
    fn from(value: agon_client::Error) -> Self {
        use agon_client::Error::*;
        match value {
            InvalidToken | Request(_) => Self::InvalidRequest,
            Transport(_) => Self::Transport,
            _ => Self::InvalidResponse,
        }
    }
}

/// Use a separate runtime for reqwest. UniFFI futures can be polled by a
/// foreign executor on any thread, including a thread without a Tokio reactor.
#[uniffi::export]
pub async fn api_request(
    root: String,
    token: Option<String>,
    method: String,
    path: String,
    input: String,
) -> Result<ApiReply, ApiError> {
    static RUNTIME: OnceLock<std::io::Result<Runtime>> = OnceLock::new();
    let runtime = RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
        })
        .as_ref()
        .map_err(|_| ApiError::Runtime)?;
    let task = runtime.spawn(async move {
        let client = match token {
            Some(t) => agon_client::Client::new(&root, &t)?,
            None => agon_client::Client::anonymous(&root)?,
        };
        let reply = client.execute(&method, &path, &input).await?;
        Ok(ApiReply {
            status: reply.status,
            body: reply.body,
            content_type: reply.content_type.into(),
        })
    });
    // Dropping a plain JoinHandle would detach a request on cancellation.
    struct Abort(tokio::task::AbortHandle);
    impl Drop for Abort {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _guard = Abort(task.abort_handle());
    task.await.map_err(|_| ApiError::Runtime)?
}

/// The score counter and the physical event selected for undo can differ.
/// Sport-specific payloads cross as JSON and are validated by agon_client.
#[derive(uniffi::Enum)]
pub enum LiveAction {
    Score,
    Events,
    Sequence,
    UndoTarget,
    Record {
        expected_last_seq: u32,
        occurred_at: String,
        event_json: String,
    },
    Undo {
        event_seq: u32,
    },
    Amend {
        event_seq: u32,
        event_json: String,
    },
}

#[uniffi::export]
pub async fn live_request(
    root: String,
    token: Option<String>,
    match_id: String,
    action: LiveAction,
) -> Result<ApiReply, ApiError> {
    use serde_json::json;
    let mut input = json!({"path":{"match_id":match_id}});
    let parse_event = |s: &str| {
        serde_json::from_str::<agon_client::Event>(s).map_err(|_| ApiError::InvalidRequest)
    };
    let (method, path) = match action {
        LiveAction::Score => ("GET", "/matches/{match_id}/score"),
        LiveAction::Sequence => ("GET", "/matches/{match_id}/live/seq"),
        LiveAction::Events | LiveAction::UndoTarget => {
            input = json!({"match_id":match_id});
            (
                "LIVE",
                if matches!(action, LiveAction::Events) {
                    "events"
                } else {
                    "undoTarget"
                },
            )
        }
        LiveAction::Record {
            expected_last_seq,
            occurred_at,
            event_json,
        } => {
            input = json!({"match_id":match_id,"expected_last_seq":expected_last_seq,
                "event":{"occurred_at":occurred_at,"event":parse_event(&event_json)?}});
            ("LIVE", "record")
        }
        LiveAction::Undo { event_seq } => {
            input["path"]["seq"] = json!(event_seq);
            ("DELETE", "/matches/{match_id}/live/events/{seq}")
        }
        LiveAction::Amend {
            event_seq,
            event_json,
        } => {
            input["path"]["seq"] = json!(event_seq);
            input["body"] = json!(parse_event(&event_json)?);
            ("PATCH", "/matches/{match_id}/live/events/{seq}")
        }
    };
    api_request(root, token, method.into(), path.into(), input.to_string()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn native_sequence_uses_session_and_api_prefix() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}/api", server.local_addr().unwrap());
        let host = std::thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut buf = [0; 512];
                let n = connection.read(&mut buf).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&buf[..n]);
            }
            let text = String::from_utf8(request).unwrap().to_lowercase();
            assert!(text.starts_with("get /api/matches/m1/live/seq "));
            assert!(text.contains("authorization: bearer test"));
            let body = r#"{"last_seq":8}"#;
            write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        // This executor has no IO driver. The binding supplies its own runtime.
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let response = rt
            .block_on(live_request(
                root,
                Some("test".into()),
                "m1".into(),
                LiveAction::Sequence,
            ))
            .unwrap();
        host.join().unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body.as_deref(), Some(r#"{"last_seq":8}"#));
    }
}
