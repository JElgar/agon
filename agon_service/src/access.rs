//! Bearer authentication, device scopes and mapping subjects to user IDs.

use crate::auth::{JwtClaims, JwtVerifier};
use crate::mapping::dao_internal;
use crate::util::now_iso;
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

/// Same as `require_uid`, but also accepts a token whose `device_scope`
/// is exactly `allowed_scope` — for the small set of endpoints a paired
/// device is actually meant to call (see `check_scope`). A full,
/// unscoped credential still passes too, same as `require_uid` — this
/// only ever *widens* what's accepted, never narrows it below a normal
/// login.
pub(crate) async fn require_uid_scoped(
    dao: &dao::Dao,
    device_touch: &DeviceTouchCache,
    jwt: &JwtClaims,
    allowed_scope: &str,
) -> Result<String> {
    require_uid_scoped_any(dao, device_touch, jwt, &[allowed_scope]).await
}

/// `require_uid_scoped` for an endpoint that accepts several scopes.
pub(crate) async fn require_uid_scoped_any(
    dao: &dao::Dao,
    device_touch: &DeviceTouchCache,
    jwt: &JwtClaims,
    allowed_scopes: &[&str],
) -> Result<String> {
    check_scope_any(jwt, allowed_scopes)?;
    let uid = dao
        .get_user_id_by_sub(&jwt.sub)
        .await
        .map_err(dao_internal)?
        .ok_or_else(|| Error::from_string("user not found", StatusCode::UNAUTHORIZED))?;
    touch_device_last_used(dao, device_touch, jwt, &uid).await;
    Ok(uid)
}

/// Checks a caller's token against what an endpoint requires, via
/// `JwtClaims::device_scope` (see its own doc comment). `allowed_scope:
/// None` means the endpoint needs a full, unscoped credential — a normal
/// login — and rejects any scoped one outright; `allowed_scope: Some(s)`
/// additionally accepts a token scoped to exactly `s`. An unscoped token
/// always passes either way: it can do anything a scoped one can, plus
/// more, so there's nothing for scope to narrow. Used by
/// `require_uid`/`require_uid_scoped` (the usual call sites) and directly
/// by the couple of handlers — `get_match_score` among them — that don't
/// otherwise need `require_uid`'s uid resolution at all.
pub(crate) fn check_scope(jwt: &JwtClaims, allowed_scope: Option<&str>) -> Result<()> {
    check_scope_any(jwt, allowed_scope.as_slice())
}

/// `check_scope` for an endpoint that accepts more than one scope.
pub(crate) fn check_scope_any(jwt: &JwtClaims, allowed_scopes: &[&str]) -> Result<()> {
    match jwt.scope() {
        None => Ok(()),
        Some(s) if allowed_scopes.contains(&s) => Ok(()),
        Some(s) => Err(Error::from_string(
            format!("this credential is scoped to `{s}` and cannot call this endpoint"),
            StatusCode::FORBIDDEN,
        )),
    }
}

/// How often a paired device's `last_used_at` is refreshed.
const DEVICE_TOUCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Devices this node has stamped within `DEVICE_TOUCH_INTERVAL`, injected
/// via `.data(..)`. Entries expire on their own and the size is capped
/// (least-recently-used go first), so it can't grow without bound. A hit
/// means "don't even try to write"; the conditional update in the DAO still
/// guards against several nodes stamping the same device.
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

/// Best-effort: stamps a paired device's `last_used_at` (at most every few
/// minutes). Never fails the request.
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

/// Resolve the authenticated caller's stable internal user id from their JWT
/// `sub` (via the `AUTH#<sub>` mapping). This is the id everything downstream
/// keys off — never the raw `sub`, so the auth provider can change without
/// touching stored data. Returns 401 if the `sub` maps to no user (i.e. the
/// caller is authenticated but hasn't completed signup via `POST /users`).
///
/// Requires a *full* credential — a paired device's `device_scope`d token
/// (see `auth::DeviceTokenSigner`) is rejected here with a 403, same as
/// every endpoint except the handful a device actually needs (those call
/// `require_uid_scoped` instead). This is the default specifically so a
/// new endpoint is closed to devices unless someone deliberately opens
/// it, not the other way around.
pub(crate) async fn require_uid(dao: &dao::Dao, jwt: &JwtClaims) -> Result<String> {
    check_scope(jwt, None)?;
    dao.get_user_id_by_sub(&jwt.sub)
        .await
        .map_err(dao_internal)?
        .ok_or_else(|| Error::from_string("user not found", StatusCode::UNAUTHORIZED))
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use crate::auth::{SCOPE_LIVE_SCORING, SCOPE_MATCHES_API};

    fn claims(device_scope: Option<&str>) -> JwtClaims {
        JwtClaims {
            sub: "device:abc".into(),
            exp: 9_999_999_999,
            iss: None,
            aud: None,
            role: None,
            email: None,
            device_scope: device_scope.map(str::to_string),
            client_id: None,
        }
    }

    #[test]
    fn an_unscoped_token_passes_any_check() {
        let jwt = claims(None);
        assert!(check_scope(&jwt, None).is_ok());
        assert!(check_scope(&jwt, Some(SCOPE_LIVE_SCORING)).is_ok());
        assert!(check_scope(&jwt, Some("something-else")).is_ok());
    }

    #[test]
    fn a_scoped_token_is_rejected_by_a_full_access_check() {
        let jwt = claims(Some(SCOPE_LIVE_SCORING));
        assert!(check_scope(&jwt, None).is_err());
    }

    #[test]
    fn a_scoped_token_passes_a_matching_scoped_check() {
        let jwt = claims(Some(SCOPE_LIVE_SCORING));
        assert!(check_scope(&jwt, Some(SCOPE_LIVE_SCORING)).is_ok());
    }

    #[test]
    fn an_oauth_client_token_only_passes_the_matches_api_scope() {
        let mut jwt = claims(None);
        jwt.client_id = Some("client".into());
        assert!(check_scope(&jwt, None).is_err());
        assert!(check_scope(&jwt, Some(SCOPE_LIVE_SCORING)).is_err());
        assert!(check_scope(&jwt, Some(SCOPE_MATCHES_API)).is_ok());
        assert!(check_scope_any(&jwt, &[SCOPE_LIVE_SCORING, SCOPE_MATCHES_API]).is_ok());
    }

    #[test]
    fn a_scoped_token_is_rejected_by_a_different_scope() {
        let jwt = claims(Some(SCOPE_LIVE_SCORING));
        assert!(check_scope(&jwt, Some("something-else")).is_err());
    }
}
