//! Manage-paired-devices: list + revoke.
//!
//! `PairedDeviceRecord` (`USER#<uid>` / `PAIREDDEV#<device_sub>`) is written
//! once, in `device_pairing::claim_device_pairing_code`'s own transaction,
//! the moment a pairing is actually claimed — this module never creates one
//! itself, only reads and deletes. It exists purely for the account owner's
//! benefit (see it, revoke it); the real credential is the
//! `AUTH#<device_sub>` guard (`Pk::AuthGuard`), which `revoke_paired_device`
//! deletes in the same transaction as the record itself, so a revoked
//! device's token stops resolving immediately — no separate blocklist
//! needed, same as how every other `AUTH#<sub>` guard in this table works.

use aws_sdk_dynamodb::types::{Delete, TransactWriteItem};

use super::client::Dao;
use super::error::{DaoError, DaoResult};
use super::item::{ATTR_PK, from_item, s};
use super::keys::{Pk, Sk};
use super::records::PairedDeviceRecord;

pub const TYPE_PAIRED_DEVICE: &str = "paired_device";
pub const TYPE_PAIRED_DEVICE_HW: &str = "paired_device_hw";

/// Generous cap on a single `list_paired_devices` page — unlike push-token
/// registration (`MAX_DEVICES_PER_USER`), nothing enforces this at write
/// time today: pairing a device takes a fresh QR scan/code and an
/// already-logged-in confirmation each time, which is enough friction that
/// a real account pairing anywhere near this many is implausible. Revisit
/// (an enforced cap + pagination) if that assumption ever stops holding.
const MAX_PAIRED_DEVICES_PER_USER: u32 = 50;

impl Dao {
    /// List every device paired to a user's account. Unpaginated — see
    /// [`MAX_PAIRED_DEVICES_PER_USER`]'s doc comment on why one page is
    /// expected to always be enough today.
    pub async fn list_paired_devices(&self, user_id: &str) -> DaoResult<Vec<PairedDeviceRecord>> {
        let page = self
            .query_page(
                self.client
                    .query()
                    .table_name(self.table())
                    .key_condition_expression("#pk = :pk AND begins_with(SK, :sk)")
                    .expression_attribute_names("#pk", ATTR_PK)
                    .expression_attribute_values(":pk", s(Pk::User(user_id.into()).to_string()))
                    .expression_attribute_values(":sk", s(Sk::paired_device_prefix())),
                None,
                MAX_PAIRED_DEVICES_PER_USER,
            )
            .await?;
        Ok(page.items)
    }

    /// Best-effort "last used" stamp for a paired device, written at most
    /// once per `min_interval_secs`-ish window (callers pass the cutoff
    /// timestamp) so a chatty watch doesn't write on every request. Silent
    /// no-op when the record is missing or was touched after `cutoff`.
    pub async fn touch_paired_device(
        &self,
        user_id: &str,
        device_sub: &str,
        now: &str,
        cutoff: &str,
    ) -> DaoResult<()> {
        let r = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::User(user_id.into()).to_string()))
            .key("SK", s(Sk::PairedDevice(device_sub.into()).to_string()))
            .update_expression("SET last_used_at = :now")
            .condition_expression(
                "attribute_exists(#pk) AND (attribute_not_exists(last_used_at) OR last_used_at < :cutoff)",
            )
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_values(":now", s(now))
            .expression_attribute_values(":cutoff", s(cutoff))
            .send()
            .await;
        match r {
            Ok(_) => Ok(()),
            Err(e) => {
                let is_cond = matches!(
                    &e,
                    aws_sdk_dynamodb::error::SdkError::ServiceError(se)
                        if se.err().is_conditional_check_failed_exception()
                );
                if is_cond {
                    Ok(())
                } else {
                    Err(DaoError::Dynamo(e.to_string()))
                }
            }
        }
    }

    /// Revoke a paired device: deletes its `PairedDeviceRecord` and its
    /// `AUTH#<device_sub>` guard atomically, so an already-minted device
    /// token stops resolving to a user the instant this returns. `NotFound`
    /// if this exact device isn't paired to this user (already revoked,
    /// never was, or belongs to someone else) — deliberately not
    /// idempotent, same reasoning as `delete_device` (push tokens): a
    /// revoke that silently no-ops on the wrong id is worth surfacing, not
    /// swallowing.
    pub async fn revoke_paired_device(&self, user_id: &str, device_sub: &str) -> DaoResult<()> {
        let hardware_id = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::User(user_id.into()).to_string()))
            .key("SK", s(Sk::PairedDevice(device_sub.into()).to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?
            .item
            .map(from_item::<PairedDeviceRecord>)
            .transpose()?
            .and_then(|r| r.hardware_id);

        let delete_record = Delete::builder()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::User(user_id.into()).to_string()))
            .key("SK", s(Sk::PairedDevice(device_sub.into()).to_string()))
            .condition_expression("attribute_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;

        // Unconditional — this only ever runs alongside `delete_record`
        // above in the same transaction, and that one's own condition is
        // what actually confirms this device belongs to `user_id` (the
        // record only exists under *this* user's partition if it does).
        // A stale/forged `device_sub` that isn't paired to this user simply
        // fails `delete_record`'s condition and rolls the whole transaction
        // back, so this never fires without that check having passed.
        let delete_guard = Delete::builder()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::AuthGuard(device_sub.into()).to_string()))
            .key("SK", s(Sk::Guard.to_string()))
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;

        let result = self
            .client
            .transact_write_items()
            .transact_items(TransactWriteItem::builder().delete(delete_record).build())
            .transact_items(TransactWriteItem::builder().delete(delete_guard).build())
            .send()
            .await;

        if let (true, Some(hw)) = (result.is_ok(), hardware_id) {
            // Tidy up the hardware-id lookup, but only if it still points at
            // this device (a re-pairing may already have moved it). Best
            // effort: a leftover lookup is harmless.
            let _ = self
                .client
                .delete_item()
                .table_name(self.table())
                .key(ATTR_PK, s(Pk::User(user_id.into()).to_string()))
                .key("SK", s(Sk::PairedDeviceHw(hw).to_string()))
                .condition_expression("device_sub = :sub")
                .expression_attribute_values(":sub", s(device_sub))
                .send()
                .await;
        }

        match result {
            Ok(_) => Ok(()),
            Err(e) if super::is_transaction_conditional_failure(&e) => Err(DaoError::NotFound(
                format!("paired device {device_sub} for user {user_id}"),
            )),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }
}
