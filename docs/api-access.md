# Third-party API access (OAuth)

Third-party apps and MCP clients call the Agon API with an OAuth 2.1 access
token issued by Supabase Auth's OAuth server, on behalf of the user who
approved the app. There is no separate Agon token format: the token is a
normal Supabase JWT, so `JwtVerifier` verifies it against the same JWKS as a
login, and `require_uid` maps its `sub` to the user's internal id.

## Flow

1. The client discovers the server at
   `https://<project-ref>.supabase.co/.well-known/oauth-authorization-server/auth/v1`
   and registers itself (dynamic client registration) or uses a client created
   in the Supabase dashboard.
2. It sends the user to the authorization endpoint with PKCE. Supabase
   redirects to `<agon_ui>/oauth/consent?authorization_id=...`
   (`OAuthConsentPage`), where the user approves or denies.
3. The client exchanges the code for an access and refresh token and sends
   `Authorization: Bearer <access token>` to the API.

## What a client token can do

A token issued to a third-party client (a `client_id` that isn't one of
Agon's own, see `AGON_FIRST_PARTY_CLIENT_IDS`) holds only the Agon scopes the
user approved for it, taken from the token's `scope` claim (a list of strings).
The scopes are Agon's own, defined once in `agon_core::scope` (`Scope` and its `ScopeInfo` wording, which the consent page reads through wasm); the client asks
for them in the authorization request, the user approves them on the consent
screen, and each endpoint declares which one it needs:

| Scope | Endpoint |
| --- | --- |
| `matches:write` | `POST /matches` (the approving user is the creator) and `PATCH /matches/{match_id}` on matches the user administers, with the same rules as for the user. |
| `matches:read` | `GET /matches/{match_id}`: visibility rules are the same as for the user. Also the MCP match tools below (search, score, live events). |
| `users:read` | Player search, profiles and stats (MCP `search_players`, `get_player`, `get_player_summary`). |
| `live_scoring` | The live-scoring endpoints, and finishing a match (nothing else about it can be edited). Also held by a paired device's token. |

Scopes Agon doesn't define (`openid`, `email`, ...) grant nothing, so a client
approved for none of Agon's can call nothing. Every other endpoint rejects a
client token with 403, the same default-closed rule as a paired device's
token, which holds `live_scoring` and `matches:read` (its match picker reads a match). A device token minted before `matches:read` was added holds `live_scoring` alone and is treated as also holding `matches:read`, so watches don't need to re-pair.

## Supabase setup (once per environment)

In the Supabase dashboard, under Authentication, OAuth Server:

- Enable the OAuth server.
- Set the authorization path to `/oauth/consent` on the Agon UI origin.
- Enable dynamic client registration if MCP clients should register
  themselves. The consent screen is what gates each registered client.

## Remote MCP server

In the cluster, `/mcp` and `/.well-known/oauth-protected-resource` are routed to the API at the host root (`agon-mcp-ingress`), while the REST API sits under `/api`.

`agon_service` also serves an MCP server at `POST /mcp`, built on the official
Rust SDK (`rmcp`), which handles the protocol: initialization, version
negotiation and JSON-RPC framing. It uses the streamable HTTP transport,
stateless, answering with plain JSON. The tools are `create_match`, `update_match`, `get_match`, `search_matches`, `get_match_score`, `list_match_events` (`matches:read`/`matches:write`), and `search_players`, `get_player`, `get_player_summary` (`users:read`). It is an OAuth
resource server: an unauthenticated request gets a 401 whose
`WWW-Authenticate` header points at
`/.well-known/oauth-protected-resource`, which names the authorization server and the Agon
scopes (`scopes_supported`); the issuer is `AGON_OAUTH_ISSUER`, or derived from
`SUPABASE_JWKS_URL`. Each tool runs the REST handler with the caller's own
token, so scope and visibility rules are the same as calling the API.

The `create_match` input schema is generated from the OpenAPI document; the other tools' come from their argument types. Each read tool calls the same function as the matching REST endpoint (`GET /matches`, `/matches/{id}/score`, `/matches/{id}/live/events`, `/users/search`, `/users/{id}`, `/users/{id}/summary`).

## Verifier settings

- `AGON_JWT_AUDIENCE`: accepted `aud` values, comma-separated (default
  `authenticated`). Add the MCP resource URL if the authorization server sets
  `aud` to the requested resource.
- `AGON_FIRST_PARTY_CLIENT_IDS`: comma-separated `client_id` values of Agon's
  own apps, for an authorization server that stamps `client_id` on every token.
  A token with any other `client_id` is treated as a third-party client's.

## Authorizer (staging)

Staging also trusts tokens from [Authorizer](https://github.com/authorizerdev/authorizer)
at `https://auth.staging.get-agon.com`, deployed in `agon_infra`. Supabase
tokens keep working. The web app signs in through Authorizer once
`pulumi config set authorizerLogin true` is applied on the stack, which sets
`VITE_AUTHORIZER_URL` on the UI (`agon_ui/src/lib/auth`); without it the UI
uses Supabase. Import the users first (the script below).

- `AUTHORIZER_JWKS_URL` is verified alongside `SUPABASE_JWKS_URL`. An unknown
  `kid` refreshes both, and one being down does not reject the other's tokens.
- Web: Authorizer's own client, `agon-web` (`--client-id`). It is in
  `AGON_FIRST_PARTY_CLIENT_IDS`, so its tokens are normal logins, with `aud`
  `agon-web`.
- MCP and other third-party clients: they register themselves through dynamic
  client registration (`--enable-dynamic-client-registration`), and Authorizer
  shows its own consent screen for them. Their `client_id` is not first party,
  so only the Agon scopes the user approved apply. The MCP resource URL is in
  `AGON_JWT_AUDIENCE` for clients that request it as `resource`, and
  `AGON_OAUTH_ISSUER` points the protected-resource metadata at Authorizer.
- Watch: not an Authorizer client. Paired devices keep using Agon's own device
  tokens (`AGON_DEVICE_JWKS`).

### Moving users from Supabase

`scripts/import_supabase_users_to_authorizer.py` copies Supabase users into
Authorizer's users table with their Supabase id and password hash, so their
token `sub` stays the same and no Agon data needs rewriting. See the script's
header for the export query and how to run it.

### Google sign-in and email on Authorizer

Google is off until configured on the stack (`agon_infra/index.ts`, Authorizer
section): `authorizerGoogleClientId` and the secret
`authorizerGoogleClientSecret`, with `<authorizer url>/oauth_callback/google`
added as an authorized redirect URI on that Google OAuth client.

Email (password reset) goes through Amazon SES, sending as
`noreply@<stack domain>`. The stack creates the domain identity, its DKIM
records in Cloudflare and an SMTP user for Authorizer. SES accounts start in
the sandbox, which only delivers to verified addresses: request production
access in the AWS console before relying on it.

### Dynamic client registration

MCP clients such as Claude register themselves with `token_endpoint_auth_method`
`client_secret_post`. Authorizer only registers public clients dynamically, so
`POST /oauth/register` on Authorizer's host is routed to the API
(`authorizer-register-ingress`). It asks Authorizer for a public client (`none`)
instead and relays the answer, which names the method actually registered; the
client then uses PKCE without a secret. All other registration metadata is
passed through unchanged, and Authorizer still validates it and shows its
consent screen for the client.
