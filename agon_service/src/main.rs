//! Service startup, CLI commands and HTTP middleware wiring.

#![allow(dead_code)]
#![allow(clippy::large_enum_variant)]
#![allow(clippy::result_large_err)]
#![allow(clippy::too_many_arguments)]

mod access;
mod admin;
mod api;
mod assets;
mod auth;
mod hydrate;
mod invites;
mod joining;
mod live_score;
mod mapping;
mod match_format;
mod match_rules;
mod mcp;
mod media;
mod membership;
mod middleware;
mod mock;
mod models;
mod notification;
mod pagination;
mod permissions;
mod qr;
mod share;
mod sports;
mod team;
mod team_stats;
mod tournament_summary;
mod user_stats;
mod util;
mod youtube;

use crate::access::DeviceTouchCache;
use crate::assets::Assets;
use crate::auth::JwtClaims;
use crate::middleware::{admin_auth_middleware, log_middleware};
use agon_services_core::dao;
use clap::{Parser, Subcommand};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use poem::listener::TcpListener;
use poem::middleware::{Cors, Tracing};
use poem::{EndpointExt, Route, RouteMethod, Server, get};
use poem_openapi::OpenApiService;
use std::fs::File;
use std::io::Write;
use tracing::{error, info};

#[derive(Debug, Parser)] // requires `derive` feature
#[command(name = "git")]
#[command(about = "Agon Service CLI", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Starts the service
    #[command(arg_required_else_help = true)]
    RunServer {
        /// The url of the service
        url: String,
    },

    /// Generates service open api schema
    GenerateSchema,

    /// Generates a signed JWT for local testing. Signs ES256 with the test key
    /// in AGON_TEST_JWT_PRIVATE_KEY (kid from AGON_TEST_JWT_KID, default
    /// `agon-test`); the service must trust the matching public JWK via
    /// AGON_STATIC_JWKS.
    GenerateToken {
        /// The subject (user id) to embed in the `sub` claim
        #[arg(default_value = "test-user")]
        sub: String,
        /// The email to embed in the `email` claim (used by signup, which reads
        /// the email from the token rather than the request body).
        #[arg(long)]
        email: Option<String>,
    },
}

#[tokio::main]
async fn main() {
    // Held for the process lifetime; dropping it flushes the OTLP batch
    // exporters on shutdown. See agon_services_core::telemetry.
    let _telemetry = agon_services_core::telemetry::init("agon-service");

    let args = Cli::parse();

    // Relative, not absolute: this string is baked once into the docs page's
    // embedded spec at startup (poem-openapi's `scalar()` renders the spec to
    // a static HTML string), so it can't be a request-derived absolute URL.
    // A relative server URL is resolved by each visitor's *browser* against
    // wherever it loaded the docs page from instead, and "." (this doc's own
    // directory) lands on the right origin in every environment `/docs` is
    // reachable from:
    //   - hitting agon_service directly (e.g. local dev, localhost:7000/docs)
    //     puts `/ping` etc. one level up from `/docs`, i.e. at ".";
    //   - through the deployed ingress (agon_infra's agon-api-ingress, which
    //     strips a leading `/api` before forwarding to this service), the
    //     docs page lives at `/api/docs` and `/api/ping` is likewise one
    //     level up from it, at "." — which the ingress then maps back to
    //     this service's own `/ping`.
    // See OpenAPI 3's Server Object: server URLs may be relative to the
    // document's own serving location.
    let api_service = OpenApiService::new(api::routes(), "Agon API", "1.0").server(".");

    match args.command {
        Commands::RunServer { url: _ } => {
            info!("Starting up server");

            let ui = api_service.scalar();
            let openapi_spec = api_service.spec();

            let table = std::env::var("AGON_TABLE_NAME").unwrap_or_else(|_| "agon".to_string());
            let dao = dao::Dao::from_env(table).await;

            // Object storage: presigned S3 uploads + CloudFront serving URLs.
            let assets = Assets::from_env().await;
            let device_touch = DeviceTouchCache::new();
            // The web app's public base URL, for the share/unfurl pages below to
            // build the SPA URL a real visitor is bounced on to (see
            // `share::UiBaseUrl`). Same env var and trailing-slash trim as
            // `agon_worker`'s push-notification deep links; defaults to the
            // local Vite dev server so `make run` renders working previews
            // with no extra setup.
            let ui_base_url = share::UiBaseUrl(
                std::env::var("AGON_UI_URL")
                    .ok()
                    .map(|v| v.trim_end_matches('/').to_string())
                    .unwrap_or_else(|| "http://localhost:5173".to_string()),
            );

            // OpenSearch, for the search endpoints (matches, users, teams),
            // the team/user stats reads and the admin panel. Indexes are kept
            // in sync by the async worker; the API only queries them and
            // hydrates results from DynamoDB. Required: the service refuses
            // to start without valid OpenSearch settings.
            let stats_store = team_stats::StatsStore(
                agon_services_core::opensearch::OpenSearchClient::from_env().unwrap_or_else(|e| {
                    error!("OpenSearch is required, refusing to start: {e}");
                    std::process::exit(1);
                }),
            );

            let mcp_service = mcp::McpService::new(
                dao.clone(),
                device_touch.clone(),
                assets.clone(),
                stats_store.clone(),
                &openapi_spec,
            );

            // Temporal, for `POST`/`GET /admin/opensearch/backfill` — starts
            // and queries the `BackfillOpenSearch` workflow that
            // `agon_worker`'s Temporal worker actually runs (see
            // `admin::backfill`'s doc comment). Optional, same convention as
            // OpenSearch above: unreachable just means that
            // endpoint answers 503 rather than the whole service failing to
            // start over an admin-only feature.
            let backfill_temporal = match admin::BackfillClient::connect().await {
                Ok(client) => Some(client),
                Err(e) => {
                    error!(
                        "failed to connect to Temporal; opensearch backfill admin endpoint disabled: {e}"
                    );
                    None
                }
            };

            // Explicit origin allowlist — NOT `*`. A wildcard origin is invalid
            // combined with `allow_credentials(true)` (the CORS spec forbids it and
            // browsers reject the preflight), and mixing `*` with specific origins
            // in poem's Cors doesn't act as a catch-all anyway. Local dev is the
            // Vite server, pinned to 5173; other stacks' subdomains match the
            // get-agon.com regex. `prod` serves the UI from the bare domain
            // itself rather than a subdomain of it, so it needs its own explicit
            // entry — the regex's `.` only matches a subdomain label, not "no
            // label at all".
            let cors = Cors::new()
                .allow_origin("http://localhost:5173")
                .allow_origin("https://get-agon.com")
                .allow_origin_regex("https://*.get-agon.com")
                .allow_methods(vec!["GET", "POST", "PUT", "DELETE", "OPTIONS"])
                .allow_headers(vec!["content-type", "authorization"])
                .allow_credentials(true);

            // JWT verifier: trusts the Supabase JWKS (real users) and/or the
            // static test key (integration tests / local). Built once, shared.
            let verifier = auth::JwtVerifier::from_env();

            // Device-pairing token signer (Garmin, ...) — `None` when
            // AGON_DEVICE_JWT_PRIVATE_KEY isn't configured, in which case
            // `POST /devices/pair` reports the feature as unavailable rather
            // than failing to start. See `DeviceTokenSigner`.
            let device_signer = auth::DeviceTokenSigner::from_env();

            // "Connect YouTube" (see youtube.rs) — both `None` when
            // unconfigured, in which case those endpoints report 503
            // rather than failing to start, same convention as
            // `device_signer` above.
            let youtube_oauth = youtube::GoogleOAuthConfig::from_env();
            let youtube_token_cipher = youtube::TokenCipher::from_env();

            let app = Route::new()
                // A specific, named route always outranks a nested "/"
                // catch-all in poem's router regardless of registration
                // order (see share.rs's own routing comment), so this is
                // safe to register alongside api_service's own "/" nest.
                .at(
                    "/devices/pairing-codes/:code/qr.png",
                    get(qr::render_pairing_qr),
                )
                .at(
                    "/mcp",
                    RouteMethod::new()
                        .post(mcp::McpEndpoint::new(mcp_service.clone(), verifier.clone()))
                        .get(mcp::McpEndpoint::new(mcp_service, verifier.clone())),
                )
                .at(
                    "/oauth/register",
                    RouteMethod::new().post(mcp::register_client),
                )
                .at(
                    "/.well-known/oauth-protected-resource",
                    get(mcp::well_known),
                )
                .at(
                    "/.well-known/oauth-protected-resource/mcp",
                    get(mcp::well_known),
                )
                .at(
                    "/.well-known/oauth-authorization-server",
                    get(mcp::authorization_server_metadata),
                )
                .at(
                    "/.well-known/oauth-authorization-server/mcp",
                    get(mcp::authorization_server_metadata),
                )
                .at(
                    "/.well-known/openid-configuration",
                    get(mcp::authorization_server_metadata),
                )
                .at(
                    "/.well-known/openid-configuration/mcp",
                    get(mcp::authorization_server_metadata),
                )
                .nest("/", api_service)
                .nest("/docs", ui)
                .nest("/share", share::routes())
                .with(cors)
                .around(admin_auth_middleware)
                .data(dao)
                .data(device_touch)
                .data(stats_store)
                .data(backfill_temporal)
                .data(verifier)
                .data(device_signer)
                .data(youtube_oauth)
                .data(youtube_token_cipher)
                .data(assets)
                .data(ui_base_url)
                .around(log_middleware)
                // Outermost: opens a tracing span per request, so it covers
                // log_middleware's logging/metrics and everything downstream.
                // Without it, `agon_services_core::telemetry`'s OTLP tracer never has a
                // span to export — requests were logged and measured but no
                // trace ever left the process.
                .with(Tracing);

            Server::new(TcpListener::bind("0.0.0.0:7000"))
                .run(app)
                .await
                .expect("Failed to start server");
        }

        Commands::GenerateSchema => {
            let mut file = File::create("schema.json").expect("Cannot create schema/schmea.json");
            file.write_all(api_service.spec().as_bytes())
                .expect("Failed to write to file");
        }

        Commands::GenerateToken { sub, email } => {
            // Sign with the ES256 test private key (PEM in AGON_TEST_JWT_PRIVATE_KEY).
            // The `kid` must match the public JWK the service trusts via
            // AGON_STATIC_JWKS. This is the test/local counterpart to Supabase's
            // asymmetric signing — there is no shared-secret path.
            let private_key_pem = std::env::var("AGON_TEST_JWT_PRIVATE_KEY")
                .expect("AGON_TEST_JWT_PRIVATE_KEY not set");
            let kid =
                std::env::var("AGON_TEST_JWT_KID").unwrap_or_else(|_| "agon-test".to_string());

            let audience =
                std::env::var("AGON_JWT_AUDIENCE").unwrap_or_else(|_| "authenticated".to_string());
            let claims = JwtClaims {
                sub,
                // far-future expiry so local/dev tokens don't need refreshing.
                exp: 9_999_999_999,
                iss: None,
                aud: Some(audience),
                role: None,
                email,
                device_scope: None,
                client_id: None,
                scope: None,
            };

            let mut header = Header::new(Algorithm::ES256);
            header.kid = Some(kid);

            let token = encode(
                &header,
                &claims,
                &EncodingKey::from_ec_pem(private_key_pem.as_bytes())
                    .expect("AGON_TEST_JWT_PRIVATE_KEY is not a valid EC PEM"),
            )
            .expect("Failed to encode JWT");

            println!("{token}");
        }
    }
}
