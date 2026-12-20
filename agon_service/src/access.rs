//! Bearer authentication, device scopes and mapping subjects to user IDs.

use crate::auth::{JwtClaims, JwtVerifier};
use crate::mapping::dao_internal;
use crate::util::now_iso;
use agon_core::scope::Scope;
use agon_services_core::dao;
use poem::http::StatusCode;
use poem::{Error, Request, Result};
use poem_openapi::SecurityScheme;
use poem_openapi::auth::Bearer;
use tracing::{info, warn};

#[derive(SecurityScheme)]
#[oai(
    ty = "bearer",
    key_name = "authorization",
    key_in = "header",
    checker = "jwt_checker"
)]
pub(crate) struct AuthSchema(pub(crate) JwtClaims);

async fn jwt_checker(req: &Request, bearer: Bearer) -> Result<JwtClaims, poem::error::Error> {
    // The verifier is injected once at startup via `.data(..)`.
    let verifier = req
        .data::<JwtVerifier>()
        .expect("JwtVerifier missing from request data");

    verifier.verify(&bearer.token).await.map_err(|err| {
        info!("JWT invalid: {}", err.0);
        Error::from_string("Invalid JWT", StatusCode::UNAUTHORIZED)
    })
}

/// Also allow credentials holding the required scope.
pub(crate) async fn require_uid_scoped(
    dao: &dao::Dao,
    device_touch: &DeviceTouchCache,
    jwt: &JwtClaims,
    allowed_scope: Scope,
) -> Result<String> {
    require_any(jwt, &[allowed_scope])?;
    let uid = dao
        .get_user_id_by_sub(&jwt.sub)
        .await
        .map_err(dao_internal)?
        .ok_or_else(|| Error::from_string("user not found", StatusCode::UNAUTHORIZED))?;
    touch_device_last_used(dao, device_touch, jwt, &uid).await;
    Ok(uid)
}

/// Full credentials always pass. A scoped credential (a paired device, or an
/// app) must hold at least one of `scopes`; an endpoint that names none
/// rejects every scoped credential.
pub(crate) fn require_any(jwt: &JwtClaims, scopes: &[Scope]) -> Result<()> {
    match jwt.granted_scopes() {
        None => Ok(()),
        Some(granted) if scopes.iter().any(|s| granted.contains(s)) => Ok(()),
        Some(granted) => Err(scope_denied(&granted)),
    }
}

/// Like `require_any`, but a scoped credential must hold every one of
/// `scopes`: for an endpoint that needs several permissions at once.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn require_all(jwt: &JwtClaims, scopes: &[Scope]) -> Result<()> {
    match jwt.granted_scopes() {
        None => Ok(()),
        Some(granted) if !scopes.is_empty() && scopes.iter().all(|s| granted.contains(s)) => Ok(()),
        Some(granted) => Err(scope_denied(&granted)),
    }
}

fn scope_denied(granted: &[Scope]) -> Error {
    Error::from_string(
        format!(
            "this credential is scoped to `{}` and cannot call this endpoint",
            granted
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatusCode::FORBIDDEN,
    )
}

const DEVICE_TOUCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Suppress repeat writes on this node. The conditional database update handles other nodes.
#[derive(Clone)]
pub(crate) struct DeviceTouchCache(moka::sync::Cache<String, ()>);

impl DeviceTouchCache {
    pub(crate) fn new() -> Self {
        Self(
            moka::sync::Cache::builder()
                .max_capacity(10_000)
                .time_to_live(DEVICE_TOUCH_INTERVAL)
                .build(),
        )
    }
}

/// A failed device timestamp update must never fail the request.
pub(crate) async fn touch_device_last_used(
    dao: &dao::Dao,
    cache: &DeviceTouchCache,
    jwt: &JwtClaims,
    uid: &str,
) {
    if jwt.device_scope.is_none() || cache.0.contains_key(&jwt.sub) {
        return;
    }
    cache.0.insert(jwt.sub.clone(), ());
    let cutoff = (chrono::Utc::now() - chrono::Duration::from_std(DEVICE_TOUCH_INTERVAL).unwrap())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let now = now_iso();
    if let Err(e) = dao.touch_paired_device(uid, &jwt.sub, &now, &cutoff).await {
        cache.0.invalidate(&jwt.sub);
        warn!("failed to record device last-used: {e}");
    }
}

/// Resolve the JWT subject to a stable user ID. Incomplete signup returns 401.
/// Reject device tokens with 403 unless the endpoint opts in via `require_uid_scoped`.
pub(crate) async fn require_uid(dao: &dao::Dao, jwt: &JwtClaims) -> Result<String> {
    require_any(jwt, &[])?;
    dao.get_user_id_by_sub(&jwt.sub)
        .await
        .map_err(dao_internal)?
        .ok_or_else(|| Error::from_string("user not found", StatusCode::UNAUTHORIZED))
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use agon_core::scope::Scope;

    fn claims(device_scope: Option<&str>) -> JwtClaims {
        JwtClaims {
            sub: "device:abc".into(),
            exp: 9_999_999_999,
            iss: None,
            aud: None,
            role: None,
            email: None,
            device_scope: device_scope.map(|s| vec![s.to_string()]),
            client_id: None,
            scope: None,
        }
    }

    #[test]
    fn an_unscoped_token_passes_any_check() {
        let jwt = claims(None);
        assert!(require_any(&jwt, &[]).is_ok());
        assert!(require_any(&jwt, &[Scope::LiveScoring]).is_ok());
        assert!(require_any(&jwt, &[Scope::MatchesRead]).is_ok());
    }

    #[test]
    fn a_scoped_token_is_rejected_by_a_full_access_check() {
        let jwt = claims(Some(Scope::LiveScoring.as_str()));
        assert!(require_any(&jwt, &[]).is_err());
    }

    #[test]
    fn a_scoped_token_passes_a_matching_scoped_check() {
        let jwt = claims(Some(Scope::LiveScoring.as_str()));
        assert!(require_any(&jwt, &[Scope::LiveScoring]).is_ok());
    }

    #[test]
    fn an_oauth_client_token_passes_only_the_scopes_it_was_approved_for() {
        let mut jwt = claims(None);
        jwt.client_id = Some("client".into());
        jwt.scope = Some(vec!["openid".into(), "matches:write".into()]);
        assert!(require_any(&jwt, &[]).is_err());
        assert!(require_any(&jwt, &[Scope::LiveScoring]).is_err());
        assert!(require_any(&jwt, &[Scope::MatchesRead]).is_err());
        assert!(require_any(&jwt, &[Scope::MatchesWrite]).is_ok());
    }

    #[test]
    fn an_oauth_client_approved_for_nothing_can_call_nothing() {
        let mut jwt = claims(None);
        jwt.client_id = Some("client".into());
        jwt.scope = Some(vec!["openid".into(), "email".into()]);
        assert!(require_any(&jwt, &[Scope::MatchesRead]).is_err());
        assert!(require_any(&jwt, &[Scope::MatchesWrite]).is_err());
    }

    #[test]
    fn a_device_token_holding_only_live_scoring_can_still_read_a_match() {
        // Tokens paired before devices were given `matches:read`.
        let jwt = claims(Some(Scope::LiveScoring.as_str()));
        assert!(require_any(&jwt, &[Scope::LiveScoring]).is_ok());
        assert!(require_any(&jwt, &[Scope::MatchesRead]).is_ok());
        assert!(require_any(&jwt, &[Scope::MatchesWrite]).is_err());
    }

    #[test]
    fn a_device_token_listing_both_scopes_passes_both_and_nothing_else() {
        let mut jwt = claims(None);
        jwt.device_scope = Some(vec!["live_scoring".into(), "matches:read".into()]);
        assert!(require_any(&jwt, &[Scope::LiveScoring]).is_ok());
        assert!(require_any(&jwt, &[Scope::MatchesRead]).is_ok());
        assert!(require_any(&jwt, &[Scope::MatchesWrite]).is_err());
        assert!(require_any(&jwt, &[]).is_err());
    }

    #[test]
    fn a_scoped_token_is_rejected_by_a_different_scope() {
        let jwt = claims(Some(Scope::LiveScoring.as_str()));
        assert!(require_any(&jwt, &[Scope::MatchesWrite]).is_err());
    }

    fn client_with(scopes: &[&str]) -> JwtClaims {
        let mut jwt = claims(None);
        jwt.client_id = Some("client".into());
        jwt.scope = Some(scopes.iter().map(|s| s.to_string()).collect());
        jwt
    }

    #[test]
    fn require_any_passes_a_credential_holding_one_of_the_scopes() {
        let jwt = client_with(&["matches:write"]);
        assert!(require_any(&jwt, &[Scope::MatchesRead, Scope::MatchesWrite]).is_ok());
        assert!(require_any(&jwt, &[Scope::MatchesRead, Scope::LiveScoring]).is_err());
    }

    #[test]
    fn require_all_needs_every_scope() {
        let both = client_with(&["matches:read", "matches:write"]);
        assert!(require_all(&both, &[Scope::MatchesRead, Scope::MatchesWrite]).is_ok());
        assert!(require_all(&both, &[Scope::MatchesRead]).is_ok());

        let one = client_with(&["matches:read"]);
        assert!(require_all(&one, &[Scope::MatchesRead, Scope::MatchesWrite]).is_err());
        assert!(require_all(&one, &[Scope::MatchesWrite]).is_err());
    }

    #[test]
    fn require_all_counts_a_legacy_device_token_as_holding_matches_read() {
        let jwt = claims(Some(Scope::LiveScoring.as_str()));
        assert!(require_all(&jwt, &[Scope::LiveScoring, Scope::MatchesRead]).is_ok());
        assert!(require_all(&jwt, &[Scope::LiveScoring, Scope::MatchesWrite]).is_err());
    }

    #[test]
    fn require_all_lets_a_full_login_through_and_rejects_scoped_credentials_for_no_scopes() {
        assert!(require_all(&claims(None), &[Scope::MatchesRead, Scope::MatchesWrite]).is_ok());
        assert!(require_all(&claims(None), &[]).is_ok());
        assert!(require_all(&client_with(&["matches:read"]), &[]).is_err());
    }

    #[test]
    fn a_denial_names_the_scopes_the_credential_holds() {
        let err = require_all(&client_with(&["matches:read"]), &[Scope::MatchesWrite]).unwrap_err();
        assert_eq!(err.status(), StatusCode::FORBIDDEN);
        assert!(err.to_string().contains("matches:read"), "{err}");
    }
}
