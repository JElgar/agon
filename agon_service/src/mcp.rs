//! A remote MCP server (streamable HTTP transport) exposing match creation
//! and lookup as tools.
//!
//! The protocol itself (initialization, version negotiation, JSON-RPC
//! framing, error shapes) is `rmcp`'s. This module supplies the tools and the
//! OAuth resource-server behaviour around it: clients find the authorization
//! server through `/.well-known/oauth-protected-resource`, get a token from it
//! (see `docs/api-access.md`), and send that token to `POST /mcp`. Each tool
//! call runs the same handler as the REST endpoint with the caller's own
//! claims, so scope checks, validation and visibility rules are identical to
//! calling the API directly.
//!
//! Stateless: no sessions and no server-initiated messages, so `GET /mcp`
//! answers 405.

use std::sync::Arc;

use http_body_util::BodyExt;
use poem::http::{HeaderMap, StatusCode, header};
use poem::web::Json as PoemJson;
use poem::{Endpoint, IntoResponse, Request, Response, handler};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::types::{ParseFromJSON, ToJSON};
use rmcp::handler::server::common::schema_for_type;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::access::DeviceTouchCache;
use crate::api::matches::{CreateMatchResponse, GetMatchResponse, create_match, get_match};
use crate::assets::Assets;
use crate::auth::{JwtClaims, JwtVerifier};
use crate::models::CreateMatchInput;
use agon_core::scope::Scope;
use agon_services_core::dao;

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

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct GetMatchArgs {
    /// The match id.
    match_id: String,
}

/// The tools and what they need to run. The service factory builds one per
/// request, so everything here is cheap to clone.
#[derive(Clone)]
struct AgonMcp {
    dao: dao::Dao,
    device_touch: DeviceTouchCache,
    assets: Assets,
    tools: Arc<Vec<Tool>>,
}

impl AgonMcp {
    /// Tool definitions. `create_match`'s input schema is taken from the
    /// generated OpenAPI document so it is the API's own and can't drift from
    /// it.
    fn tools(openapi_spec: &str) -> Vec<Tool> {
        let spec: Value = serde_json::from_str(openapi_spec).unwrap_or(Value::Null);
        let create_match_schema = json!({
            "$ref": "#/components/schemas/CreateMatchInput",
            "components": { "schemas": spec["components"]["schemas"].clone() },
        });
        let Value::Object(create_match_schema) = create_match_schema else {
            unreachable!("json! built an object")
        };
        vec![
            Tool::new(
                "create_match",
                "Create a match for the authorized user. Times are UTC (RFC 3339). The user is the creator; set creator_side_client_id to also play in it. A user cannot invite themselves.",
                create_match_schema,
            ),
            Tool::new(
                "get_match",
                "Get a match by id.",
                schema_for_type::<GetMatchArgs>(),
            ),
        ]
    }
}

fn tool_error(text: impl Into<String>) -> CallToolResponse {
    CallToolResult::error(vec![ContentBlock::text(text)]).into()
}

fn tool_ok(value: Value) -> CallToolResponse {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())]).into()
}

impl ServerHandler for AgonMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.to_vec()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        // The HTTP handler verified the bearer token and left the claims on the
        // request.
        let claims = context
            .extensions
            .get::<poem::http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<JwtClaims>())
            .cloned()
            .ok_or_else(|| ErrorData::internal_error("missing caller claims", None))?;
        let args = Value::Object(request.arguments.unwrap_or_default());

        match request.name.as_ref() {
            "create_match" => {
                let input = match CreateMatchInput::parse_from_json(Some(args)) {
                    Ok(i) => i,
                    Err(e) => {
                        return Ok(tool_error(format!(
                            "invalid arguments: {}",
                            e.into_message()
                        )));
                    }
                };
                Ok(
                    match create_match(&self.dao, &self.device_touch, &self.assets, claims, input)
                        .await
                    {
                        Ok(CreateMatchResponse::Match(Json(m))) => {
                            tool_ok(m.to_json().unwrap_or(Value::Null))
                        }
                        Ok(CreateMatchResponse::ValidationError(PlainText(msg))) => tool_error(msg),
                        Err(e) => tool_error(e.to_string()),
                    },
                )
            }
            "get_match" => {
                let args: GetMatchArgs = match serde_json::from_value(args) {
                    Ok(a) => a,
                    Err(e) => return Ok(tool_error(format!("invalid arguments: {e}"))),
                };
                Ok(
                    match get_match(
                        &self.dao,
                        &self.device_touch,
                        &self.assets,
                        claims,
                        args.match_id,
                    )
                    .await
                    {
                        Ok(GetMatchResponse::Match(Json(m))) => {
                            tool_ok(m.to_json().unwrap_or(Value::Null))
                        }
                        Ok(GetMatchResponse::NotFound(Json(e))) => tool_error(e.message),
                        Err(e) => tool_error(e.to_string()),
                    },
                )
            }
            other => Err(ErrorData::invalid_params(
                format!("unknown tool: {other}"),
                None,
            )),
        }
    }
}

/// The `/mcp` endpoint's protocol service, built once at startup.
#[derive(Clone)]
pub struct McpService(Arc<StreamableHttpService<AgonMcp, NeverSessionManager>>);

impl McpService {
    pub(crate) fn new(
        dao: dao::Dao,
        device_touch: DeviceTouchCache,
        assets: Assets,
        openapi_spec: &str,
    ) -> Self {
        let server = AgonMcp {
            dao,
            device_touch,
            assets,
            tools: Arc::new(AgonMcp::tools(openapi_spec)),
        };
        // Stateless, answering with plain JSON. Requests arrive through the
        // deployment's own host routing, so rmcp's loopback-only Host check
        // (meant for local servers) is off.
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .disable_allowed_hosts();
        Self(Arc::new(StreamableHttpService::new(
            move || Ok(server.clone()),
            Arc::new(NeverSessionManager::default()),
            config,
        )))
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
    let scopes = [Scope::MatchesRead, Scope::MatchesWrite].map(Scope::as_str);
    let body = json!({
        "resource": format!("{origin}/mcp"),
        "authorization_servers": oauth_issuer().into_iter().collect::<Vec<_>>(),
        "scopes_supported": scopes,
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

/// `/.well-known/oauth-authorization-server` and `/.well-known/openid-configuration`
/// on the API host (with or without the `/mcp` suffix). Clients that look for
/// the authorization server's metadata next to the MCP server rather than
/// through the protected resource metadata are sent to the authorization
/// server's own document.
#[handler]
pub fn authorization_server_metadata(req: &Request) -> Response {
    let Some(issuer) = oauth_issuer() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let document = if req.uri().path().contains("openid-configuration") {
        "openid-configuration"
    } else {
        "oauth-authorization-server"
    };
    Response::builder()
        .status(StatusCode::TEMPORARY_REDIRECT)
        .header(header::LOCATION, format!("{issuer}/.well-known/{document}"))
        .finish()
}

/// `POST /oauth/register` on the authorization server's host: dynamic client
/// registration with confidential-client requests turned into public ones.
///
/// Some MCP clients (Claude) ask for `client_secret_post` when they register.
/// Authorizer only registers public clients dynamically, so it refuses those.
/// A server may answer with different metadata than was requested (RFC 7591
/// section 3.2.1), so this asks for `none` instead and relays Authorizer's
/// answer, which names the method actually registered. The client then uses
/// PKCE without a secret. Everything else is passed through untouched.
#[handler]
pub async fn register_client(req: &Request, body: poem::Body) -> Response {
    let Ok(upstream) = std::env::var("AGON_AUTHORIZER_INTERNAL_URL") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(mut metadata) = body.into_json::<Value>().await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if let Some(method) = metadata
        .get("token_endpoint_auth_method")
        .and_then(Value::as_str)
        && method.starts_with("client_secret")
    {
        metadata["token_endpoint_auth_method"] = json!("none");
    }

    let mut forward = reqwest::Client::new()
        .post(format!("{}/oauth/register", upstream.trim_end_matches('/')))
        .json(&metadata);
    // Authorizer rate-limits and logs by client address.
    for name in ["x-forwarded-for", "x-forwarded-proto", "x-real-ip"] {
        if let Some(value) = req.headers().get(name) {
            forward = forward.header(name, value.as_bytes());
        }
    }
    let Ok(answer) = forward.send().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let status = StatusCode::from_u16(answer.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let Ok(bytes) = answer.bytes().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(bytes)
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

/// `POST /mcp`: verifies the bearer token, then hands the request to rmcp with
/// the caller's claims attached.
pub struct McpEndpoint {
    service: McpService,
    verifier: JwtVerifier,
}

impl McpEndpoint {
    pub fn new(service: McpService, verifier: JwtVerifier) -> Self {
        Self { service, verifier }
    }
}

impl Endpoint for McpEndpoint {
    type Output = Response;

    async fn call(&self, mut req: Request) -> poem::Result<Response> {
        let Some(token) = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer "))
        else {
            return Ok(unauthorized(&req));
        };
        let Ok(claims) = self.verifier.verify(token).await else {
            return Ok(unauthorized(&req));
        };
        req.extensions_mut().insert(claims);
        // Authentication comes first for every method, so a client probing
        // with GET still learns where to sign in. There is no server-initiated
        // stream: signed-in GETs are refused.
        if req.method() != poem::http::Method::POST {
            return Ok(Response::builder()
                .status(StatusCode::METHOD_NOT_ALLOWED)
                .header(header::ALLOW, "POST")
                .finish());
        }

        // Stateless JSON replies are small, so the body is read whole.
        let (parts, body) = self.service.0.handle(req.into()).await.into_parts();
        let body = body
            .collect()
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        let mut response = Response::from((parts.status, body));
        *response.headers_mut() = parts.headers;
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poem::Endpoint;

    #[test]
    fn create_match_schema_embeds_the_api_schemas() {
        let spec = r##"{"components":{"schemas":{"CreateMatchInput":{"type":"object"}}}}"##;
        let tools = AgonMcp::tools(spec);
        assert_eq!(tools[0].name, "create_match");
        assert_eq!(
            tools[0].input_schema["components"]["schemas"]["CreateMatchInput"]["type"],
            "object"
        );
        assert_eq!(tools[1].name, "get_match");
        assert!(tools[1].input_schema["properties"]["match_id"].is_object());
    }

    #[test]
    fn origin_uses_forwarded_proto_and_host() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "api.example.com".parse().unwrap());
        h.insert("x-forwarded-proto", "https".parse().unwrap());
        assert_eq!(origin(&h), "https://api.example.com");
    }

    async fn endpoint() -> McpEndpoint {
        let spec = r##"{"components":{"schemas":{"CreateMatchInput":{"type":"object"}}}}"##;
        let service = McpService::new(
            dao::Dao::from_env("agon-test").await,
            DeviceTouchCache::new(),
            Assets::from_env().await,
            spec,
        );
        McpEndpoint::new(service, crate::auth::tests::static_verifier())
    }

    async fn rpc(
        ep: &McpEndpoint,
        token: Option<String>,
        body: Value,
    ) -> (StatusCode, Option<String>, Value) {
        let mut req = Request::builder()
            .method(poem::http::Method::POST)
            .uri(poem::http::Uri::from_static("http://api.example.com/mcp"))
            .header(header::HOST, "api.example.com")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let resp = ep.call(req.body(body.to_string())).await.unwrap();
        let status = resp.status();
        let challenge = resp
            .headers()
            .get(header::WWW_AUTHENTICATE)
            .map(|h| h.to_str().unwrap().to_string());
        let bytes = resp.into_body().into_bytes().await.unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, challenge, json)
    }

    #[tokio::test]
    async fn a_request_without_a_valid_token_gets_the_resource_metadata_challenge() {
        let ep = endpoint().await;
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        for token in [None, Some("not-a-jwt".to_string())] {
            let (status, challenge, _) = rpc(&ep, token, body.clone()).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            assert_eq!(
                challenge.as_deref(),
                Some(
                    "Bearer resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\""
                )
            );
        }
    }

    #[tokio::test]
    async fn initialize_and_tools_list_work_with_a_token() {
        let ep = endpoint().await;
        let token = crate::auth::tests::valid_token();

        let init = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1"},
            },
        });
        let (status, _, body) = rpc(&ep, Some(token.clone()), init).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body["result"]["capabilities"]["tools"].is_object(),
            "{body}"
        );

        let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
        let (status, _, body) = rpc(&ep, Some(token), list).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let names: Vec<_> = body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["create_match", "get_match"]);
    }

    #[tokio::test]
    async fn a_client_token_without_the_matches_scopes_cannot_call_the_tools() {
        use crate::auth::tests::{client_claims, sign_with};
        let ep = endpoint().await;
        let token = sign_with(
            &client_claims(Some(vec!["openid".into()])),
            Some("agon-test"),
            jsonwebtoken::Algorithm::ES256,
        );
        let call = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "get_match", "arguments": { "match_id": "m1" } },
        });
        let (status, _, body) = rpc(&ep, Some(token), call).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["result"]["isError"], true, "{body}");
        assert!(
            body["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("cannot call this endpoint"),
            "{body}"
        );
    }
}
