import Toybox.Lang;
import Toybox.Application;

//! A plain `const` declared inside a class isn't reachable from that same
//! class's own `static function`s — not bare (no `self` in a static
//! function) and not even as `DeviceAuth.STORAGE_KEY_ACCESS_TOKEN` (real
//! compiler errors on both: "Cannot find symbol ':STORAGE_KEY_ACCESS_TOKEN'
//! on type 'self'", then "...on type '$.DeviceAuth'"). File-scope consts
//! (outside any class) don't have this problem — same pattern
//! MatchPickerView.mc's `MAX_MATCH_ITEMS` already uses successfully.
const DEVICE_AUTH_STORAGE_KEY_ACCESS_TOKEN = "device_access_token";

//! Persists the device's own access token — the credential
//! `POST /devices/pair` hands back once someone confirms this watch's
//! pairing code (see PairingView, agon_service's `PairDeviceOutput`).
//! Once this exists, `agonApp.getInitialView()` skips straight past
//! PairingView to the sport picker on every future launch. When the server
//! stops accepting the token (revoked, or minted by another deployment),
//! MatchPickerView clears it and the watch goes back to PairingView.
class DeviceAuth {

    static function getAccessToken() as String or Null {
        return Application.Storage.getValue(DEVICE_AUTH_STORAGE_KEY_ACCESS_TOKEN);
    }

    //! Forgets the stored token so the next launch (or `agonApp.onUnpaired`)
    //! shows PairingView again.
    static function clearAccessToken() as Void {
        Application.Storage.deleteValue(DEVICE_AUTH_STORAGE_KEY_ACCESS_TOKEN);
    }

    static function setAccessToken(token as String) as Void {
        Application.Storage.setValue(DEVICE_AUTH_STORAGE_KEY_ACCESS_TOKEN, token);
    }
}
