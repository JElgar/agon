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

Supabase stamps tokens issued to a client with a `client_id` claim. The API
treats any such token as scoped to `SCOPE_MATCHES_API` (`JwtClaims::scope`),
so it is accepted only by:

- `POST /matches`: the approving user is the creator.
- `GET /matches/{match_id}`: visibility rules are the same as for the user.

Every other endpoint rejects it with 403, the same default-closed rule as a
paired device's token. Supabase's OAuth server only offers the OIDC scopes
(`openid`, `email`, `profile`, `phone`), so this restriction is fixed by the
API and not negotiated per client.

## Supabase setup (once per environment)

In the Supabase dashboard, under Authentication, OAuth Server:

- Enable the OAuth server.
- Set the authorization path to `/oauth/consent` on the Agon UI origin.
- Enable dynamic client registration if MCP clients should register
  themselves. The consent screen is what gates each registered client.

## Remote MCP server

`agon_service` also serves an MCP server (streamable HTTP, stateless) at
`POST /mcp`, with tools `create_match` and `get_match`. It is an OAuth
resource server: an unauthenticated request gets a 401 whose
`WWW-Authenticate` header points at
`/.well-known/oauth-protected-resource`, which names the Supabase
authorization server (`AGON_OAUTH_ISSUER`, or derived from
`SUPABASE_JWKS_URL`). Each tool runs the REST handler with the caller's own
token, so scope and visibility rules are the same as calling the API.

The `create_match` input schema is generated from the OpenAPI document.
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
tokens keep working; the app has not moved over.

- `AUTHORIZER_JWKS_URL` is verified alongside `SUPABASE_JWKS_URL`. An unknown
  `kid` refreshes both, and one being down does not reject the other's tokens.
- Web: Authorizer's own client, `agon-web` (`--client-id`). It is in
  `AGON_FIRST_PARTY_CLIENT_IDS`, so its tokens are normal logins, with `aud`
  `agon-web`.
- MCP and other third-party clients: they register themselves through dynamic
  client registration (`--enable-dynamic-client-registration`), and Authorizer
  shows its own consent screen for them. Their `client_id` is not first party,
  so the matches-only scope applies. The MCP resource URL is in
  `AGON_JWT_AUDIENCE` for clients that request it as `resource`, and
  `AGON_OAUTH_ISSUER` points the protected-resource metadata at Authorizer.
- Watch: not an Authorizer client. Paired devices keep using Agon's own device
  tokens (`AGON_DEVICE_JWKS`).
