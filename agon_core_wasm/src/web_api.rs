// Browser experiment. The web host supplies a trusted API root and typed inputs.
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

struct Session {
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

struct Reply {
    status: u16,
    body: Option<String>,
    content_type: String,
}
impl Reply {
    fn json(&self) -> Result<Value, JsValue> {
        serde_json::from_str(self.body.as_deref().ok_or("missing body")?)
            .map_err(|_| "invalid JSON".into())
    }
    fn encode(self) -> String {
        json!({"status":self.status,"body":self.body,"content_type":self.content_type}).to_string()
    }
}

impl Session {
    async fn send(&self, method: &str, template: &str, input: &Value) -> Result<Reply, JsValue> {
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

    async fn live(&self, action: &str, input: &Value) -> Result<Reply, JsValue> {
        const EVENTS: &str = "/matches/{match_id}/live/events";
        let path = json!({"match_id":input["match_id"]});
        if action == "record" {
            let mut req = json!({"path":path,"body":{"expected_last_seq":input["expected_last_seq"],"events":[input["event"]]}});
            let first = self.send("POST", EVENTS, &req).await?;
            if first.status != 409 {
                return Ok(first);
            }
            let counter = self
                .send("GET", "/matches/{match_id}/live/seq", &json!({"path":path}))
                .await?;
            if counter.status != 200 {
                return Ok(counter);
            }
            let seq = counter.json()?["last_seq"]
                .as_u64()
                .ok_or("missing last_seq")?;
            req["body"]["expected_last_seq"] = json!(seq);
            return self.send("POST", EVENTS, &req).await;
        }
        if !matches!(action, "events" | "undoTarget") {
            return Err("unknown live operation".into());
        }
        let mut req = json!({"path":path,"query":{"limit":50}});
        let mut result = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut tip = 0;
        loop {
            let page = self.send("GET", EVENTS, &req).await?;
            if page.status != 200 {
                return Ok(page);
            }
            let data = page.json()?;
            let items = data["items"].as_array().ok_or("missing events")?;
            if let Some(last) = items.last() {
                tip = last["seq"].as_u64().ok_or("missing seq")?
            }
            if action == "events" {
                result.extend(items.iter().cloned())
            }
            let Some(cursor) = data["next_cursor"].as_str() else {
                break;
            };
            if !seen.insert(cursor.to_owned()) {
                return Err("repeated cursor".into());
            }
            req["query"]["cursor"] = json!(cursor);
        }
        let data = if action == "events" {
            Value::Array(result)
        } else {
            json!(tip)
        };
        Ok(Reply {
            status: 200,
            body: Some(data.to_string()),
            content_type: "application/json".into(),
        })
    }
}

#[wasm_bindgen(js_name=apiRequest)]
pub async fn api_request(
    root: String,
    token: Option<String>,
    method: String,
    path: String,
    input: String,
    signal: Option<AbortSignal>,
) -> Result<String, JsValue> {
    let url = Url::new(&root)?;
    if !matches!(url.protocol().as_str(), "https:" | "http:")
        || !url.username().is_empty()
        || !url.password().is_empty()
        || root.contains(['?', '#'])
    {
        return Err("invalid root".into());
    }
    let session = Session {
        root: root.trim_end_matches('/').into(),
        token,
        signal,
    };
    let input: Value = serde_json::from_str(&input).map_err(|_| "invalid input")?;
    let reply = if method == "LIVE" {
        session.live(&path, &input).await?
    } else {
        session.send(&method, &path, &input).await?
    };
    Ok(reply.encode())
}
