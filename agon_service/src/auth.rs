//! Verify ES256 and RS256 tokens against configured static keys and cached Supabase keys.
//! An unknown key ID triggers one refresh to handle rotation. Verification also requires
//! a valid signature, expiry, audience and subject.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use agon_core::scope::Scope;
use jsonwebtoken::jwk::{Jwk, JwkSet};
use jsonwebtoken::{
    Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, decode_header, encode,
};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// Map the verified subject to an internal user ID. Signup trusts the token email only.
/// Paired devices carry a single `device_scope` restriction. The separate name avoids
/// collisions with OAuth scopes issued by the identity provider.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JwtClaims {
    pub sub: String,
    pub exp: usize,
    pub iss: Option<String>,
    pub aud: Option<String>,
    pub role: Option<String>,
    pub email: Option<String>,
    #[serde(default)]
    pub device_scope: Option<Vec<String>>,
    /// Set by the authorization server on a token it issued to an OAuth
    /// client acting for the user. Unless the client is one of Agon's own
    /// (`AGON_FIRST_PARTY_CLIENT_IDS`), the token is restricted to the Agon
    /// scopes the user approved (see `JwtClaims::granted_scopes`).
    #[serde(default)]
    pub client_id: Option<String>,
    /// OAuth scopes the user approved for the client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<String>>,
}

impl JwtClaims {
    /// What this credential may do, as a list of Agon scopes: `None` is a
    /// full login. A paired device holds its `device_scope`. A token issued to
    /// a third-party client holds the Agon scopes the user approved for it,
    /// from the token's `scope` claim; scopes Agon doesn't define, such as
    /// `openid`, grant nothing, so a client approved for none can call nothing.
    pub fn granted_scopes(&self) -> Option<Vec<Scope>> {
        if let Some(device) = &self.device_scope {
            let mut scopes: Vec<Scope> = device.iter().filter_map(|s| Scope::parse(s)).collect();
            // Tokens minted before a device was given `matches:read` hold
            // `live_scoring` alone; scoring a match includes reading it.
            if scopes.contains(&Scope::LiveScoring) && !scopes.contains(&Scope::MatchesRead) {
                scopes.push(Scope::MatchesRead);
            }
            return Some(scopes);
        }
        let _ = self.client_id.as_ref()?;
        Some(
            self.scope
                .iter()
                .flatten()
                .filter_map(|s| Scope::parse(s))
                .collect(),
        )
    }
}

/// Unverified subject for log correlation only. Never use it for authorization.
pub fn unverified_sub(bearer_token: &str) -> Option<String> {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    #[derive(serde::Deserialize)]
    struct Payload {
        sub: String,
    }

    let payload = bearer_token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice::<Payload>(&bytes)
        .ok()
        .map(|p| p.sub)
}

/// Clones share the remote key cache.
#[derive(Clone)]
pub struct JwtVerifier {
    inner: Arc<Inner>,
}

struct Inner {
    http: reqwest::Client,
    /// Keys of the identity providers whose tokens are trusted: Supabase Auth
    /// and/or Authorizer.
    remote: RemoteJwks,
    /// Always-trusted device and test keys.
    static_keys: Vec<Jwk>,
    /// Accepted `aud` claims; a token must carry one of them. Supabase issues
    /// `authenticated` for logged-in users.
    expected_audiences: Vec<String>,
    /// `client_id` values of Agon's own apps. A token issued to one of these
    /// is a normal login, not a third-party client's.
    first_party_client_ids: Vec<String>,
    /// Clock-skew tolerance (seconds) applied to `exp` validation.
    leeway_secs: u64,
}

/// Earliest a remote JWKS may be fetched again after the last attempt, so
/// tokens with made-up key ids can't make every request fetch from the
/// identity providers.
const JWKS_MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(10);

/// The remote identity providers' signing keys, cached per JWKS URL so a
/// provider that is down keeps the keys it was last fetched with.
struct RemoteJwks {
    urls: Vec<String>,
    keys: RwLock<HashMap<String, Vec<Jwk>>>,
    /// When the last fetch attempt started. Held across a fetch, so requests
    /// that arrive meanwhile wait for it instead of fetching again.
    last_refresh: tokio::sync::Mutex<Option<Instant>>,
    min_refresh_interval: Duration,
}

impl RemoteJwks {
    fn new(urls: Vec<String>) -> Self {
        Self::with_refresh_interval(urls, JWKS_MIN_REFRESH_INTERVAL)
    }

    fn with_refresh_interval(urls: Vec<String>, min_refresh_interval: Duration) -> Self {
        Self {
            urls,
            keys: RwLock::new(HashMap::new()),
            last_refresh: tokio::sync::Mutex::new(None),
            min_refresh_interval,
        }
    }

    fn find(&self, kid: &str) -> Option<Jwk> {
        let keys = self.keys.read().expect("jwks cache poisoned");
        keys.values().find_map(|set| find_by_kid(set, kid))
    }
}

/// Verification failure. Callers map this to a 401.
#[derive(Debug)]
pub struct AuthError(pub String);

impl JwtVerifier {
    /// Configure rotating keys with `SUPABASE_JWKS_URL` and/or `AUTHORIZER_JWKS_URL`
    /// (both are trusted when both are set), device keys with `AGON_DEVICE_JWKS`
    /// and local test keys with `AGON_STATIC_JWKS`. Without a trusted key, all tokens fail.
    /// `AGON_JWT_AUDIENCE` lists the accepted audiences, comma-separated, defaulting to
    /// `authenticated`. `AGON_FIRST_PARTY_CLIENT_IDS` lists Agon's own `client_id` values;
    /// a token with any other `client_id` is treated as a third-party client's.
    pub fn from_env() -> Self {
        let jwks_urls: Vec<String> = ["SUPABASE_JWKS_URL", "AUTHORIZER_JWKS_URL"]
            .iter()
            .filter_map(|var| std::env::var(var).ok())
            .filter(|s| !s.is_empty())
            .collect();

        let expected_audiences = csv_env("AGON_JWT_AUDIENCE")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec!["authenticated".to_string()]);
        let first_party_client_ids = csv_env("AGON_FIRST_PARTY_CLIENT_IDS").unwrap_or_default();

        let mut static_keys = load_jwk_set_env("AGON_STATIC_JWKS");
        static_keys.extend(load_jwk_set_env("AGON_DEVICE_JWKS"));

        if jwks_urls.is_empty() && static_keys.is_empty() {
            warn!(
                "no JWT trust configured (set SUPABASE_JWKS_URL, AUTHORIZER_JWKS_URL and/or AGON_STATIC_JWKS); \
                 all tokens will be rejected"
            );
        }

        Self {
            inner: Arc::new(Inner {
                http: reqwest::Client::new(),
                remote: RemoteJwks::new(jwks_urls),
                static_keys,
                expected_audiences,
                first_party_client_ids,
                leeway_secs: 60,
            }),
        }
    }

    pub async fn verify(&self, token: &str) -> Result<JwtClaims, AuthError> {
        let header =
            decode_header(token).map_err(|e| AuthError(format!("bad token header: {e}")))?;
        let kid = header
            .kid
            .ok_or_else(|| AuthError("token has no `kid`".into()))?;

        // Static keys first (cheap, in-memory), then the cached remote set.
        if let Some(jwk) = self.find_static(&kid) {
            return self.decode_with(token, &jwk, header.alg);
        }
        if let Some(jwk) = self.find_remote_cached(&kid) {
            return self.decode_with(token, &jwk, header.alg);
        }

        // Unknown kid: refetch the remote JWKS (handles key rotation) and retry.
        self.refresh_remote().await?;
        if let Some(jwk) = self.find_remote_cached(&kid) {
            return self.decode_with(token, &jwk, header.alg);
        }

        Err(AuthError(format!("no trusted key for kid `{kid}`")))
    }

    /// Decode + verify a token against one JWK, enforcing the algorithm
    /// allowlist, expiry (with leeway), and the expected audience.
    fn decode_with(&self, token: &str, jwk: &Jwk, alg: Algorithm) -> Result<JwtClaims, AuthError> {
        // Only asymmetric algorithms are accepted — reject `alg: none` and any
        // symmetric alg outright, so a token can never dictate a weaker scheme.
        if !matches!(alg, Algorithm::ES256 | Algorithm::RS256) {
            return Err(AuthError(format!("unsupported alg {alg:?}")));
        }
        let key = DecodingKey::from_jwk(jwk).map_err(|e| AuthError(format!("bad JWK: {e}")))?;

        let mut validation = Validation::new(alg);
        validation.algorithms = vec![alg];
        validation.leeway = self.inner.leeway_secs;
        // Enforce expiry and audience. `exp` and `aud` are added to the required
        // claims so a token missing either is rejected, not silently accepted.
        validation.validate_exp = true;
        validation.validate_nbf = true;
        validation.validate_aud = true;
        validation.set_audience(&self.inner.expected_audiences);
        validation.set_required_spec_claims(&["exp", "aud", "sub"]);

        let mut claims = decode::<JwtClaims>(token, &key, &validation)
            .map(|data| data.claims)
            .map_err(|e| AuthError(format!("invalid token: {e}")))?;
        claims.client_id = claims
            .client_id
            .filter(|id| !self.inner.first_party_client_ids.contains(id));
        Ok(claims)
    }

    fn find_static(&self, kid: &str) -> Option<Jwk> {
        find_by_kid(&self.inner.static_keys, kid)
    }

    fn find_remote_cached(&self, kid: &str) -> Option<Jwk> {
        self.inner.remote.find(kid)
    }

    /// Fetch every configured JWKS, replacing each provider's cached keys with
    /// what it returned. A provider that can't be fetched keeps its cached
    /// keys, and the call only fails when none of them could be fetched.
    /// Does nothing if a fetch started less than `min_refresh_interval` ago, so
    /// a caller waiting on another request's fetch finds its keys already
    /// cached.
    async fn refresh_remote(&self) -> Result<(), AuthError> {
        let remote = &self.inner.remote;
        if remote.urls.is_empty() {
            return Ok(());
        }
        let mut last_refresh = remote.last_refresh.lock().await;
        if last_refresh.is_some_and(|at| at.elapsed() < remote.min_refresh_interval) {
            return Ok(());
        }
        *last_refresh = Some(Instant::now());

        let mut fetched_any = false;
        let mut last_err = None;
        for url in &remote.urls {
            info!("refreshing remote JWKS from {url}");
            match self.fetch_jwks(url).await {
                Ok(set) => {
                    fetched_any = true;
                    remote
                        .keys
                        .write()
                        .expect("jwks cache poisoned")
                        .insert(url.clone(), set.keys);
                }
                Err(e) => {
                    warn!("JWKS refresh from {url} failed: {}", e.0);
                    last_err = Some(e);
                }
            }
        }
        match last_err {
            Some(e) if !fetched_any => Err(e),
            _ => Ok(()),
        }
    }

    async fn fetch_jwks(&self, url: &str) -> Result<JwkSet, AuthError> {
        self.inner
            .http
            .get(url)
            .send()
            .await
            .and_then(|response| response.error_for_status())
            .map_err(|e| AuthError(format!("fetch JWKS: {e}")))?
            .json()
            .await
            .map_err(|e| AuthError(format!("parse JWKS: {e}")))
    }
}

fn find_by_kid(keys: &[Jwk], kid: &str) -> Option<Jwk> {
    keys.iter()
        .find(|k| k.common.key_id.as_deref() == Some(kid))
        .cloned()
}

/// A comma-separated env var as trimmed, non-empty items; `None` if unset.
fn csv_env(var: &str) -> Option<Vec<String>> {
    std::env::var(var).ok().map(|raw| {
        raw.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    })
}

/// Ignore missing or empty key sets and log malformed ones.
fn load_jwk_set_env(var: &str) -> Vec<Jwk> {
    match std::env::var(var) {
        Ok(raw) if !raw.is_empty() => match serde_json::from_str::<JwkSet>(&raw) {
            Ok(set) => set.keys,
            Err(e) => {
                warn!("{var} is not a valid JWK Set: {e}; ignoring");
                Vec::new()
            }
        },
        _ => Vec::new(),
    }
}

/// Mint live-scoring tokens for paired devices. Every verifier needs the matching
/// public key in `AGON_DEVICE_JWKS`. Device access is restricted by `access::check_scope`.
#[derive(Clone)]
pub struct DeviceTokenSigner {
    private_key_pem: String,
    kid: String,
    audience: String,
}

/// Watches cannot refresh tokens unattended, so the lifetime covers a season.
pub const DEVICE_TOKEN_TTL: chrono::Duration = chrono::Duration::days(365);

impl DeviceTokenSigner {
    /// Pairing requires a PEM-encoded ES256 `AGON_DEVICE_JWT_PRIVATE_KEY`.
    /// The key ID defaults to `agon-device` unless `AGON_DEVICE_JWT_KID` is set.
    /// The signer and verifier share `AGON_JWT_AUDIENCE`.
    pub fn from_env() -> Option<Self> {
        let private_key_pem = std::env::var("AGON_DEVICE_JWT_PRIVATE_KEY")
            .ok()
            .filter(|s| !s.is_empty())?;
        let kid =
            std::env::var("AGON_DEVICE_JWT_KID").unwrap_or_else(|_| "agon-device".to_string());
        let audience =
            std::env::var("AGON_JWT_AUDIENCE").unwrap_or_else(|_| "authenticated".to_string());
        Some(Self {
            private_key_pem,
            kid,
            audience,
        })
    }

    /// Use the device’s reserved auth subject.
    pub fn mint(&self, sub: &str) -> Result<String, AuthError> {
        let claims = JwtClaims {
            sub: sub.to_string(),
            exp: (chrono::Utc::now() + DEVICE_TOKEN_TTL).timestamp() as usize,
            iss: Some("agon-device".into()),
            aud: Some(self.audience.clone()),
            role: None,
            email: None,
            device_scope: Some(vec![
                Scope::LiveScoring.as_str().to_string(),
                Scope::MatchesRead.as_str().to_string(),
            ]),
            client_id: None,
            scope: None,
        };

        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(self.kid.clone());

        let key = EncodingKey::from_ec_pem(self.private_key_pem.as_bytes())
            .map_err(|e| AuthError(format!("invalid AGON_DEVICE_JWT_PRIVATE_KEY: {e}")))?;

        encode(&header, &claims, &key)
            .map_err(|e| AuthError(format!("failed to sign device token: {e}")))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use jsonwebtoken::{EncodingKey, Header, encode};

    // A throwaway ES256 (P-256) keypair generated only for these tests. The JWK
    // is the public half of the PEM below; `kid` ties them together.
    // PKCS#8 PEM (`from_ec_pem` requires PKCS#8, not SEC1).
    const TEST_PRIV_PEM: &str = "-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgjkDc4ep8cMPLMPcg\n\
uxuqun2gyIcAExkBa3ftFbZYe4ShRANCAAQF8AGIa9WK61lduEn3imE8PFCJKzHy\n\
yuPC5L8ZcNr/wsPZHrn9SKPfMfhIiE9Ay0nj+7bSFLz3QafZDk6t6fbR\n\
-----END PRIVATE KEY-----\n";

    const TEST_JWKS: &str = r#"{"keys":[{"kty":"EC","crv":"P-256","alg":"ES256","use":"sig","kid":"agon-test","x":"BfABiGvViutZXbhJ94phPDxQiSsx8srjwuS_GXDa_8I","y":"w9keuf1Io98x-EiIT0DLSeP7ttIUvPdBp9kOTq3p9tE"}]}"#;

    pub(crate) fn static_verifier() -> JwtVerifier {
        let keys = serde_json::from_str::<JwkSet>(TEST_JWKS).unwrap().keys;
        JwtVerifier {
            inner: Arc::new(Inner {
                http: reqwest::Client::new(),
                remote: RemoteJwks::new(Vec::new()),
                static_keys: keys,
                expected_audiences: vec!["authenticated".into()],
                first_party_client_ids: vec!["agon-web".into()],
                leeway_secs: 60,
            }),
        }
    }

    /// A far-future / far-past unix timestamp for exp tests.
    const FUTURE: usize = 4_102_444_800; // 2100-01-01
    const PAST: usize = 1_000_000_000; // 2001-09-09

    fn claims(exp: usize, aud: Option<&str>) -> JwtClaims {
        JwtClaims {
            sub: "user-1".into(),
            exp,
            iss: None,
            aud: aud.map(str::to_string),
            role: None,
            email: Some("user-1@example.com".into()),
            device_scope: None,
            client_id: None,
            scope: None,
        }
    }

    pub(crate) fn sign_with(claims: &JwtClaims, kid: Option<&str>, alg: Algorithm) -> String {
        let mut header = Header::new(alg);
        header.kid = kid.map(str::to_string);
        encode(
            &header,
            claims,
            &EncodingKey::from_ec_pem(TEST_PRIV_PEM.as_bytes()).unwrap(),
        )
        .unwrap()
    }

    /// A valid token: trusted kid, ES256, future expiry, expected audience.
    pub(crate) fn valid_token() -> String {
        sign_with(
            &claims(FUTURE, Some("authenticated")),
            Some("agon-test"),
            Algorithm::ES256,
        )
    }

    #[tokio::test]
    async fn verifies_valid_token() {
        let out = static_verifier()
            .verify(&valid_token())
            .await
            .expect("should verify");
        assert_eq!(out.sub, "user-1");
        assert_eq!(out.email.as_deref(), Some("user-1@example.com"));
    }

    fn verifier_accepting(audiences: &[&str]) -> JwtVerifier {
        let keys = serde_json::from_str::<JwkSet>(TEST_JWKS).unwrap().keys;
        JwtVerifier {
            inner: Arc::new(Inner {
                http: reqwest::Client::new(),
                remote: RemoteJwks::new(Vec::new()),
                static_keys: keys,
                expected_audiences: audiences.iter().map(|a| a.to_string()).collect(),
                first_party_client_ids: vec!["agon-web".into()],
                leeway_secs: 60,
            }),
        }
    }

    #[tokio::test]
    async fn accepts_any_listed_audience() {
        let v = verifier_accepting(&["authenticated", "https://api.example.com/mcp"]);
        for aud in ["authenticated", "https://api.example.com/mcp"] {
            let token = sign_with(
                &claims(FUTURE, Some(aud)),
                Some("agon-test"),
                Algorithm::ES256,
            );
            assert!(v.verify(&token).await.is_ok(), "{aud}");
        }
        let other = sign_with(
            &claims(FUTURE, Some("other")),
            Some("agon-test"),
            Algorithm::ES256,
        );
        assert!(v.verify(&other).await.is_err());
    }

    #[tokio::test]
    async fn first_party_client_id_is_not_a_third_party_client() {
        let sign = |client: &str| {
            let mut c = claims(FUTURE, Some("authenticated"));
            c.client_id = Some(client.into());
            sign_with(&c, Some("agon-test"), Algorithm::ES256)
        };
        let v = static_verifier();
        assert!(
            v.verify(&sign("agon-web"))
                .await
                .unwrap()
                .granted_scopes()
                .is_none()
        );
        assert!(
            v.verify(&sign("some-mcp-client"))
                .await
                .unwrap()
                .granted_scopes()
                .is_some()
        );
    }

    pub(crate) fn client_claims(scope: Option<Vec<String>>) -> JwtClaims {
        let mut c = claims(FUTURE, Some("authenticated"));
        c.client_id = Some("some-mcp-client".into());
        c.scope = scope;
        c
    }

    #[test]
    fn a_client_holds_only_the_agon_scopes_it_was_approved_for() {
        let granted = |scope: Option<Vec<String>>| {
            client_claims(scope).granted_scopes().map(|v| {
                v.into_iter()
                    .map(|s| s.as_str().to_string())
                    .collect::<Vec<_>>()
            })
        };
        // Scopes Agon doesn't define grant nothing.
        assert_eq!(
            granted(Some(vec![
                "openid".into(),
                "email".into(),
                "matches:read".into(),
                "matches:write".into(),
                "other".into()
            ])),
            Some(vec![
                "matches:read".to_string(),
                "matches:write".to_string()
            ])
        );
        assert_eq!(
            granted(Some(vec!["openid".into(), "matches:write".into()])),
            Some(vec!["matches:write".to_string()])
        );
        assert_eq!(granted(Some(vec!["openid".into()])), Some(vec![]));
        assert_eq!(granted(None), Some(vec![]));
    }

    #[test]
    fn the_scope_claim_parses_as_a_list() {
        let c: JwtClaims = serde_json::from_str(
            r#"{"sub":"u","exp":1,"scope":["openid","matches:read"],"client_id":"c"}"#,
        )
        .unwrap();
        assert_eq!(c.granted_scopes(), Some(vec![Scope::MatchesRead]));
    }

    #[tokio::test]
    async fn rejects_unknown_kid() {
        let token = sign_with(
            &claims(FUTURE, Some("authenticated")),
            Some("nope"),
            Algorithm::ES256,
        );
        assert!(static_verifier().verify(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_token_without_kid() {
        let token = sign_with(
            &claims(FUTURE, Some("authenticated")),
            None,
            Algorithm::ES256,
        );
        assert!(static_verifier().verify(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_expired_token() {
        let token = sign_with(
            &claims(PAST, Some("authenticated")),
            Some("agon-test"),
            Algorithm::ES256,
        );
        assert!(static_verifier().verify(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_wrong_audience() {
        let token = sign_with(
            &claims(FUTURE, Some("anon")),
            Some("agon-test"),
            Algorithm::ES256,
        );
        assert!(static_verifier().verify(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_missing_audience() {
        let token = sign_with(&claims(FUTURE, None), Some("agon-test"), Algorithm::ES256);
        assert!(static_verifier().verify(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_hs256_token() {
        // A symmetric-signed token must never be accepted, even if it names a
        // trusted kid — the alg allowlist rejects it.
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some("agon-test".into());
        let token = encode(
            &header,
            &claims(FUTURE, Some("authenticated")),
            &EncodingKey::from_secret(b"guessed"),
        )
        .unwrap();
        assert!(static_verifier().verify(&token).await.is_err());
    }

    // ── DeviceTokenSigner ───────────────────────────────────────────────

    // A second throwaway ES256 keypair standing in for the device-signing
    // key (`AGON_DEVICE_JWT_PRIVATE_KEY` / `AGON_DEVICE_JWKS`), generated only
    // for these tests — same spirit as TEST_PRIV_PEM/TEST_JWKS above, just a
    // distinct keypair so a device token can never accidentally verify
    // against the plain test-key trust store or vice versa.
    const DEVICE_PRIV_PEM: &str = "-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg9aF8EoAP3W+9lWIp\n\
WZh/XzzyP7WuhO9mf3AC5JcWB1ehRANCAAT4Unn5HgobZXWGBnsnrn1h8E975gnU\n\
rdMKmVzU3xhtCEnDnDWxqRISC9Ylad533olIZCkeALgwXkkDIW+V1ePB\n\
-----END PRIVATE KEY-----\n";
    const DEVICE_KID: &str = "agon-device-dev";
    const DEVICE_JWKS: &str = r#"{"keys":[{"kty":"EC","crv":"P-256","alg":"ES256","use":"sig","kid":"agon-device-dev","x":"-FJ5-R4KG2V1hgZ7J659YfBPe-YJ1K3TCplc1N8YbQg","y":"ScOcNbGpEhIL1iVp3nfeiUhkKR4AuDBeSQMhb5XV48E"}]}"#;

    fn device_signer() -> DeviceTokenSigner {
        DeviceTokenSigner {
            private_key_pem: DEVICE_PRIV_PEM.to_string(),
            kid: DEVICE_KID.to_string(),
            audience: "authenticated".to_string(),
        }
    }

    /// A verifier trusting only the device-signing key — standing in for
    /// what `AGON_DEVICE_JWKS` wires into the real `static_keys` set.
    fn verifier_trusting_device_key() -> JwtVerifier {
        let keys = serde_json::from_str::<JwkSet>(DEVICE_JWKS).unwrap().keys;
        JwtVerifier {
            inner: Arc::new(Inner {
                http: reqwest::Client::new(),
                remote: RemoteJwks::new(Vec::new()),
                static_keys: keys,
                expected_audiences: vec!["authenticated".into()],
                first_party_client_ids: vec!["agon-web".into()],
                leeway_secs: 60,
            }),
        }
    }

    #[tokio::test]
    async fn device_token_round_trips_through_the_verifier() {
        let token = device_signer().mint("device:abc123").expect("mint");

        let claims = verifier_trusting_device_key()
            .verify(&token)
            .await
            .expect("device token should verify against its own trusted key");

        assert_eq!(claims.sub, "device:abc123");
        assert_eq!(claims.aud.as_deref(), Some("authenticated"));
        // Long-lived, not a near-term expiry — see DEVICE_TOKEN_TTL.
        assert!(claims.exp as i64 > chrono::Utc::now().timestamp() + 60 * 60 * 24 * 300);
    }

    #[tokio::test]
    async fn device_token_does_not_verify_against_the_unrelated_test_key() {
        let token = device_signer().mint("device:abc123").expect("mint");
        assert!(static_verifier().verify(&token).await.is_err());
    }

    #[test]
    fn device_signer_from_env_is_none_when_unconfigured() {
        // Env var mutation is `unsafe` (edition 2024) since it's
        // process-global — fine here, nothing else in this crate reads this
        // particular var, and clearing it first makes the test correct even
        // if a real deployment config happens to be present in the process
        // environment.
        unsafe {
            std::env::remove_var("AGON_DEVICE_JWT_PRIVATE_KEY");
        }
        assert!(DeviceTokenSigner::from_env().is_none());
    }

    #[test]
    fn unverified_sub_reads_the_claim_without_checking_the_signature() {
        let token = sign_with(
            &claims(FUTURE, Some("authenticated")),
            Some("agon-test"),
            Algorithm::ES256,
        );
        assert_eq!(unverified_sub(&token), Some("user-1".to_string()));
    }

    #[test]
    fn unverified_sub_is_none_for_garbage_input() {
        assert_eq!(unverified_sub("not-a-jwt"), None);
        assert_eq!(unverified_sub(""), None);
    }

    /// A JWKS endpoint the tests can switch between serving a key and failing.
    struct Provider {
        kid: &'static str,
        down: std::sync::atomic::AtomicBool,
        hits: std::sync::atomic::AtomicUsize,
    }

    impl Provider {
        fn new(kid: &'static str) -> Arc<Self> {
            Arc::new(Self {
                kid,
                down: Default::default(),
                hits: Default::default(),
            })
        }

        fn set_down(&self, down: bool) {
            self.down.store(down, std::sync::atomic::Ordering::SeqCst);
        }

        fn hits(&self) -> usize {
            self.hits.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[poem::handler]
    fn serve_jwks(poem::web::Data(p): poem::web::Data<&Arc<Provider>>) -> poem::Response {
        use std::sync::atomic::Ordering::SeqCst;
        p.hits.fetch_add(1, SeqCst);
        if p.down.load(SeqCst) {
            return poem::http::StatusCode::INTERNAL_SERVER_ERROR.into();
        }
        poem::Response::builder()
            .content_type("application/json")
            .body(TEST_JWKS.replace("agon-test", p.kid))
    }

    /// Serves each provider's JWKS on its own path and returns the base URL.
    async fn serve_providers(providers: &[(&str, &Arc<Provider>)]) -> String {
        use poem::EndpointExt;
        let mut app = poem::Route::new();
        for (path, provider) in providers {
            app = app.at(*path, poem::get(serve_jwks).data((*provider).clone()));
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let acceptor = poem::listener::TcpAcceptor::from_tokio(listener).unwrap();
        tokio::spawn(poem::Server::new_with_acceptor(acceptor).run(app));
        base
    }

    fn verifier_with_remote(urls: Vec<String>, min_refresh_interval: Duration) -> JwtVerifier {
        JwtVerifier {
            inner: Arc::new(Inner {
                http: reqwest::Client::new(),
                remote: RemoteJwks::with_refresh_interval(urls, min_refresh_interval),
                static_keys: Vec::new(),
                expected_audiences: vec!["authenticated".into()],
                first_party_client_ids: Vec::new(),
                leeway_secs: 60,
            }),
        }
    }

    #[tokio::test]
    async fn a_provider_that_is_down_keeps_the_keys_it_was_last_fetched_with() {
        let supabase = Provider::new("supabase-key");
        let authorizer = Provider::new("authorizer-key");
        let base = serve_providers(&[("/supabase", &supabase), ("/authorizer", &authorizer)]).await;
        let verifier = verifier_with_remote(
            vec![format!("{base}/supabase"), format!("{base}/authorizer")],
            Duration::ZERO,
        );

        verifier.refresh_remote().await.unwrap();
        assert!(verifier.find_remote_cached("supabase-key").is_some());
        assert!(verifier.find_remote_cached("authorizer-key").is_some());

        authorizer.set_down(true);
        verifier.refresh_remote().await.unwrap();
        assert!(verifier.find_remote_cached("supabase-key").is_some());
        assert!(
            verifier.find_remote_cached("authorizer-key").is_some(),
            "a provider that failed to refresh lost its cached keys"
        );
    }

    #[tokio::test]
    async fn refreshing_fails_only_when_no_provider_can_be_fetched() {
        let supabase = Provider::new("supabase-key");
        let authorizer = Provider::new("authorizer-key");
        let base = serve_providers(&[("/supabase", &supabase), ("/authorizer", &authorizer)]).await;
        let verifier = verifier_with_remote(
            vec![format!("{base}/supabase"), format!("{base}/authorizer")],
            Duration::ZERO,
        );

        authorizer.set_down(true);
        verifier.refresh_remote().await.unwrap();
        assert!(verifier.find_remote_cached("supabase-key").is_some());

        supabase.set_down(true);
        assert!(verifier.refresh_remote().await.is_err());
    }

    #[tokio::test]
    async fn unknown_key_ids_cannot_make_every_request_fetch_the_keys() {
        let supabase = Provider::new("supabase-key");
        let base = serve_providers(&[("/supabase", &supabase)]).await;
        let verifier =
            verifier_with_remote(vec![format!("{base}/supabase")], Duration::from_secs(3600));

        for _ in 0..5 {
            verifier.refresh_remote().await.unwrap();
        }
        assert_eq!(supabase.hits(), 1);
    }

    #[tokio::test]
    async fn a_token_signed_with_a_remote_key_verifies_after_one_fetch() {
        let supabase = Provider::new("supabase-key");
        let base = serve_providers(&[("/supabase", &supabase)]).await;
        let verifier =
            verifier_with_remote(vec![format!("{base}/supabase")], Duration::from_secs(3600));
        let token = sign_with(
            &claims(FUTURE, Some("authenticated")),
            Some("supabase-key"),
            Algorithm::ES256,
        );

        let (a, b) = tokio::join!(verifier.verify(&token), verifier.verify(&token));
        assert_eq!(a.unwrap().sub, "user-1");
        assert_eq!(b.unwrap().sub, "user-1");
        assert_eq!(supabase.hits(), 1);
    }
}
