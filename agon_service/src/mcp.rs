//! A remote MCP server (streamable HTTP transport) exposing match creation
//! and lookup as tools.
//!
//! It is an OAuth resource server: clients find the authorization server
//! through `/.well-known/oauth-protected-resource`, get a token from it (see
//! `docs/api-access.md`), and send that token to `POST /mcp`. Each tool call
//! runs the same handler as the REST endpoint with the caller's own claims,
//! so scope checks, validation and visibility rules are identical to calling
//! the API directly.
//!
//! Stateless: no sessions and no server-initiated messages, so `GET /mcp`
//! answers 405.

use poem::http::{HeaderMap, StatusCode, header};
use poem::web::{Data, Json as PoemJson};
use poem::{IntoResponse, Request, Response, handler};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::types::{ParseFromJSON, ToJSON};
use serde_json::{Value, json};

use crate::assets::Assets;
use crate::auth::JwtVerifier;
use crate::{
    Api, AuthSchema, CreateMatchInput, CreateMatchResponse, DeviceTouchCache, GetMatchResponse, dao,
};

const SUPPORTED_PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2025-03-26"];

/// Where the authorization server lives, advertised in the protected resource
/// metadata. `AGON_OAUTH_ISSUER` wins; otherwise it is derived from the
/// Supabase JWKS URL (`<issuer>/.well-known/jwks.json`).
pub fn oauth_issuer() -> Option<String> {
    if let Ok(v) = std::env::var("AGON_OAUTH_ISSUER") {
        return Some(v.trim_end_matches('/').to_string());
    }
    let jwks = std::env::var("SUPABASE_JWKS_URL").ok()?;
    jwks.strip_suffix("/.well-known/jwks.json")
        .map(str::to_string)
}

/// Tool definitions, built once from the generated OpenAPI document so the
/// input schema is the API's own and can't drift from it.
#[derive(Clone)]
pub struct McpTools(Value);

impl McpTools {
    pub fn new(openapi_spec: &str) -> Self {
        let spec: Value = serde_json::from_str(openapi_spec).unwrap_or(Value::Null);
        let schemas = spec["components"]["schemas"].clone();
        let create_match_schema = json!({
            "$ref": "#/components/schemas/CreateMatchInput",
            "components": { "schemas": schemas },
        });
        Self(json!([
            {
                "name": "create_match",
                "description": "Create a match for the authorized user. Times are UTC (RFC 3339). The user is the creator; set creator_side_client_id to also play in it. A user cannot invite themselves.",
                "inputSchema": create_match_schema,
            },
            {
                "name": "get_match",
                "description": "Get a match by id.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "match_id": { "type": "string" } },
                    "required": ["match_id"],
                },
            },
        ]))
    }
}

fn origin(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost:7000");
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("https");
    format!("{proto}://{host}")
}

fn protected_resource_metadata(req: &Request) -> Response {
    let origin = origin(req.headers());
    let body = json!({
        "resource": format!("{origin}/mcp"),
        "authorization_servers": oauth_issuer().into_iter().collect::<Vec<_>>(),
        "bearer_methods_supported": ["header"],
    });
    PoemJson(body).into_response()
}

/// `/.well-known/oauth-protected-resource` (also served with the `/mcp` path
/// suffix some clients try first).
#[handler]
pub fn well_known(req: &Request) -> Response {
    protected_resource_metadata(req)
}

fn unauthorized(req: &Request) -> Response {
    let metadata = format!(
        "{}/.well-known/oauth-protected-resource",
        origin(req.headers())
    );
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(
            header::WWW_AUTHENTICATE,
            format!("Bearer resource_metadata=\"{metadata}\""),
        )
        .finish()
}

#[handler]
pub fn get_not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

#[handler]
pub async fn post(
    req: &Request,
    Data(dao): Data<&dao::Dao>,
    Data(device_touch): Data<&DeviceTouchCache>,
    Data(assets): Data<&Assets>,
    Data(verifier): Data<&JwtVerifier>,
    Data(tools): Data<&McpTools>,
    PoemJson(msg): PoemJson<Value>,
) -> Response {
    let Some(token) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
    else {
        return unauthorized(req);
    };
    let Ok(claims) = verifier.verify(token).await else {
        return unauthorized(req);
    };

    // A message with no id is a notification: acknowledge, no body.
    let Some(id) = msg.get("id").cloned() else {
        return Response::builder().status(StatusCode::ACCEPTED).finish();
    };

    let result = match msg["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let requested = msg["params"]["protocolVersion"]
                .as_str()
                .unwrap_or_default();
            let version = SUPPORTED_PROTOCOL_VERSIONS
                .iter()
                .find(|v| **v == requested)
                .unwrap_or(&SUPPORTED_PROTOCOL_VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "agon", "version": env!("CARGO_PKG_VERSION") },
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools.0 })),
        "tools/call" => Ok(call_tool(dao, device_touch, assets, claims, &msg["params"]).await),
        other => Err(json!({ "code": -32601, "message": format!("method not found: {other}") })),
    };

    let body = match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    };
    PoemJson(body).into_response()
}

fn tool_result(text: String, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

async fn call_tool(
    dao: &dao::Dao,
    device_touch: &DeviceTouchCache,
    assets: &Assets,
    claims: crate::auth::JwtClaims,
    params: &Value,
) -> Value {
    let args = params["arguments"].clone();
    match params["name"].as_str().unwrap_or_default() {
        "create_match" => {
            let input = match CreateMatchInput::parse_from_json(Some(args)) {
                Ok(i) => i,
                Err(e) => {
                    return tool_result(format!("invalid arguments: {}", e.into_message()), true);
                }
            };
            match Api
                .create_match(
                    Data(dao),
                    Data(device_touch),
                    Data(assets),
                    AuthSchema(claims),
                    Json(input),
                )
                .await
            {
                Ok(CreateMatchResponse::Match(Json(m))) => {
                    tool_result(m.to_json().unwrap_or(Value::Null).to_string(), false)
                }
                Ok(CreateMatchResponse::ValidationError(PlainText(msg))) => tool_result(msg, true),
                Err(e) => tool_result(e.to_string(), true),
            }
        }
        "get_match" => {
            let Some(match_id) = args["match_id"].as_str() else {
                return tool_result("match_id is required".into(), true);
            };
            match Api
                .get_match(
                    Data(dao),
                    Data(device_touch),
                    Data(assets),
                    AuthSchema(claims),
                    poem_openapi::param::Path(match_id.to_string()),
                )
                .await
            {
                Ok(GetMatchResponse::Match(Json(m))) => {
                    tool_result(m.to_json().unwrap_or(Value::Null).to_string(), false)
                }
                Ok(GetMatchResponse::NotFound(Json(e))) => tool_result(e.message, true),
                Err(e) => tool_result(e.to_string(), true),
            }
        }
        other => tool_result(format!("unknown tool: {other}"), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schema_embeds_the_api_schemas() {
        let spec = r##"{"components":{"schemas":{"CreateMatchInput":{"type":"object"}}}}"##;
        let tools = McpTools::new(spec).0;
        assert_eq!(tools[0]["name"], "create_match");
        assert_eq!(
            tools[0]["inputSchema"]["components"]["schemas"]["CreateMatchInput"]["type"],
            "object"
        );
        assert_eq!(tools[1]["name"], "get_match");
    }

    #[test]
    fn origin_uses_forwarded_proto_and_host() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "api.example.com".parse().unwrap());
        h.insert("x-forwarded-proto", "https".parse().unwrap());
        assert_eq!(origin(&h), "https://api.example.com");
    }
}
