//! "Connect YouTube": a standalone Google OAuth2 flow granting YouTube
//! access, independent of how someone logs into Agon (Supabase email/
//! password today — see the design doc, "Google sign-in and the YouTube
//! scope"). The routes are registered in `api::routes`.
//!
//! Flow: `agon_ui` opens `connect_url`'s URL in a popup/redirect; Google
//! bounces the user back to a page in `agon_ui` with a `code` query param;
//! that page calls `POST /youtube/connect` with the code, which is this
//! module's only handler that talks to Google's token endpoint. Nothing
//! here ever sees the user's Agon password or vice versa.
//!
//! Uploading a match recording: the browser can't hold a long-lived Google
//! credential, so `POST /matches/:id/video/upload-session` starts a resumable
//! upload server-side with the user's stored refresh token and hands the
//! browser only the one-off upload URL. The browser sends the video straight
//! to Google, then registers the finished upload with `POST
//! /matches/:id/video`, where the video is checked to be on the caller's own
//! channel before it is attached to the match.
//!
//! What's NOT built yet (Phase 2, native-app-gated — see the design doc):
//! creating a live broadcast with the stored refresh token.

use openssl::rand::rand_bytes;
use openssl::symm::{Cipher, decrypt_aead, encrypt_aead};
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, Enum, Object, OpenApi, Union};
use serde::Deserialize;

use agon_services_core::dao;
use agon_services_core::dao::records::{
    MatchVideoRecord, MatchVideoSource as RecordSource, MatchVideoStatus, YoutubeConnectionRecord,
};

use crate::access::AuthSchema;
use crate::access::require_uid;
use crate::mapping::dao_internal;

pub struct YoutubeApi;

const YOUTUBE_SCOPE: &str = "https://www.googleapis.com/auth/youtube";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const YOUTUBE_CHANNELS_URL: &str =
    "https://www.googleapis.com/youtube/v3/channels?part=snippet&mine=true";
const YOUTUBE_UPLOAD_URL: &str = "https://www.googleapis.com/upload/youtube/v3/videos\
     ?uploadType=resumable&part=snippet,status";
const YOUTUBE_VIDEOS_URL: &str = "https://www.googleapis.com/youtube/v3/videos";
/// YouTube's cap on a video title.
const MAX_TITLE_CHARS: usize = 100;

/// Google OAuth client config, loaded once at startup. `None` (via
/// `from_env`) means YouTube connection isn't configured on this
/// deployment — every handler below reports that as 503 rather than
/// failing confusingly partway through a flow, the same convention
/// `auth::DeviceTokenSigner::from_env` uses for device pairing.
#[derive(Clone)]
pub struct GoogleOAuthConfig {
    client_id: String,
    client_secret: String,
    /// Where Google redirects back to after consent — an `agon_ui` page,
    /// not this service (this service never receives Google's redirect
    /// directly; `agon_ui` reads the `code` off its own URL and calls
    /// `POST /youtube/connect` with it).
    redirect_uri: String,
    http: reqwest::Client,
}

impl GoogleOAuthConfig {
    pub fn from_env() -> Option<Self> {
        let client_id = std::env::var("GOOGLE_OAUTH_CLIENT_ID").ok()?;
        let client_secret = std::env::var("GOOGLE_OAUTH_CLIENT_SECRET").ok()?;
        let redirect_uri = std::env::var("GOOGLE_OAUTH_REDIRECT_URI").ok()?;
        Some(Self {
            client_id,
            client_secret,
            redirect_uri,
            http: reqwest::Client::new(),
        })
    }

    fn consent_url(&self) -> String {
        url::Url::parse_with_params(
            "https://accounts.google.com/o/oauth2/v2/auth",
            &[
                ("client_id", self.client_id.as_str()),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("response_type", "code"),
                ("scope", YOUTUBE_SCOPE),
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("include_granted_scopes", "true"),
            ],
        )
        .expect("static base URL always parses")
        .to_string()
    }
}

#[derive(Deserialize)]
struct GoogleTokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    scope: String,
}

#[derive(Deserialize)]
struct YoutubeChannelsResponse {
    items: Vec<YoutubeChannelItem>,
}

#[derive(Deserialize)]
struct YoutubeChannelItem {
    id: String,
    snippet: YoutubeChannelSnippet,
}

#[derive(Deserialize)]
struct YoutubeChannelSnippet {
    title: String,
}

/// Encrypts/decrypts refresh tokens at rest (AES-256-GCM). The DAO stores
/// only what this produces — an opaque base64 blob — and never sees the
/// key or the plaintext. `None` (via `from_env`) means YouTube connection
/// isn't configured, same as `GoogleOAuthConfig`.
#[derive(Clone)]
pub struct TokenCipher {
    key: Vec<u8>,
}

const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

impl TokenCipher {
    /// Reads `AGON_YOUTUBE_TOKEN_KEY`: base64, must decode to exactly 32
    /// bytes (AES-256's key size). Deliberately `None`, not a panic, on a
    /// missing/malformed key — a misconfigured deployment should report
    /// "not configured" (503) rather than fail to start.
    pub fn from_env() -> Option<Self> {
        let encoded = std::env::var("AGON_YOUTUBE_TOKEN_KEY").ok()?;
        let key =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded).ok()?;
        if key.len() != 32 {
            return None;
        }
        Some(Self { key })
    }

    /// Encrypts `plaintext`, returning `base64(nonce || tag || ciphertext)`.
    /// A fresh random nonce every call (GCM requires never reusing a nonce
    /// under the same key) — prepended rather than stored separately so
    /// the DAO's `encrypted_refresh_token` stays a single opaque string.
    fn encrypt(&self, plaintext: &str) -> Result<String, openssl::error::ErrorStack> {
        let mut nonce = [0u8; NONCE_LEN];
        rand_bytes(&mut nonce)?;
        let mut tag = [0u8; TAG_LEN];
        let ciphertext = encrypt_aead(
            Cipher::aes_256_gcm(),
            &self.key,
            Some(&nonce),
            &[],
            plaintext.as_bytes(),
            &mut tag,
        )?;
        let mut blob = Vec::with_capacity(NONCE_LEN + TAG_LEN + ciphertext.len());
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&tag);
        blob.extend_from_slice(&ciphertext);
        Ok(base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            blob,
        ))
    }

    fn decrypt(&self, blob: &str) -> Option<String> {
        let bytes =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, blob).ok()?;
        if bytes.len() < NONCE_LEN + TAG_LEN {
            return None;
        }
        let (nonce, rest) = bytes.split_at(NONCE_LEN);
        let (tag, ciphertext) = rest.split_at(TAG_LEN);
        let plaintext = decrypt_aead(
            Cipher::aes_256_gcm(),
            &self.key,
            Some(nonce),
            &[],
            ciphertext,
            tag,
        )
        .ok()?;
        String::from_utf8(plaintext).ok()
    }
}

/// Who can see a match's video on YouTube. `private` is deliberately absent:
/// a private video can't be embedded for the other people in the match.
#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
#[oai(rename_all = "snake_case")]
enum VideoPrivacy {
    /// Anyone with the link can watch; not listed on the channel.
    Unlisted,
    Public,
}

impl VideoPrivacy {
    fn as_youtube(self) -> &'static str {
        match self {
            VideoPrivacy::Unlisted => "unlisted",
            VideoPrivacy::Public => "public",
        }
    }
}

#[derive(Object)]
struct UploadSessionInput {
    privacy: VideoPrivacy,
    /// Shown as the video's title on YouTube. Trimmed and cut to YouTube's
    /// 100-character limit.
    title: String,
    /// The recording's MIME type, e.g. `video/webm`.
    content_type: String,
    /// The recording's size in bytes.
    content_length: u64,
}

#[derive(Object)]
struct UploadSession {
    /// A one-off URL the browser uploads the video to. It needs no other
    /// credential and works only for this video.
    upload_url: String,
}

#[derive(Object)]
struct AddYoutubeVideoInput {
    /// The id YouTube returned when the upload finished.
    video_id: String,
}

/// A video to add to a match, by where it is hosted.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
enum AddMatchVideoInput {
    Youtube(AddYoutubeVideoInput),
}

#[derive(Enum, Clone, Copy, PartialEq, Eq, Debug)]
#[oai(rename_all = "snake_case")]
enum MatchVideoState {
    Processing,
    Ready,
    Failed,
}

impl From<MatchVideoStatus> for MatchVideoState {
    fn from(s: MatchVideoStatus) -> Self {
        match s {
            MatchVideoStatus::Processing => MatchVideoState::Processing,
            MatchVideoStatus::Ready => MatchVideoState::Ready,
            MatchVideoStatus::Failed => MatchVideoState::Failed,
        }
    }
}

#[derive(Object)]
struct YoutubeVideoSource {
    video_id: String,
    /// `unlisted`, `public` or `private`. A private video can't be embedded.
    privacy_status: String,
    uploaded_by_user_id: String,
}

/// Where the video is hosted. Today only YouTube.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
enum MatchVideoSource {
    Youtube(YoutubeVideoSource),
}

#[derive(Object)]
struct MatchVideo {
    id: String,
    status: MatchVideoState,
    source: MatchVideoSource,
}

impl From<MatchVideoRecord> for MatchVideo {
    fn from(r: MatchVideoRecord) -> Self {
        let source = match r.source {
            RecordSource::Youtube {
                video_id,
                uploaded_by_user_id,
                privacy_status,
            } => MatchVideoSource::Youtube(YoutubeVideoSource {
                video_id,
                privacy_status,
                uploaded_by_user_id,
            }),
        };
        Self {
            id: r.id,
            status: r.status.into(),
            source,
        }
    }
}

/// What can go wrong on the video endpoints, shared so each handler can use
/// `?` on any step.
#[derive(ApiResponse)]
enum VideoApiError {
    /// Not a match admin, or the video isn't on the caller's own channel.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
    /// No such match, or the match has no video.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
    /// The caller hasn't connected YouTube, or Google no longer accepts the
    /// stored connection (access was revoked); either way they need to
    /// connect again.
    #[oai(status = 409)]
    NotConnected(PlainText<String>),
    /// Google's API failed or refused the request.
    #[oai(status = 502)]
    Google(PlainText<String>),
    /// YouTube isn't configured on this deployment.
    #[oai(status = 503)]
    NotConfigured(PlainText<String>),
    #[oai(status = 500)]
    Internal(PlainText<String>),
}

impl From<poem::Error> for VideoApiError {
    fn from(e: poem::Error) -> Self {
        VideoApiError::Internal(PlainText(e.to_string()))
    }
}

impl From<agon_services_core::dao::DaoError> for VideoApiError {
    fn from(e: agon_services_core::dao::DaoError) -> Self {
        tracing::error!(error = %e, "dao error on match video");
        VideoApiError::Internal(PlainText("internal error".into()))
    }
}

fn google_failed(what: &str, e: impl std::fmt::Display) -> VideoApiError {
    tracing::warn!(error = %e, "{what}");
    VideoApiError::Google(PlainText(format!("{what} failed")))
}

#[derive(Deserialize)]
struct RefreshedToken {
    access_token: String,
}

#[derive(Deserialize)]
struct VideosListResponse {
    items: Vec<VideoItem>,
}

#[derive(Deserialize)]
struct VideoItem {
    snippet: Option<VideoSnippet>,
    status: Option<VideoStatusPart>,
}

#[derive(Deserialize)]
struct VideoSnippet {
    #[serde(rename = "channelId")]
    channel_id: String,
}

#[derive(Deserialize)]
struct VideoStatusPart {
    #[serde(rename = "uploadStatus")]
    upload_status: String,
    #[serde(rename = "privacyStatus")]
    privacy_status: String,
}

/// YouTube's `uploadStatus` as a match video state: `processed` is playable,
/// any of the failure states is final, and everything else is still going.
fn state_for_upload_status(upload_status: &str) -> MatchVideoStatus {
    match upload_status {
        "processed" => MatchVideoStatus::Ready,
        "failed" | "rejected" | "deleted" => MatchVideoStatus::Failed,
        _ => MatchVideoStatus::Processing,
    }
}

fn clean_title(raw: &str) -> String {
    let trimmed = raw.trim();
    let title: String = trimmed.chars().take(MAX_TITLE_CHARS).collect();
    if title.is_empty() {
        "Match recording".into()
    } else {
        title
    }
}

/// The origin Google should allow the browser's upload from: the UI's own,
/// taken from where Google redirects back to after connecting.
fn ui_origin(redirect_uri: &str) -> Option<String> {
    let url = url::Url::parse(redirect_uri).ok()?;
    Some(url.origin().ascii_serialization())
}

/// Everything the video endpoints need from the deployment's configuration.
struct YoutubeServices<'a> {
    oauth: &'a GoogleOAuthConfig,
    cipher: &'a TokenCipher,
}

impl<'a> YoutubeServices<'a> {
    fn new(
        oauth: &'a Option<GoogleOAuthConfig>,
        cipher: &'a Option<TokenCipher>,
    ) -> Result<Self, VideoApiError> {
        match (oauth, cipher) {
            (Some(oauth), Some(cipher)) => Ok(Self { oauth, cipher }),
            _ => Err(VideoApiError::NotConfigured(PlainText(
                "YouTube is not configured on this deployment".into(),
            ))),
        }
    }

    /// A short-lived access token for the user's connection.
    async fn access_token(&self, c: &YoutubeConnectionRecord) -> Result<String, VideoApiError> {
        let refresh_token = self
            .cipher
            .decrypt(&c.encrypted_refresh_token)
            .ok_or_else(|| {
                VideoApiError::Internal(PlainText("stored YouTube token could not be read".into()))
            })?;
        let res = self
            .oauth
            .http
            .post(GOOGLE_TOKEN_URL)
            .form(&[
                ("refresh_token", refresh_token.as_str()),
                ("client_id", self.oauth.client_id.as_str()),
                ("client_secret", self.oauth.client_secret.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(|e| google_failed("refreshing the YouTube token", e))?;
        if res.status() == reqwest::StatusCode::BAD_REQUEST {
            // `invalid_grant`: the user revoked access or it expired.
            return Err(VideoApiError::NotConnected(PlainText(
                "YouTube access was revoked; connect YouTube again".into(),
            )));
        }
        if !res.status().is_success() {
            return Err(google_failed("refreshing the YouTube token", res.status()));
        }
        let token: RefreshedToken = res
            .json()
            .await
            .map_err(|e| google_failed("refreshing the YouTube token", e))?;
        Ok(token.access_token)
    }

    async fn video(
        &self,
        access_token: &str,
        video_id: &str,
    ) -> Result<Option<VideoItem>, VideoApiError> {
        let res = self
            .oauth
            .http
            .get(YOUTUBE_VIDEOS_URL)
            .query(&[("part", "snippet,status"), ("id", video_id)])
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|e| google_failed("looking up the video", e))?;
        if !res.status().is_success() {
            return Err(google_failed("looking up the video", res.status()));
        }
        let list: VideosListResponse = res
            .json()
            .await
            .map_err(|e| google_failed("looking up the video", e))?;
        Ok(list.items.into_iter().next())
    }
}

/// Re-checks a processing YouTube video with YouTube and saves any change. A
/// failed check just leaves the last known state.
async fn refresh_youtube_video(
    dao: &dao::Dao,
    youtube: &YoutubeServices<'_>,
    record: &mut MatchVideoRecord,
) -> Result<(), VideoApiError> {
    let RecordSource::Youtube {
        video_id,
        uploaded_by_user_id,
        privacy_status,
    } = &mut record.source;
    let Some(connection) = dao.get_youtube_connection(uploaded_by_user_id).await? else {
        return Ok(());
    };
    let Ok(access_token) = youtube.access_token(&connection).await else {
        return Ok(());
    };
    let Ok(found) = youtube.video(&access_token, video_id).await else {
        return Ok(());
    };
    let (status, privacy) = match found.and_then(|v| v.status) {
        Some(s) => (state_for_upload_status(&s.upload_status), s.privacy_status),
        None => (MatchVideoStatus::Failed, privacy_status.clone()),
    };
    if status != record.status || privacy != *privacy_status {
        *privacy_status = privacy;
        record.status = status;
        record.updated_at = chrono::Utc::now().to_rfc3339();
        dao.put_match_video(record).await?;
    }
    Ok(())
}

async fn require_connection(
    dao: &dao::Dao,
    uid: &str,
) -> Result<YoutubeConnectionRecord, VideoApiError> {
    dao.get_youtube_connection(uid)
        .await?
        .ok_or_else(|| VideoApiError::NotConnected(PlainText("connect YouTube first".into())))
}

async fn require_match_admin(
    dao: &dao::Dao,
    match_id: &str,
    uid: &str,
) -> Result<(), VideoApiError> {
    let agg = dao
        .get_match(match_id)
        .await?
        .ok_or_else(|| VideoApiError::NotFound(PlainText("match not found".into())))?;
    if !crate::permissions::caller_is_match_admin(dao, &agg, uid).await? {
        return Err(VideoApiError::Forbidden(PlainText(
            "only a match admin can manage this match's video".into(),
        )));
    }
    Ok(())
}

#[derive(Object)]
struct YoutubeConnectUrl {
    url: String,
}

#[derive(Object)]
struct YoutubeConnectInput {
    /// The `code` query param Google redirected `agon_ui` back with.
    code: String,
}

#[derive(Object)]
struct YoutubeConnectionStatus {
    connected: bool,
    channel_title: Option<String>,
}

#[derive(ApiResponse)]
enum YoutubeConnectUrlResponse {
    #[oai(status = 200)]
    Ok(Json<YoutubeConnectUrl>),

    /// YouTube connection isn't configured on this deployment (missing
    /// `GOOGLE_OAUTH_*` env vars — see `GoogleOAuthConfig::from_env`).
    #[oai(status = 503)]
    NotConfigured(PlainText<String>),
}

#[derive(ApiResponse)]
enum YoutubeConnectResponse {
    #[oai(status = 200)]
    Ok(Json<YoutubeConnectionStatus>),

    /// Google didn't return a refresh token — happens if the user has
    /// already granted this app offline access before and Google's consent
    /// screen was skipped. The client should send the user back through
    /// Google's "remove access" flow for this app, then retry.
    #[oai(status = 400)]
    NoRefreshToken(PlainText<String>),

    /// The code exchange or the channel lookup failed against Google's API.
    #[oai(status = 502)]
    GoogleError(PlainText<String>),

    #[oai(status = 503)]
    NotConfigured(PlainText<String>),
}

#[derive(ApiResponse)]
enum YoutubeConnectionStatusResponse {
    #[oai(status = 200)]
    Ok(Json<YoutubeConnectionStatus>),
}

#[OpenApi]
impl YoutubeApi {
    /// The Google consent URL to send the user to. Doesn't itself require
    /// auth beyond being a logged-in Agon user — the uid isn't embedded in
    /// this URL at all; `POST /youtube/connect` resolves it fresh from the
    /// caller's own bearer token.
    #[oai(
        path = "/youtube/connect-url",
        method = "get",
        operation_id = "youtube_connect_url"
    )]
    async fn youtube_connect_url(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(oauth): Data<&Option<GoogleOAuthConfig>>,
        AuthSchema(jwt): AuthSchema,
    ) -> poem::Result<YoutubeConnectUrlResponse> {
        require_uid(dao, &jwt).await?;
        let Some(oauth) = oauth else {
            return Ok(YoutubeConnectUrlResponse::NotConfigured(PlainText(
                "YouTube connection is not configured on this deployment".into(),
            )));
        };
        Ok(YoutubeConnectUrlResponse::Ok(Json(YoutubeConnectUrl {
            url: oauth.consent_url(),
        })))
    }

    /// Exchange an OAuth code for tokens, look up the connected channel,
    /// and store the (encrypted) refresh token against the caller.
    /// Reconnecting (e.g. a different Google account) overwrites the
    /// previous connection.
    #[oai(
        path = "/youtube/connect",
        method = "post",
        operation_id = "youtube_connect"
    )]
    async fn youtube_connect(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(oauth): Data<&Option<GoogleOAuthConfig>>,
        Data(cipher): Data<&Option<TokenCipher>>,
        AuthSchema(jwt): AuthSchema,
        Json(input): Json<YoutubeConnectInput>,
    ) -> poem::Result<YoutubeConnectResponse> {
        let uid = require_uid(dao, &jwt).await?;
        let (Some(oauth), Some(cipher)) = (oauth, cipher) else {
            return Ok(YoutubeConnectResponse::NotConfigured(PlainText(
                "YouTube connection is not configured on this deployment".into(),
            )));
        };

        let token_res = oauth
            .http
            .post(GOOGLE_TOKEN_URL)
            .form(&[
                ("code", input.code.as_str()),
                ("client_id", oauth.client_id.as_str()),
                ("client_secret", oauth.client_secret.as_str()),
                ("redirect_uri", oauth.redirect_uri.as_str()),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await
            .map_err(google_error)?;
        if !token_res.status().is_success() {
            let status = token_res.status();
            let body = token_res.text().await.unwrap_or_default();
            tracing::warn!(%status, %body, "token exchange failed");
            return Ok(YoutubeConnectResponse::GoogleError(PlainText(format!(
                "token exchange failed: {body}"
            ))));
        }
        let token: GoogleTokenResponse = token_res.json().await.map_err(google_error)?;
        let Some(refresh_token) = token.refresh_token else {
            return Ok(YoutubeConnectResponse::NoRefreshToken(PlainText(
                "Google did not return a refresh token \u{2014} remove this app's access in your \
                 Google account and try connecting again"
                    .into(),
            )));
        };

        let channels_res = oauth
            .http
            .get(YOUTUBE_CHANNELS_URL)
            .bearer_auth(&token.access_token)
            .send()
            .await
            .map_err(google_error)?;
        if !channels_res.status().is_success() {
            let status = channels_res.status();
            let body = channels_res.text().await.unwrap_or_default();
            tracing::warn!(%status, %body, "channel lookup failed");
            return Ok(YoutubeConnectResponse::GoogleError(PlainText(format!(
                "channel lookup failed: {body}"
            ))));
        }
        let channels: YoutubeChannelsResponse = channels_res.json().await.map_err(google_error)?;
        let Some(channel) = channels.items.into_iter().next() else {
            tracing::warn!("no YouTube channel found on this Google account");
            return Ok(YoutubeConnectResponse::GoogleError(PlainText(
                "no YouTube channel found on this Google account".into(),
            )));
        };

        let encrypted_refresh_token = cipher.encrypt(&refresh_token).map_err(|e| {
            poem::Error::from_string(
                format!("failed to encrypt refresh token: {e}"),
                poem::http::StatusCode::INTERNAL_SERVER_ERROR,
            )
        })?;

        let record = YoutubeConnectionRecord {
            user_id: uid,
            channel_id: channel.id,
            channel_title: channel.snippet.title.clone(),
            encrypted_refresh_token,
            scope: token.scope,
            connected_at: chrono::Utc::now().to_rfc3339(),
        };
        dao.upsert_youtube_connection(&record)
            .await
            .map_err(dao_internal)?;

        Ok(YoutubeConnectResponse::Ok(Json(YoutubeConnectionStatus {
            connected: true,
            channel_title: Some(channel.snippet.title),
        })))
    }

    /// Whether the caller has a YouTube connection, and which channel —
    /// for the settings page's "Connected as {channel}" UI.
    #[oai(
        path = "/youtube/connection",
        method = "get",
        operation_id = "youtube_connection"
    )]
    async fn youtube_connection(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt): AuthSchema,
    ) -> poem::Result<YoutubeConnectionStatusResponse> {
        let uid = require_uid(dao, &jwt).await?;
        let connection = dao
            .get_youtube_connection(&uid)
            .await
            .map_err(dao_internal)?;
        Ok(YoutubeConnectionStatusResponse::Ok(Json(
            YoutubeConnectionStatus {
                connected: connection.is_some(),
                channel_title: connection.map(|c| c.channel_title),
            },
        )))
    }

    /// Starts a resumable upload of a match recording to the caller's own
    /// YouTube channel and returns the one-off URL to send the video to.
    /// Match admins only; the caller must have connected YouTube.
    #[oai(
        path = "/matches/:match_id/videos/youtube/upload-session",
        method = "post",
        operation_id = "create_video_upload_session"
    )]
    async fn create_video_upload_session(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(oauth): Data<&Option<GoogleOAuthConfig>>,
        Data(cipher): Data<&Option<TokenCipher>>,
        AuthSchema(jwt): AuthSchema,
        Path(match_id): Path<String>,
        Json(input): Json<UploadSessionInput>,
    ) -> Result<Json<UploadSession>, VideoApiError> {
        let uid = require_uid(dao, &jwt).await?;
        let youtube = YoutubeServices::new(oauth, cipher)?;
        require_match_admin(dao, &match_id, &uid).await?;
        let connection = require_connection(dao, &uid).await?;
        let access_token = youtube.access_token(&connection).await?;

        let mut request = youtube
            .oauth
            .http
            .post(YOUTUBE_UPLOAD_URL)
            .bearer_auth(&access_token)
            .header("X-Upload-Content-Length", input.content_length.to_string())
            .header("X-Upload-Content-Type", &input.content_type)
            .json(&serde_json::json!({
                "snippet": { "title": clean_title(&input.title) },
                "status": {
                    "privacyStatus": input.privacy.as_youtube(),
                    "selfDeclaredMadeForKids": false,
                },
            }));
        // With the UI's origin on the start request, Google lets the browser
        // upload to the returned URL (CORS).
        if let Some(origin) = ui_origin(&youtube.oauth.redirect_uri) {
            request = request.header("Origin", origin);
        }
        let res = request
            .send()
            .await
            .map_err(|e| google_failed("starting the upload", e))?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            tracing::warn!(%status, %body, "starting the YouTube upload failed");
            return Err(VideoApiError::Google(PlainText(
                "starting the upload failed".into(),
            )));
        }
        let upload_url = res
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| google_failed("starting the upload", "no upload URL returned"))?;
        Ok(Json(UploadSession { upload_url }))
    }

    /// Adds a video to the match. A YouTube video must be on the caller's
    /// connected channel. Adding one that's already on the match returns it.
    #[oai(
        path = "/matches/:match_id/videos",
        method = "post",
        operation_id = "register_match_video"
    )]
    async fn register_match_video(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(oauth): Data<&Option<GoogleOAuthConfig>>,
        Data(cipher): Data<&Option<TokenCipher>>,
        AuthSchema(jwt): AuthSchema,
        Path(match_id): Path<String>,
        Json(input): Json<AddMatchVideoInput>,
    ) -> Result<Json<MatchVideo>, VideoApiError> {
        let AddMatchVideoInput::Youtube(input) = input;
        let uid = require_uid(dao, &jwt).await?;
        let youtube = YoutubeServices::new(oauth, cipher)?;
        require_match_admin(dao, &match_id, &uid).await?;
        let connection = require_connection(dao, &uid).await?;
        let access_token = youtube.access_token(&connection).await?;

        let video = youtube
            .video(&access_token, &input.video_id)
            .await?
            .ok_or_else(|| VideoApiError::NotFound(PlainText("video not found".into())))?;
        let (Some(snippet), Some(status)) = (video.snippet, video.status) else {
            return Err(google_failed("looking up the video", "incomplete response"));
        };
        if snippet.channel_id != connection.channel_id {
            return Err(VideoApiError::Forbidden(PlainText(
                "that video isn't on your connected channel".into(),
            )));
        }

        // Registering the same YouTube video twice keeps the one record.
        let existing = dao.list_match_videos(&match_id).await?;
        if let Some(found) = existing.into_iter().find(|v| {
            matches!(&v.source, RecordSource::Youtube { video_id, .. } if *video_id == input.video_id)
        }) {
            return Ok(Json(found.into()));
        }

        let now = chrono::Utc::now().to_rfc3339();
        let record = MatchVideoRecord {
            id: agon_services_core::id::new_id(),
            match_id,
            status: state_for_upload_status(&status.upload_status),
            source: RecordSource::Youtube {
                video_id: input.video_id,
                uploaded_by_user_id: uid,
                privacy_status: status.privacy_status,
            },
            created_at: now.clone(),
            updated_at: now,
        };
        dao.put_match_video(&record).await?;
        Ok(Json(record.into()))
    }

    /// The match's videos, oldest first. Any still processing on YouTube are
    /// checked with YouTube and returned in their latest state.
    #[oai(
        path = "/matches/:match_id/videos",
        method = "get",
        operation_id = "list_match_videos"
    )]
    async fn list_match_videos(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(oauth): Data<&Option<GoogleOAuthConfig>>,
        Data(cipher): Data<&Option<TokenCipher>>,
        AuthSchema(jwt): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<Json<Vec<MatchVideo>>, VideoApiError> {
        require_uid(dao, &jwt).await?;
        let mut out = Vec::new();
        for mut record in dao.list_match_videos(&match_id).await? {
            if record.status == MatchVideoStatus::Processing
                && let Ok(youtube) = YoutubeServices::new(oauth, cipher)
            {
                refresh_youtube_video(dao, &youtube, &mut record).await?;
            }
            out.push(record.into());
        }
        Ok(Json(out))
    }

    /// Removes a video from the match. It stays wherever it is hosted (a
    /// YouTube video stays on the owner's channel). Match admins only.
    #[oai(
        path = "/matches/:match_id/videos/:video_id",
        method = "delete",
        operation_id = "delete_match_video"
    )]
    async fn delete_match_video(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt): AuthSchema,
        Path(match_id): Path<String>,
        Path(video_id): Path<String>,
    ) -> Result<PlainText<String>, VideoApiError> {
        let uid = require_uid(dao, &jwt).await?;
        require_match_admin(dao, &match_id, &uid).await?;
        dao.delete_match_video(&match_id, &video_id).await?;
        Ok(PlainText("removed".into()))
    }

    /// Disconnect YouTube. Doesn't revoke the grant on Google's side (the
    /// user can do that from their Google account) — just stops Agon from
    /// being able to use it.
    #[oai(
        path = "/youtube/connection",
        method = "delete",
        operation_id = "youtube_disconnect"
    )]
    async fn youtube_disconnect(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt): AuthSchema,
    ) -> poem::Result<PlainText<String>> {
        let uid = require_uid(dao, &jwt).await?;
        dao.delete_youtube_connection(&uid)
            .await
            .map_err(dao_internal)?;
        Ok(PlainText("disconnected".into()))
    }
}

fn google_error(e: reqwest::Error) -> poem::Error {
    poem::Error::from_string(
        format!("request to Google failed: {e}"),
        poem::http::StatusCode::BAD_GATEWAY,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher() -> TokenCipher {
        TokenCipher { key: vec![7u8; 32] }
    }

    #[test]
    fn encrypt_then_decrypt_round_trips() {
        let c = cipher();
        let blob = c.encrypt("a-real-refresh-token").unwrap();
        assert_eq!(c.decrypt(&blob).unwrap(), "a-real-refresh-token");
    }

    #[test]
    fn two_encryptions_of_the_same_plaintext_differ() {
        // Different random nonces each call -> different ciphertext, even
        // for the same input. A non-random/reused nonce would be a real
        // vulnerability for GCM, so this is worth pinning down in a test.
        let c = cipher();
        assert_ne!(
            c.encrypt("same-token").unwrap(),
            c.encrypt("same-token").unwrap()
        );
    }

    #[test]
    fn tampered_ciphertext_fails_to_decrypt() {
        let c = cipher();
        let mut blob = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            c.encrypt("a-real-refresh-token").unwrap(),
        )
        .unwrap();
        let last = blob.len() - 1;
        blob[last] ^= 0xFF;
        let tampered = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, blob);
        assert!(c.decrypt(&tampered).is_none());
    }

    #[test]
    fn upload_status_maps_to_video_state() {
        assert_eq!(
            state_for_upload_status("processed"),
            MatchVideoStatus::Ready
        );
        assert_eq!(
            state_for_upload_status("uploaded"),
            MatchVideoStatus::Processing
        );
        for failed in ["failed", "rejected", "deleted"] {
            assert_eq!(state_for_upload_status(failed), MatchVideoStatus::Failed);
        }
    }

    #[test]
    fn titles_are_trimmed_capped_and_never_empty() {
        assert_eq!(clean_title("  Sunday five-a-side  "), "Sunday five-a-side");
        assert_eq!(
            clean_title(&"x".repeat(150)).chars().count(),
            MAX_TITLE_CHARS
        );
        assert_eq!(clean_title("   "), "Match recording");
    }

    #[test]
    fn upload_origin_is_the_uis_origin() {
        assert_eq!(
            ui_origin("https://get-agon.com/settings/youtube").as_deref(),
            Some("https://get-agon.com")
        );
        assert_eq!(
            ui_origin("http://localhost:5173/settings/youtube").as_deref(),
            Some("http://localhost:5173")
        );
        assert!(ui_origin("not a url").is_none());
    }

    #[test]
    fn from_env_is_none_when_unconfigured() {
        // SAFETY: test-only, no other test in this process reads this var
        // concurrently.
        unsafe {
            std::env::remove_var("AGON_YOUTUBE_TOKEN_KEY");
        }
        assert!(TokenCipher::from_env().is_none());
    }
}
