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
use poem_openapi::types::{ParseFromJSON, ParseFromParameter, ToJSON};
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
use crate::access::require_uid_scoped;
use crate::api::live::{
    GetMatchScoreResponse, ListLiveEventsResponse, get_match_score, list_live_events,
};
use crate::api::matches::{
    CreateMatchResponse, GetMatchResponse, ListMatchesResponse, MatchSearch, UpdateMatchResponse,
    create_match, get_match, search_matches, update_match,
};
use crate::api::users::{
    GetUserProfileResponse, SearchUsersResponse, get_user_profile, search_users,
};
use crate::assets::Assets;
use crate::auth::{JwtClaims, JwtVerifier};
use crate::models::{CreateMatchInput, MatchStatus, MatchType, SortOrder, UpdateMatchInput};
use crate::team_stats::StatsStore;
use crate::user_stats::{UserSummaryResponse, user_summary};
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

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SearchMatchesArgs {
    /// Free text over the match name and its players.
    q: Option<String>,
    /// Only matches this player took part in (a user id from `search_players`).
    participant: Option<String>,
    /// Only matches involving these teams (a side's team id).
    team_ids: Option<Vec<String>>,
    /// Only these sports: football, cricket, netball, tennis, padel, badminton,
    /// squash, table_tennis, or others the API lists in `match_type`.
    match_types: Option<Vec<String>>,
    /// scheduled, in_progress, completed or cancelled.
    status: Option<String>,
    /// Only matches in this tournament.
    tournament_id: Option<String>,
    /// Only matches starting at or after this time (RFC 3339, UTC).
    from: Option<String>,
    /// Only matches starting at or before this time (RFC 3339, UTC).
    to: Option<String>,
    /// `desc` (newest first, the default) or `asc` (soonest first).
    sort: Option<String>,
    /// `next_cursor` from the previous page.
    cursor: Option<String>,
    /// Page size, up to 50 (default 20).
    limit: Option<u32>,
}

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ListMatchEventsArgs {
    /// The match id.
    match_id: String,
    /// `next_cursor` from the previous page.
    cursor: Option<String>,
    /// Page size, up to 50 (default 20).
    limit: Option<u32>,
}

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SearchPlayersArgs {
    /// Part of the player's name.
    q: String,
}

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct GetPlayerArgs {
    /// The player's user id.
    user_id: String,
}

#[derive(Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct PlayerSummaryArgs {
    /// The player's user id.
    user_id: String,
    /// One sport (as in `search_matches`' `match_types`); omit for all sports together.
    sport: Option<String>,
    /// Only count matches starting at or after this time (RFC 3339, UTC).
    from: Option<String>,
    /// Only count matches starting at or before this time (RFC 3339, UTC).
    to: Option<String>,
}

/// An enum argument as the API names it (`in_progress`, `table_tennis`).
fn parse_enum<T: ParseFromParameter>(field: &str, value: &str) -> Result<T, String> {
    T::parse_from_parameter(value).map_err(|_| format!("invalid {field}: `{value}`"))
}

fn parse_time(field: &str, value: &str) -> Result<chrono::DateTime<chrono::Utc>, String> {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|t| t.with_timezone(&chrono::Utc))
        .map_err(|_| format!("invalid {field}: `{value}` is not an RFC 3339 time"))
}

impl SearchMatchesArgs {
    fn into_search(self) -> Result<MatchSearch, String> {
        Ok(MatchSearch {
            query: self.q,
            participant: self.participant,
            team_ids: self.team_ids.unwrap_or_default(),
            match_types: self
                .match_types
                .unwrap_or_default()
                .iter()
                .map(|v| parse_enum::<MatchType>("match_types", v))
                .collect::<Result<_, _>>()?,
            status: self
                .status
                .as_deref()
                .map(|v| parse_enum::<MatchStatus>("status", v))
                .transpose()?,
            tournament_id: self.tournament_id,
            from: self
                .from
                .as_deref()
                .map(|v| parse_time("from", v))
                .transpose()?,
            to: self
                .to
                .as_deref()
                .map(|v| parse_time("to", v))
                .transpose()?,
            sort: self
                .sort
                .as_deref()
                .map(|v| parse_enum::<SortOrder>("sort", v))
                .transpose()?,
            cursor: self.cursor,
            limit: self.limit,
            ..Default::default()
        })
    }
}

/// The tools and what they need to run. The service factory builds one per
/// request, so everything here is cheap to clone.
#[derive(Clone)]
struct AgonMcp {
    dao: dao::Dao,
    device_touch: DeviceTouchCache,
    assets: Assets,
    stats: StatsStore,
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
        let update_match_schema = json!({
            "type": "object",
            "properties": {
                "match_id": { "type": "string", "description": "The match to edit." },
                "changes": {
                    "$ref": "#/components/schemas/UpdateMatchInput",
                    "description": "Only the fields to change; omitted fields are left alone.",
                },
            },
            "required": ["match_id", "changes"],
            "components": { "schemas": spec["components"]["schemas"].clone() },
        });
        let Value::Object(update_match_schema) = update_match_schema else {
            unreachable!("json! built an object")
        };
        vec![
            Tool::new(
                "create_match",
                "Create a match for the authorized user. Times are UTC (RFC 3339). The user is the creator; set creator_side_client_id to also play in it. A user cannot invite themselves.",
                create_match_schema,
            ),
            Tool::new(
                "update_match",
                "Edit a match you organise: name, description, time, location, status (e.g. cancel), roster, sides' names and colours, and score. Send only the fields to change inside `changes`.",
                update_match_schema,
            ),
            Tool::new(
                "get_match",
                "Get a match by id: its sides, players, confirmed score, format and social counts.",
                schema_for_type::<GetMatchArgs>(),
            ),
            Tool::new(
                "search_matches",
                "Search matches by text, player, team, sport, status, tournament and date range. Returns a page of summaries (sides, score, outcome); use get_match for the full details.",
                schema_for_type::<SearchMatchesArgs>(),
            ),
            Tool::new(
                "get_match_score",
                "A match's current score: goals and scorers, sets, or the cricket scorecard, depending on the sport.",
                schema_for_type::<GetMatchArgs>(),
            ),
            Tool::new(
                "list_match_events",
                "A match's live event log (goals, wickets, deliveries and so on), oldest first, paginated.",
                schema_for_type::<ListMatchEventsArgs>(),
            ),
            Tool::new(
                "search_players",
                "Find players by name. Returns their profiles, including the user id the other player tools take.",
                schema_for_type::<SearchPlayersArgs>(),
            ),
            Tool::new(
                "get_player",
                "A player's profile by user id.",
                schema_for_type::<GetPlayerArgs>(),
            ),
            Tool::new(
                "get_player_summary",
                "A player's stats: win/draw/loss records by kind of match and by sport, recent form, streak, sport-specific counters and bests (with `sport`), and their next match.",
                schema_for_type::<PlayerSummaryArgs>(),
            ),
        ]
    }
}

impl AgonMcp {
    /// The caller's user id, if the credential may read matches.
    async fn matches_reader(&self, claims: &JwtClaims) -> poem::Result<String> {
        require_uid_scoped(&self.dao, &self.device_touch, claims, Scope::MatchesRead).await
    }

    /// The caller's user id, if the credential may read players.
    async fn users_reader(&self, claims: &JwtClaims) -> poem::Result<String> {
        require_uid_scoped(&self.dao, &self.device_touch, claims, Scope::UsersRead).await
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
            "update_match" => {
                let Some(match_id) = args.get("match_id").and_then(Value::as_str) else {
                    return Ok(tool_error("invalid arguments: match_id is required"));
                };
                let match_id = match_id.to_string();
                let changes = match UpdateMatchInput::parse_from_json(args.get("changes").cloned())
                {
                    Ok(c) => c,
                    Err(e) => {
                        return Ok(tool_error(format!(
                            "invalid arguments: {}",
                            e.into_message()
                        )));
                    }
                };
                Ok(
                    match update_match(
                        &self.dao,
                        &self.assets,
                        &self.device_touch,
                        claims,
                        match_id,
                        changes,
                    )
                    .await
                    {
                        Ok(UpdateMatchResponse::Match(Json(m))) => {
                            tool_ok(m.to_json().unwrap_or(Value::Null))
                        }
                        Ok(
                            UpdateMatchResponse::ValidationError(PlainText(msg))
                            | UpdateMatchResponse::Forbidden(PlainText(msg))
                            | UpdateMatchResponse::NotFound(PlainText(msg))
                            | UpdateMatchResponse::Conflict(PlainText(msg)),
                        ) => tool_error(msg),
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
            "search_matches" => {
                let search = match serde_json::from_value::<SearchMatchesArgs>(args)
                    .map_err(|e| format!("invalid arguments: {e}"))
                    .and_then(SearchMatchesArgs::into_search)
                {
                    Ok(s) => s,
                    Err(e) => return Ok(tool_error(e)),
                };
                Ok(match self.matches_reader(&claims).await {
                    Ok(uid) => {
                        match search_matches(&self.dao, &self.stats, &self.assets, uid, search)
                            .await
                        {
                            Ok(ListMatchesResponse::Matches(Json(page))) => {
                                tool_ok(page.to_json().unwrap_or(Value::Null))
                            }
                            Ok(ListMatchesResponse::ValidationError(Json(e))) => {
                                tool_error(e.message)
                            }
                            Err(e) => tool_error(e.to_string()),
                        }
                    }
                    Err(e) => tool_error(e.to_string()),
                })
            }
            "get_match_score" => {
                let args: GetMatchArgs = match serde_json::from_value(args) {
                    Ok(a) => a,
                    Err(e) => return Ok(tool_error(format!("invalid arguments: {e}"))),
                };
                if let Err(e) = self.matches_reader(&claims).await {
                    return Ok(tool_error(e.to_string()));
                }
                Ok(match get_match_score(&self.dao, args.match_id).await {
                    Ok(GetMatchScoreResponse::Score(Json(s), _)) => {
                        tool_ok(s.to_json().unwrap_or(Value::Null))
                    }
                    Ok(GetMatchScoreResponse::NotFound(Json(e))) => tool_error(e.message),
                    Err(e) => tool_error(e.to_string()),
                })
            }
            "list_match_events" => {
                let args: ListMatchEventsArgs = match serde_json::from_value(args) {
                    Ok(a) => a,
                    Err(e) => return Ok(tool_error(format!("invalid arguments: {e}"))),
                };
                if let Err(e) = self.matches_reader(&claims).await {
                    return Ok(tool_error(e.to_string()));
                }
                Ok(
                    match list_live_events(&self.dao, args.match_id, args.cursor, args.limit).await
                    {
                        Ok(ListLiveEventsResponse::Events(Json(p))) => {
                            tool_ok(p.to_json().unwrap_or(Value::Null))
                        }
                        Ok(ListLiveEventsResponse::NotFound(Json(e))) => tool_error(e.message),
                        Err(e) => tool_error(e.to_string()),
                    },
                )
            }
            "search_players" => {
                let args: SearchPlayersArgs = match serde_json::from_value(args) {
                    Ok(a) => a,
                    Err(e) => return Ok(tool_error(format!("invalid arguments: {e}"))),
                };
                let uid = match self.users_reader(&claims).await {
                    Ok(uid) => uid,
                    Err(e) => return Ok(tool_error(e.to_string())),
                };
                Ok(
                    match search_users(&self.dao, &self.stats, &uid, args.q).await {
                        Ok(SearchUsersResponse::Users(Json(u))) => {
                            tool_ok(u.to_json().unwrap_or(Value::Null))
                        }
                        Ok(SearchUsersResponse::ValidationError(PlainText(m))) => tool_error(m),
                        Err(e) => tool_error(e.to_string()),
                    },
                )
            }
            "get_player" => {
                let args: GetPlayerArgs = match serde_json::from_value(args) {
                    Ok(a) => a,
                    Err(e) => return Ok(tool_error(format!("invalid arguments: {e}"))),
                };
                let uid = match self.users_reader(&claims).await {
                    Ok(uid) => uid,
                    Err(e) => return Ok(tool_error(e.to_string())),
                };
                Ok(
                    match get_user_profile(&self.dao, &uid, args.user_id).await {
                        Ok(GetUserProfileResponse::User(Json(u))) => {
                            tool_ok(u.to_json().unwrap_or(Value::Null))
                        }
                        Ok(GetUserProfileResponse::NotFound(PlainText(m))) => tool_error(m),
                        Err(e) => tool_error(e.to_string()),
                    },
                )
            }
            "get_player_summary" => {
                let args: PlayerSummaryArgs = match serde_json::from_value(args) {
                    Ok(a) => a,
                    Err(e) => return Ok(tool_error(format!("invalid arguments: {e}"))),
                };
                let parsed = (|| {
                    Ok::<_, String>((
                        args.sport
                            .as_deref()
                            .map(|v| parse_enum::<MatchType>("sport", v))
                            .transpose()?,
                        args.from
                            .as_deref()
                            .map(|v| parse_time("from", v))
                            .transpose()?,
                        args.to
                            .as_deref()
                            .map(|v| parse_time("to", v))
                            .transpose()?,
                    ))
                })();
                let (sport, from, to) = match parsed {
                    Ok(p) => p,
                    Err(e) => return Ok(tool_error(e)),
                };
                if let Err(e) = self.users_reader(&claims).await {
                    return Ok(tool_error(e.to_string()));
                }
                Ok(
                    match user_summary(&self.dao, &self.stats, args.user_id, sport, from, to).await
                    {
                        Ok(UserSummaryResponse::Summary(Json(s))) => {
                            tool_ok(s.to_json().unwrap_or(Value::Null))
                        }
                        Ok(UserSummaryResponse::NotFound(PlainText(m))) => tool_error(m),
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
        stats: StatsStore,
        openapi_spec: &str,
    ) -> Self {
        let server = AgonMcp {
            dao,
            device_touch,
            assets,
            stats,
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
        let schema = |name: &str| &tools.iter().find(|t| t.name == name).unwrap().input_schema;
        assert_eq!(
            schema("create_match")["components"]["schemas"]["CreateMatchInput"]["type"],
            "object"
        );
        assert!(schema("get_match")["properties"]["match_id"].is_object());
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
            StatsStore(
                agon_services_core::opensearch::OpenSearchClient::new(
                    "http://localhost:9200",
                    None,
                    "",
                )
                .unwrap(),
            ),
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
        assert_eq!(
            names,
            [
                "create_match",
                "update_match",
                "get_match",
                "search_matches",
                "get_match_score",
                "list_match_events",
                "search_players",
                "get_player",
                "get_player_summary",
            ]
        );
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
