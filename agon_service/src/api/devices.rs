use crate::access::{AuthSchema, require_uid};
use crate::auth::DeviceTokenSigner;
use crate::mapping::{dao_internal, device_platform_to_record};
use crate::models::{ApiError, ApiErrorKind, DevicePlatform};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::http::StatusCode;
use poem::web::Data;
use poem::{Error, Result};
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, Object, OpenApi, Union};
use tracing::{error, info};

#[derive(Object)]
struct RegisterDeviceInput {
    /// The FCM registration token issued to this device/browser.
    push_token: String,
    platform: DevicePlatform,
}

#[derive(Object)]
struct UnregisterDeviceInput {
    push_token: String,
}

#[derive(ApiResponse)]
enum RegisterDeviceResponse {
    #[oai(status = 204)]
    Ok,

    /// The user already has the maximum number of registered devices.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum UnregisterDeviceResponse {
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// How long a confirmed-but-not-yet-claimed device-pairing code stays
/// valid, once someone actually confirms it (see
/// `POST /devices/pairing-codes/:code/confirm`) — *not* from whenever the
/// device first generated/displayed the code, since nothing about it
/// exists server-side until confirmation happens (see
/// `agon_services_core::dao::device_pairing`'s doc comment). This bounds the gap
/// between "confirmed" and "the device actually comes back to claim it"
/// (e.g. it was switched off right after being scanned) — it isn't what
/// limits how long the device's own QR/code stays displayable, which the
/// device enforces itself by giving up and generating a fresh one.
const DEVICE_PAIRING_CODE_TTL: chrono::Duration = chrono::Duration::minutes(10);

#[derive(ApiResponse)]
enum ConfirmDevicePairingResponse {
    #[oai(status = 204)]
    Confirmed,

    /// This code has already been confirmed — by this caller or someone
    /// else — or the code is malformed. Single-use, same as the final
    /// claim step; the device should generate a fresh code and restart
    /// pairing if it sees a device-side error corresponding to this.
    #[oai(status = 409)]
    AlreadyUsed(PlainText<String>),
}

#[derive(Object)]
struct PairDeviceInput {
    /// The pairing code the device itself generated and displayed (as a
    /// QR code + human-typeable fallback) — see
    /// `POST /devices/pairing-codes/:code/confirm`, which is what actually
    /// attaches a user to it.
    code: String,
    /// The device's stable hardware identifier (Garmin
    /// `DeviceSettings.uniqueIdentifier`). Pairing again with the same one
    /// replaces the existing pairing instead of adding a new device.
    device_id: Option<String>,
    /// The device's model / part number, shown in the paired devices list.
    device_model: Option<String>,
}

#[derive(Object)]
struct PairedDevice {
    /// A long-lived bearer credential this device should send as
    /// `Authorization: Bearer <access_token>` on every subsequent request —
    /// the same header, and the same `AuthSchema`, as a normal user session.
    access_token: String,
}

#[derive(Object)]
struct PendingPairing {}

/// The watch keeps polling on 202 (pending) and saves access_token on 200 (paired).
#[derive(Union)]
#[oai(one_of, discriminator_name = "status")]
enum PairDeviceOutput {
    #[oai(mapping = "pending")]
    Pending(PendingPairing),
    #[oai(mapping = "paired")]
    Paired(PairedDevice),
}

#[derive(ApiResponse)]
enum PairDeviceResponse {
    #[oai(status = 200)]
    Paired(Json<PairDeviceOutput>),

    /// Nobody has confirmed this code yet — not an error, the code simply
    /// doesn't exist as a server-side record until
    /// `POST /devices/pairing-codes/:code/confirm` creates it. The device
    /// should keep polling (with its own give-up timeout) rather than
    /// treat this as failure.
    #[oai(status = 202)]
    Pending(Json<PairDeviceOutput>),

    /// The code was confirmed and then already claimed by an earlier
    /// request, or has expired since being confirmed. Terminal, unlike
    /// `Pending` — the device should generate a fresh code and restart
    /// pairing rather than keep polling this one.
    #[oai(status = 400)]
    InvalidCode(Json<ApiError>),

    /// Device pairing isn't configured on this deployment (no
    /// `AGON_DEVICE_JWT_PRIVATE_KEY` — see `DeviceTokenSigner::from_env`).
    #[oai(status = 503)]
    NotConfigured(Json<ApiError>),
}

/// One device paired to the caller's account — see `dao::paired_device`.
#[derive(Object)]
struct PairedDeviceInfo {
    /// The device's own auth identity (`device:<id>`) — what
    /// `DELETE /devices/paired/:device_sub` takes to revoke it.
    device_sub: String,
    /// When this device was paired: its first successful
    /// `POST /devices/pair`, not when the pairing code was confirmed in
    /// the browser (see `dao::device_pairing`'s doc comment on that
    /// distinction).
    paired_at: String,
    /// Device model / part number as the device reported it, if it did.
    model: Option<String>,
    /// Best-effort time this device last used its credential.
    last_used_at: Option<String>,
}

#[derive(ApiResponse)]
enum ListPairedDevicesResponse {
    #[oai(status = 200)]
    Devices(Json<Vec<PairedDeviceInfo>>),
}

#[derive(ApiResponse)]
enum RevokePairedDeviceResponse {
    /// The device's guard is gone; any token already minted for it will no
    /// longer resolve to a user.
    #[oai(status = 204)]
    Ok,

    /// This device isn't paired to the caller's account — already revoked,
    /// never was, or belongs to someone else.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct DevicesApi;

#[OpenApi]
impl DevicesApi {
    #[oai(path = "/devices", method = "post", operation_id = "register_device")]
    async fn register_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<RegisterDeviceInput>,
    ) -> Result<RegisterDeviceResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Registering device for {uid}");
        let now = chrono::Utc::now().to_rfc3339();
        match dao
            .register_device(
                &uid,
                &input.push_token,
                device_platform_to_record(&input.platform),
                &now,
            )
            .await
        {
            Ok(()) => Ok(RegisterDeviceResponse::Ok),
            Err(dao::DaoError::Conflict(msg)) => {
                Ok(RegisterDeviceResponse::ValidationError(PlainText(msg)))
            }
            Err(e) => Err(dao_internal(e)),
        }
    }

    #[oai(
        path = "/devices/unregister",
        method = "post",
        operation_id = "unregister_device"
    )]
    async fn unregister_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<UnregisterDeviceInput>,
    ) -> Result<UnregisterDeviceResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Unregistering device for {uid}");
        match dao.delete_device(&uid, &input.push_token).await {
            Ok(()) => Ok(UnregisterDeviceResponse::Ok),
            Err(dao::DaoError::NotFound(_)) => Ok(UnregisterDeviceResponse::NotFound(PlainText(
                "device not registered".into(),
            ))),
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// Confirm a device-pairing code the device itself generated and is
    /// displaying (as a QR code — see `qr::render_pairing_qr` — plus a
    /// human-typeable fallback). This is what actually creates the pairing
    /// record for the first time, attaching the caller's account to a code
    /// that until now existed only on the device's own screen. See
    /// `POST /devices/pair`, which the device polls to notice this
    /// happened and claim its credential.
    #[oai(
        path = "/devices/pairing-codes/:code/confirm",
        method = "post",
        operation_id = "confirm_device_pairing"
    )]
    async fn confirm_device_pairing(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(code): Path<String>,
    ) -> Result<ConfirmDevicePairingResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        let code = code.trim().to_uppercase();
        if code.is_empty() || code.len() > 32 {
            return Ok(ConfirmDevicePairingResponse::AlreadyUsed(PlainText(
                "invalid pairing code".into(),
            )));
        }
        info!("Confirming device pairing code for {uid}");

        let now = chrono::Utc::now();
        let pairing = dao::records::DevicePairingRecord {
            code: code.clone(),
            user_id: uid,
            device_sub: format!("device:{}", new_id()),
            created_at: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            expires_at: (now + DEVICE_PAIRING_CODE_TTL)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            claimed_at: None,
        };

        match dao.create_device_pairing_code(&pairing).await {
            Ok(()) => Ok(ConfirmDevicePairingResponse::Confirmed),
            // Someone (this caller retrying, or someone else) already
            // confirmed this exact code — single-use, same spirit as the
            // final claim step's own guard.
            Err(dao::DaoError::Conflict(_)) => Ok(ConfirmDevicePairingResponse::AlreadyUsed(
                PlainText("this code has already been confirmed".into()),
            )),
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// Exchange a pairing code for a long-lived device credential. Called by
    /// the device itself, unauthenticated — no bearer token to send yet,
    /// since the whole point of pairing is a device with no practical way to
    /// log in on its own. This and signup are the only endpoints that don't
    /// take `AuthSchema`. Meant to be polled: nothing exists server-side for
    /// a freshly-generated code until someone confirms it (see
    /// `confirm_device_pairing`), so an unconfirmed code is expected to
    /// come back `Pending`, not an error.
    #[oai(path = "/devices/pair", method = "post", operation_id = "pair_device")]
    async fn pair_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_signer): Data<&Option<DeviceTokenSigner>>,
        input: Json<PairDeviceInput>,
    ) -> Result<PairDeviceResponse> {
        let Some(signer) = device_signer else {
            return Ok(PairDeviceResponse::NotConfigured(Json(ApiError::new(
                ApiErrorKind::NotConfigured,
                "device pairing is not configured on this deployment",
            ))));
        };

        let code = input.code.trim().to_uppercase();
        let now = now_iso();

        match dao
            .claim_device_pairing_code(
                &code,
                &now,
                input.device_id.as_deref().filter(|v| !v.is_empty()),
                input.device_model.as_deref().filter(|v| !v.is_empty()),
            )
            .await
        {
            Ok(pairing) => {
                let access_token = signer.mint(&pairing.device_sub).map_err(|e| {
                    error!("failed to mint device token: {}", e.0);
                    Error::from_string(
                        "failed to mint device token",
                        StatusCode::INTERNAL_SERVER_ERROR,
                    )
                })?;
                Ok(PairDeviceResponse::Paired(Json(PairDeviceOutput::Paired(
                    PairedDevice { access_token },
                ))))
            }
            // No record exists yet — nobody's confirmed this code. Keep
            // polling; this is the expected steady state, not a failure.
            Err(dao::DaoError::NotFound(_)) => Ok(PairDeviceResponse::Pending(Json(
                PairDeviceOutput::Pending(PendingPairing {}),
            ))),
            // A record exists but is already claimed or has expired since
            // being confirmed — terminal, unlike the above.
            Err(dao::DaoError::Conflict(_)) => {
                Ok(PairDeviceResponse::InvalidCode(Json(ApiError::new(
                    ApiErrorKind::InvalidCode,
                    "pairing code already used or expired",
                ))))
            }
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// List the devices paired to the caller's account (see
    /// `dao::paired_device`) — the "manage paired devices" screen's data
    /// source. Full access only (`require_uid`, not `require_uid_scoped`):
    /// a paired device's own live-scoring-scoped token can't call this,
    /// only the real, logged-in account owner can see/manage what's
    /// paired to them.
    #[oai(
        path = "/devices/paired",
        method = "get",
        operation_id = "list_paired_devices"
    )]
    async fn list_paired_devices(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<ListPairedDevicesResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Listing paired devices for {uid}");
        let records = dao.list_paired_devices(&uid).await.map_err(dao_internal)?;
        let devices = records
            .into_iter()
            .map(|r| PairedDeviceInfo {
                device_sub: r.device_sub,
                paired_at: r.paired_at,
                model: r.model,
                last_used_at: r.last_used_at,
            })
            .collect();
        Ok(ListPairedDevicesResponse::Devices(Json(devices)))
    }

    /// Revoke a paired device — deletes its `AUTH#<device_sub>` guard
    /// along with its `PairedDeviceRecord`, atomically, so any
    /// already-minted device token for it stops resolving to a user the
    /// instant this returns (no separate blocklist — see
    /// `dao::paired_device::revoke_paired_device`). Full access only, same
    /// reasoning as `list_paired_devices`.
    #[oai(
        path = "/devices/paired/:device_sub",
        method = "delete",
        operation_id = "revoke_paired_device"
    )]
    async fn revoke_paired_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(device_sub): Path<String>,
    ) -> Result<RevokePairedDeviceResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Revoking paired device {device_sub} for {uid}");
        match dao.revoke_paired_device(&uid, &device_sub).await {
            Ok(()) => Ok(RevokePairedDeviceResponse::Ok),
            Err(dao::DaoError::NotFound(_)) => Ok(RevokePairedDeviceResponse::NotFound(PlainText(
                "device not paired to this account".into(),
            ))),
            Err(e) => Err(dao_internal(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poem::IntoResponse;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn pairing_preserves_watch_status_and_top_level_token() {
        for (reply, status, body) in [
            (
                PairDeviceResponse::Pending(Json(PairDeviceOutput::Pending(PendingPairing {}))),
                StatusCode::ACCEPTED,
                json!({"status":"pending"}),
            ),
            (
                PairDeviceResponse::Paired(Json(PairDeviceOutput::Paired(PairedDevice {
                    access_token: "token".into(),
                }))),
                StatusCode::OK,
                json!({"status":"paired", "access_token":"token"}),
            ),
            (
                PairDeviceResponse::InvalidCode(Json(ApiError::new(
                    ApiErrorKind::InvalidCode,
                    "expired",
                ))),
                StatusCode::BAD_REQUEST,
                json!({"kind":"invalid_code", "message":"expired"}),
            ),
        ] {
            let response = reply.into_response();
            assert_eq!(response.status(), status);
            assert!(
                response
                    .content_type()
                    .unwrap()
                    .starts_with("application/json")
            );
            assert_eq!(
                response.into_body().into_json::<Value>().await.unwrap(),
                body
            );
        }
    }
}
