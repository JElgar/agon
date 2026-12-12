// The service is currently mock-backed: error response variants and the cricket
// score aggregator are part of the intended API surface but aren't constructed
// until the real DAO is wired in, so dead_code is expected for now. The enum/arg
// size lints are not worth restructuring generated-API response types over.
#![allow(dead_code)]
#![allow(clippy::large_enum_variant)]
#![allow(clippy::result_large_err)]
#![allow(clippy::too_many_arguments)]

use std::{collections::HashMap, fs::File, io::Write};

use clap::{Parser, Subcommand};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use poem::http::Uri;
use poem::{Endpoint, IntoResponse, Response};
use poem::{
    EndpointExt, Error, Request, Result, Route, Server, get,
    http::StatusCode,
    listener::TcpListener,
    middleware::{Cors, Tracing},
    web::Data,
};
use poem_openapi::auth::Bearer;
use poem_openapi::param::Query;
use poem_openapi::{
    ApiResponse, Enum, Object, OpenApi, OpenApiService, SecurityScheme, Union,
    param::Path,
    payload::{Json, PlainText},
};
use tracing::{error, info, warn};

// Data access layer for DynamoDB — now the shared `agon_services_core` crate. Aliased as
// `dao` so existing `dao::…` paths in handlers keep working.
use agon_services_core::dao;
// JWT verification (asymmetric; Supabase JWKS + static test key).
mod admin;
mod auth;
use auth::{DeviceTokenSigner, JwtClaims, JwtVerifier, SCOPE_LIVE_SCORING};
// Boundary mapping between API models and DAO records.
mod mapping;
// Per-sport API-side surface (types, event fold, dispatch helpers, DAO
// mapping), one module per sport — see its own doc comment.
mod sports;
use mapping::{
    apply_new_live_events, assignable_team_role_str, comment_from_record, dao_internal,
    deleted_user_profile, derive_live_score, device_platform_to_record, feed_match_from_records,
    has_roster_identity, invitation_context_match_id, invitation_detail_from_record,
    invitation_from_record, invitation_status_from_str, invitation_status_str,
    is_live_scored_sport, join_link_from_record, join_link_scope_from_record,
    join_link_scope_to_record, live_event_from_record, location_to_record, match_format_sport_tag,
    match_format_to_record, match_from_records, match_player_role_from_record,
    match_score_from_record, match_score_to_record, match_series_from_record,
    match_series_occurrence_from_record, match_series_status_str, match_status_str, match_type_tag,
    matches_played_for_sport, new_live_event_to_dao, notification_actor_id,
    notification_from_record, ranked_added_players_reason, ranked_guest_invites_reason,
    ranked_lock_reason_for_update, rated_ranked_edit_reason, rating_history_point_from_record,
    rating_ladder, rating_ladder_for, rating_placements_from_record, resolve_score_ids,
    roster_preview_player, score_player_ids, score_side_ids, score_submission_from_record,
    score_to_record, search_match_from_records, series_end_record_from_input, set_score_players,
    switch_to_ranked_reason, team_from_records, team_list_item_from_record,
    team_member_from_record, tournament_entry_from_record, tournament_from_record,
    tournament_match_summary_from_record, unrankable_sport_reason, unratable_players,
    user_profile_from_record, winner_from_score,
};

// Object-storage integration: S3 presigned uploads + CloudFront serving URLs.
mod assets;
use assets::Assets;

mod match_format;
use match_format::MatchFormat;

mod live_score;
use live_score::{
    AppendLiveEventsInput, LiveEvent, LiveEventInput, LiveScoreSnapshot, NewLiveEventInput,
};

mod membership;
use membership::{
    AddInvitationsInput, CreateJoinLinkInput, Invitation, InvitationContext, InvitationDetail,
    InvitationKind, InvitationMatchContext, InvitationStatus, JoinLink, JoinLinkPreview,
    JoinMatchInput, JoinRequest, JoinRequestInput, MatchPlayerRole, Member, OpenJoinScope,
    OpenJoinScopeInput, OpenJoinScopeKind, RespondByTokenInput, RespondToInvitationInput,
    SetMatchPlayerRoleInput, SideOpenJoinInput, SideOpenJoinPolicy, TokenInvitation,
    TransferMatchOwnershipInput, UserInvitation, UserMember,
};

mod team;
use team::{
    AddTeamMembersInput, CreateTeamInput, Team, TeamListItem, TeamMatchMode, TeamMember, TeamRole,
    TransferTeamOwnershipInput, UpdateTeamInput, UpdateTeamMemberRoleInput,
};

mod notification;
use notification::{
    CommentNotification, FollowNotification, InvitationAcceptedNotification, LikeNotification,
    MatchInvitationNotification, MatchReminderNotification, Notification, NotificationKind,
    NotificationPage, ReplyNotification, ScoreConfirmedNotification, ScoreSubmittedNotification,
    TeamInvitationNotification, TeamMatchJoinableNotification, UnreadCount,
};

// Plain (non-OpenAPI) HTML "unfurl" pages for match/invite/join links, so
// messaging apps that unfurl a shared link (WhatsApp, iMessage, Slack, ...)
// see the actual match/invite instead of a generic "Agon" card. See its own
// doc comment for why this can't be done from `agon_ui` (a client-only SPA).
mod share;

// Team summary and leaderboard, read from OpenSearch. Its own `OpenApi`
// type, combined with `Api` like `admin::AdminApi`.
mod team_stats;

// A player's own summary, read from OpenSearch. Reuses `team_stats`'s
// `StatsStore` and shares its OpenSearch client/config.
mod user_stats;

// Plain (non-OpenAPI) device-pairing QR code image — see its own doc
// comment for why this can't be a typed `#[oai(...)]` endpoint.
mod qr;
mod youtube;

#[derive(SecurityScheme)]
#[oai(
    ty = "bearer",
    key_name = "authorization",
    key_in = "header",
    checker = "jwt_checker"
)]
struct AuthSchema(JwtClaims);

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

struct Api;

/// Lifetime stats common to every sport: matches played and the outcome
/// breakdown (win/draw/loss), plus a derived win percentage. Also the full
/// shape for a sport with no richer per-player detail to add (tennis,
/// badminton, squash, table tennis, "other") — each fully-modeled sport's own
/// stats type (`crate::sports::<sport>`) flattens this in and adds its own
/// fields on top.
#[derive(Object)]
pub struct GenericPlayerStats {
    pub matches_played: i32,
    pub wins: i32,
    pub draws: i32,
    pub losses: i32,
    /// `None` when no confirmed matches have been played yet — display as
    /// "-", not 0%.
    pub win_percentage: Option<f32>,
    // TODO Elo
}

/// A personal-best single-match value for one counter, plus the match it
/// happened in — e.g. "5 wickets" and the match id of that bowling
/// performance. `None` on the containing stats until the counter's ever
/// been above zero in a single match. Only ever increases — see
/// `agon_services_core::dao::stats::Dao::update_best_figures` for why a downward
/// re-score or a cancelled match doesn't retroactively revise it.
#[derive(Object)]
pub struct BestFigure {
    pub value: i32,
    pub match_id: String,
}

#[derive(Object)]
pub struct UserProfile {
    pub id: String,
    pub name: String,
    /// Profile image. Uploaded by the client directly to object storage
    /// (Supabase Storage); the API only stores/returns the resulting URL.
    pub profile_image: Option<Photo>,
    pub stats: UserStats,
    pub follower_count: u32,
    pub following_count: u32,
    /// Whether the requesting user follows this profile. False for your own.
    pub is_followed_by_me: bool,
    /// This user's **published** ratings, ordered by ladder.
    ///
    /// A ladder is absent until they have five ranked matches behind them on
    /// it. Everybody who plays a ranked match is rated for it, but a rating
    /// still in its placements is shown to nobody — not to other users, and
    /// not to the user themselves. There is deliberately no field anywhere
    /// that exposes one: a brand-new rating reads as `1500 ±750` and moves
    /// eighty points a game, which is `σ` being honest rather than a number
    /// anybody should be judged on. `User::rating_placements` is what the
    /// player sees instead, and only the player.
    pub ratings: Vec<LadderRating>,
}

/// One ladder a user has a published rating on.
#[derive(Object)]
pub struct LadderRating {
    /// The ladder, as `Match.rating_ladder` names it (e.g. `"tennis"`).
    pub ladder: String,
    /// The headline number. 1500 is an average, unproven player.
    pub rating: i32,
    /// The `±` half-width to show beside it. Wide for a freshly placed
    /// player and narrowing as they play.
    pub confidence: i32,
    /// `rating - confidence`: the conservative value, for anything that
    /// ranks or gates rather than displays.
    pub floor: i32,
    /// Ranked matches behind this rating — the "· 12 games" beside it. Every
    /// match that moved it, since friendlies move nothing.
    pub matches_rated: u32,
}

/// Progress towards a published rating on one ladder.
#[derive(Object)]
pub struct LadderPlacement {
    /// The ladder, as `Match.rating_ladder` names it.
    pub ladder: String,
    /// Ranked matches played so far.
    pub played: u32,
    /// How many are needed in all before the rating is published.
    pub required: u32,
}

/// One point on a rating-over-time chart: where a player's rating stood after
/// one rated match, and the step that got it there.
#[derive(Object)]
pub struct RatingHistoryPoint {
    /// The match this point is the effect of.
    pub match_id: String,
    /// When that match was **played** (its `starts_at`) — not when its rating
    /// was applied. Played order is what the collection is sorted by, so a
    /// result confirmed late is still plotted where it belongs.
    pub played_at: chrono::DateTime<chrono::Utc>,
    /// The rating after this match: the value to plot.
    pub rating: i32,
    /// The `±` half-width after this match, for the confidence band. It
    /// narrows as a player settles, which is most of what a new player's
    /// chart has to show.
    pub confidence: i32,
    /// `rating - confidence` after this match.
    pub floor: i32,
    /// The rating this match started from.
    ///
    /// **Not redundant with the previous point's `rating`, and that is the
    /// reason it is here.** Ratings are applied in confirmation order but
    /// plotted in played order, so a match confirmed after a later one was
    /// already folded in starts from a rating no earlier *point* ever had.
    /// Comparing the two is how a client tells where its line is genuinely
    /// discontinuous, and draws it without implying a step that never
    /// happened. See `RepairTrigger::OutOfOrder` in `agon_worker`.
    pub rating_before: i32,
    /// The movement as the player was shown it on the day — the "+18" on a
    /// match card.
    ///
    /// Stored rather than recomputed from `rating_before` and `rating`,
    /// deliberately. Every other number here goes through `rating::scale` on
    /// read so that retuning the scale moves every chart at once; this one is
    /// a record of what the player was actually told, and recomputing it
    /// would rewrite history.
    pub delta: i32,
}

/// A page of one player's rating history on one ladder, **oldest first**.
#[derive(Object)]
pub struct RatingHistoryPage {
    pub items: Vec<RatingHistoryPoint>,
    /// Pass back as `cursor` for the next page; `None` on the last one.
    pub next_cursor: Option<String>,
}

/// The authenticated user's own view: their public `profile` plus private fields
/// (e.g. email) that only they can see. Returned by `/users/me`.
#[derive(Object)]
struct User {
    /// Private to the user. Unique across all users.
    email: String,
    /// The same public profile others see (id, name, image, stats, follower
    /// counts).
    profile: UserProfile,
    /// Ladders this user has a rating on but has not been placed on, with
    /// how far through their placement matches they are — the "3 more games"
    /// a client shows in place of a rating.
    ///
    /// Private, and the only thing a user sees while placing: the rating
    /// being settled is deliberately not here, because it is moving fast by
    /// design and showing it would be showing a number we are in the middle
    /// of disagreeing with. Progress is theirs to see; a stranger reading it
    /// would be reading a hint about a number being withheld.
    ///
    /// A ladder appears in exactly one of this and `UserProfile::ratings`,
    /// never both.
    rating_placements: Vec<LadderPlacement>,
    /// Whether this account can use the admin panel (`agon_service::admin`).
    /// Private, same as `email` — nobody else's admin status is any of a
    /// caller's business.
    is_admin: bool,
}

#[derive(Object)]
struct CreateUserInput {
    /// The user's display name. The email is NOT accepted here — it's taken from
    /// the verified JWT (`email` claim), so a caller can't sign up as an
    /// arbitrary/other email.
    name: String,
}

/// Editable fields on the current user's own profile. All optional — only
/// supplied fields change. `profile_image_asset_id` references an `Asset` the
/// client created via `POST /assets`; the server rejects it unless the asset
/// is `Uploaded`, and resolves it to the stored image URL. None leaves the image
/// unchanged.
#[derive(Object)]
struct UpdateUserInput {
    name: Option<String>,
    profile_image_asset_id: Option<String>,
    // Note: no `email` field. Email is owned by the identity provider (the JWT
    // `email` claim), not user-editable through the API — accepting it here would
    // be both a no-op (the DAO doesn't update email) and misleading.
}

#[derive(Object)]
pub struct Photo {
    /// The image, re-encoded as WebP with all metadata stripped. For images
    /// uploaded since resizing shipped it ends in `/2048.webp` (fits within
    /// 2048×2048), and the same URL with that segment replaced by `128`,
    /// `256`, `512` or `1024` is the image fitted to that box: fetch the
    /// smallest that covers the rendered size. A URL without that suffix (an
    /// older upload) or with a query string (a signed match header) must be
    /// used as-is.
    pub image_url: String,
    /// The asset backing this photo, when known — pass it back in
    /// `header_photo_asset_ids` to keep, reorder, or mix it with newly
    /// uploaded photos on a future edit. `None` for a profile image (single,
    /// always replaced wholesale) or a header photo attached before asset
    /// ids were tracked alongside the URL.
    pub asset_id: Option<String>,
}

/// What an upload is for. Drives the storage bucket/path and the size/type
/// constraints the server applies when issuing the presigned URL.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
enum UploadPurpose {
    ProfileImage,
    TeamLogo,
    MatchHeader,
}

/// Lifecycle of an uploadable asset.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
enum AssetStatus {
    /// A presigned URL has been issued; the bytes have not arrived yet.
    Pending,
    /// Storage notified us the object exists (and any processing is done).
    Uploaded,
    /// The upload expired or was rejected.
    Failed,
}

/// A tracked uploadable asset. Created `Pending` when requested and flipped to
/// `Uploaded` by a storage event (not by the client), so the API is the source
/// of truth for whether bytes actually landed. Resources reference an asset by
/// `id`; the API only attaches it once it is `Uploaded`. Both `POST /assets` and
/// `GET /assets/:id` return this same representation.
#[derive(Object)]
struct Asset {
    id: String,
    status: AssetStatus,
    content_type: String,
    /// Where/how to upload the bytes. Present only while `status` is `Pending`;
    /// None once `Uploaded`/`Failed`. Regenerated fresh on each read (the
    /// presigned URL is short-lived), so re-reading a pending asset yields a
    /// usable URL — that is the upload-retry mechanism.
    upload: Option<UploadTarget>,
    /// The readable URL. Populated by the server once `status` is `Uploaded`;
    /// None while `Pending`/`Failed`. Points at the largest re-encoded variant
    /// (metadata stripped), never the uploaded original — see `Photo::image_url`
    /// for the smaller sizes.
    url: Option<String>,
}

/// Create an asset. Returns the asset in `Pending` status with its `upload`
/// target populated. The client uploads the bytes directly to storage using that
/// target, then references the asset by `id` on the relevant resource (e.g.
/// `PATCH /users/me` with `profile_image_asset_id`).
#[derive(Object)]
struct CreateAssetInput {
    purpose: UploadPurpose,
    /// MIME type of the file to upload, e.g. "image/jpeg". The server validates
    /// it against the purpose and bakes it into the presigned URL.
    content_type: String,
    /// Exact byte length of the file to upload. The server rejects anything over
    /// its per-purpose max and bakes this exact length into the presigned URL, so
    /// S3 refuses an upload of any other size.
    content_length: i64,
}

/// Where and how to upload an asset's bytes. Provider-agnostic: the client just
/// replays `method` + `headers` against `upload_url`. None of these fields name a
/// specific storage provider, so the backend can swap S3/R2/GCS/Supabase without
/// changing the contract.
#[derive(Object)]
struct UploadTarget {
    /// Short-lived presigned URL to send the file bytes to.
    upload_url: String,
    /// HTTP method to use for the upload request (e.g. "PUT").
    method: String,
    /// Headers the client must include on the upload request.
    headers: Vec<UploadHeader>,
}

#[derive(Object)]
struct UploadHeader {
    name: String,
    value: String,
}

/// One side of a match. Carries optional team metadata (a side may be a
/// persistent team or an ad-hoc group of manually picked players) plus the
/// authoritative roster of who actually played for this side. `Score` entries
/// and `winner_side_id` reference `id`.
#[derive(Object)]
struct MatchSide {
    /// Stable id for this side within the match. `Score` entries and
    /// `winner_side_id` reference this; players link to it via `side_id`.
    id: String,
    /// Optional link to a persistent Team (drives "Kent vs Surrey" labelling and
    /// the pick-from-squad UI). None = ad-hoc side with manually picked players.
    team_id: Option<String>,
    /// The custom name the creator gave this side, or `None`. Clients work
    /// out the display name: this name, else `team_name` (or "Deleted team"
    /// when `team_id` is set without one), else — for a side whose
    /// `max_players` is 2 or less — its players' names from
    /// `roster_preview` ("Sam" or "Sam & Alex"). Create/update validation
    /// requires a name on any other side with no team, so nothing past that
    /// chain is needed for new matches.
    name: Option<String>,
    /// The linked team's logo, resolved fresh alongside `team_name` (see
    /// `Api::hydrate_match`) whenever `team_id` is set and that team has one.
    /// `None` for an ad-hoc side, a team with no logo uploaded, or a
    /// not-yet-resolved side — callers fall back to initials (e.g. `Avatar`'s
    /// `name`-derived placeholder) when this is absent.
    team_logo: Option<Photo>,
    /// The linked team's actual name, resolved fresh alongside `team_logo`
    /// whenever `team_id` is set and that team still exists. With no custom
    /// `name` it's the side's display name; with one (e.g. two sides sharing
    /// a club told apart as "1st XI"/"2nd XI") a caller can show it
    /// alongside. `None` for an ad-hoc side or one whose linked team has
    /// since been deleted.
    team_name: Option<String>,
    /// This side's own colour (a hex string, e.g. `"#2952D9"`), set for an
    /// ad-hoc side with no `team_id`, or one sharing its `team_id` with
    /// another side (a derby) — a linked team's colour (once teams have one)
    /// is otherwise the source of truth instead. Required by the
    /// create-match API for a side without a team; the client picks one
    /// automatically (inferring it from a colour name typed into the side's
    /// `name`, where possible) rather than asking the creator to.
    colour: Option<String>,
    /// This side's full roster, when small enough to show directly instead of
    /// just `name`/`team_id`'s logo (1v1, doubles, a small squad). `None`
    /// when the side has more players than that — render `name`/the team's
    /// logo instead. On `Match` this is resolved live from `players`; on a
    /// feed's `FeedMatch` (which never fetches the full roster) it comes from
    /// a denormalized cache refreshed whenever the roster changes, so it can
    /// occasionally lag a just-now roster change.
    roster_preview: Option<Vec<RosterPreviewPlayer>>,
    /// Total players currently on this side — unlike `roster_preview`, always
    /// present regardless of roster size, so callers can show "4/10" (with
    /// `max_players`) even once there are too many players to list by name.
    /// On `Match` this is resolved live from `players` (see
    /// `Api::hydrate_sides`), alongside `roster_preview`; on a feed's
    /// `FeedMatch`/a search hit's `SearchMatch` it comes from the same
    /// denormalized cache as `roster_preview` (`MatchSideRecord::player_count`),
    /// so it can occasionally lag a just-now roster change the same way.
    player_count: u32,
    /// Cap on this side's roster. `None` = uncapped. When every side of a
    /// match has one set, the match's overall cap is their sum rather than a
    /// separate setting — see `Match.allow_unassigned`'s neighboring doc
    /// comments.
    max_players: Option<u32>,
    /// Whether an accepted member of `team_id` may join this side directly.
    /// See `CreateMatchSideInput.team_join_enabled` — not yet read by any
    /// join flow.
    team_join_enabled: bool,
    /// Whether this side takes individual ringers under the match's own
    /// `Match.open_join` policy, when that policy's `mode` is `match_wide`
    /// (meaningless under `per_side`, where `open_join` below governs
    /// instead, and meaningless whenever `Match.open_join` is `None`).
    open_join_enabled: bool,
    /// This side's own open-join policy, present only when `Match.open_join`
    /// is set with `mode: per_side` and this side is open to ringers.
    /// `None` under `match_wide` scope (where `open_join_enabled` above
    /// governs instead) or when this side is closed.
    open_join: Option<SideOpenJoinPolicy>,
    /// Cap on how many ringers this side accepts, independent of the
    /// match-wide `OpenJoinPolicy::max_open_spots`. `None` = uncapped.
    max_open_spots: Option<u32>,
    /// How many of `player_count` arrived as a ringer through open joining
    /// — what `max_open_spots` is enforced against.
    open_joined_count: u32,
    /// Users with `MatchPlayerRole::SideAdmin` over this side — full
    /// authority over just its own ringer settings and inviting people to
    /// it. Set via `PUT /matches/:match_id/sides/:side_id/admins`
    /// (match-admin only); doesn't require being a player on this side, or
    /// anywhere on the roster.
    side_admin_user_ids: Vec<String>,
}

/// A player in a side's `roster_preview` — name/avatar only, not the full
/// `MatchPlayer`/`Member` shape (no invitation status; this is a display hint,
/// not the roster management view).
#[derive(Object)]
struct RosterPreviewPlayer {
    /// Present for a linked Agon account; `None` for an unlinked "external"
    /// player (only a display name known).
    user_id: Option<String>,
    name: String,
    avatar_url: Option<String>,
}

/// A player in a match. Held in a flat match-level list (not nested under a
/// side) so an invited player can exist before being assigned to a side. The
/// shared `Member` (Agon user or external, with optional invitation) plus
/// match-specific context. Score events reference the player's `Member` id,
/// which is stable across External -> User acceptance.
#[derive(Object)]
struct MatchPlayer {
    member: Member,
    /// The side this player is on (references `MatchSide.id`). None until they
    /// accept and are assigned a side; once accepted a player must have a side.
    side_id: Option<String>,
    /// True if this player is a member of their side's team; false = a ringer.
    /// None when unassigned or the side has no team.
    is_member_of_team: Option<bool>,
    /// This player's authority on the match — includes who owns it (see
    /// `MatchPlayerRole::Owner`).
    role: MatchPlayerRole,
}

/// Builds `Score`, `MatchType` and `UserStats` from the sport registry
/// (`agon_services_core::for_each_sport!`). Each modeled sport's types are documented
/// in its own `crate::sports::<sport>` module.
macro_rules! define_score_and_match_type {
    (
        modeled: [$( $variant:ident { tag: $tag:literal, key: $key:ident } ),+ $(,)?],
        generic: [$( $gvariant:ident { tag: $gtag:literal, key: $gkey:ident, label: $glabel:literal } ),* $(,)?] $(,)?
    ) => {
        /// Match score. Tagged union so each sport's scoring shape is modelled
        /// explicitly; clients switch on `type` to pick a renderer. New sports
        /// are added to the sport registry (see `agon_services_core::sports`) without
        /// breaking existing clients.
        ///
        /// One type serves three roles for football/cricket: the confirmable result
        /// embedded on `Match.confirmed_score`/`pending_score`, the persisted
        /// live-scoring record, and `GET /matches/:id/score`'s live-poll response —
        /// live or finished, confirmed or not, it's the same shape either way. Every
        /// field beyond the settled headline (goal tally; per-innings totals) is
        /// `Option`: `None` for a bare manually-entered result with no richer detail
        /// behind it, `Some(...)` (possibly containing empty collections) once
        /// there's live or backfilled detail to carry.
        #[derive(Union)]
        #[oai(one_of, discriminator_name = "type")]
        enum Score {
            /// Single number per side: basketball, rugby, and any other sport with no
            /// richer native shape.
            Simple(SimpleScore),
            /// Set-based: tennis, volleyball, badminton.
            Sets(SetsScore),
            $( $variant(<agon_services_core::sports::$key::$variant as crate::sports::Sport>::Score), )+
        }

        /// The sport a match was played in. Determines the expected `Score` shape
        /// (e.g. racket sports use `Score::Sets`, football uses `Score::Football`,
        /// and cricket uses `Score::Cricket`).
        #[derive(Enum)]
        #[oai(rename_all = "snake_case")]
        pub enum MatchType {
            $( $gvariant, )*
            $( $variant, )+
            /// Fallback for sports not yet modelled explicitly.
            Other,
        }

        /// A user's lifetime stats, one field per sport — `None` for a sport
        /// they've never played a confirmed match in. Each modeled sport
        /// carries its own typed detail; generic sports use the common shape.
        #[derive(Object)]
        pub struct UserStats {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::PlayerStats>, )+
            $( pub $gkey: Option<GenericPlayerStats>, )*
            pub other: Option<GenericPlayerStats>,
        }

        /// A sport's own counters summed over a set of matches, for a team
        /// or a player: one field per modeled sport, only the sport asked
        /// about set. Every field is absent for a sport without its own
        /// counters (tennis, badminton, squash, table tennis).
        #[derive(Object, Debug, Clone, PartialEq, Eq, Default)]
        pub struct SportMatchStats {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::MatchStats>, )+
        }

        /// A player's single-match personal bests in one sport: one field per
        /// modeled sport, only the sport asked about set. Every field is absent
        /// for a sport without personal bests.
        #[derive(Object, Default)]
        pub struct SportBests {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::Bests>, )+
        }

        /// A team's scoreline summed over a set of matches, in its sport's
        /// own terms: one field per modeled sport, only the sport asked
        /// about set. Every field is absent for a sport without its own
        /// scoreline yet (tennis, badminton, squash, table tennis).
        #[derive(Object, Debug, Clone, PartialEq, Eq, Default)]
        pub struct SportSideResult {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::SideResult>, )+
        }
    };
}
agon_services_core::for_each_sport!(define_score_and_match_type);

#[derive(Object)]
struct SimpleScore {
    /// Points per side, keyed by side id — exactly one entry per side, so a
    /// map rather than a `Vec<{side_id, ...}>` list.
    entries: HashMap<String, u32>,
}

#[derive(Object)]
struct SetsScore {
    /// Games won per set per side, keyed by side id. Each side's list is
    /// index-aligned with every other side's — the same index is the same
    /// set (e.g. `["side_a": [6, 4, 7], "side_b": [4, 6, 5]]`).
    entries: HashMap<String, Vec<u32>>,
}

// Each fully-modeled sport's own score/format/live-event/stats types live in
// `crate::sports::<sport>`; `Score`/`MatchType`/`UserStats` above are
// generated from the sport list by `define_score_and_match_type!`.

/// Lifecycle state of a match. Independent of score confirmation: a `Completed`
/// match may still have an unconfirmed score.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub enum MatchStatus {
    /// Created, not yet played. `starts_at` is in the future.
    Scheduled,
    /// Currently being played (and, optionally, scored live).
    InProgress,
    /// Finished.
    Completed,
    /// Called off.
    Cancelled,
}

/// Sort direction for `GET /matches`'s `starts_at` ordering.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub enum SortOrder {
    /// Soonest/oldest first.
    Asc,
    /// Latest first. The default.
    Desc,
}

/// Where a match is played. `text` is always present and is what's shown to
/// users — free-typed, or (once a Places suggestion is picked) that place's
/// formatted address. `latitude`/`longitude`/`place_id` are only ever set
/// together, when the location was resolved to an actual place — a client
/// should only offer a "get directions" link once one of those is present;
/// free text alone isn't reliable enough to build a maps query from.
#[derive(Object)]
struct Location {
    text: String,
    latitude: Option<f64>,
    longitude: Option<f64>,
    /// Google Place ID, when this resolved to a real place — use it to link
    /// to that place's own listing rather than a bare coordinate pin.
    place_id: Option<String>,
    /// The picked place's formatted address. Set alongside `place_id`, and
    /// kept when `text` is renamed so the real address can still be shown.
    address: Option<String>,
}

/// A match's place within its tournament, carried on `Match`/`FeedMatch`/
/// `SearchMatch` so a client can show a "Tournament name · Round 2" chip and
/// link back to `GET /tournaments/:id` without a second lookup. The
/// tournament fields here (`name`/`format`/`status`) are a snapshot taken
/// when the match was mapped — hydrated via `Dao::batch_get_tournaments`
/// alongside the match page, same pattern as `MatchSide.team_name`/`team_logo`
/// for a team-linked side.
#[derive(Object)]
struct MatchTournamentInfo {
    tournament_id: String,
    tournament_name: String,
    format: TournamentFormat,
    /// `"open"` | `"in_progress"` | `"completed"` | `"cancelled"`.
    status: String,
    /// 0-based. Knockout: 0 is the first round with matches after byes are
    /// resolved. League: 0 is matchday 1.
    round: u32,
    /// Bracket position within the round; meaningful for knockout only
    /// (always 0 for league).
    slot: u32,
}

#[derive(Object)]
struct Match {
    id: String,
    name: String,
    description: String,
    match_type: MatchType,
    status: MatchStatus,
    /// When the match starts / started. Used as the scheduled time for upcoming
    /// matches and the played time for past ones.
    starts_at: chrono::DateTime<chrono::Utc>,
    /// Where the match is / was played. Optional.
    location: Option<Location>,
    header_photos: Vec<Photo>,
    /// The opposing sides (always present — score needs them).
    sides: Vec<MatchSide>,
    /// Flat roster of everyone in the match. Each player links to a side via
    /// `side_id` (None while invited but not yet assigned).
    players: Vec<MatchPlayer>,
    /// The agreed, official result. Present once a submission is fully
    /// confirmed; None until then.
    confirmed_score: Option<ConfirmedScore>,
    /// A submitted score awaiting confirmation, shown to participants as a
    /// "confirm this result?" prompt. May be present alongside `confirmed_score`
    /// when a correction to an already-agreed score has been proposed.
    pending_score: Option<PendingScore>,
    /// Like/comment counts and the viewer's own like state, so feed and detail
    /// cards render without extra requests.
    social: MatchSocial,
    /// Sport-specific format/rules (half length, overs limit, penalty runs,
    /// ...), if configured. `None` means the creator didn't set one — clients
    /// should fall back to their own sensible per-sport defaults.
    format: Option<MatchFormat>,
    /// Whether a self-serve joiner (a join link, or a team member via
    /// `MatchSide.team_join_enabled`) may ever land unassigned rather than
    /// on a specific side. A hard ceiling, not a default: a join link's own
    /// `JoinLinkScope.allow_unassigned` is capped by this one, never the
    /// other way round.
    allow_unassigned: bool,
    /// The requesting user's own role on this match, if they're an accepted
    /// player — `None` if they're not playing (not on the roster, or still a
    /// pending invitee). Server-computed (see `caller_match_role`) so a
    /// client never has to re-derive it by scanning `players` itself — the
    /// same reasoning as `MatchSocial.i_liked`/`FeedMatch.viewer_side_id`.
    viewer_role: Option<MatchPlayerRole>,
    /// Side ids the viewer may join directly, by virtue of an accepted
    /// membership on that side's team (`MatchSide.team_join_enabled`) —
    /// `None` if they're already a participant, no side offers this, or
    /// they don't belong to any of the teams that do. Two or more ids means
    /// an intra-squad match where they're eligible via more than one side —
    /// `POST /matches/:id/join` with no `token` resolves that the same way a
    /// join link naming multiple sides does (pick one, or unassigned if
    /// `allow_unassigned`). Only computed by `GET /matches/:id` (the view
    /// that decides whether to show a "join" affordance at all) — `None` on
    /// every other `Match`-returning response, not because it doesn't
    /// apply, just because nothing reads it there.
    viewer_team_join_side_ids: Option<Vec<String>>,
    /// This match's open-join scope and policy, set via `PUT
    /// /matches/:match_id/open-join`. `None` means invite/link/team-only —
    /// as every match was before open joining existed.
    open_join: Option<OpenJoinScope>,
    /// The recurring series this match was generated from, if any
    /// (`GET /match-series/:id` fetches the series itself).
    series_id: Option<String>,
    /// The tournament this match was generated by and its place in it, if
    /// any (`GET /tournaments/:id` fetches the tournament itself).
    tournament: Option<MatchTournamentInfo>,
    /// Whether this match counts towards its players' ratings; `false` is a
    /// friendly, which is what every match is unless its organiser chose
    /// ranked. Can only change until the result could be known — see
    /// `UpdateMatchInput.ranked`.
    ranked: bool,
    /// The rating ladder this match's result counts towards, e.g. `"tennis"`
    /// — `Some` exactly when `ranked`. Ladders are per sport and this is
    /// derived from `match_type` on every read, so a client never maps sports
    /// to ladders itself.
    rating_ladder: Option<String>,
    /// What this match did to **the caller's own** rating, as the number
    /// they were shown on the day (`RatingMovementRecord::display_delta`) —
    /// the "+14" on the match page.
    ///
    /// Only ever the caller's own, never another player's: a participant
    /// still in placements would otherwise have their movement read off
    /// somebody else's screen.
    ///
    /// `None` covers every reason there is nothing to show, deliberately
    /// without distinguishing them — the match is a friendly, the caller
    /// didn't play in it, it hasn't been rated yet, or **the caller's own
    /// rating on this ladder is still in placements**. That last one is the
    /// placements rule, not an omission: a delta is not a position, but
    /// deltas sum from a known origin, so a player who can see every one of
    /// them can add up the number being withheld. Withheld and absent look
    /// identical here for the same reason they do on
    /// `GET /users/:id/ratings/:ladder/history`.
    viewer_rating_delta: Option<i32>,
}

/// Social engagement summary for a match. Counts plus whether the requesting
/// user has liked it, for rendering feed/detail cards in one fetch.
#[derive(Object)]
struct MatchSocial {
    like_count: u32,
    comment_count: u32,
    /// Whether the requesting user has liked this match.
    i_liked: bool,
}

/// A comment on a match. Threads are two levels: a top-level comment
/// (`parent_id` None) may have replies (`parent_id` set); replies cannot
/// themselves be replied to.
#[derive(Object)]
struct Comment {
    id: String,
    /// The top-level comment this is a reply to. None = a top-level comment.
    parent_id: Option<String>,
    /// The author's profile, for rendering name/avatar inline. None on a
    /// tombstone (a deleted comment kept because it has replies).
    author: Option<UserProfile>,
    /// The comment body. None on a tombstone — clients render "[deleted]".
    text: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    /// When the comment was last edited. None if never edited — clients can show
    /// an "edited" marker when this is present.
    edited_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Number of replies. Always 0 for a reply (replies can't be replied to).
    reply_count: u32,
    /// When the comment was deleted. When set, this is a tombstone: `author` and
    /// `text` are null and the client shows "[deleted]", but the row is kept so
    /// its replies remain visible. A deleted comment with no replies is removed
    /// entirely rather than tombstoned.
    deleted_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Object)]
struct CreateCommentInput {
    text: String,
    /// To reply, set this to a top-level comment's id. Omit for a top-level
    /// comment. Replying to a reply is rejected.
    parent_id: Option<String>,
}

#[derive(Object)]
struct UpdateCommentInput {
    text: String,
}

/// One page of comments. `next_cursor` absent => end.
#[derive(Object)]
struct CommentPage {
    items: Vec<Comment>,
    next_cursor: Option<String>,
}

/// The settled result of a match.
#[derive(Object)]
pub struct ConfirmedScore {
    score: Score,
    /// Explicit winner so clients never reverse-engineer the result from sets.
    winner_side_id: Option<String>,
}

/// A score awaiting confirmation. Carries the submission id (so a participant
/// can confirm/dispute exactly this submission) and the per-side confirmation
/// progress so far.
#[derive(Object)]
struct PendingScore {
    submission_id: String,
    score: Score,
    winner_side_id: Option<String>,
    /// Which sides have confirmed so far. A submission becomes the
    /// `confirmed_score` once every side has confirmed.
    confirmations: Vec<ScoreConfirmation>,
}

/// One side's confirmation of a submitted score.
#[derive(Object)]
struct ScoreConfirmation {
    side_id: String,
    /// The player (member id) who confirmed on the side's behalf.
    confirmed_by_player_id: String,
    confirmed_at: chrono::DateTime<chrono::Utc>,
}

/// Status of a single score submission in the history.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
enum ScoreSubmissionStatus {
    /// Awaiting confirmations.
    Pending,
    /// Every side confirmed — this is (or was) the agreed score.
    Confirmed,
    /// A side disputed it; superseded by a later submission.
    Disputed,
    /// Replaced by a newer submission before being resolved.
    Superseded,
}

/// A historical score submission and the responses it received. Surfaced via the
/// score-history endpoint, not on `Match` (which shows only the resolved
/// confirmed/pending scores).
#[derive(Object)]
struct ScoreSubmission {
    id: String,
    score: Score,
    winner_side_id: Option<String>,
    status: ScoreSubmissionStatus,
    /// Member id of the player who submitted this score.
    submitted_by_player_id: String,
    submitted_at: chrono::DateTime<chrono::Utc>,
    /// Confirm/dispute responses this submission received, in order.
    responses: Vec<ScoreSubmissionResponse>,
}

#[derive(Object)]
struct ScoreSubmissionResponse {
    side_id: String,
    responded_by_player_id: String,
    response: ScoreResponseKind,
    responded_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Enum, Debug)]
#[oai(rename_all = "snake_case")]
enum ScoreResponseKind {
    Confirm,
    Dispute,
}

/// Confirm or dispute a specific score submission. Targeting a submission id
/// (rather than "the current score") prevents responding to a score that has
/// since been replaced.
#[derive(Object)]
struct RespondToScoreInput {
    response: ScoreResponseKind,
}

/// An ad-hoc player to add to a match at update time (e.g. a ringer who turned
/// up but was never invited). No invitation is created.
#[derive(Object)]
struct AddMatchPlayerInput {
    /// Existing Agon user to add, if known.
    user_id: Option<String>,
    /// Display name, for an external person with no account.
    display_name: Option<String>,
    /// The side they played for. None to add them unassigned.
    side_id: Option<String>,
}

/// Reassign an existing player to a side (or correct who played for whom).
#[derive(Object)]
struct SetPlayerSideInput {
    /// The player's member id.
    player_id: String,
    /// The side to place them on. None to unassign.
    side_id: Option<String>,
}

/// Rename an existing side. `name: None` clears any custom name, falling
/// back to the priority chain in `MatchSide::name`'s doc comment (the
/// linked team's name, then a 1-2-player side's player names) — the same
/// validation as at create time applies: a name alongside a `team_id` is
/// only allowed when another side shares that team, and a side with no team
/// can only drop its name while its `max_players` is 2 or less.
#[derive(Object)]
struct UpdateMatchSideNameInput {
    side_id: String,
    name: Option<String>,
}

/// Set an existing side's colour. `colour: None` clears it, which is only
/// valid when the side has a `team_id` (the create/update validation
/// otherwise requires a team-less side to always have one) — the same
/// derby exception as `UpdateMatchSideNameInput`/create-time validation
/// applies: `colour: Some(_)` alongside a `team_id` is only allowed when
/// another side shares that team.
#[derive(Object)]
struct UpdateMatchSideColourInput {
    side_id: String,
    colour: Option<String>,
}

/// A side to create as part of a new match. The server assigns the real side id;
/// `client_id` lets the request reference this side from `invites` and `score`.
#[derive(Object)]
struct CreateMatchSideInput {
    /// Caller-chosen temporary id, unique within the request, used to wire up
    /// invites and score entries to this side before real ids exist.
    client_id: String,
    team_id: Option<String>,
    /// A custom name for this side. Rejected (validation error) alongside a
    /// `team_id` unless another side in the same request shares that team —
    /// the team is normally the source of truth for the side's name, but two
    /// sides sharing one team need a name each to be told apart. Required on
    /// a side with no `team_id` unless its `max_players` is 2 or less, in
    /// which case the side is shown by its players' names instead ("Sam" or
    /// "Sam & Alex").
    name: Option<String>,
    /// This side's colour (a hex string, e.g. `"#2952D9"`). Required unless
    /// `team_id` is set (a linked team is the source of truth for colour
    /// instead) — rejected (validation error) alongside a `team_id` unless
    /// another side in the same request shares that team, the same derby
    /// exception `name` gets (two sides sharing one team need a colour each
    /// to be told apart too).
    colour: Option<String>,
    /// Cap on this side's roster. `None` = uncapped.
    max_players: Option<u32>,
    /// Whether an accepted member of `team_id` may join this side directly,
    /// with no invite or join link. Meaningless without a `team_id`. Omit
    /// for the default (`false`).
    team_join_enabled: Option<bool>,
    /// This side's squad, when the match belongs to a teamless tournament
    /// (`CreateMatchInput.tournament_id` set, and that tournament's
    /// `entry_audience` is `"players"`) — the 0-based squad number entries
    /// are assigned via `POST /tournaments/:id/entries/:entrant_id/squad`.
    /// Mutually exclusive with `team_id`/`name`/`colour`: the server sets
    /// `team_id` to the squad's tournament team (the one `start_tournament`
    /// created), and the side shows that team's name and colour. Rejected
    /// everywhere else.
    tournament_squad: Option<u32>,
}

/// An invitation to create with the match. `side_client_id` references a
/// `CreateMatchSideInput.client_id` (None = invite without assigning a side).
#[derive(Object)]
struct CreateMatchInviteInput {
    side_client_id: Option<String>,
    /// Real Agon users, referenced by their own (already-known, stable) user
    /// id — a create-time score's goal/card/batting detail can reference one
    /// of these ids directly, no separate client id needed.
    invited_user_ids: Vec<String>,
    /// Guests with no Agon account, each given a caller-chosen temporary id
    /// (unique within the request) so a create-time score's detail can
    /// reference them too, the same way `CreateMatchSideInput.client_id`
    /// lets a score reference a side before it has a real id.
    invited_externals: Vec<CreateMatchExternalInviteInput>,
    /// Whether every invitee in this batch holds a roster slot while their
    /// invite is still pending, instead of only once they accept. Omit for
    /// the default (`false`) — see `AddInvitationsInput::reserve_spot`.
    reserve_spot: Option<bool>,
}

#[derive(Object)]
struct CreateMatchExternalInviteInput {
    client_id: String,
    name: String,
}

#[derive(Object)]
struct CreateMatchInput {
    name: String,
    description: String,
    match_type: MatchType,
    /// When the match starts / started. When no `score` is supplied (an
    /// upcoming, Scheduled match) this can be at most 24 hours in the past;
    /// when a `score` is supplied (an already-played, Completed match) it
    /// must be in the past.
    starts_at: chrono::DateTime<chrono::Utc>,
    location: Option<Location>,
    /// The opposing sides. At least two are required.
    sides: Vec<CreateMatchSideInput>,
    /// Players to invite up front. Optional — more can be added later.
    invites: Vec<CreateMatchInviteInput>,
    /// If set, the caller is added to the match as an already-accepted player on
    /// this side (references a `CreateMatchSideInput.client_id`). This is how the
    /// creator opts to play in their own match — no self-invitation is created.
    /// None means the caller creates the match but doesn't play in it.
    creator_side_client_id: Option<String>,
    /// If present, the match is created already played (status `Completed`) and
    /// the score enters the confirmation flow. `side_id`s reference the created
    /// sides' `client_id`s. Absent => an upcoming match.
    score: Option<Score>,
    winner_side_id: Option<String>,
    /// Header images for the match. Each references an `Asset` the caller created
    /// via `POST /assets` (purpose `match_header`) and uploaded; the server
    /// rejects any that aren't `Uploaded` and owned by the caller, and resolves
    /// them to stored URLs. Omit/null for no header.
    header_photo_asset_ids: Option<Vec<String>>,
    /// Sport-specific format/rules. Optional — omit for the app's own
    /// defaults; must match `match_type`'s sport if supplied.
    format: Option<MatchFormat>,
    /// Whether a self-serve joiner may ever land unassigned. Omit for the
    /// default (`true`) — see `Match.allow_unassigned`'s doc comment.
    allow_unassigned: Option<bool>,
    /// Whether the result should count towards everyone's rating. Omit for a
    /// friendly, the default. Refused (400) for a sport with no rating ladder
    /// (`other`).
    ///
    /// Friendly by default because a ranked match is the one that counts:
    /// everybody who plays in one is rated for it, and nothing else moves a
    /// rating. Most games are casual, so ranked is the organiser's explicit
    /// choice rather than something a kickabout falls into.
    ///
    /// **Creation is deliberately unconstrained, including for a match that
    /// has already been played.** This endpoint accepts a completed match with
    /// a score and a past start time, so somebody logging last night's game
    /// picks this flag knowing how it went. The lock on
    /// `UpdateMatchInput.ranked` doesn't cover that and couldn't: logging after
    /// the fact has no moment "before the result was knowable", and refusing
    /// to rate results logged afterwards would refuse most amateur sport — the
    /// ladders' whole input.
    ///
    /// What limits it is confirmation, not this field: nothing is rated
    /// without a confirmed score, so every other side has agreed to the result.
    /// The gap that leaves is real and known — the opponent confirms the
    /// **score**, never the **flag**, so a creator could log their wins ranked
    /// and their losses friendly. The principled fix is making `ranked` part
    /// of what the other side confirms, which changes the confirmation flow
    /// rather than restricting creation, and isn't worth building before
    /// anyone is seen doing it.
    ranked: Option<bool>,
    /// Adds this match to an existing tournament — manual-generation
    /// leagues only (see `TournamentGenerationRecord`'s doc comment); a
    /// knockout or auto-generated league tournament's matches are only ever
    /// created by `start_tournament`. The tournament must be
    /// `"in_progress"`, and the caller must be its owner/admin. Each side's
    /// `team_id` (or `tournament_squad`, for a teamless tournament) must
    /// reference one of the tournament's accepted entrants. The resulting
    /// match carries no `tournament_round` — manually-added matches aren't
    /// part of a round/bracket structure.
    tournament_id: Option<String>,
}

// ===========================================================================
// Recurring match series (`POST /match-series`, `GET /match-series/:id`)
// ===========================================================================
//
// Deliberately a separate endpoint and input type from `CreateMatchInput`
// above, not a `repeat` field bolted onto it: a series template carries no
// player/roster/invite fields at all — series creation can't set players yet
// (team-linked sides only, no invite-list support for a series), so those
// fields shouldn't even be offered here, not just ignored if present.

/// A side template for a recurring match series. Narrower than
/// `CreateMatchSideInput` on purpose: `team_id` is required (a series only
/// supports team-linked sides — no ad-hoc/named-only sides, since there's no
/// invite-list support for a series template) and there's nothing
/// player/invite-adjacent at all.
#[derive(Object)]
struct CreateMatchSeriesSideInput {
    /// Caller-chosen temporary id, unique within the request — reused
    /// verbatim as the `CreateMatchSideInput.client_id` of every occurrence
    /// generated from this template.
    client_id: String,
    team_id: String,
    /// Derby override, same exception as `CreateMatchSideInput.name`: only
    /// valid alongside another side in this template sharing the same
    /// `team_id` (two sides from one team need a name each to be told
    /// apart) — otherwise the linked team is the name's source of truth, on
    /// every generated occurrence.
    name: Option<String>,
    /// Derby override, same exception as `CreateMatchSideInput.colour`.
    colour: Option<String>,
    /// Cap on this side's roster, applied to every generated occurrence.
    /// `None` = uncapped.
    max_players: Option<u32>,
}

/// `ends: OnDate`'s payload — the last calendar date (inclusive) an
/// occurrence may fall on, as `YYYY-MM-DD`.
#[derive(Object)]
struct CreateMatchSeriesEndOnDateInput {
    date: String,
}

/// `ends: AfterN`'s payload — the series' total occurrence count (including
/// the first), at least 1. No upper bound: `materialize_series` generates a
/// bounded series the same windowed way as an indefinite one (see
/// `CreateMatchSeriesEndInput`'s doc comment), so there's nothing a large
/// total would generate all at once.
#[derive(Object)]
struct CreateMatchSeriesEndAfterNInput {
    count: u32,
}

/// `ends: Never`'s payload — empty; `Never` carries no data of its own, only
/// the discriminator.
#[derive(Object)]
struct CreateMatchSeriesEndNeverInput {}

/// Where a series stops generating new occurrences. `OnDate`/`AfterN` are
/// bounded (at least 1 occurrence — `ends.date`/`ends.count` imply the
/// rest); `Never` is indefinite. Either way, `materialize_series` generates
/// occurrences the same windowed way: a small rolling window of not-yet-
/// started occurrences kept generated ahead of time, never everything
/// upfront — a bounded series' total just gives it a point to eventually
/// stop at, nothing more.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
enum CreateMatchSeriesEndInput {
    OnDate(CreateMatchSeriesEndOnDateInput),
    AfterN(CreateMatchSeriesEndAfterNInput),
    Never(CreateMatchSeriesEndNeverInput),
}

/// Create a recurring match series: a template plus a cadence, materialized
/// into independent matches (the series' "occurrences"). The first
/// occurrence is created synchronously (its id comes back in the response,
/// alongside the series); the rest are generated asynchronously — see
/// `GET /match-series/:id`'s `status` field.
#[derive(Object)]
struct CreateMatchSeriesInput {
    match_type: MatchType,
    /// Template value every generated occurrence starts from.
    name: String,
    /// Template value every generated occurrence starts from.
    description: String,
    /// Template value every generated occurrence starts from.
    location: Option<Location>,
    /// The first occurrence's start time — must be in the future, and its
    /// own weekday must match `weekday` below (the first occurrence has to
    /// actually land on the day the series recurs on). Also anchors the
    /// recurrence: later occurrences advance from this same time-of-day by
    /// `frequency`.
    starts_at: chrono::DateTime<chrono::Utc>,
    /// The IANA timezone `starts_at` was picked in (e.g. `Europe/London`) —
    /// every later occurrence advances in this zone's local wall-clock time,
    /// so the series' time-of-day stays fixed across DST transitions
    /// instead of drifting by the transition's offset.
    timezone: String,
    /// How often an occurrence recurs: "weekly" | "fortnightly" | "monthly"
    /// | "yearly".
    frequency: String,
    /// The recurrence day: 0 = Sunday .. 6 = Saturday.
    weekday: u8,
    /// When the series stops generating new occurrences. For `AfterN`/
    /// `OnDate` the implied occurrence count (direct for `AfterN`; computed
    /// from `starts_at` and `frequency` for `OnDate`) must be at least 1 —
    /// no upper bound. `Never` recurs indefinitely, with no count to
    /// validate at all.
    ends: CreateMatchSeriesEndInput,
    /// The opposing sides' templates, copied onto every generated
    /// occurrence. At least two are required, same as a one-off match.
    sides: Vec<CreateMatchSeriesSideInput>,
    /// Whether every occurrence counts towards the sport's rating ladder.
    /// Friendly by default, same as `CreateMatchInput.ranked` and for the
    /// same reason.
    ///
    /// This is the only moment a series' occurrences can be made ranked:
    /// generation is unattended, so there is nobody to ask once it is
    /// running, and an organiser who had to switch each generated occurrence
    /// by hand would be running a ranked ladder on a reminder. Set here, the
    /// choice is made once and every occurrence inherits it.
    ///
    /// Refused for a sport with no ladder (`other`), exactly as
    /// `CreateMatchInput.ranked` is. Nothing else is checked, and nothing
    /// else needs to be: a series' sides are team-linked with team self-join
    /// and no invite list, so the only players who can ever reach an
    /// occurrence are Agon accounts — which is the one thing a ranked match
    /// requires of a player (see `mapping::unratable_players`). An organiser
    /// adding someone by hand to a generated occurrence is still checked
    /// there, by `ranked_added_players_reason`.
    ///
    /// There is no series equivalent of `UpdateMatchInput.ranked`, because
    /// there is no `PATCH /match-series` at all. A series created friendly
    /// stays friendly; the occurrences it has already generated can each be
    /// switched individually, under the ordinary per-match ranked lock.
    ranked: Option<bool>,
}

/// A side template as returned by the API — the same shape as
/// `CreateMatchSeriesSideInput`, just named for the output side (mirrors
/// `CreateMatchSideInput`/`MatchSide`).
#[derive(Object)]
struct MatchSeriesSide {
    client_id: String,
    team_id: String,
    name: Option<String>,
    colour: Option<String>,
    max_players: Option<u32>,
}

/// Lifecycle of a recurring match series — independent of any one
/// occurrence's own `MatchStatus`. `Generating` is the brief transient state
/// right after creation while `materialize_series` tops up its first rolling
/// window of occurrences; it flips to `Active` once that happens (for an
/// indefinite series, generation then just keeps going in the background).
/// `Paused`/`Ended` aren't settable through any endpoint in this change —
/// that's a separate piece of work — but `materialize_series` already reacts
/// to both once something else sets them: `Paused` stops generation without
/// touching occurrences already created, `Ended` stops the workflow for
/// good.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
enum MatchSeriesStatus {
    Generating,
    Active,
    Paused,
    Ended,
}

#[derive(Object)]
struct MatchSeries {
    id: String,
    created_by_user_id: String,
    match_type: MatchType,
    name: String,
    description: String,
    location: Option<Location>,
    frequency: String,
    weekday: u8,
    ends: CreateMatchSeriesEndInput,
    sides: Vec<MatchSeriesSide>,
    /// Whether this series' occurrences are generated ranked — see
    /// `CreateMatchSeriesInput.ranked`. A series-level answer, and not
    /// necessarily any one occurrence's: each generated match carries its
    /// own `Match.ranked`, which an organiser may since have flipped.
    ranked: bool,
    /// The ladder those occurrences count towards (e.g. `"tennis"`) —
    /// derived from `match_type`, `Some` exactly when `ranked`, the same
    /// relationship `Match.rating_ladder` has to `Match.ranked`.
    rating_ladder: Option<String>,
    /// User ids holding `Admin` authority over the series (see
    /// `SetSeriesUserRoleInput`) — alongside `created_by_user_id`, who is
    /// always the owner and never listed here. Each is copied onto every
    /// occurrence generated from this point on, as that match's own
    /// `Admin`.
    admin_user_ids: Vec<String>,
    status: MatchSeriesStatus,
    /// How many occurrences have been created so far (including the first,
    /// created synchronously). For a bounded series (`ends: OnDate`/
    /// `AfterN`), climbs toward the total `ends` implies and then stops. For
    /// an indefinite series (`ends: Never`), keeps climbing for as long as
    /// `materialize_series` keeps its rolling window topped up — there's no
    /// total to stop at.
    occurrences_generated: u32,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// `POST /match-series`'s response payload: the created series plus the id
/// of its synchronously-created first occurrence, so the client can
/// navigate straight to it (the same match it would land on creating a
/// one-off match today).
#[derive(Object)]
struct CreateMatchSeriesResult {
    series: MatchSeries,
    first_match_id: String,
}

/// One entry of `GET /match-series/:id/occurrences` — an occurrence this
/// series has generated so far, including the first (created synchronously
/// at series-creation time).
#[derive(Object)]
struct MatchSeriesOccurrence {
    /// 0-based position in the series.
    index: u32,
    starts_at: chrono::DateTime<chrono::Utc>,
    /// The occurrence's own, independently-fetchable match (`GET
    /// /matches/:id`).
    match_id: String,
    /// Set when the occurrence was split into a tournament (players changed
    /// teams mid-match): the tournament is shown in the series in place of
    /// the match, since its later rounds aren't occurrences of the series.
    tournament_id: Option<String>,
    tournament_name: Option<String>,
}

/// One page of a series' occurrences (`GET /match-series/{series_id}/occurrences`).
/// `next_cursor` absent => end.
#[derive(Object)]
struct MatchSeriesOccurrencePage {
    items: Vec<MatchSeriesOccurrence>,
    next_cursor: Option<String>,
}

/// A tournament's generation format.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
enum TournamentFormat {
    Knockout,
    League,
    /// Rounds between the same players with the sides reshuffled each round.
    /// Only ever created by `POST /matches/{id}/split`, never directly.
    Rotating,
}

/// Who enters a tournament.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
enum TournamentEntryAudience {
    Teams,
    Players,
}

/// How entrants are ordered into the bracket/fixture list at `start`.
/// `Manual` reads each entry's `seed`; `Random` shuffles.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
enum TournamentSeeding {
    Random,
    Manual,
}

/// `ends: Manual`'s payload — empty, only the discriminator.
#[derive(Object)]
struct TournamentGenerationManualInput {}

#[derive(Object)]
struct TournamentGenerationRoundRobinInput {
    /// How many times each entrant plays each other entrant. Must be at
    /// least 1.
    times: u32,
}

/// How a **league** tournament's matches get created — see
/// `TournamentGenerationRecord`'s doc comment. Only accepted (and only
/// meaningful) when `CreateTournamentInput.format` is `"league"`: a
/// knockout tournament always generates its bracket automatically at
/// `start`, with no manual mode.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
enum TournamentGenerationInput {
    Manual(TournamentGenerationManualInput),
    RoundRobin(TournamentGenerationRoundRobinInput),
}

/// `POST /tournaments` input. v1 only supports `entry_audience: "teams"` —
/// a teamless tournament (`"players"` on a team sport, squads reassembled
/// each round) is designed but not yet buildable (see `team_formation`'s doc
/// comment on `TournamentTeamFormationRecord`); this input still accepts the
/// fields so the schema doesn't need to change again once it is.
#[derive(Object)]
struct CreateTournamentInput {
    match_type: MatchType,
    name: String,
    description: String,
    format: TournamentFormat,
    /// Sport-specific format/rules applied to every generated match, same
    /// shape as `CreateMatchInput.format`. Optional — omit for each match's
    /// own per-sport default; must match `match_type`'s sport if supplied.
    match_format: Option<MatchFormat>,
    /// Only `Teams` is supported by `start` today.
    entry_audience: TournamentEntryAudience,
    /// `"manual"` | `"auto"` — only meaningful (and only accepted) when
    /// `entry_audience` is `"players"` on a team sport.
    team_formation: Option<String>,
    /// `"wins"` | `"rating"` | `"games_played"` — required when
    /// `team_formation` is `"auto"`.
    team_formation_auto_by: Option<String>,
    squad_size: Option<u32>,
    min_teams: u32,
    max_teams: Option<u32>,
    location: Option<Location>,
    /// "weekly" | "fortnightly" | "monthly" | "yearly". Unused for now —
    /// every generated match starts at `first_round_starts_at` (see
    /// `start_tournament`'s doc comment) — but still stored so a future
    /// auto-cadence feature has somewhere to read it back from. Defaults to
    /// `"weekly"` when omitted.
    frequency: Option<String>,
    /// 0 = Sunday .. 6 = Saturday. Defaults to `first_round_starts_at`'s own
    /// weekday when omitted (and must match it when given, same as before).
    weekday: Option<u8>,
    /// Every generated match's `starts_at`, verbatim — see
    /// `start_tournament`'s doc comment for why this isn't advanced
    /// per-round yet.
    first_round_starts_at: chrono::DateTime<chrono::Utc>,
    timezone: String,
    /// Defaults to 3/1/0 when omitted; irrelevant for knockout.
    points_win: Option<u32>,
    points_draw: Option<u32>,
    points_loss: Option<u32>,
    seeding: TournamentSeeding,
    /// Only accepted when `format` is `"league"` — see
    /// `TournamentGenerationInput`'s doc comment. Defaults to a single
    /// round robin (`RoundRobin { times: 1 }`) when omitted.
    generation: Option<TournamentGenerationInput>,
}

/// `TOURNAMENT#<id>` as the API sees it — see `TournamentRecord`'s doc
/// comment for the full lifecycle.
#[derive(Object)]
struct Tournament {
    id: String,
    created_by_user_id: String,
    name: String,
    description: String,
    match_type: MatchType,
    format: TournamentFormat,
    match_format: Option<MatchFormat>,
    /// `"open"` | `"in_progress"` | `"completed"` | `"cancelled"`.
    status: String,
    entry_audience: TournamentEntryAudience,
    team_formation: Option<String>,
    team_formation_auto_by: Option<String>,
    squad_size: Option<u32>,
    min_teams: u32,
    max_teams: Option<u32>,
    location: Option<Location>,
    frequency: String,
    weekday: u8,
    first_round_starts_at: chrono::DateTime<chrono::Utc>,
    timezone: String,
    points_win: u32,
    points_draw: u32,
    points_loss: u32,
    seeding: TournamentSeeding,
    /// `None` for a knockout tournament — see
    /// `TournamentGenerationInput`'s doc comment.
    generation: Option<TournamentGenerationInput>,
    entry_count: u64,
    /// A teamless tournament's squad name/colour, keyed by squad index
    /// (as a string), set via `PUT /tournaments/{id}/squads/{squad}`. Every
    /// squad needs one before the tournament can start. On start each squad
    /// becomes a tournament team carrying this name and colour, and match
    /// sides and standings rows refer to it by that team's id. Renaming a
    /// squad after that renames its team.
    squad_labels: HashMap<String, SquadLabel>,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// One squad's organiser-chosen name/colour — same two fields as an ad-hoc
/// match side's.
#[derive(Object, Clone)]
struct SquadLabel {
    name: String,
    colour: String,
}

/// `PUT /tournaments/{id}/squads/{squad}` input.
#[derive(Object)]
struct SetSquadLabelInput {
    name: String,
    colour: String,
}

/// One entrant's place in a tournament (`entrant_id` is a team id when
/// `entry_audience` is `Teams`, a user id when `Players`).
#[derive(Object)]
struct TournamentEntry {
    tournament_id: String,
    entrant_id: String,
    /// `"requested"` | `"accepted"` — v1 only ever writes `"accepted"`
    /// (direct add by the organiser; no open-entry/approval flow yet).
    status: String,
    seed: Option<u32>,
    /// Which fixed squad (0-based) this entrant belongs to — only set on a
    /// teamless tournament (`entry_audience: "players"`). `None` is
    /// "unassigned", same as a player with no side in an ordinary match;
    /// set it via `POST /tournaments/{id}/entries/{entrant_id}/squad`.
    squad: Option<u32>,
    added_by_user_id: String,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// One page of `GET /tournaments/{id}/entries`. `next_cursor` absent => end.
#[derive(Object)]
struct TournamentEntryPage {
    items: Vec<TournamentEntry>,
    next_cursor: Option<String>,
}

/// `POST /tournaments/{id}/entries` input — the organiser directly adding an
/// entrant (v1 has no request/approve flow).
#[derive(Object)]
struct AddTournamentEntryInput {
    /// A team id when the tournament's `entry_audience` is `"teams"`.
    entrant_id: String,
    /// Required when the tournament's `seeding` is `"manual"`.
    seed: Option<u32>,
}

/// `POST /tournaments/{id}/entries/{entrant_id}/squad` input — assigns (or
/// reassigns) which fixed squad a teamless entrant plays in, same shape as
/// assigning an unassigned player to a side in an ordinary match.
#[derive(Object)]
struct AssignTournamentEntrySquadInput {
    squad: u32,
}

/// One entrant's standing in a league tournament, computed on read from its
/// generated matches (see `GET /tournaments/{id}/standings`'s doc comment) —
/// never denormalized onto the tournament or entry records.
#[derive(Object)]
struct TournamentStandingsRow {
    entrant_id: String,
    played: u32,
    won: u32,
    drawn: u32,
    lost: u32,
    points: u32,
}

/// `GET /tournaments/{id}/standings` — ordered by `points` descending.
#[derive(Object)]
struct TournamentStandings {
    rows: Vec<TournamentStandingsRow>,
}

/// One match within a tournament, as listed by `GET /tournaments/{id}/matches`
/// — just what a bracket/fixtures view needs (sides, score, round/slot),
/// not the full roster `Match` carries (not needed for a list view; link to
/// `GET /matches/{id}` for that).
#[derive(Object)]
struct TournamentMatchSummary {
    id: String,
    /// 0-based (knockout: 0 = the first round with matches, after byes are
    /// resolved; league: 0 = matchday 1).
    round: u32,
    /// Bracket position within the round; always 0 for league.
    slot: u32,
    starts_at: chrono::DateTime<chrono::Utc>,
    status: MatchStatus,
    sides: Vec<MatchSide>,
    confirmed_score: Option<ConfirmedScore>,
}

/// One page of `GET /tournaments/{id}/matches`. `next_cursor` absent => end.
#[derive(Object)]
struct TournamentMatchPage {
    items: Vec<TournamentMatchSummary>,
    next_cursor: Option<String>,
}

/// The organiser's one-stop update for a match: edit metadata, reconcile the
/// actual line-up, and/or record the result — all in one validated, atomic call.
/// All fields optional; only supplied fields take effect. The server validates
/// the *resulting* state (legal status transition, every scored player has a
/// side, a cancelled match can't be scored, etc.) and rejects the whole request
/// on any violation.
///
/// Score handling is set-vs-submission aware: a supplied `score` only creates a
/// new score submission when it differs from the current one — re-sending the
/// same score while editing, say, the time is a no-op for the score. A genuinely
/// new/changed score creates a submission and (re)starts confirmation.
/// Confirming/disputing a submission is a *different actor's* action and lives on
/// its own endpoint, not here.
#[derive(Object)]
struct UpdateMatchInput {
    name: Option<String>,
    description: Option<String>,
    starts_at: Option<chrono::DateTime<chrono::Utc>>,
    location: Option<Location>,
    /// Move the match through its lifecycle (e.g. cancel).
    status: Option<MatchStatus>,
    /// Ad-hoc players who actually played but weren't invited (e.g. ringers).
    /// They take a spot without being asked anything, so on a match that is
    /// (or this request makes) ranked, every one of them needs an Agon
    /// account: one without is refused (400), and should be invited instead.
    /// Nothing further is asked of them — playing a ranked match is the whole
    /// of the agreement — but a guest has no profile to keep a rating on, and
    /// the pipeline refuses to rate such a match at all rather than rate
    /// around them (see `UnratablePlayers::without_account`).
    added_players: Option<Vec<AddMatchPlayerInput>>,
    /// Reassign existing players to sides (late changes to who played for whom).
    side_assignments: Option<Vec<SetPlayerSideInput>>,
    /// Drop players from the roster entirely, by member id (e.g. someone added
    /// by mistake, or who dropped out before the match). Unlike `side_assignments`
    /// with a `None` side, this removes the player record itself rather than
    /// just unassigning them from a side.
    removed_player_ids: Option<Vec<String>>,
    /// Rename one or more of the match's sides — the custom name given at
    /// creation (or a previous edit here). Only the sides listed are
    /// touched; every other side's name is left alone.
    side_names: Option<Vec<UpdateMatchSideNameInput>>,
    /// Recolour one or more of the match's sides — the colour given at
    /// creation (or a previous edit here). Only the sides listed are
    /// touched; every other side's colour is left alone.
    side_colours: Option<Vec<UpdateMatchSideColourInput>>,
    /// The result. Creates a score submission when changed; for a not-yet-played
    /// match this also completes it. `side_id`s reference the match's sides.
    /// Required to complete a match — there is no server-side fallback if
    /// it's omitted, even for a live-scored match (see `override_live_score`
    /// for submitting one the server disagrees with).
    score: Option<Score>,
    /// For a live-scored football/cricket/netball match: submit `score` even
    /// though it doesn't match what the server derives from the match's own
    /// persisted live detail. Without this, a mismatch is rejected (409)
    /// rather than silently accepted, so `score` staying in sync with live
    /// scoring is the default; this is the explicit escape hatch for a
    /// deliberate correction. Checked whenever the match has live detail
    /// recorded, not just when the submission completes the match — so a
    /// score submitted while live scoring is still in progress (e.g. from
    /// the general result editor instead of finishing the live-scored game)
    /// is held to the same standard. Ignored when there's no live detail to
    /// disagree with.
    override_live_score: Option<bool>,
    winner_side_id: Option<String>,
    /// A separate, fuller version of `score` to persist as the match's
    /// live-scoring record (e.g. attaching a goal-by-goal/ball-by-ball
    /// breakdown to a manual entry without it being what `score` itself
    /// carries). Writes straight to the same record `GET /matches/:id/score`
    /// reads and live scoring incrementally updates — has no bearing on
    /// confirmation, which is `score`'s job alone.
    detailed_score: Option<Score>,
    /// Replace the match's header images. Each references an `Asset` (purpose
    /// `match_header`) the caller created and uploaded. `Some([])` clears the
    /// headers; `None` leaves them unchanged. Any asset not `Uploaded`/owned by
    /// the caller rejects the whole request.
    header_photo_asset_ids: Option<Vec<String>>,
    /// Replace the match's format/rules. `None` leaves it unchanged; must
    /// match the match's sport if supplied.
    format: Option<MatchFormat>,
    /// Change whether a self-serve joiner may ever land unassigned (a hard
    /// ceiling every join link's own `allow_unassigned` is capped by — see
    /// `Match.allow_unassigned`'s doc comment). Gated to a match admin
    /// (owner, an `Admin`-role player, or an admin of a participating team)
    /// — a stricter check than the rest of this input, which any participant
    /// may edit.
    allow_unassigned: Option<bool>,
    /// Change one or more sides' `max_players`/`team_join_enabled`. Omitting
    /// a side from this list leaves both settings untouched; an included
    /// entry sets both together (whole-row replace, not a per-field diff) —
    /// `max_players: None` uncaps that side. Rejected if a new cap would be
    /// below that side's current roster size, or would take a side with no
    /// team and no name above 2 (it needs a name first). Same admin gate as
    /// `allow_unassigned`.
    side_join_settings: Option<Vec<SetSideJoinSettingsInput>>,
    /// Switch the match between ranked and friendly — **only while nobody
    /// could know the result yet**. Refused (400), not ignored, once a score
    /// has been submitted (even one later disputed), the start time has
    /// passed, or the match has left `scheduled`; refused at any time for
    /// switching on a sport with no rating ladder (`other`).
    ///
    /// The lock is a correctness requirement, not a nicety: without it you
    /// could log a game, see that you won, and only *then* put it on the
    /// ladder. It's judged against the match as stored **and** the state this
    /// request would leave it in, because either alone is exploitable in one
    /// call: stored-only lets `{ score, ranked: false }` through on a
    /// not-yet-started match and then records the result, while resulting-only
    /// lets a request push `starts_at` back into the future to unlock a match
    /// that has already been played. So a PATCH that submits a score, moves
    /// the status on, or backdates the start time can't also change this flag
    /// — change the flag first, on its own.
    ///
    /// Re-sending the value the match already has is always accepted, locked
    /// or not: a client that PATCHes its whole edit form mustn't be refused
    /// for mentioning a flag it isn't changing.
    ///
    /// This constrains *changing* the flag only. Choosing it at creation is
    /// unconstrained even for an already-played match; see
    /// `CreateMatchInput.ranked` for why, and for what limits it instead.
    ///
    /// Switching **to** ranked also needs everyone it would rate to be
    /// rateable: every player in a spot must have an Agon account, or it's
    /// refused (400) naming them. Pending invitees don't count — they hold no
    /// spot until they accept — and the waitlist isn't read at all, because a
    /// waitlist entry always names an account and so can never fail this.
    ranked: Option<bool>,
    // Note: no `match_type`. A match's sport is fixed at creation, and a
    // ranked match relies on that: a new sport would move its result to
    // another ladder, or off the ladders altogether. A sport edit, if one is
    // ever added, needs the two checks `ranked` gets in `update_match` —
    // refused on a ranked match while `ranked_lock_reason_for_update` says it
    // is locked, and refused for a ladderless sport whenever it is ranked.
}

#[derive(Object)]
struct SetSideJoinSettingsInput {
    side_id: String,
    max_players: Option<u32>,
    team_join_enabled: bool,
}

/// A single entry in the feed. Modelled as a union so new item types
/// (member joined, achievements, etc.) can be added without breaking clients.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
enum FeedItem {
    Match(FeedMatch),
}

/// A match as it appears in the feed — everything [`Match`] has except the
/// full roster (`players`), which the feed never renders and so never fetches
/// (see `Dao::batch_get_match_summaries`). In its place, `known_participants`:
/// a capped, denormalized hint ("people you follow are playing") computed at
/// fan-out time. For the full roster, fetch the match itself via
/// `GET /matches/:match_id`.
#[derive(Object)]
struct FeedMatch {
    id: String,
    name: String,
    description: String,
    match_type: MatchType,
    status: MatchStatus,
    /// When the match starts / started.
    starts_at: chrono::DateTime<chrono::Utc>,
    location: Option<Location>,
    header_photos: Vec<Photo>,
    /// The opposing sides (always present — score needs them).
    sides: Vec<MatchSide>,
    /// Up to a few participants the viewer follows, so the card can show
    /// "you know who's playing" without the full roster. Always populated
    /// with `is_followed_by_me: true` (that's why they're on the list) —
    /// empty if the viewer doesn't follow any participant directly (e.g. they
    /// only follow an involved team), or for the viewer's own matches.
    known_participants: Vec<UserProfile>,
    /// How many of the match's participants the viewer follows, in total.
    /// `known_participants` itself is capped (see
    /// `agon_services_core::dao::audience::MAX_KNOWN_PLAYERS`), so this is what a
    /// client uses to render "+N more" beyond the hydrated list.
    known_participants_count: u32,
    /// The side *the caller themselves* plays on, if they're a participant in
    /// this match — `None` if they're not playing (they're seeing this card
    /// via a follow) or not yet assigned a side. Lets a client resolve the
    /// score confirm/dispute prompt without the full roster `Match` carries.
    /// NOT the right field for "is the caller going" — see `viewer_is_going`.
    viewer_side_id: Option<String>,
    /// Whether the caller themselves is a participant in this match, playing
    /// or not yet assigned a side — unlike `viewer_side_id`, this is `true`
    /// for an unassigned participant (a match with `allow_unassigned`), so
    /// it's the right field for a feed card's RSVP state ("Going"/"I'm in").
    viewer_is_going: bool,
    /// Whether the caller has a pending (not yet responded to) invitation to
    /// this match. Lets "Coming up" surface a match the caller hasn't
    /// accepted yet, distinct from `viewer_is_going`.
    viewer_invitation_pending: bool,
    /// Side ids the caller could join directly via an accepted membership on
    /// that side's team (`MatchSide.team_join_enabled`) — the feed's
    /// cheaper, denormalized counterpart to `Match.viewer_team_join_side_ids`
    /// (computed per-viewer at fan-out time rather than per-request, since a
    /// feed page can't afford a team lookup per match). Empty, not `None`,
    /// when there's nothing to join — simpler for a client to check
    /// `is_empty()` than unwrap an option.
    viewer_can_join_side_ids: Vec<String>,
    confirmed_score: Option<ConfirmedScore>,
    pending_score: Option<PendingScore>,
    social: MatchSocial,
    format: Option<MatchFormat>,
    /// How many players take a spot on the match in total — every side plus
    /// anyone still unassigned. Unlike summing `MatchSide.player_count`
    /// across `sides`, this also covers unassigned players, so it's the
    /// right figure for a card's "N going" (see `MatchRecord::total_player_count`).
    total_player_count: u32,
    /// The tournament this match was generated by and its place in it, if
    /// any — see `Match.tournament`.
    tournament: Option<MatchTournamentInfo>,
    /// Whether this match counts towards its players' ratings — the same
    /// field as [`Match::ranked`], carried here so a feed card can mark a
    /// ranked match. Without it a ranked match and a friendly are
    /// indistinguishable everywhere except the match's own page, which
    /// undercuts a model whose whole point is that the choice is made up
    /// front and visible.
    ranked: bool,
    /// The ladder the result counts towards — [`Match::rating_ladder`],
    /// derived rather than stored, `Some` exactly when `ranked`.
    rating_ladder: Option<String>,
}

/// One page of the feed. `next_cursor` is an opaque token; when it is
/// absent/null the client has reached the end of the feed.
#[derive(Object)]
struct FeedPage {
    items: Vec<FeedItem>,
    next_cursor: Option<String>,
}

/// A queried `participant`'s result in a match — resolved from the search
/// index's outcome buckets (see `agon_services_core::opensearch::matches::search_matches`),
/// no extra lookup.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
enum MatchOutcome {
    Won,
    Lost,
    Draw,
}

/// A match as it appears in discovery/search results — the same trimmed
/// shape as the feed's `FeedMatch` (no full roster; `MatchSide.roster_preview`
/// covers "show players directly" for small sides), minus the feed-specific
/// `known_participants` (a per-viewer fan-out concept that doesn't apply to
/// a generic search hit) and `viewer_side_id` (no per-viewer audience to
/// source it from cheaply here — see `outcome` below for what a `participant`
/// filter *can* get for free instead).
#[derive(Object)]
struct SearchMatch {
    id: String,
    name: String,
    description: String,
    match_type: MatchType,
    status: MatchStatus,
    starts_at: chrono::DateTime<chrono::Utc>,
    location: Option<Location>,
    header_photos: Vec<Photo>,
    sides: Vec<MatchSide>,
    /// The `participant` query parameter's result in this match — `None` if
    /// no `participant` filter was supplied, or if the match has no
    /// confirmed result yet (not a draw, just undecided).
    outcome: Option<MatchOutcome>,
    confirmed_score: Option<ConfirmedScore>,
    pending_score: Option<PendingScore>,
    social: MatchSocial,
    format: Option<MatchFormat>,
    /// The tournament this match was generated by and its place in it, if
    /// any — see `Match.tournament`.
    tournament: Option<MatchTournamentInfo>,
    /// Whether this match counts towards its players' ratings — see
    /// [`FeedMatch::ranked`]. Search backs the profile's and sport page's
    /// match lists as well as discovery, so without it a player's own list
    /// of ranked games can't be told apart from their friendlies.
    ranked: bool,
    /// The ladder the result counts towards — [`Match::rating_ladder`].
    rating_ladder: Option<String>,
}

/// One page of matches from discovery/search. `next_cursor` absent => end.
#[derive(Object)]
struct MatchPage {
    items: Vec<SearchMatch>,
    next_cursor: Option<String>,
}

/// One page of users (e.g. followers / following). `next_cursor` absent => end.
#[derive(Object)]
struct UserPage {
    items: Vec<UserProfile>,
    next_cursor: Option<String>,
}

/// One page of invitations (the inbox). `next_cursor` absent => end.
#[derive(Object)]
struct InvitationPage {
    items: Vec<InvitationDetail>,
    next_cursor: Option<String>,
}

/// One page of teams (my teams / search). `next_cursor` absent => end.
#[derive(Object)]
struct TeamPage {
    items: Vec<TeamListItem>,
    next_cursor: Option<String>,
}

/// One page of a team's members (`GET /teams/{team_id}/members`).
/// `next_cursor` absent => end.
#[derive(Object)]
struct TeamMemberPage {
    items: Vec<TeamMember>,
    next_cursor: Option<String>,
}

/// JSON-wrapped error body, used instead of `PlainText<String>` on every
/// non-2xx response of the endpoints a paired device (the Garmin watch
/// app) calls. `Communications.makeWebRequest` checks the actual
/// response `Content-Type` header against the `:responseType` the device
/// requested, and — confirmed from a real device — refuses to deliver
/// the real HTTP status at all when they don't match: a `PlainText`
/// (`text/plain`) error body on an endpoint requested as JSON came back
/// as a synthetic `-400`/`INVALID_HTTP_BODY_IN_NETWORK_RESPONSE`
/// instead of the real `409`/`403`/`404`/etc., which the device has no
/// way to distinguish or react to (see docs/garmin-live-scoring.md).
/// Scoped to just the watch-facing endpoints for now — the same masking
/// would apply to any other endpoint's `PlainText` error body too, but
/// only these six are reachable with `device_scope` set (`check_scope`),
/// and a broader switch is a bigger, separate change (also: `check_scope`
/// itself, and any other generic `poem::Error` a handler propagates via
/// `?` rather than a named response variant, still renders as
/// `text/plain` by Poem's own default and isn't covered by this either —
/// see docs/garmin-live-scoring.md's residual-gap note).
#[derive(Object)]
struct ErrorMessage {
    message: String,
}

#[derive(ApiResponse)]
enum GetUserResponse {
    #[oai(status = 200)]
    User(Json<User>),

    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum GetUserProfileResponse {
    #[oai(status = 200)]
    User(Json<UserProfile>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateUserResponse {
    #[oai(status = 200)]
    User(Json<User>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateUserResponse {
    #[oai(status = 200)]
    User(Json<User>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateAssetResponse {
    #[oai(status = 200)]
    Asset(Json<Asset>),

    /// The content type isn't allowed for the requested purpose.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetAssetResponse {
    #[oai(status = 200)]
    Asset(Json<Asset>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateTeamResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is neither the team's owner nor an admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RemoveTeamMemberResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    /// The caller is neither the team's owner nor an admin, or the target is
    /// the team's owner (never removable — see the endpoint's doc comment).
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum DeleteTeamResponse {
    /// The team (and everything in its partition) is gone.
    #[oai(status = 204)]
    Ok,

    /// The caller is not the team's owner.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateTeamMemberRoleResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller is neither the team's owner nor an admin, or the target is
    /// the team's owner (role is permanent — see the endpoint's doc comment).
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The team, or the membership within it, doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum LeaveTeamResponse {
    /// The caller is no longer a member.
    #[oai(status = 204)]
    Ok,

    /// The caller is the team's owner — they must transfer ownership (`POST
    /// /teams/:team_id/transfer-ownership`) before they can leave.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The team doesn't exist, or the caller isn't a member of it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum TransferTeamOwnershipResponse {
    /// Ownership moved; the caller is now an admin instead.
    #[oai(status = 204)]
    Ok,

    /// The target is already the owner, or isn't an accepted member (a
    /// pending invitee, say — ownership can only go to someone who's
    /// actually joined).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is not the team's owner.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The team, or the target membership, doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RevokeInvitationResponse {
    /// The invitation was revoked (or was already gone).
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not allowed to revoke this invitation.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

#[derive(ApiResponse)]
enum SearchUsersResponse {
    #[oai(status = 200)]
    Users(Json<Vec<UserProfile>>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetFeedResponse {
    #[oai(status = 200)]
    Feed(Json<FeedPage>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 404 in this file uses.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum ListMatchesResponse {
    #[oai(status = 200)]
    Matches(Json<MatchPage>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 400 in this file uses.
    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum CreateMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

/// Starts (or extends) a rotating tournament by ending the current match
/// as one round and opening the next with different sides.
#[derive(Object)]
struct SplitMatchInput {
    /// Who plays on which side in the next round. Players not listed keep
    /// the side they have now, so only the players who change teams need to
    /// be sent. Side ids are this match's own; the next round's sides are
    /// copies of them.
    side_assignments: Vec<SetPlayerSideInput>,
    /// The final score of the round being ended. Leave out for a live-scored
    /// match: the server uses the score its live events add up to.
    score: Option<Score>,
    /// The winning side of the round being ended, if `score` doesn't say.
    winner_side_id: Option<String>,
}

#[derive(ApiResponse)]
enum SplitMatchResponse {
    /// The next round's match.
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only a match's owner or an admin can split it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The match stopped being in progress before the split went through.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is not a participant in this match, so may not edit it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The submitted `score` doesn't match what the server derives from the
    /// match's own persisted live detail. Refresh and resubmit, or set
    /// `override_live_score` to submit it anyway.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateMatchSeriesResponse {
    #[oai(status = 200)]
    Series(Json<CreateMatchSeriesResult>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetMatchSeriesResponse {
    #[oai(status = 200)]
    Series(Json<MatchSeries>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListMatchSeriesOccurrencesResponse {
    #[oai(status = 200)]
    Occurrences(Json<MatchSeriesOccurrencePage>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// `PATCH /match-series/:id`'s input: moves a series between `Active`,
/// `Paused`, and `Ended`. `Generating` can't be set here — it's an internal
/// transient state `materialize_series` owns.
#[derive(Object)]
struct UpdateMatchSeriesInput {
    status: MatchSeriesStatus,
}

#[derive(ApiResponse)]
enum UpdateMatchSeriesResponse {
    #[oai(status = 200)]
    Series(Json<MatchSeries>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only the series' owner or an admin may pause/resume/end it.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// `POST /match-series/:series_id/users/:user_id/role`'s input: grants or
/// revokes a series admin. Only `Admin`/`Player` are accepted — mirrors
/// `SetMatchPlayerRoleInput`.
#[derive(Object)]
struct SetSeriesUserRoleInput {
    role: MatchPlayerRole,
}

#[derive(ApiResponse)]
enum SetSeriesUserRoleResponse {
    /// The role was changed; `GET /match-series/:id`'s `admin_user_ids`
    /// already reflects it on the next read.
    #[oai(status = 204)]
    Ok,

    /// Tried to set the `Owner`/`SideAdmin` role — a series has neither:
    /// `created_by_user_id` is the permanent owner, and there's nothing for
    /// `SideAdmin` to apply to.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the series' owner or an admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTournamentEntriesResponse {
    #[oai(status = 200)]
    Entries(Json<TournamentEntryPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum AddTournamentEntryResponse {
    #[oai(status = 200)]
    Entry(Json<TournamentEntry>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The tournament (or, for `"teams"`, the entrant team) doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// This entrant already has an entry.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum AssignTournamentEntrySquadResponse {
    #[oai(status = 200)]
    Entry(Json<TournamentEntry>),

    /// The tournament isn't teamless, or isn't `"open"`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum SetSquadLabelResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    /// The tournament isn't teamless, or isn't `"open"`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum WithdrawTournamentEntryResponse {
    /// The entry no longer exists.
    #[oai(status = 204)]
    Ok,

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum StartTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetTournamentStandingsResponse {
    #[oai(status = 200)]
    Standings(Json<TournamentStandings>),

    /// Standings aren't meaningful for a knockout tournament, or a
    /// teamless one (not supported yet).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTournamentMatchesResponse {
    #[oai(status = 200)]
    Matches(Json<TournamentMatchPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CancelTournamentResponse {
    #[oai(status = 200)]
    Tournament(Json<Tournament>),

    /// The tournament is already `"completed"`/`"cancelled"`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't the tournament's owner/admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum SubmitScoreResponse {
    #[oai(status = 200)]
    Submission(Json<ScoreSubmission>),

    /// The score is invalid (e.g. references a player without a side, or the
    /// match is Scheduled/Cancelled and cannot be scored).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RespondToScoreResponse {
    #[oai(status = 200)]
    Submission(Json<ScoreSubmission>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not a participant of the side they are responding for, or
    /// the submission has already been superseded.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListScoreSubmissionsResponse {
    #[oai(status = 200)]
    Submissions(Json<Vec<ScoreSubmission>>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Result of liking/unliking a match.
#[derive(ApiResponse)]
enum LikeResponse {
    /// The like now exists (like) or no longer exists (unlike).
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListLikesResponse {
    #[oai(status = 200)]
    Users(Json<UserPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListCommentsResponse {
    #[oai(status = 200)]
    Comments(Json<CommentPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateCommentResponse {
    #[oai(status = 200)]
    Comment(Json<Comment>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateCommentResponse {
    #[oai(status = 200)]
    Comment(Json<Comment>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not the comment's author.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

#[derive(ApiResponse)]
enum DeleteCommentResponse {
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not the comment's author.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListNotificationsResponse {
    #[oai(status = 200)]
    Notifications(Json<NotificationPage>),
}

#[derive(ApiResponse)]
enum UnreadCountResponse {
    #[oai(status = 200)]
    Count(Json<UnreadCount>),
}

#[derive(ApiResponse)]
enum MarkNotificationReadResponse {
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// The client platform a registered push token belongs to.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
enum DevicePlatform {
    Web,
    Android,
    Ios,
}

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

/// How far into the past a match/tournament's start time is allowed to be
/// when it isn't being created with a result (i.e. it's still "Scheduled",
/// not "Completed") — covers someone logging a game shortly after it
/// actually started instead of waiting for the no-score/has-score split to
/// force it into the future. Older than this and it's rejected outright.
const MAX_SCHEDULED_START_IN_PAST: chrono::Duration = chrono::Duration::hours(24);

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
struct PairDeviceOutput {
    /// A long-lived bearer credential this device should send as
    /// `Authorization: Bearer <access_token>` on every subsequent request —
    /// the same header, and the same `AuthSchema`, as a normal user session.
    access_token: String,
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
    Pending,

    /// The code was confirmed and then already claimed by an earlier
    /// request, or has expired since being confirmed. Terminal, unlike
    /// `Pending` — the device should generate a fresh code and restart
    /// pairing rather than keep polling this one.
    #[oai(status = 400)]
    InvalidCode(PlainText<String>),

    /// Device pairing isn't configured on this deployment (no
    /// `AGON_DEVICE_JWT_PRIVATE_KEY` — see `DeviceTokenSigner::from_env`).
    #[oai(status = 503)]
    NotConfigured(PlainText<String>),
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

#[derive(ApiResponse)]
enum GetMatchScoreResponse {
    #[oai(status = 200)]
    Score(Json<Score>),

    /// The match exists but has no score recorded. See `ErrorMessage`'s
    /// doc comment on why this is JSON, not the `PlainText` every other
    /// 404 in this file uses.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum AppendLiveEventsResponse {
    #[oai(status = 200)]
    Ok(Json<LiveScoreSnapshot>),

    /// See `ErrorMessage`'s doc comment on why every error variant on
    /// this response is JSON, not the `PlainText` most others in this
    /// file use — this is the endpoint whose masked `Conflict` (below)
    /// was actually observed breaking the watch app on a real device.
    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),

    /// Only a participant may record live events for a match.
    #[oai(status = 403)]
    Forbidden(Json<ErrorMessage>),

    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),

    /// `expected_last_seq` doesn't match the match's current log tip —
    /// another device advanced it, or this is a stale retry. The caller
    /// should re-fetch the log/state and reconcile before retrying.
    #[oai(status = 409)]
    Conflict(Json<ErrorMessage>),
}

/// Up to this many samples in one `POST .../metrics` call.
/// The watch normally sends 6 per 30s, but a watch that was offline catches up
/// in larger batches. 500 samples is about 40 KB of GPS fixes, well under
/// DynamoDB's 400 KB item limit, and covers 40 minutes of 5s samples.
const MAX_METRIC_SAMPLES_PER_BATCH: usize = 500;

/// A heart-rate reading.
#[derive(Object)]
struct HeartRateSampleInput {
    /// Seconds after the batch's `started_at`.
    offset_s: i64,
    /// Beats per minute.
    bpm: u32,
}

/// Distance covered since the previous distance sample.
#[derive(Object)]
struct DistanceSampleInput {
    /// Seconds after the batch's `started_at`.
    offset_s: i64,
    metres: f64,
}

/// A GPS fix.
#[derive(Object)]
struct GpsSampleInput {
    /// Seconds after the batch's `started_at`.
    offset_s: i64,
    /// Degrees.
    lat: f64,
    lng: f64,
    /// Connect IQ position quality, 0 (not available) to 4 (good).
    quality: u8,
}

/// A batch of heart-rate readings.
#[derive(Object)]
struct HeartRateBatchInput {
    /// When the device took the batch's first sample; `offset_s` on each
    /// sample is relative to this.
    started_at: chrono::DateTime<chrono::Utc>,
    samples: Vec<HeartRateSampleInput>,
}

#[derive(Object)]
struct DistanceBatchInput {
    started_at: chrono::DateTime<chrono::Utc>,
    samples: Vec<DistanceSampleInput>,
}

#[derive(Object)]
struct GpsBatchInput {
    started_at: chrono::DateTime<chrono::Utc>,
    samples: Vec<GpsSampleInput>,
}

/// A batch of wearable-metric samples to append for the calling device's own
/// account; the `metric` says which kind.
#[derive(Union)]
#[oai(one_of, discriminator_name = "metric")]
enum AppendMetricBatchInput {
    #[oai(mapping = "heart_rate")]
    HeartRate(HeartRateBatchInput),
    #[oai(mapping = "distance")]
    Distance(DistanceBatchInput),
    #[oai(mapping = "gps")]
    Gps(GpsBatchInput),
}

/// One player's heart rate and distance for a match, from their watch.
#[derive(Object)]
struct PlayerMetricsSummary {
    user_id: String,
    /// Highest heart rate recorded, in beats per minute.
    max_heart_rate_bpm: Option<u32>,
    /// Mean heart rate over the match, in beats per minute.
    avg_heart_rate_bpm: Option<u32>,
    /// Distance travelled during the match, in metres.
    distance_m: Option<f64>,
    /// Whether this player's GPS fixes are good enough to draw a heat map:
    /// enough fixes, and most of them at Connect IQ's top quality band.
    gps_heat_map_available: bool,
}

#[derive(Object)]
struct HeartRatePoint {
    at: chrono::DateTime<chrono::Utc>,
    bpm: u32,
}

#[derive(Object)]
struct DistancePoint {
    at: chrono::DateTime<chrono::Utc>,
    /// Metres covered since the previous point.
    metres: f64,
}

#[derive(Object)]
struct GpsPoint {
    at: chrono::DateTime<chrono::Utc>,
    lat: f64,
    lng: f64,
}

/// Which wearable metric to read.
#[derive(Enum, Clone, Copy)]
#[oai(rename_all = "snake_case")]
enum MetricKind {
    HeartRate,
    Distance,
    Gps,
}

#[derive(Object)]
struct HeartRateSeries {
    points: Vec<HeartRatePoint>,
}

#[derive(Object)]
struct DistanceSeries {
    points: Vec<DistancePoint>,
}

#[derive(Object)]
struct GpsSeries {
    /// False when the player's GPS track isn't good enough for a heat map
    /// (see `GpsContributionRecord::supports_heat_map`); `points` is then
    /// empty.
    available: bool,
    /// Good-quality fixes only.
    points: Vec<GpsPoint>,
}

/// One player's readings of one metric over a match, oldest first.
#[derive(Union)]
#[oai(one_of, discriminator_name = "metric")]
enum PlayerMetricSeries {
    #[oai(mapping = "heart_rate")]
    HeartRate(HeartRateSeries),
    #[oai(mapping = "distance")]
    Distance(DistanceSeries),
    #[oai(mapping = "gps")]
    Gps(GpsSeries),
}

#[derive(Object)]
struct MatchMetricsSummary {
    /// Only players whose watch recorded something.
    players: Vec<PlayerMetricsSummary>,
}

#[derive(ApiResponse)]
enum AppendMetricBatchResponse {
    /// Appended. The summary and series are read from their own endpoints.
    #[oai(status = 204)]
    Ok,

    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),

    #[oai(status = 403)]
    Forbidden(Json<ErrorMessage>),

    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

/// One page of a match's live event log, oldest first. `next_cursor` absent
/// => end.
#[derive(Object)]
struct LiveEventPage {
    items: Vec<LiveEvent>,
    next_cursor: Option<String>,
}

/// The match's current live-scoring counter — `GET
/// /matches/:match_id/live/seq`. A client with no cached mutation response
/// to seed `expected_last_seq` from (a fresh page load, a different device)
/// needs this: the physical event log's own max seq (`GET
/// /matches/:match_id/live/events`) is *not* a safe substitute once any
/// event has ever been undone — it permanently understates the true
/// counter from that point on (see `Dao::delete_live_event`'s doc comment).
#[derive(Object)]
struct LiveSeq {
    last_seq: u32,
}

#[derive(ApiResponse)]
enum GetLiveSeqResponse {
    #[oai(status = 200)]
    Ok(Json<LiveSeq>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 404 in this file uses.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum ListLiveEventsResponse {
    #[oai(status = 200)]
    Events(Json<LiveEventPage>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 404 in this file uses — the watch app's
    /// own undo feature now depends on this endpoint (see
    /// `docs/garmin-live-scoring.md`), same as the six it already called.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum DeleteLiveEventResponse {
    /// Deleted; the returned state has already been recomputed without it.
    #[oai(status = 200)]
    Ok(Json<LiveScoreSnapshot>),

    /// See `ErrorMessage`'s doc comment on why every error variant on
    /// this response is JSON — this is scoped the same way as
    /// `AppendLiveEventsResponse` (`SCOPE_LIVE_SCORING`), even though no
    /// current client (the watch app included) calls it yet.
    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),

    /// The caller is not a match admin.
    #[oai(status = 403)]
    Forbidden(Json<ErrorMessage>),

    /// Either the match or that specific seq doesn't exist.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
enum AmendLiveEventResponse {
    /// Amended; the returned state has already been recomputed with the
    /// corrected content.
    #[oai(status = 200)]
    Ok(Json<LiveScoreSnapshot>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Either the match or that specific seq doesn't exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateTeamResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTeamsResponse {
    #[oai(status = 200)]
    Teams(Json<TeamPage>),
}

#[derive(ApiResponse)]
enum GetTeamResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListTeamMembersResponse {
    #[oai(status = 200)]
    Members(Json<TeamMemberPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum AddTeamMembersResponse {
    #[oai(status = 200)]
    Team(Json<Team>),

    /// The caller is neither the team's owner nor an admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum AddInvitationsResponse {
    #[oai(status = 200)]
    Invitations(Json<Vec<Invitation>>),

    /// The caller is not a participant in this match, so may not invite others.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The team or match being invited to was not found.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The request invites the caller to their own match.
    #[oai(status = 400)]
    BadRequest(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListInvitationsResponse {
    #[oai(status = 200)]
    Invitations(Json<InvitationPage>),
}

#[derive(ApiResponse)]
enum CreateJoinLinkResponse {
    #[oai(status = 200)]
    JoinLink(Json<JoinLink>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only a match admin may create a join link.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListJoinLinksResponse {
    #[oai(status = 200)]
    JoinLinks(Json<Vec<JoinLink>>),

    /// Only a match admin may list this match's join links.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RevokeJoinLinkResponse {
    #[oai(status = 204)]
    Ok,

    /// Only a match admin may revoke this join link.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetJoinLinkPreviewResponse {
    #[oai(status = 200)]
    Preview(Json<JoinLinkPreview>),

    /// No such link, or it's been revoked.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Why joining/accepting into a match roster was refused — the machine
/// -readable half of `RosterConflict`, so a client can tell "there's no room,
/// offer the waiting list" apart from "you're already in" without matching on
/// `message` text.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
enum RosterConflictKind {
    /// The caller is already on this match's roster (or the invitation was
    /// already accepted/declined).
    AlreadyOnRoster,
    /// The targeted side has no room. `POST /matches/:match_id/waitlist/join`
    /// queues for it instead.
    SideFull,
    /// The match's derived overall cap has no room. `POST
    /// /matches/:match_id/waitlist/join` queues for it instead.
    MatchFull,
}

/// Typed 409 body for a roster join/accept conflict — see
/// `RosterConflictKind`.
#[derive(Object)]
struct RosterConflict {
    kind: RosterConflictKind,
    message: String,
}

impl RosterConflict {
    fn already_on_roster(message: impl Into<String>) -> Self {
        Self {
            kind: RosterConflictKind::AlreadyOnRoster,
            message: message.into(),
        }
    }
}

#[derive(ApiResponse)]
enum JoinMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The match or the targeted side is full, or the caller is already on
    /// the roster — see `RosterConflict::kind`.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

/// A person waiting for a spot on a match/side — see
/// `dao::records::MatchWaitlistEntryRecord`. Deliberately lighter than
/// `MatchPlayer`: a waitlist entry is always a real account (only an
/// authenticated caller can join one), so there's no external-member case to
/// carry.
#[derive(Object)]
struct WaitlistEntry {
    user_id: String,
    name: String,
    avatar_url: Option<String>,
    /// The side they're waiting for; `None` = waiting for any/unassigned spot.
    side_id: Option<String>,
    waitlisted_at: chrono::DateTime<chrono::Utc>,
    /// This entry's 1-based place in the queue — for the side it's waiting
    /// for if it named one, otherwise across the whole match. Longest-waiting
    /// first. Informational only: moving someone in is always a manual admin
    /// pick, never automatic promotion by position.
    position: u32,
}

#[derive(ApiResponse)]
enum ListWaitlistResponse {
    #[oai(status = 200)]
    Entries(Json<Vec<WaitlistEntry>>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Join a match's waitlist — via the same join-link token / team self-join
/// eligibility `POST /matches/:match_id/join` resolves a side from
/// (`JoinMatchInput`'s fields, reused as-is), but with no capacity check:
/// the whole point is queueing for a spot that isn't free right now. If the
/// caller has a pending invitation to this match, that invitation is
/// accepted in the same step (so it isn't left dangling, and they aren't
/// asked to respond separately) and `token`/`side_id` are ignored in favor
/// of the invitation's own side.
#[derive(ApiResponse)]
enum WaitlistJoinResponse {
    #[oai(status = 201)]
    Entry(Json<WaitlistEntry>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is already on the match's roster, or already on its
    /// waitlist.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

#[derive(ApiResponse)]
enum LeaveWaitlistResponse {
    /// The caller is no longer on the waitlist (or wasn't to begin with —
    /// leaving is idempotent, same as `POST /matches/:match_id/leave`).
    #[oai(status = 204)]
    Ok,

    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Move a waitlisted player into a real roster spot — admin-only, and only
/// if one is actually free: a cap is usually the number a pitch was booked
/// for, so raising it (rather than moving someone in past it) is the
/// organiser's call. Nobody is promoted automatically; this is always a
/// manual pick.
#[derive(ApiResponse)]
enum MoveInFromWaitlistResponse {
    /// Moved in; the match/side headcounts already reflect it.
    #[oai(status = 204)]
    Ok,

    /// The match is ranked and the waiting player hasn't opted in to its
    /// sport's ladder. Nobody can opt in on someone else's behalf, so this
    /// isn't the consent 422 the joining endpoints answer. Switching a match
    /// to ranked already refuses while anyone waiting isn't opted in, so this
    /// is the backstop for a waitlist join that raced that switch, or one
    /// from before ranked matches asked for consent at all. The way
    /// round it goes through the player: remove the entry and invite them, and
    /// they consent when they accept.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// No free spot — see `RosterConflict::kind`.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

#[derive(ApiResponse)]
enum TransferMatchOwnershipResponse {
    /// Ownership moved; the caller is now an admin instead.
    #[oai(status = 204)]
    Ok,

    /// The target is already the owner, or isn't an accepted player (a
    /// pending invitee, say — ownership can only go to someone who's
    /// actually joined).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller is not the match's owner.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Promote a player to admin, or demote an admin back to a plain player.
#[derive(ApiResponse)]
enum SetMatchPlayerRoleResponse {
    /// The role was changed; the match's own `players`/`viewer_role` already
    /// reflect it on the next read.
    #[oai(status = 204)]
    Ok,

    /// Tried to set (or the target already holds) the `Owner` role — that
    /// only ever moves via `POST /matches/:match_id/transfer-ownership`.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match doesn't exist, or the target isn't a player on it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Set a match's open-join scope — `PUT /matches/:match_id/open-join`.
#[derive(ApiResponse)]
enum SetOpenJoinPolicyResponse {
    #[oai(status = 200)]
    Scope(Json<OpenJoinScope>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Close a match back to invite/link/team-only — `DELETE
/// /matches/:match_id/open-join`. Idempotent.
#[derive(ApiResponse)]
enum ClearOpenJoinPolicyResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Open or close one side to individual ringers — `PUT
/// /matches/:match_id/sides/:side_id/open-join`.
#[derive(ApiResponse)]
enum SetSideOpenJoinResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match doesn't exist, or the side isn't part of it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Whole-value replace of one side's `MatchPlayerRole::SideAdmin` grants —
/// `PUT /matches/:match_id/sides/:side_id/admins`.
#[derive(Object)]
struct SetSideAdminsInput {
    /// The users who should hold `SideAdmin` over this side afterward — an
    /// empty list clears it. Replaces the side's current grants wholesale,
    /// same convention as `SideOpenJoinInput`.
    user_ids: Vec<String>,
}

#[derive(ApiResponse)]
enum SetSideAdminsResponse {
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match doesn't exist, or the side isn't part of it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Request to join a match through its open-join policy — `POST
/// /matches/:match_id/join-requests`. Used only when the policy requires
/// approval; otherwise `POST /matches/:match_id/join` seats the caller
/// directly. See `JoinRequestInput`'s doc comment.
#[derive(ApiResponse)]
enum CreateJoinRequestResponse {
    #[oai(status = 201)]
    Request(Json<JoinRequest>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is already on the roster, or already has a request
    /// (pending or decided) for this match.
    #[oai(status = 409)]
    Conflict(PlainText<String>),
}

/// List a match's join requests, oldest-requested first — admin-only, same
/// as `GET /matches/:match_id/waitlist`.
#[derive(ApiResponse)]
enum ListJoinRequestsResponse {
    #[oai(status = 200)]
    Requests(Json<Vec<JoinRequest>>),

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Approve or decline a pending join request — admin-only.
#[derive(ApiResponse)]
enum DecideJoinRequestResponse {
    /// Approved: the requester is now seated and the match/side headcounts
    /// already reflect it. Declined: the request is marked `Declined`;
    /// nothing else changes.
    #[oai(status = 204)]
    Ok,

    /// The caller isn't a match admin.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// The match doesn't exist, or there's no such request.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The request is no longer pending (already decided), or (approving
    /// only) a cap has been reached since the caller's own read.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

#[derive(ApiResponse)]
enum LeaveMatchResponse {
    /// The caller is no longer on the roster.
    #[oai(status = 204)]
    Ok,

    /// The caller is the match's owner — they must transfer ownership (`POST
    /// /matches/:match_id/transfer-ownership`) before they can leave.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The match doesn't exist, or the caller isn't an accepted player on it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetInvitationResponse {
    #[oai(status = 200)]
    Invitation(Json<InvitationDetail>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RespondToInvitationResponse {
    #[oai(status = 200)]
    Invitation(Json<Invitation>),

    /// The invitation does not exist.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not the user this invitation targets.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    /// Accepting a match invitation into a full match/side — the invitation
    /// is left pending. See `RosterConflict::kind` (only ever `SideFull` or
    /// `MatchFull` here); `POST /matches/:match_id/waitlist/join` accepts the
    /// invitation and queues for the spot in one step.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

#[derive(ApiResponse)]
enum RespondByTokenResponse {
    #[oai(status = 200)]
    Invitation(Json<Invitation>),

    /// No invitation matches the supplied token.
    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// See `RespondToInvitationResponse::Conflict`.
    #[oai(status = 409)]
    Conflict(Json<RosterConflict>),
}

/// Result of a follow/unfollow action.
#[derive(ApiResponse)]
enum FollowResponse {
    /// The follow edge now exists (follow) or no longer exists (unfollow).
    #[oai(status = 204)]
    Ok,

    /// The request is not allowed, e.g. following yourself.
    #[oai(status = 400)]
    BadRequest(PlainText<String>),

    /// The user or team being followed was not found.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListFollowsResponse {
    #[oai(status = 200)]
    Users(Json<UserPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// `GET /users/:user_id/ratings/:ladder/history`.
///
/// There is deliberately **no status for a withheld rating** — and none for
/// an unknown user either. An empty page is the answer to "no published
/// rating on this ladder" however that came about: never played it, still in
/// placements, or no such user. A response that fired only while a rating was
/// being withheld would be exactly the hint the withholding exists to
/// prevent, in the same way `User::rating_placements` is kept off other
/// people's profiles.
#[derive(ApiResponse)]
enum GetRatingHistoryResponse {
    #[oai(status = 200)]
    History(Json<RatingHistoryPage>),

    /// `ladder` doesn't name a rating ladder. Ladders are sport tags, and
    /// `other` deliberately has none (see `rating::ladder_for`).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[OpenApi]
impl Api {
    #[oai(path = "/ping", method = "get")]
    async fn ping(&self) -> Result<PlainText<String>> {
        Ok(PlainText("Pong".to_string()))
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
    async fn require_uid(&self, dao: &dao::Dao, jwt: &JwtClaims) -> Result<String> {
        require_uid(dao, jwt).await
    }

    /// Same as `require_uid`, but also accepts a token whose `device_scope`
    /// is exactly `allowed_scope` — for the small set of endpoints a paired
    /// device is actually meant to call (see `check_scope`). A full,
    /// unscoped credential still passes too, same as `require_uid` — this
    /// only ever *widens* what's accepted, never narrows it below a normal
    /// login.
    async fn require_uid_scoped(
        &self,
        dao: &dao::Dao,
        device_touch: &DeviceTouchCache,
        jwt: &JwtClaims,
        allowed_scope: &str,
    ) -> Result<String> {
        check_scope(jwt, Some(allowed_scope))?;
        let uid = dao
            .get_user_id_by_sub(&jwt.sub)
            .await
            .map_err(dao_internal)?
            .ok_or_else(|| Error::from_string("user not found", StatusCode::UNAUTHORIZED))?;
        touch_device_last_used(dao, device_touch, jwt, &uid).await;
        Ok(uid)
    }

    #[oai(path = "/users/me", method = "get")]
    async fn get_current_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<GetUserResponse> {
        // Scoped (not just an unchecked AuthSchema, which is what this
        // handler had before): a paired device needs its own account's
        // internal user id (to then call GET /matches?participant=<id> for
        // its match picker — see docs/garmin-live-scoring.md), and this is
        // the only endpoint that hands that back for "whoever this token
        // belongs to" rather than needing the id already in hand.
        check_scope(&jwt_data, Some(SCOPE_LIVE_SCORING))?;
        info!("Getting current user");
        // Resolve sub -> internal id. A caller who hasn't signed up yet maps to
        // nothing → 404 (the existing contract for /users/me).
        let uid = match dao
            .get_user_id_by_sub(&jwt_data.sub)
            .await
            .map_err(dao_internal)?
        {
            Some(id) => id,
            None => {
                return Ok(GetUserResponse::NotFound(Json(ErrorMessage {
                    message: "user not found".into(),
                })));
            }
        };
        touch_device_last_used(dao, device_touch, &jwt_data, &uid).await;
        let record = match dao.get_user(&uid).await.map_err(dao_internal)? {
            Some(r) => r,
            None => {
                return Ok(GetUserResponse::NotFound(Json(ErrorMessage {
                    message: "user not found".into(),
                })));
            }
        };
        // Own profile: not "followed by me".
        let profile = user_profile_from_record(&record, false);
        Ok(GetUserResponse::User(Json(User {
            rating_placements: rating_placements_from_record(&record),
            is_admin: record.is_admin,
            email: record.email,
            profile,
        })))
    }

    #[oai(path = "/users/me", method = "patch")]
    async fn update_current_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<UpdateUserInput>,
    ) -> Result<UpdateUserResponse> {
        info!("Updating current user profile");
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        // Resolve an attached asset id to its stored URL (must be Uploaded, owned
        // by the caller, and of `profile_image` purpose). Some(Some(url)) = set
        // image; None = leave as-is.
        let resolved_image: Option<Option<String>> = match &input.profile_image_asset_id {
            Some(asset_id) => {
                let ids = std::slice::from_ref(asset_id);
                match resolve_asset_urls(dao, &uid, "profile_image", ids).await? {
                    Ok(resolved) => Some(resolved.into_iter().next().map(|(_, url)| url)),
                    Err(msg) => {
                        return Ok(UpdateUserResponse::ValidationError(PlainText(msg)));
                    }
                }
            }
            None => None,
        };

        dao.update_user_profile(
            &uid,
            input.name.as_deref(),
            resolved_image.as_ref().map(|o| o.as_deref()),
        )
        .await
        .map_err(|e| match e {
            dao::DaoError::NotFound(_) => {
                Error::from_string("user not found", StatusCode::NOT_FOUND)
            }
            other => dao_internal(other),
        })?;

        // Return the updated profile.
        let record = dao
            .get_user(&uid)
            .await
            .map_err(dao_internal)?
            .ok_or_else(|| Error::from_string("user not found", StatusCode::NOT_FOUND))?;
        let profile = user_profile_from_record(&record, false);
        Ok(UpdateUserResponse::User(Json(User {
            rating_placements: rating_placements_from_record(&record),
            is_admin: record.is_admin,
            email: record.email,
            profile,
        })))
    }

    #[oai(path = "/assets", method = "post")]
    async fn create_asset(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateAssetInput>,
    ) -> Result<CreateAssetResponse> {
        info!("Creating asset for content type {}", input.content_type);
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        // Validate the content type against the purpose (images only for now):
        // the formats the worker can decode and re-encode into served variants
        // (`agon_worker/src/image_variants.rs`). Anything else would only be
        // marked `failed` after the upload.
        if !UPLOAD_IMAGE_TYPES.contains(&input.content_type.as_str()) {
            return Ok(CreateAssetResponse::ValidationError(PlainText(
                "content_type not allowed for this purpose".into(),
            )));
        }

        // Enforce a size limit up front: the declared length must be positive and
        // within the max. It's baked into the presigned PUT below, so S3 also
        // rejects an upload whose actual size differs from what was declared.
        if input.content_length <= 0 || input.content_length > MAX_UPLOAD_BYTES {
            return Ok(CreateAssetResponse::ValidationError(PlainText(format!(
                "content_length must be between 1 and {MAX_UPLOAD_BYTES} bytes"
            ))));
        }

        let id = new_id();
        // Provider-agnostic object key, under the private `originals/` prefix
        // CloudFront won't serve: the original still carries its metadata (EXIF
        // location etc.). The worker renders resized, metadata-free variants
        // under `{purpose}/{id}/` from it, then flips the asset to Uploaded
        // with the largest variant's URL.
        let storage_key = format!("originals/{}/{}", upload_purpose_str(&input.purpose), id);
        let record = dao::records::AssetRecord {
            id: id.clone(),
            owner_user_id: uid,
            purpose: upload_purpose_str(&input.purpose).to_string(),
            content_type: input.content_type,
            content_length: input.content_length,
            status: String::from("pending"),
            storage_key,
            url: None,
            created_at: now_iso(),
        };
        dao.create_asset(&record).await.map_err(dao_internal)?;
        Ok(CreateAssetResponse::Asset(Json(
            asset_from_record(assets, &record).await,
        )))
    }

    #[oai(path = "/assets/:asset_id", method = "get")]
    async fn get_asset(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(asset_id): Path<String>,
    ) -> Result<GetAssetResponse> {
        info!("Getting asset {asset_id}");
        match dao.get_asset(&asset_id).await.map_err(dao_internal)? {
            // Pending assets get a fresh presigned upload target on each read
            // (the previous one may have expired) — that is the retry mechanism.
            Some(record) => Ok(GetAssetResponse::Asset(Json(
                asset_from_record(assets, &record).await,
            ))),
            None => Ok(GetAssetResponse::NotFound(PlainText(
                "asset not found".into(),
            ))),
        }
    }

    #[oai(path = "/users/:user_id", method = "get")]
    async fn get_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
    ) -> Result<GetUserProfileResponse> {
        info!("Getting user {user_id}");
        let record = match dao.get_user(&user_id).await.map_err(dao_internal)? {
            Some(r) => r,
            None => {
                return Ok(GetUserProfileResponse::NotFound(PlainText(
                    "user not found".into(),
                )));
            }
        };
        let caller_uid = self.require_uid(dao, &jwt_data).await?;
        let is_followed = if caller_uid == user_id {
            false
        } else {
            dao.is_following_user(&caller_uid, &user_id)
                .await
                .map_err(dao_internal)?
        };
        Ok(GetUserProfileResponse::User(Json(
            user_profile_from_record(&record, is_followed),
        )))
    }

    /// A player's rating over time on one ladder, oldest first.
    ///
    /// Read from `USER#<uid>` / `RATING#<ladder>#<played_at>#<matchId>`, which
    /// the rating pipeline has written since it shipped — one item per rated
    /// match, carrying the before and after of both μ and σ. Nothing is
    /// recomputed here except the display scale, and the collection is
    /// time-ordered by its own key, so this handler is a read and a map.
    ///
    /// **Published ratings only, and that is the whole of the
    /// authorization.** A rating in placements is withheld from everybody
    /// including its owner — `UserProfile::ratings` has the argument — so the
    /// test is `published(matches_rated)` on the stored rating and nothing at
    /// all about who is asking. One condition, in one place, on the only
    /// endpoint that serves this collection: the same reason
    /// `published_ratings_from_record` does the filtering for profiles rather
    /// than leaving it to each caller.
    ///
    /// Once published the **whole** path is returned, placement matches
    /// included. The early points have a wide band narrowing as the player
    /// settles, which is the honest shape of a new rating and the most
    /// interesting thing on the chart — not something to trim off.
    ///
    /// Ascending only, with no `from` parameter: `Dao::list_rating_history`
    /// walks forwards because a chart plots left to right and the planned
    /// `RepairRatings` replay walks forwards too, and a client wanting the
    /// recent end can reverse a page it already holds. `from` exists for that
    /// replay and isn't a client concern.
    #[oai(path = "/users/:user_id/ratings/:ladder/history", method = "get")]
    async fn get_rating_history(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
        Path(ladder): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<GetRatingHistoryResponse> {
        self.require_uid(dao, &jwt_data).await?;
        info!("Getting {user_id} rating history on {ladder}");

        if agon_services_core::rating::ladder_for_tag(&ladder).is_none() {
            return Ok(GetRatingHistoryResponse::ValidationError(PlainText(
                format!("`{ladder}` is not a rating ladder"),
            )));
        }

        // The `ratings` projection rather than `Dao::get_user`: reading a
        // rating should depend on nothing but that attribute's shape (see
        // `Dao::get_ratings`), and nothing else on the profile is wanted here.
        let published = dao
            .get_rating(&user_id, &ladder)
            .await
            .map_err(dao_internal)?
            .is_some_and(|rating| agon_services_core::rating::published(rating.matches_rated));

        // Withheld and absent answer identically — see the response enum.
        if !published {
            return Ok(GetRatingHistoryResponse::History(Json(RatingHistoryPage {
                items: Vec::new(),
                next_cursor: None,
            })));
        }

        let page = dao
            .list_rating_history(
                &user_id,
                &ladder,
                None,
                cursor.as_deref(),
                page_limit(limit),
            )
            .await
            .map_err(dao_internal)?;
        Ok(GetRatingHistoryResponse::History(Json(RatingHistoryPage {
            items: page
                .items
                .iter()
                .map(rating_history_point_from_record)
                .collect(),
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/users", method = "post")]
    async fn create_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateUserInput>,
    ) -> Result<CreateUserResponse> {
        // A device token has no email claim (see DeviceTokenSigner::mint),
        // so this already fails validation below either way — checked
        // explicitly regardless, for the same reason every other endpoint
        // is closed by default: signup should never be something a paired
        // device's credential can even attempt.
        check_scope(&jwt_data, None)?;
        info!("Creating user");
        let input = input.0;
        // Identity comes entirely from the verified JWT: `sub` is the id, `email`
        // is the trusted email claim. We do NOT accept an email from the body —
        // that would let any authenticated caller sign up as an arbitrary email.
        let email = match jwt_data.email.clone() {
            Some(email) => email,
            None => {
                return Ok(CreateUserResponse::ValidationError(PlainText(
                    "authentication token has no email claim".into(),
                )));
            }
        };
        // The internal id is freshly minted and stable — it is NOT the JWT `sub`.
        // The `sub` is mapped to it via the AUTH# guard so the auth provider can
        // change without rewriting any user-keyed data.
        let record = dao::records::UserRecord {
            id: new_id(),
            email,
            name: input.name,
            profile_image_url: None,
            follower_count: 0,
            following_count: 0,
            unread_count: 0,
            stats: dao::records::UserStatsRecord::default(),
            // A brand-new account has played nothing, so it is rated on no
            // ladder — the same state a profile written before ratings
            // existed deserializes into. Not settable at signup: only the
            // rating pipeline writes `ratings`.
            ratings: HashMap::new(),
            created_at: now_iso(),
            is_admin: false,
        };
        match dao.create_user(&jwt_data.sub, &record).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(_)) => {
                return Ok(CreateUserResponse::ValidationError(PlainText(
                    "a user with that email or subject already exists".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }
        let profile = user_profile_from_record(&record, false);
        Ok(CreateUserResponse::User(Json(User {
            rating_placements: rating_placements_from_record(&record),
            is_admin: record.is_admin,
            email: record.email,
            profile,
        })))
    }

    #[oai(path = "/users/search", method = "get")]
    async fn search_users(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(stats): Data<&crate::team_stats::StatsStore>,
        AuthSchema(jwt_data): AuthSchema,
        #[oai(name = "q")] Query(query): Query<String>,
    ) -> Result<SearchUsersResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Searching users with query: {}", query);

        // Search the OpenSearch users index by name for matching ids, then
        // hydrate full profiles from DynamoDB (the index stores only a few
        // fields). This response is a plain list (no cursor), so we return one
        // page at the default limit. Never matches on email.
        let os = crate::team_stats::store(stats);
        let (ids, _total) = agon_services_core::opensearch::search_users(
            os,
            Some(&query),
            agon_services_core::opensearch::UserSearchFields::Name,
            0,
            page_limit(None),
        )
        .await
        .map_err(opensearch_internal)?;

        let profiles = self.hydrate_user_profiles(dao, &ids, Some(&uid)).await?;
        Ok(SearchUsersResponse::Users(Json(profiles)))
    }

    #[oai(path = "/feed", method = "get")]
    async fn get_user_feed(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 20 —
        /// tighter than other list endpoints, see `FEED_MAX_PAGE_LIMIT`).
        Query(limit): Query<Option<u32>>,
        /// Only include items at or after this time (inclusive).
        Query(from): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Only include items at or before this time (inclusive).
        Query(to): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Only include matches in this lifecycle state — e.g. `scheduled`,
        /// for "browse the scheduled matches my feed would show". Unlike
        /// `GET /matches`'s `status`/`match_type` (search-index filters over
        /// every match in the app), this filters the caller's own fan-out
        /// feed page in memory post-hydration — the feed has no search index
        /// of its own, but pages are small (`FEED_MAX_PAGE_LIMIT`) so this
        /// stays cheap. A page can come back with fewer than `limit` items
        /// (or none) when most of it doesn't match; page again with
        /// `next_cursor` as usual, same as the date-range filter above.
        Query(status): Query<Option<MatchStatus>>,
        /// Only include matches of this sport. See `status`'s doc comment.
        Query(match_type): Query<Option<MatchType>>,
    ) -> Result<GetFeedResponse> {
        info!("Getting caller's social feed");
        let uid = self.require_uid(dao, &jwt_data).await?;

        // The feed is always the authenticated caller's own social feed (matches
        // from people/teams they follow). Free-text search / arbitrary-user
        // discovery is still `GET /matches` (search-index-backed) — `status`/
        // `match_type` here only narrow the feed's own audience-scoped items,
        // for "the scheduled matches my feed would show" (not "every scheduled
        // match in the app", which `GET /matches` without `participant` gives).

        let limit = feed_page_limit(limit);

        // Reject an inverted date range early.
        if let (Some(from), Some(to)) = (from, to)
            && from > to
        {
            return Ok(GetFeedResponse::ValidationError(PlainText(
                "`from` must be before `to`".to_string(),
            )));
        }

        // Read the caller's fan-out feed partition (UFEED#<caller>), newest
        // first. The cursor is the DAO's opaque LastEvaluatedKey (400 if
        // malformed). Feed entries are thin pointers, so hydrate each referenced
        // match from DynamoDB — entries never carry stale copies.
        let page = match dao.list_feed(&uid, cursor.as_deref(), limit).await {
            Ok(p) => p,
            Err(dao::DaoError::Malformed(_)) => {
                return Ok(GetFeedResponse::ValidationError(PlainText(
                    "Invalid cursor".to_string(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        };

        // (match_id, known_player_ids) for entries that pass the date filter —
        // `known_player_ids`/`viewer_side_id` are already on the feed entry
        // (denormalized at fan-out time), never fetched here.
        struct EligibleEntry {
            match_id: String,
            known_player_ids: Vec<String>,
            known_player_count: u32,
            viewer_side_id: Option<String>,
            viewer_is_going: bool,
            viewer_invitation_pending: bool,
            viewer_can_join_side_ids: Vec<String>,
        }
        let mut eligible: Vec<EligibleEntry> = Vec::with_capacity(page.items.len());
        for entry in &page.items {
            // Apply the optional date range on the entry's start time (cheap;
            // avoids hydrating matches outside the window).
            if !within_range(&entry.starts_at, from, to) {
                continue;
            }
            // Currently every feed entry references a match.
            if entry.ref_type != "match" {
                continue;
            }
            eligible.push(EligibleEntry {
                match_id: entry.ref_id.clone(),
                known_player_ids: entry.known_player_ids.clone(),
                known_player_count: entry.known_player_count,
                viewer_side_id: entry.viewer_side_id.clone(),
                viewer_is_going: entry.viewer_is_going,
                viewer_invitation_pending: entry.viewer_invitation_pending,
                viewer_can_join_side_ids: entry.viewer_can_join_side_ids.clone(),
            });
        }
        let match_ids: Vec<String> = eligible.iter().map(|e| e.match_id.clone()).collect();

        // Hydrate every referenced match's meta + sides (never players — the
        // feed doesn't render the full roster, see `FeedMatch`) and this
        // viewer's likes, in two round-trips total, run concurrently. Neither
        // call's DB request count grows with page size.
        let (summaries, liked) = tokio::try_join!(
            dao.batch_get_match_summaries(&match_ids),
            dao.batch_has_liked_matches(&match_ids, &uid),
        )
        .map_err(dao_internal)?;

        // One more round-trip: every user this page needs to hydrate by name/
        // avatar — the union of each entry's `known_participants` and each
        // match's small per-side `roster_preview`s (both id-only; see
        // `MatchSideRecord::roster_preview`'s doc comment on why a live name/
        // avatar beats a possibly-stale cached one). `batch_get_users` chunks
        // internally if the union happens to exceed one `BatchGetItem`, but
        // page size is capped specifically so it normally won't need to.
        let mut user_ids: Vec<String> = Vec::new();
        for entry in &eligible {
            user_ids.extend(entry.known_player_ids.iter().cloned());
        }
        for summary in summaries.values() {
            for side in &summary.sides {
                user_ids.extend(side.roster_preview.iter().filter_map(|p| p.user_id.clone()));
            }
        }
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

        // Side names/logos need the same team-meta fallback `Match` gets (via
        // `hydrate_matches`) — without it a team-linked side with no custom
        // name would render blank. `roster_preview` already covers the
        // players'-names case, so only team meta needs a batch fetch.
        let team_ids: Vec<String> = summaries
            .values()
            .flat_map(|s| s.sides.iter().filter_map(|s| s.team_id.clone()))
            .collect();
        let team_metas = self.batch_team_metas(dao, &team_ids).await?;
        let tournaments =
            tournaments_for_matches(dao, summaries.values().map(|s| &s.match_)).await?;

        let mut built: Vec<FeedMatch> = Vec::with_capacity(eligible.len());
        for entry in &eligible {
            if let Some(summary) = summaries.get(&entry.match_id) {
                // A cancelled match never belongs in the feed, regardless of
                // the `status` filter above — there's nothing to show once
                // the match has been called off.
                if summary.match_.status == "cancelled" {
                    continue;
                }
                if let Some(s) = &status
                    && summary.match_.status != match_status_str(s)
                {
                    continue;
                }
                if let Some(mt) = &match_type
                    && summary.match_.match_type != match_type_tag(mt)
                {
                    continue;
                }
                let i_liked = liked.contains(&entry.match_id);
                let known_participants = entry
                    .known_player_ids
                    .iter()
                    .filter_map(|uid| users.get(uid))
                    .map(|record| user_profile_from_record(record, true))
                    .collect();
                let mut m = feed_match_from_records(
                    &summary.match_,
                    &summary.sides,
                    &users,
                    known_participants,
                    entry.known_player_count,
                    entry.viewer_side_id.clone(),
                    entry.viewer_is_going,
                    entry.viewer_invitation_pending,
                    entry.viewer_can_join_side_ids.clone(),
                    i_liked,
                    &tournaments,
                );
                Self::hydrate_sides_from_cache(&mut m.sides, &team_metas);
                sign_feed_match_headers(assets, &mut m);
                built.push(m);
            }
        }

        // `confirmed_score`/`pending_score`'s scorer/batter names — same
        // batched-across-the-page treatment as everything else here, not a
        // per-match live-score fetch (see
        // `hydrate_confirmed_pending_score_players`'s doc comment).
        let mut score_refs: Vec<_> = built
            .iter_mut()
            .map(|m| (m.id.as_str(), &mut m.confirmed_score, &mut m.pending_score))
            .collect();
        self.hydrate_confirmed_pending_score_players(dao, &mut score_refs)
            .await?;

        let items = built.into_iter().map(FeedItem::Match).collect();

        Ok(GetFeedResponse::Feed(Json(FeedPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/matches", method = "get")]
    async fn list_matches(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        Data(stats): Data<&crate::team_stats::StatsStore>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        /// Free-text query over match name / participants.
        #[oai(name = "q")]
        Query(query): Query<Option<String>>,
        /// Only matches this user played in (member id or user id).
        Query(participant): Query<Option<String>>,
        /// Only matches these teams were involved in (a side's `team_id`).
        /// One id powers a team profile's matches tab, the same way
        /// `participant` powers a user profile's; two or more, combined via
        /// `team_match`, power team-vs-team lookups (e.g. head-to-head).
        // `Vec<T>` query params are `required` by default in the generated
        // schema even though an absent one just parses as empty — `default`
        // marks it optional there too (falling back to `Vec::default()`,
        // the same empty-vec behavior), so existing callers that don't pass
        // `team_id` at all (e.g. a plain `participant` search) still
        // typecheck against the generated client.
        #[oai(name = "team_id", default)]
        Query(team_ids): Query<Vec<String>>,
        /// How multiple `team_id` values combine: `any` (default) matches a
        /// game involving at least one of them, `all` matches a game
        /// involving every one of them (head-to-head between exactly two
        /// teams is the `all` case). Ignored with fewer than two `team_id`s.
        Query(team_match): Query<Option<TeamMatchMode>>,
        /// Only matches of these sports (any one of them matches — same
        /// `Vec` + `default` shape as `team_id` above, for the same reason:
        /// a plain single-sport caller still passes one value).
        #[oai(name = "match_type", default)]
        Query(match_types): Query<Vec<MatchType>>,
        /// Only matches in this lifecycle state (e.g. `scheduled`) — powers the
        /// "all scheduled matches" browse view.
        Query(status): Query<Option<MatchStatus>>,
        /// Only matches with an open-join policy set — the Discover "open to
        /// ringers" filter.
        Query(open): Query<Option<bool>>,
        /// Only matches that are `open` and currently have room for another
        /// individual arrival — see `agon_services_core::dao::open_join::
        /// open_has_space`'s doc comment on what this approximates. Ignored
        /// (not applied) unless `open` is also `true`.
        Query(open_has_space): Query<Option<bool>>,
        /// Only matches of this kind (a team's friendlies, league fixtures,
        /// squad games, ...).
        Query(kind): Query<Option<crate::team_stats::TeamMatchKind>>,
        /// Only matches in this tournament (a league season or a cup).
        Query(tournament_id): Query<Option<String>>,
        /// Only matches at or after this time (inclusive).
        Query(from): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Only matches at or before this time (inclusive).
        Query(to): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Sort order on `starts_at`: `desc` (default, newest first — the
        /// existing behavior) or `asc` (soonest first, for browsing upcoming
        /// matches).
        Query(sort): Query<Option<SortOrder>>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListMatchesResponse> {
        info!("Searching matches");
        // Scoped (not just require_uid) so a paired device can list matches
        // to pick which one to score — see docs/garmin-live-scoring.md.
        let caller_uid = self
            .require_uid_scoped(dao, device_touch, &jwt_data, SCOPE_LIVE_SCORING)
            .await?;

        // Match discovery is served by the OpenSearch `matches` index, NOT
        // DynamoDB — it supports arbitrary combinations of text / participant /
        // team / sport / date-range with date sorting. This is distinct from
        // GET /feed (the caller's social feed). Powers the profile "recent
        // activity" view (participant = the profile's user), a team profile's
        // matches tab (one team_id), team-vs-team / head-to-head lookups (two+
        // team_ids with team_match=all), and general match search.
        if let (Some(from), Some(to)) = (from, to)
            && from > to
        {
            return Ok(ListMatchesResponse::ValidationError(Json(ErrorMessage {
                message: "`from` must be before `to`".to_string(),
            })));
        }

        let offset = match search_offset(cursor.as_deref()) {
            Ok(o) => o,
            Err(()) => {
                return Ok(ListMatchesResponse::ValidationError(Json(ErrorMessage {
                    message: "Invalid cursor".to_string(),
                })));
            }
        };

        let os = crate::team_stats::store(stats);
        let from = from.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let to = to.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let sports: Vec<&str> = match_types.iter().map(match_type_tag).collect();
        let team_id_refs: Vec<&str> = team_ids.iter().map(String::as_str).collect();
        let status_tag = status.as_ref().map(match_status_str);
        let filters = agon_services_core::opensearch::matches::MatchFilters {
            q: query.as_deref(),
            sports: &sports,
            status: status_tag,
            from: from.as_deref(),
            to: to.as_deref(),
            participant: participant.as_deref(),
            team_ids: &team_id_refs,
            all_teams: matches!(team_match, Some(TeamMatchMode::All)),
            kind: kind.map(crate::team_stats::kind_tag),
            tournament_id: tournament_id.as_deref(),
            open,
            open_has_space: open_has_space == Some(true),
            ascending: matches!(sort, Some(SortOrder::Asc)),
        };
        // `participant` doubles as the outcome subject: the same id scoping
        // the filter is who each hit's won/lost/draw is resolved for.
        let (hits, total) = agon_services_core::opensearch::matches::search_matches(
            os,
            filters,
            offset,
            page_limit(limit),
        )
        .await
        .map_err(opensearch_internal)?;
        let consumed = offset.saturating_add(hits.len() as u32);
        let next_offset = ((consumed as u64) < total).then_some(consumed);
        let match_ids: Vec<String> = hits.iter().map(|h| h.row.match_id.clone()).collect();

        // Hydrate each match's meta + sides (never players — search results
        // don't render the full roster, see `SearchMatch`) and this caller's
        // like state, in two round-trips total instead of a `get_match` +
        // `has_liked_match` per hit.
        let (summaries, liked) = tokio::try_join!(
            dao.batch_get_match_summaries(&match_ids),
            dao.batch_has_liked_matches(&match_ids, &caller_uid),
        )
        .map_err(dao_internal)?;

        // Side `roster_preview` entries' live name/avatar, and team meta for
        // the side-name/side-logo fallback chain (same two batch reads the
        // feed makes; no per-viewer `known_participants` here, so no user-id
        // union from that source).
        let mut user_ids: Vec<String> = Vec::new();
        for summary in summaries.values() {
            for side in &summary.sides {
                user_ids.extend(side.roster_preview.iter().filter_map(|p| p.user_id.clone()));
            }
        }
        let team_ids: Vec<String> = summaries
            .values()
            .flat_map(|s| s.sides.iter().filter_map(|s| s.team_id.clone()))
            .collect();
        let (users, team_metas) = tokio::try_join!(
            async { dao.batch_get_users(&user_ids).await.map_err(dao_internal) },
            async { self.batch_team_metas(dao, &team_ids).await },
        )?;
        let tournaments =
            tournaments_for_matches(dao, summaries.values().map(|s| &s.match_)).await?;

        let mut items: Vec<SearchMatch> = Vec::with_capacity(hits.len());
        for hit in &hits {
            if let Some(summary) = summaries.get(&hit.row.match_id) {
                let i_liked = liked.contains(&hit.row.match_id);
                let mut m = search_match_from_records(
                    &summary.match_,
                    &summary.sides,
                    &users,
                    hit.outcome,
                    i_liked,
                    &tournaments,
                );
                Self::hydrate_sides_from_cache(&mut m.sides, &team_metas);
                sign_search_match_headers(assets, &mut m);
                items.push(m);
            }
        }

        // `confirmed_score`/`pending_score`'s scorer/batter names — same
        // batched-across-the-page treatment as everything else here, not a
        // per-match live-score fetch (see
        // `hydrate_confirmed_pending_score_players`'s doc comment).
        let mut score_refs: Vec<_> = items
            .iter_mut()
            .map(|m| (m.id.as_str(), &mut m.confirmed_score, &mut m.pending_score))
            .collect();
        self.hydrate_confirmed_pending_score_players(dao, &mut score_refs)
            .await?;

        Ok(ListMatchesResponse::Matches(Json(MatchPage {
            items,
            next_cursor: search_cursor(next_offset),
        })))
    }

    #[oai(path = "/matches", method = "post")]
    async fn create_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateMatchInput>,
    ) -> Result<CreateMatchResponse> {
        info!("Creating match {}", input.name);
        let mut input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        // Adding this match to an existing tournament (manual-generation
        // league only — see `CreateMatchInput::tournament_id`'s doc
        // comment). Resolves each side's `team_id`/`tournament_squad`
        // against the tournament's accepted entrants up front, so every
        // ordinary validation below (name/colour/team_shared, roster
        // checks, …) runs against the same fully-resolved `input.sides` an
        // ordinary ad-hoc match would have.
        //
        // `squad_side_client_ids` remembers which sides were resolved from
        // a `tournament_squad`, so the squad's accepted-entry members can
        // be added as already-in players below, the same shape
        // `start_tournament`'s teamless generation uses.
        let mut squad_side_client_ids: std::collections::HashMap<String, u32> = Default::default();
        // Populated only inside the `Players`-audience branch below; read
        // afterwards to seed each squad side's roster with its accepted
        // entrants (see the player-building section further down).
        let mut tournament_squad_members: std::collections::HashMap<u32, Vec<String>> =
            Default::default();
        if let Some(tournament_id) = input.tournament_id.clone() {
            let Some(tournament) = dao
                .get_tournament(&tournament_id)
                .await
                .map_err(dao_internal)?
            else {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "tournament not found".into(),
                )));
            };
            if !caller_is_tournament_admin(&tournament, &uid) {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "only the tournament's owner or an admin can add a match to it".into(),
                )));
            }
            if tournament.status != "in_progress" {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "tournament is `{}`, not `in_progress`",
                    tournament.status
                ))));
            }
            if tournament.format != dao::records::TournamentFormatRecord::League
                || tournament.generation != dao::records::TournamentGenerationRecord::Manual
            {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "matches can only be added one at a time to a manual-generation league tournament"
                        .into(),
                )));
            }

            // Accepted entries, bucketed by squad for a teamless
            // tournament — same source `start_tournament` reads, just on
            // demand rather than once at `start`.
            let mut accepted_entrant_ids: std::collections::HashSet<String> = Default::default();
            let mut cursor: Option<String> = None;
            loop {
                let page = dao
                    .list_tournament_entries(&tournament_id, cursor.as_deref(), 50)
                    .await
                    .map_err(dao_internal)?;
                for e in page.items {
                    if e.status != "accepted" {
                        continue;
                    }
                    accepted_entrant_ids.insert(e.entrant_id.clone());
                    if let Some(squad) = e.squad {
                        tournament_squad_members
                            .entry(squad)
                            .or_default()
                            .push(e.entrant_id);
                    }
                }
                match page.next_cursor {
                    Some(c) => cursor = Some(c),
                    None => break,
                }
            }

            let mut resolved_sides = Vec::with_capacity(input.sides.len());
            for side in input.sides.into_iter() {
                match tournament.entry_audience {
                    dao::records::TournamentEntryAudienceRecord::Teams => {
                        if side.tournament_squad.is_some() {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(
                                "tournament_squad only applies to a teamless tournament".into(),
                            )));
                        }
                        let Some(team_id) = &side.team_id else {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "side `{}` needs a team_id — this tournament's entrants are teams",
                                side.client_id
                            ))));
                        };
                        if !accepted_entrant_ids.contains(team_id) {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "`{team_id}` is not an accepted entrant of this tournament"
                            ))));
                        }
                        resolved_sides.push(side);
                    }
                    dao::records::TournamentEntryAudienceRecord::Players => {
                        if side.team_id.is_some() {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "side `{}` needs tournament_squad, not team_id — this tournament's entrants are players",
                                side.client_id
                            ))));
                        }
                        let Some(squad) = side.tournament_squad else {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "side `{}` needs tournament_squad — this tournament's entrants are players",
                                side.client_id
                            ))));
                        };
                        if !tournament_squad_members.contains_key(&squad) {
                            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                                "no accepted entrants are assigned to squad {squad}"
                            ))));
                        }
                        // The squad's tournament team, created when the
                        // tournament started. The side shows the team's name
                        // and colour, so nothing is copied onto it.
                        squad_side_client_ids.insert(side.client_id.clone(), squad);
                        resolved_sides.push(CreateMatchSideInput {
                            client_id: side.client_id,
                            team_id: Some(dao::records::squad_team_id(&tournament_id, squad)),
                            name: None,
                            colour: None,
                            max_players: side.max_players,
                            team_join_enabled: Some(false),
                            tournament_squad: None,
                        });
                    }
                }
            }
            input.sides = resolved_sides;
        } else if let Some(msg) =
            tournament_team_side_refusal(dao, input.sides.iter().filter_map(|s| s.team_id.clone()))
                .await?
        {
            // Outside a tournament, no side may be a tournament's squad team.
            return Ok(CreateMatchResponse::ValidationError(PlainText(msg)));
        }

        // Resolve any header images to asset id + stored URL (must be
        // uploaded, owned by the caller, and of `match_header` purpose).
        let header_asset_ids = input.header_photo_asset_ids.clone().unwrap_or_default();
        let header_photos =
            match resolve_asset_urls(dao, &uid, "match_header", &header_asset_ids).await? {
                Ok(resolved) => resolved
                    .into_iter()
                    .map(|(asset_id, url)| dao::records::HeaderPhotoRecord { asset_id, url })
                    .collect::<Vec<_>>(),
                Err(msg) => return Ok(CreateMatchResponse::ValidationError(PlainText(msg))),
            };

        // A match needs at least two sides for a score to be meaningful.
        if input.sides.len() < 2 {
            return Ok(CreateMatchResponse::ValidationError(PlainText(
                "a match must have at least two sides".to_string(),
            )));
        }

        // A side's name normally comes from its team, so a client-supplied
        // name alongside a `team_id` is redundant — except when two sides
        // share the *same* team (e.g. an intra-squad practice match), where
        // the team name alone can't tell the sides apart and a name is the
        // only way to distinguish them.
        for side in &input.sides {
            if side.team_id.is_none()
                || side.name.is_none()
                || squad_side_client_ids.contains_key(&side.client_id)
            {
                continue;
            }
            let team_shared = input
                .sides
                .iter()
                .any(|other| other.client_id != side.client_id && other.team_id == side.team_id);
            if !team_shared {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` can't have both a name and a team unless another side shares that team",
                    side.client_id
                ))));
            }
        }

        // An ad-hoc side (no team) needs a name unless it's capped small
        // enough to be identified by its players instead (1v1 or 2v2, see
        // `has_roster_identity`). This keys off the cap rather than the
        // sport, so the UI decides what a format means (singles sets 1,
        // doubles 2) and a bigger racket side or a 2-a-side football game
        // follow the same rule.
        for side in &input.sides {
            let has_name = side
                .name
                .as_deref()
                .map(str::trim)
                .is_some_and(|n| !n.is_empty());
            if side.team_id.is_none() && !has_name && !has_roster_identity(side.max_players) {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` needs a name unless it has a team or a max_players of 2 or less",
                    side.client_id
                ))));
            }
        }

        // Colour is only for an ad-hoc side: a linked team is normally the
        // source of truth for colour instead — except the same derby
        // exception as name, since two sides sharing one team need a colour
        // each to be told apart the same way they need a name each. An
        // ad-hoc side always needs one, having no team to fall back on.
        for side in &input.sides {
            if side.colour.is_none() && side.team_id.is_none() {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` needs a colour when it has no team",
                    side.client_id
                ))));
            }
            if side.colour.is_some()
                && side.team_id.is_some()
                && !squad_side_client_ids.contains_key(&side.client_id)
            {
                let team_shared = input.sides.iter().any(|other| {
                    other.client_id != side.client_id && other.team_id == side.team_id
                });
                if !team_shared {
                    return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` can't have both a colour and a team unless another side shares that team",
                        side.client_id
                    ))));
                }
            }
        }

        // A supplied format must be for this match's own sport — a football
        // match can't carry cricket's overs-per-innings setting, say.
        if let Some(fmt) = &input.format {
            let tag = match_format_sport_tag(fmt);
            if tag != match_type_tag(&input.match_type) {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "format is for `{tag}` but match is `{}`",
                    match_type_tag(&input.match_type)
                ))));
            }
        }

        // Ranked needs a ladder to rate into, and a sport without one
        // (`other`, deliberately — see `rating::ladder_for`) would make a
        // ranked match nothing ever rates. There is no lock to check here, and
        // none to add: see `CreateMatchInput::ranked`.
        if input.ranked == Some(true)
            && let Some(reason) = unrankable_sport_reason(match_type_tag(&input.match_type))
        {
            return Ok(CreateMatchResponse::ValidationError(PlainText(reason)));
        }

        // A guest on a side makes a ranked match rate *nobody* — not them
        // (there is no profile to keep a rating on) and not anyone else
        // (Weng-Lin sums a side's beliefs, so rating around them would credit
        // their share of the result to their team-mates). The pipeline
        // refuses the whole match rather than rate part of it, which means
        // the organiser picks ranked, everyone plays, the score is agreed,
        // and nothing moves — with no response saying so, only a `warn` in
        // the worker. `update_match` has refused this for a while; creation
        // was the last way to reach a ranked match that can never be rated.
        //
        // Every external invited is judged, not only those given a side. An
        // unassigned guest is harmless to the gate as it stands, but someone
        // invited to a ranked match is meant to play in it, and the first
        // thing that puts them on a side makes the match unrateable — by
        // which point the result exists and this answer is far too late.
        // Creation is the only moment the choice is still free.
        if input.ranked == Some(true) {
            let guests = unratable_players(input.invites.iter().flat_map(|invite| {
                invite
                    .invited_externals
                    .iter()
                    .map(|external| (None, Some(external.name.as_str())))
            }));
            if let Some(reason) = ranked_guest_invites_reason(&guests) {
                return Ok(CreateMatchResponse::ValidationError(PlainText(reason)));
            }
        }

        // The `starts_at` time must be consistent with whether a result is being
        // recorded: a match created with a score is already played (Completed),
        // so it must have started in the past; one without a score is upcoming
        // (Scheduled), so it must start in the future. This keeps the two create
        // modes ("scheduled" vs "complete") honest.
        let now_ts = chrono::Utc::now();
        if input.score.is_some() {
            if input.starts_at > now_ts {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "a completed match's time must be in the past".to_string(),
                )));
            }
        } else if input.starts_at <= now_ts - MAX_SCHEDULED_START_IN_PAST {
            return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                "a scheduled match's time can't be more than {} hours in the past",
                MAX_SCHEDULED_START_IN_PAST.num_hours()
            ))));
        }

        let now = now_iso();
        let match_id = new_id();

        // Assign a real side id per input side and remember the client_id -> id
        // mapping so invites and the score can be re-pointed at real ids.
        // Keyed by side_id (not a Vec) — sides are embedded on the match
        // record as a map, see `MatchRecord::sides`.
        let mut side_ids: std::collections::HashMap<String, String> = Default::default();
        let mut sides: std::collections::HashMap<String, dao::records::MatchSideRecord> =
            Default::default();
        for side in &input.sides {
            let side_id = new_id();
            side_ids.insert(side.client_id.clone(), side_id.clone());
            sides.insert(
                side_id.clone(),
                dao::records::MatchSideRecord {
                    side_id,
                    team_id: side.team_id.clone(),
                    // Validated above: a name is only allowed here without a
                    // team, or alongside a team shared with another side (to
                    // tell the two apart) — never a lone team-assigned side.
                    name: side.name.clone(),
                    // Validated above: set exactly when there's no `team_id`.
                    colour: side.colour.clone(),
                    max_players: side.max_players,
                    team_join_enabled: side.team_join_enabled.unwrap_or(false),
                    // Ringers aren't configurable at creation — an organiser
                    // opens a side to them afterwards, via the open-join
                    // settings endpoint.
                    open_join_enabled: false,
                    open_join: None,
                    max_open_spots: None,
                    open_joined_count: 0,
                    // `Dao::create_match` recomputes both from the players
                    // list it's given, in the same transaction — placeholders.
                    player_count: 0,
                    roster_preview: Vec::new(),
                },
            );
        }

        // Build a player + invitation per invitee. Externals get a minted token
        // and a standalone invitation record; users get a user-kind invitation.
        // Also remember each invitee's "reference" (their own user id for a
        // real Agon user, or their caller-chosen `client_id` for a guest) ->
        // minted player id, so a create-time score's goal/card/batting detail
        // can be re-pointed at real player ids below, the same way side ids
        // already are.
        let mut player_records: Vec<dao::records::MatchPlayerRecord> = Vec::new();
        let mut invitation_records: Vec<dao::records::InvitationRecord> = Vec::new();
        let mut player_ids: std::collections::HashMap<String, String> = Default::default();

        // A teamless-tournament squad side's roster comes straight from its
        // accepted entrants, same shape as `start_tournament`'s teamless
        // generation (`invitation: None` — already in, no accept step).
        for (client_id, squad) in &squad_side_client_ids {
            let side_id = side_ids[client_id].clone();
            for user_id in tournament_squad_members.get(squad).into_iter().flatten() {
                player_records.push(dao::records::MatchPlayerRecord {
                    player_id: new_id(),
                    user_id: Some(user_id.clone()),
                    display_name: None,
                    side_id: Some(side_id.clone()),
                    is_member_of_team: None,
                    invitation: None,
                    joined_via: None,
                });
            }
        }

        // If the creator opted to play, add them as an already-accepted player on
        // the chosen side — no invitation (they're the source of truth, not an
        // invitee, so there's no pending self-invite / notification to accept).
        // Remember their player id + side so a create-time score submission can be
        // attributed to them and their side pre-confirmed.
        let mut creator_player_id: Option<String> = None;
        let mut creator_side_id: Option<String> = None;
        // The creator always gets `Owner` in `authority`, whether or not
        // they play — see `MatchRecord::authority`'s doc comment.
        let authority =
            std::collections::HashMap::from([(uid.clone(), dao::records::MatchPlayerRole::Owner)]);
        if let Some(client_id) = &input.creator_side_client_id {
            let Some(side_id) = side_ids.get(client_id).cloned() else {
                return Ok(CreateMatchResponse::ValidationError(PlainText(
                    "creator_side_client_id references an unknown side".into(),
                )));
            };
            let player_id = new_id();
            creator_player_id = Some(player_id.clone());
            creator_side_id = Some(side_id.clone());
            player_ids.insert(uid.clone(), player_id.clone());
            player_records.push(dao::records::MatchPlayerRecord {
                player_id,
                user_id: Some(uid.clone()),
                display_name: None,
                side_id: Some(side_id),
                is_member_of_team: None,
                invitation: None,
                joined_via: None,
            });
        }
        // Playing in your own match is `creator_side_client_id`, not an invite to
        // yourself: a self-invite would sit pending in the creator's own inbox and
        // never count them as a player.
        if input
            .invites
            .iter()
            .any(|invite| invite.invited_user_ids.contains(&uid))
        {
            return Ok(CreateMatchResponse::ValidationError(PlainText(
                "you can't invite yourself to a match; set creator_side_client_id to play in it"
                    .into(),
            )));
        }
        for invite in &input.invites {
            let side_id = invite
                .side_client_id
                .as_ref()
                .and_then(|c| side_ids.get(c).cloned());
            let reserve_spot = invite.reserve_spot.unwrap_or(false);
            for user_id in &invite.invited_user_ids {
                let (player, inv) = build_invited_player(
                    &match_id,
                    &input.name,
                    &uid,
                    side_id.clone(),
                    Some(user_id.clone()),
                    None,
                    reserve_spot,
                    &now,
                );
                player_ids.insert(user_id.clone(), player.player_id.clone());
                player_records.push(player);
                invitation_records.push(inv);
            }
            for external in &invite.invited_externals {
                let (player, inv) = build_invited_player(
                    &match_id,
                    &input.name,
                    &uid,
                    side_id.clone(),
                    None,
                    Some(external.name.clone()),
                    reserve_spot,
                    &now,
                );
                player_ids.insert(external.client_id.clone(), player.player_id.clone());
                player_records.push(player);
                invitation_records.push(inv);
            }
        }

        // A side with no players has no roster to fall back on for its display
        // name (see `MatchSide::name`'s chain: custom name -> team's name ->
        // a small side's players' names), so it needs a team or an explicit
        // name to be identifiable at all — e.g.
        // recording a result against an opposition you don't know the roster of.
        for side in &input.sides {
            let side_id = &side_ids[&side.client_id];
            let has_players = player_records
                .iter()
                .any(|p| p.side_id.as_deref() == Some(side_id.as_str()));
            if !has_players && side.team_id.is_none() && side.name.is_none() {
                return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` has no players, so it needs a name or a team",
                    side.client_id
                ))));
            }
            if let Some(max) = side.max_players {
                let count = player_records
                    .iter()
                    .filter(|p| p.side_id.as_deref() == Some(side_id.as_str()) && p.occupies_slot())
                    .count() as u32;
                if count > max {
                    return Ok(CreateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` has {count} players, over its max_players of {max}",
                        side.client_id
                    ))));
                }
            }
        }

        // Resolve a create-time score's client-side ids to real side/player ids
        // (reject an unknown reference). This becomes a PENDING submission, not
        // a confirmed score: the reported result awaits the other side(s)'
        // confirmation via `POST /matches/:id/score-submissions/:sid/respond`
        // (mirrors the post-creation flow). The submitter's side is implicitly
        // confirmed.
        let (resolved_score, resolved_winner) = match &input.score {
            Some(score) => match resolve_score_ids(score, &side_ids, &player_ids) {
                Some(resolved) => (
                    Some(score_to_record(&resolved)),
                    submitted_winner(
                        &resolved,
                        &side_ids.values().cloned().collect::<Vec<_>>(),
                        input
                            .winner_side_id
                            .as_ref()
                            .and_then(|c| side_ids.get(c).cloned()),
                    ),
                ),
                None => {
                    return Ok(CreateMatchResponse::ValidationError(PlainText(
                        "score references an unknown side or player".into(),
                    )));
                }
            },
            None => (None, None),
        };

        // A supplied score means the match was already played (Completed);
        // otherwise it is Scheduled. Confirmation is independent of status — a
        // Completed match may still carry an unconfirmed (pending) score.
        let status = if resolved_score.is_some() {
            "completed"
        } else {
            "scheduled"
        };

        // A create-time score becomes a PENDING submission attributed to the
        // creator, with the creator's side pre-confirmed (mirrors the respond
        // endpoint, which requires every side to confirm and treats the
        // submitter's side as implicitly confirmed). It only promotes to a
        // confirmed score once the other side(s) confirm. Submitting a score
        // therefore requires the creator to be a participant (someone must own
        // the submission); reject a score without `creator_side_client_id`.
        let (pending_score, pending_submission) = match resolved_score {
            Some(score_rec) => {
                let (Some(player_id), Some(side_id)) =
                    (creator_player_id.clone(), creator_side_id.clone())
                else {
                    return Ok(CreateMatchResponse::ValidationError(PlainText(
                        "a score can only be submitted by a participant; set \
                         creator_side_client_id to record the result"
                            .into(),
                    )));
                };
                let submission_id = new_id();
                let confirmation = dao::records::ScoreConfirmationRecord {
                    side_id: side_id.clone(),
                    confirmed_by_player_id: player_id.clone(),
                    confirmed_at: now.clone(),
                };
                let pending = dao::records::PendingScoreRecord {
                    submission_id: submission_id.clone(),
                    score: score_rec.clone(),
                    winner_side_id: resolved_winner.clone(),
                    confirmations: vec![confirmation],
                };
                let submission = dao::records::ScoreSubmissionRecord {
                    submission_id,
                    score: score_rec,
                    winner_side_id: resolved_winner.clone(),
                    status: String::from("pending"),
                    submitted_by_player_id: player_id.clone(),
                    submitted_at: now.clone(),
                    // Seed the submitter's side as confirmed, so once the other
                    // side responds "confirm" the submission is fully confirmed.
                    responses: vec![dao::records::ScoreResponseRecord {
                        side_id,
                        responded_by_player_id: player_id,
                        response: String::from("confirm"),
                        responded_at: now.clone(),
                    }],
                };
                (Some(pending), Some(submission))
            }
            None => (None, None),
        };

        let match_record = dao::records::MatchRecord {
            id: match_id.clone(),
            created_by_user_id: uid.clone(),
            name: input.name,
            description: input.description,
            match_type: match_type_tag(&input.match_type).to_string(),
            status: status.to_string(),
            starts_at: input
                .starts_at
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            allow_unassigned: input.allow_unassigned.unwrap_or(true),
            // Seeded here as a placeholder; `Dao::create_match` recomputes it
            // from `player_records` in the same transaction (mirrors how the
            // sides' own `player_count`/`roster_preview` above are handled).
            total_player_count: 0,
            location: input.location.as_ref().map(location_to_record),
            series_id: None,
            tournament_id: input.tournament_id.clone(),
            // A manually-added match isn't part of a round/bracket
            // structure — see `CreateMatchInput::tournament_id`'s doc
            // comment.
            tournament_round: None,
            header_photos,
            sides,
            confirmed_score: None,
            pending_score,
            like_count: 0,
            comment_count: 0,
            live_seq: 0,
            live_tip_seq: None,
            format: input.format.as_ref().map(match_format_to_record),
            // Friendly unless the organiser asked for ranked. Unconstrained on
            // purpose, even for an already-played match (a score and a past
            // `starts_at`) whose creator picks this knowing the result: there
            // is no earlier moment to have picked it at, and refusing to rate
            // after-the-fact results would refuse most amateur sport.
            // `CreateMatchInput::ranked` has the full argument, including the
            // gap confirmation doesn't close.
            ranked: input.ranked.unwrap_or(false),
            // A match created ranked never opens prompts: every player in a
            // spot at creation is the caller (who consents inline, above) or
            // an invitee, who is asked when they accept. Prompts exist only
            // for a *switch*, which finds players already in place.
            authority: authority.clone(),
            // No side-admin grants at creation — an organiser adds them
            // afterwards, via `PUT /matches/:match_id/sides/:side_id/admins`.
            side_authority: std::collections::HashMap::new(),
            // Not configurable at creation — an organiser opens a match to
            // the public afterwards, via the open-join settings endpoint.
            open_join: None,
            open_joined_count: 0,
            created_at: now.clone(),
        };

        // A creator who plays takes a spot like anyone else, so on a ranked
        // match they must be opted in, or consent now. A creator who only
        // organises takes no spot and is asked nothing, even if the box was
        // ticked: the consent is to *your own* rating.
        //
        // Nobody else on this roster needs checking. Every other player here
        // comes from `build_invited_player`, a pending invitation that takes no
        // spot, and the invitee consents on accepting it. That includes an
        // external's token invitation, since by the time anyone accepts it
        // they have an account. It's also why there is no "no externals on a
        // ranked match" check here: creation can only invite people, never add
        // them directly. (`update_match`'s `added_players` can, and is checked.)

        match dao.create_match(&match_record, &player_records).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(CreateMatchResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        // Persist the standalone invitation entities (best-effort; the match is
        // already created). These drive the invitee inbox / token acceptance.
        for inv in &invitation_records {
            dao.create_invitation(inv).await.map_err(dao_internal)?;
        }

        // Persist the create-time score submission (the pending score's history
        // record), so the other side can respond to it by id.
        if let Some(submission) = &pending_submission {
            dao.put_score_submission(&match_id, submission)
                .await
                .map_err(dao_internal)?;
        }

        // Stable order for the response (`hydrate_match` below re-resolves
        // each side's real name/roster_preview live from `player_records`
        // anyway — this only needs the right side_id/team_id/name per side).
        let mut sides_for_response: Vec<dao::records::MatchSideRecord> =
            match_record.sides.values().cloned().collect();
        sides_for_response.sort_by(|a, b| a.side_id.cmp(&b.side_id));

        let tournaments = tournaments_for_matches(dao, [&match_record]).await?;
        let mut m = match_from_records(
            &match_record,
            &sides_for_response,
            &player_records,
            false,
            &tournaments,
        );
        m.viewer_role =
            caller_match_authority_role(&match_record, &uid).map(match_player_role_from_record);
        sign_match_headers(assets, &mut m);
        let m = self.hydrate_match(dao, m).await?;
        Ok(CreateMatchResponse::Match(Json(m)))
    }

    /// Ends a match that's in progress as one round of a rotating
    /// tournament and opens the next round with the new sides. The first
    /// split creates the tournament (named after the match, with the match's
    /// owner and admins as its organisers) and makes this match its first
    /// round; splitting a match that's already a round of a rotating
    /// tournament adds another round to it. The new round copies this
    /// match's details, sides and joined players, and starts out in
    /// progress. Players who are still only invited stay on this match.
    ///
    /// Owner or admin only. Rejects a match that isn't in progress, or one
    /// that belongs to a league or knockout tournament.
    #[oai(path = "/matches/:match_id/split", method = "post")]
    async fn split_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<SplitMatchInput>,
    ) -> Result<SplitMatchResponse> {
        info!("Splitting match {match_id} into a new round");
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(SplitMatchResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        if !matches!(
            caller_match_authority_role(&agg.match_, &uid),
            Some(dao::records::MatchPlayerRole::Owner | dao::records::MatchPlayerRole::Admin)
        ) {
            return Ok(SplitMatchResponse::Forbidden(PlainText(
                "only a match owner or admin can split it into a new round".into(),
            )));
        }
        if agg.match_.status != "in_progress" {
            return Ok(SplitMatchResponse::ValidationError(PlainText(
                "only a match that's in progress can be split into a new round".into(),
            )));
        }

        // A match already in a tournament can only continue a rotating one.
        let existing_tournament = match &agg.match_.tournament_id {
            Some(tournament_id) => {
                let tournament = dao
                    .get_tournament(tournament_id)
                    .await
                    .map_err(dao_internal)?;
                match tournament {
                    Some(t)
                        if t.format == dao::records::TournamentFormatRecord::Rotating
                            && t.status == "in_progress" =>
                    {
                        Some(t)
                    }
                    _ => {
                        return Ok(SplitMatchResponse::ValidationError(PlainText(
                            "this match is part of a tournament that can't take another round"
                                .into(),
                        )));
                    }
                }
            }
            None => None,
        };

        let side_ids: std::collections::HashSet<&str> =
            agg.sides.iter().map(|s| s.side_id.as_str()).collect();
        for a in &input.side_assignments {
            if !agg.players.iter().any(|p| p.player_id == a.player_id) {
                return Ok(SplitMatchResponse::ValidationError(PlainText(format!(
                    "player `{}` is not on this match",
                    a.player_id
                ))));
            }
            if let Some(side_id) = &a.side_id
                && !side_ids.contains(side_id.as_str())
            {
                return Ok(SplitMatchResponse::ValidationError(PlainText(format!(
                    "side `{side_id}` is not part of this match"
                ))));
            }
        }

        // The round's result: the caller's, or what live scoring adds up to.
        let (score_record, winner_side_id) = match &input.score {
            Some(score) => {
                if score_side_ids(score)
                    .iter()
                    .any(|sid| !side_ids.contains(sid))
                {
                    return Ok(SplitMatchResponse::ValidationError(PlainText(
                        "score references a side that is not part of this match".into(),
                    )));
                }
                (score_to_record(score), input.winner_side_id.clone())
            }
            None => {
                let live = if is_live_scored_sport(&agg.match_.match_type) {
                    dao.get_match_score(&match_id, &agg.match_.match_type)
                        .await
                        .map_err(dao_internal)?
                } else {
                    None
                };
                let Some(record) = live else {
                    return Ok(SplitMatchResponse::ValidationError(PlainText(
                        "this match has no score yet, so it can't be ended as a round".into(),
                    )));
                };
                let derived = match_score_from_record(&record);
                let ids: Vec<String> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
                let winner = input
                    .winner_side_id
                    .clone()
                    .or_else(|| winner_from_score(&derived, &ids));
                (score_to_record(&derived), winner)
            }
        };

        let now = now_iso();

        // The tournament this round belongs to, and the next round's number.
        let (tournament_id, new_round, created_tournament) = match &existing_tournament {
            Some(t) => {
                let mut max_round = 0;
                let mut cursor: Option<String> = None;
                loop {
                    let page = dao
                        .list_tournament_matches(&t.id, cursor.as_deref(), 50)
                        .await
                        .map_err(dao_internal)?;
                    for m in &page.items {
                        if let Some(r) = m.tournament_round {
                            max_round = max_round.max(r.round);
                        }
                    }
                    match page.next_cursor {
                        Some(c) => cursor = Some(c),
                        None => break,
                    }
                }
                (t.id.clone(), max_round + 1, None)
            }
            None => {
                let mut authority = agg.match_.authority.clone();
                authority
                    .entry(agg.match_.created_by_user_id.clone())
                    .or_insert(dao::records::MatchPlayerRole::Owner);
                let starts_at = chrono::DateTime::parse_from_rfc3339(&agg.match_.starts_at)
                    .map_err(|e| {
                        Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
                    })?;
                let tournament = dao::records::TournamentRecord {
                    id: new_id(),
                    created_by_user_id: uid.clone(),
                    name: agg.match_.name.clone(),
                    description: agg.match_.description.clone(),
                    match_type: agg.match_.match_type.clone(),
                    format: dao::records::TournamentFormatRecord::Rotating,
                    match_format: agg.match_.format.clone(),
                    status: "in_progress".to_string(),
                    entry_audience: dao::records::TournamentEntryAudienceRecord::Players,
                    team_formation: None,
                    squad_size: None,
                    min_teams: 2,
                    max_teams: None,
                    location: agg.match_.location.clone(),
                    frequency: "weekly".to_string(),
                    weekday: chrono::Datelike::weekday(&starts_at).num_days_from_sunday() as u8,
                    first_round_starts_at: agg.match_.starts_at.clone(),
                    timezone: "UTC".to_string(),
                    points_win: 1,
                    points_draw: 0,
                    points_loss: 0,
                    seeding: dao::records::TournamentSeedingRecord::Random,
                    generation: dao::records::TournamentGenerationRecord::Manual,
                    entry_count: 0,
                    authority,
                    squad_labels: std::collections::HashMap::new(),
                    created_at: now.clone(),
                };
                match dao.create_tournament(&tournament).await {
                    Ok(()) => {}
                    Err(dao::DaoError::Conflict(msg)) => {
                        return Ok(SplitMatchResponse::ValidationError(PlainText(msg)));
                    }
                    Err(e) => return Err(dao_internal(e)),
                }
                (tournament.id.clone(), 1, Some(tournament))
            }
        };

        // The next round: same match, fresh result, sides re-minted so its
        // scores and rosters never touch this round's.
        let side_id_map: HashMap<String, String> = agg
            .sides
            .iter()
            .map(|s| (s.side_id.clone(), new_id()))
            .collect();
        let new_match_id = new_id();
        let mut next = agg.match_.clone();
        next.id = new_match_id.clone();
        next.status = "in_progress".to_string();
        next.starts_at = now.clone();
        next.created_at = now.clone();
        next.series_id = None;
        next.tournament_id = Some(tournament_id.clone());
        next.tournament_round = Some(dao::records::TournamentRoundInfo {
            round: new_round,
            slot: 0,
        });
        next.confirmed_score = None;
        next.pending_score = None;
        next.like_count = 0;
        next.comment_count = 0;
        next.live_seq = 0;
        next.live_tip_seq = None;
        next.open_joined_count = 0;
        next.sides = agg
            .sides
            .iter()
            .map(|s| {
                let mut side = s.clone();
                side.side_id = side_id_map[&s.side_id].clone();
                side.open_joined_count = 0;
                (side.side_id.clone(), side)
            })
            .collect();
        next.side_authority = agg
            .match_
            .side_authority
            .iter()
            .filter_map(|(side_id, admins)| {
                Some((side_id_map.get(side_id)?.clone(), admins.clone()))
            })
            .collect();

        let reassigned: HashMap<&str, &Option<String>> = input
            .side_assignments
            .iter()
            .map(|a| (a.player_id.as_str(), &a.side_id))
            .collect();
        let next_players: Vec<dao::records::MatchPlayerRecord> = agg
            .players
            .iter()
            .filter(|p| p.invitation.is_none())
            .map(|p| {
                let side_id = match reassigned.get(p.player_id.as_str()) {
                    Some(side_id) => (*side_id).clone(),
                    None => p.side_id.clone(),
                };
                let mut player = p.clone();
                player.player_id = new_id();
                player.side_id = side_id.and_then(|id| side_id_map.get(&id).cloned());
                player
            })
            .collect();

        match dao.create_match(&next, &next_players).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(SplitMatchResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        // Only now end this round: if anything above failed, the match is
        // still running and the split can simply be tried again.
        match dao
            .end_match_as_tournament_round(
                &match_id,
                dao::records::ConfirmedScoreRecord {
                    score: score_record,
                    winner_side_id,
                },
                created_tournament.as_ref().map(|t| (t.id.as_str(), 0)),
            )
            .await
        {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(SplitMatchResponse::Conflict(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        let tournaments = tournaments_for_matches(dao, [&next]).await?;
        let mut sides: Vec<dao::records::MatchSideRecord> = next.sides.values().cloned().collect();
        sides.sort_by(|a, b| a.side_id.cmp(&b.side_id));
        let mut m = match_from_records(&next, &sides, &next_players, false, &tournaments);
        m.viewer_role = caller_match_authority_role(&next, &uid).map(match_player_role_from_record);
        sign_match_headers(assets, &mut m);
        let m = self.hydrate_match(dao, m).await?;
        Ok(SplitMatchResponse::Match(Json(m)))
    }

    #[oai(path = "/matches/:match_id", method = "get")]
    async fn get_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<GetMatchResponse> {
        info!("Getting match {match_id}");
        // Scoped (not just require_uid) so a paired device can look up
        // match details for its picker — see docs/garmin-live-scoring.md.
        let uid = self
            .require_uid_scoped(dao, device_touch, &jwt_data, SCOPE_LIVE_SCORING)
            .await?;
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(GetMatchResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };
        let i_liked = dao
            .has_liked_match(&match_id, &uid)
            .await
            .map_err(dao_internal)?;
        let tournaments = tournaments_for_matches(dao, [&agg.match_]).await?;
        let mut m =
            match_from_records(&agg.match_, &agg.sides, &agg.players, i_liked, &tournaments);
        m.viewer_role =
            caller_match_authority_role(&agg.match_, &uid).map(match_player_role_from_record);
        // Only worth the extra team lookups for a non-participant on a match
        // that actually offers team self-join somewhere. Checked against the
        // roster (`caller_is_participant`), not `viewer_role`: a match's
        // owner/admin can hold authority without ever being on the roster
        // (e.g. a series occurrence's organiser never plays in the
        // template), so gating on `viewer_role.is_none()` hid this caller's
        // own eligibility to join their own match as a player.
        if !caller_is_participant(&agg.players, &uid)
            && agg.sides.iter().any(|s| s.team_join_enabled)
        {
            let eligible = caller_team_join_sides(dao, &agg, &uid).await?;
            m.viewer_team_join_side_ids = (!eligible.is_empty()).then_some(eligible);
        }
        m.viewer_rating_delta = viewer_rating_delta(dao, &agg.match_, &uid).await?;
        sign_match_headers(assets, &mut m);
        let m = self.hydrate_match(dao, m).await?;
        Ok(GetMatchResponse::Match(Json(m)))
    }

    #[oai(path = "/matches/:match_id", method = "patch")]
    async fn update_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<UpdateMatchInput>,
    ) -> Result<UpdateMatchResponse> {
        info!("Updating match {match_id}");
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        // Load the current state (404 if missing).
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(UpdateMatchResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        // Editing a match — details, format, roster, scores, or status (e.g.
        // cancelling it) — is a match-admin action. An ordinary player is
        // read-only on the match itself; `POST /matches/:match_id/leave` is
        // the one action left to them (see `caller_is_match_admin`'s doc
        // comment for exactly who qualifies as an admin here).
        //
        // A `SideAdmin` (authority over just one side, see
        // `MatchRecord::side_authority`) gets a narrower exception: they may
        // use this endpoint, but only to submit a score — never the rest of
        // this input, which stays match-admin-only.
        let caller_is_admin = caller_is_match_admin(dao, &agg, &uid).await?;
        let caller_side_admin_side =
            caller_side_admin_side_id(&agg.match_, &uid).map(str::to_string);
        if !caller_is_admin {
            match &caller_side_admin_side {
                Some(_) if update_match_input_is_scoring_only(&input) => {}
                _ => {
                    return Ok(UpdateMatchResponse::Forbidden(PlainText(
                        "only a match admin can edit this match".into(),
                    )));
                }
            }
        }

        // A lowered cap can't drop below the side's current roster — reject
        // rather than silently leaving it over-full.
        let side_join_settings: Vec<(String, Option<u32>, bool)> = match &input.side_join_settings {
            Some(updates) => {
                for u in updates {
                    let Some(side) = agg.sides.iter().find(|s| s.side_id == u.side_id) else {
                        return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                            "side `{}` is not part of this match",
                            u.side_id
                        ))));
                    };
                    if let Some(max) = u.max_players
                        && side.player_count > max
                    {
                        return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                            "side `{}` already has {} players, over the requested max_players of {max}",
                            u.side_id, side.player_count
                        ))));
                    }
                }
                updates
                    .iter()
                    .map(|u| (u.side_id.clone(), u.max_players, u.team_join_enabled))
                    .collect()
            }
            None => Vec::new(),
        };

        if let Some(fmt) = &input.format {
            // The format is locked once the match has left `scheduled`: it
            // can no longer be changed once scoring has started (live events
            // or a submitted score both move it to `in_progress`/`completed`)
            // or once the match is complete.
            if agg.match_.status != "scheduled" {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(
                    "match format cannot be changed once scoring has started".into(),
                )));
            }

            // A supplied format must be for this match's own sport.
            let tag = match_format_sport_tag(fmt);
            if tag != agg.match_.match_type {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                    "format is for `{tag}` but match is `{}`",
                    agg.match_.match_type
                ))));
            }
        }

        // The state this request would leave the match in, needed by both the
        // ranked lock just below and the score validation further down —
        // computed once so the two can't disagree about what this PATCH does.
        let resulting_status = input
            .status
            .as_ref()
            .map(match_status_str)
            .unwrap_or(agg.match_.status.as_str());
        let resulting_starts_at = input
            .starts_at
            .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));

        // Only a genuine *change* of `ranked` is judged. Re-sending the flag
        // the match already has is a no-op, so a client PATCHing its whole
        // edit form keeps working once the match has been played.
        let ranked_change = input.ranked.filter(|r| *r != agg.match_.ranked);
        if ranked_change == Some(true)
            && let Some(reason) = unrankable_sport_reason(&agg.match_.match_type)
        {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(reason)));
        }
        // Ranked/friendly locks once the result could be known — see
        // `ranked_lock_reason_for_update` for the rule, and for why it is
        // judged against the stored record *and* this request's resulting
        // state rather than either alone. Refused rather than ignored: a
        // caller who asked to put a played match on the ladder needs to be
        // told it didn't happen. Checked before anything below writes.
        if ranked_change.is_some()
            && let Some(reason) = ranked_lock_reason_for_update(
                &agg.match_,
                resulting_status,
                resulting_starts_at
                    .as_deref()
                    .unwrap_or(&agg.match_.starts_at),
                input.score.is_some(),
                chrono::Utc::now(),
            )
        {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                "a match can no longer be changed between ranked and friendly: {reason}"
            ))));
        }

        // A rated ranked match's inputs are closed: only its score can still
        // be corrected. See `rated_ranked_edit_reason` for why each of the
        // three is in the list, and why the score deliberately isn't.
        // Checked here, before anything below writes, because this handler's
        // writes aren't one transaction — a refusal after the first of them
        // would leave the roster half-edited.
        if let Some(reason) = rated_ranked_edit_reason(
            &agg.match_,
            input.added_players.as_ref().is_some_and(|p| !p.is_empty())
                || input
                    .removed_player_ids
                    .as_ref()
                    .is_some_and(|p| !p.is_empty())
                || input
                    .side_assignments
                    .as_ref()
                    .is_some_and(|p| !p.is_empty()),
            resulting_starts_at
                .as_deref()
                .is_some_and(|at| at != agg.match_.starts_at.as_str()),
            resulting_status != agg.match_.status.as_str(),
        ) {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                "{reason}: a rating can't be recomputed from a changed match, \
                 so only the score can be corrected"
            ))));
        }

        // Everyone a ranked match rates, or could move in, is a linked account
        // opted in to its ladder. This request could break that in two ways,
        // and both are refused here, before anything below writes: adding
        // players directly to a match that is, or is about to be, ranked; and
        // switching a match to ranked with somebody in a spot, or waiting for
        // one, who can't be rated. Both put someone else in a ranked game, and
        // consent has to come from the player, so both refuse rather than ask.
        // Checked after the lock: on a match whose flag can't change anyway,
        // who is opted in is beside the point.
        //
        // The switch judges the roster as stored, so removing a player in the
        // same PATCH doesn't clear the way. That's deliberate. This handler's
        // writes aren't one transaction, and the flag (`update_match_meta`)
        // lands before the removals do, so a removal failing after it would
        // leave a ranked match with an unrateable player in a spot. Removing
        // them first costs one request. (Waitlist entries can't be removed by
        // this endpoint at all; `DELETE /matches/:match_id/waitlist/:user_id`
        // does that.)
        //
        // `added_players` is judged against the *resulting* `ranked`, so
        // switching and adding in one request is checked whole, while switching
        // to friendly and adding a ringer in one request is allowed.
        let resulting_ladder = rating_ladder_for(
            &agg.match_.match_type,
            input.ranked.unwrap_or(agg.match_.ranked),
        );
        let added_players = input.added_players.as_deref().unwrap_or_default();
        // The ladder itself is no longer needed, only whether the match would
        // have one: the surviving rules say nothing about which sport it is.
        if resulting_ladder.is_some() && (ranked_change == Some(true) || !added_players.is_empty())
        {
            // The players already in only need judging on a switch: a match
            // that was already ranked judged each of them on the way in.
            //
            // This used to read the waitlist and then batch-read every
            // profile involved, both for the opt-in rule. Nobody has to have
            // opted in for a match to rate now, so all that is left to check
            // is whether a player has an account — which their roster row
            // already says. The switch costs no extra read at all.
            let in_a_spot: Vec<&dao::records::MatchPlayerRecord> = if ranked_change == Some(true) {
                agg.players.iter().filter(|p| p.occupies_slot()).collect()
            } else {
                Vec::new()
            };

            let unratable_in_a_spot = unratable_players(
                in_a_spot
                    .iter()
                    .map(|p| (p.user_id.as_deref(), p.display_name.as_deref())),
            );
            if let Some(reason) = switch_to_ranked_reason(&unratable_in_a_spot) {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(reason)));
            }
            let unratable_added = unratable_players(
                added_players
                    .iter()
                    .map(|p| (p.user_id.as_deref(), p.display_name.as_deref())),
            );
            if let Some(reason) = ranked_added_players_reason(&unratable_added) {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(reason)));
            }
        }

        // Resolve any replacement header images to asset id + stored URL
        // (must be uploaded, owned by the caller, `match_header` purpose).
        // `None` = leave unchanged. The caller sends the *complete* desired
        // set each time (there's no append/remove-by-id on the server), so a
        // client that wants to keep existing photos re-sends their asset ids
        // (from `Match.header_photos[].asset_id`) alongside any new ones.
        let header_photos: Option<Vec<dao::records::HeaderPhotoRecord>> = match &input
            .header_photo_asset_ids
        {
            Some(ids) => match resolve_asset_urls(dao, &uid, "match_header", ids).await? {
                Ok(resolved) => Some(
                    resolved
                        .into_iter()
                        .map(|(asset_id, url)| dao::records::HeaderPhotoRecord { asset_id, url })
                        .collect(),
                ),
                Err(msg) => return Ok(UpdateMatchResponse::ValidationError(PlainText(msg))),
            },
            None => None,
        };

        // A cancelled match can't be scored.
        if resulting_status == "cancelled" && input.score.is_some() {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(
                "a cancelled match cannot be scored".into(),
            )));
        }

        // Set of valid side ids on this match, to validate score references.
        let valid_sides: std::collections::HashSet<&str> =
            agg.sides.iter().map(|s| s.side_id.as_str()).collect();

        // Renaming a side: every referenced side must exist, and — mirroring
        // `create_match`'s validation — a side already linked to a team can
        // only get a custom name when another side shares that same team
        // (otherwise the team is the source of truth for the name).
        if let Some(renames) = &input.side_names {
            for rename in renames {
                let Some(side) = agg.sides.iter().find(|s| s.side_id == rename.side_id) else {
                    return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` is not part of this match",
                        rename.side_id
                    ))));
                };
                if let (Some(team_id), Some(_)) = (&side.team_id, &rename.name) {
                    let team_shared = agg.sides.iter().any(|other| {
                        other.side_id != side.side_id && other.team_id.as_deref() == Some(team_id)
                    });
                    if !team_shared {
                        return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                            "side `{}` can't have both a name and a team unless another side \
                             shares that team",
                            rename.side_id
                        ))));
                    }
                }
            }
        }

        // Recolouring a side: every referenced side must exist. Setting a
        // colour alongside a team mirrors the rename rule above (only
        // allowed when another side shares that team); clearing a colour
        // (`colour: None`) is only valid when the side already has a team to
        // fall back on — mirrors `create_match`'s "needs a colour when it
        // has no team" rule, since clearing on a team-less side would leave
        // it without one.
        if let Some(colours) = &input.side_colours {
            for update in colours {
                let Some(side) = agg.sides.iter().find(|s| s.side_id == update.side_id) else {
                    return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` is not part of this match",
                        update.side_id
                    ))));
                };
                match (&side.team_id, &update.colour) {
                    (Some(team_id), Some(_)) => {
                        let team_shared = agg.sides.iter().any(|other| {
                            other.side_id != side.side_id
                                && other.team_id.as_deref() == Some(team_id.as_str())
                        });
                        if !team_shared {
                            return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                                "side `{}` can't have both a colour and a team unless another \
                                 side shares that team",
                                update.side_id
                            ))));
                        }
                    }
                    (None, None) => {
                        return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                            "side `{}` needs a colour when it has no team",
                            update.side_id
                        ))));
                    }
                    _ => {}
                }
            }
        }

        // A side with no players (after this request's roster edits, if any)
        // needs a team or an explicit name to remain identifiable — same rule
        // `create_match` enforces up front. Only worth projecting when this
        // request can actually change a side's player count or name; an
        // unrelated edit (e.g. renaming the match) leaves existing sides alone.
        if input.added_players.is_some()
            || input.removed_player_ids.is_some()
            || input.side_assignments.is_some()
            || input.side_names.is_some()
        {
            // Project each existing player's resulting side_id: drop removed
            // ids, then apply this request's reassignments (unlisted players
            // keep their current side). `added_players` contribute their own
            // side_id straight away — they don't exist in `agg.players` yet.
            let removed: std::collections::HashSet<&str> = input
                .removed_player_ids
                .iter()
                .flatten()
                .map(String::as_str)
                .collect();
            let reassigned: std::collections::HashMap<&str, &Option<String>> = input
                .side_assignments
                .iter()
                .flatten()
                .map(|a| (a.player_id.as_str(), &a.side_id))
                .collect();

            let mut final_side_ids: Vec<Option<String>> = agg
                .players
                .iter()
                .filter(|p| !removed.contains(p.player_id.as_str()))
                .map(|p| match reassigned.get(p.player_id.as_str()) {
                    Some(side_id) => (*side_id).clone(),
                    None => p.side_id.clone(),
                })
                .collect();
            final_side_ids.extend(
                input
                    .added_players
                    .iter()
                    .flatten()
                    .map(|p| p.side_id.clone()),
            );

            for side in &agg.sides {
                let has_players = final_side_ids
                    .iter()
                    .any(|sid| sid.as_deref() == Some(side.side_id.as_str()));
                if has_players {
                    continue;
                }
                // A rename in this request wins over the side's existing
                // custom name (mirrors how the rename itself is applied).
                let effective_name = input
                    .side_names
                    .iter()
                    .flatten()
                    .find(|r| r.side_id == side.side_id)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| side.name.clone());
                if side.team_id.is_none() && effective_name.is_none() {
                    return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                        "side `{}` would have no players, so it needs a name or a team",
                        side.side_id
                    ))));
                }
            }
        }

        // `create_match`'s "an ad-hoc side needs a name unless it's capped at
        // 2" rule, applied to the side as it'll be after this request: a
        // rename and a cap change in the same request count together. Only
        // a change that breaks the rule is rejected, so an older unnamed,
        // uncapped side can still be edited (the UI resubmits every side's
        // settings on each save).
        for side in &agg.sides {
            if side.team_id.is_some() {
                continue;
            }
            let has_name = |name: Option<&str>| name.map(str::trim).is_some_and(|n| !n.is_empty());
            let name = match input
                .side_names
                .iter()
                .flatten()
                .find(|r| r.side_id == side.side_id)
            {
                Some(rename) => rename.name.as_deref(),
                None => side.name.as_deref(),
            };
            let max_players = match side_join_settings
                .iter()
                .find(|(id, _, _)| *id == side.side_id)
            {
                Some((_, max, _)) => *max,
                None => side.max_players,
            };
            let ok_before = has_name(side.name.as_deref()) || has_roster_identity(side.max_players);
            let ok_after = has_name(name) || has_roster_identity(max_players);
            if ok_before && !ok_after {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(format!(
                    "side `{}` needs a name unless it has a team or a max_players of 2 or less",
                    side.side_id
                ))));
            }
        }

        // Completing a live-scored football/cricket/netball match still
        // requires an explicit `score` from the client (see
        // `LiveScoringPage`/`CricketLiveScoringPage`'s `finishMatch`, which
        // now builds one locally from the same persisted live detail before
        // sending it) — the server never fills one in silently. What it does
        // instead is cross-check: derive its own score from the match's
        // persisted live detail and, unless `override_live_score` says
        // otherwise, reject a client score that disagrees with it, so
        // confirmed results stay in sync with live scoring by default rather
        // than by convention.
        //
        // This check isn't limited to the PATCH that completes the match: it
        // fires for any submitted `score` as long as the match has live
        // detail recorded, whatever `status` this request carries (or
        // doesn't). A match still `in_progress` under live scoring can be
        // scored over by a plain "add/edit result" submission just as easily
        // as by one that explicitly completes it — that score differing from
        // the live detail is the same mistake either way (a separate score
        // quietly displacing the live-scored one instead of finishing it),
        // so it gets the same guard rather than only catching it at
        // completion time.
        if input.score.is_some()
            && is_live_scored_sport(&agg.match_.match_type)
            && let Some(record) = dao
                .get_match_score(&match_id, &agg.match_.match_type)
                .await
                .map_err(dao_internal)?
        {
            let derived_score = match_score_from_record(&record);

            if let Some(client_score) = &input.score
                && score_to_record(client_score) != score_to_record(&derived_score)
                && !input.override_live_score.unwrap_or(false)
            {
                return Ok(UpdateMatchResponse::Conflict(PlainText(
                    "the submitted score doesn't match the match's live result — refresh \
                     and resubmit, or set override_live_score to submit it anyway"
                        .into(),
                )));
            }
        }
        let effective_score = input.score.as_ref();

        // A match can't land on `completed` with no score at all — supplied,
        // or already recorded from an earlier submission (this PATCH might
        // just be re-asserting `completed`, or editing something unrelated,
        // on a match that already has one).
        if resulting_status == "completed"
            && effective_score.is_none()
            && agg.match_.confirmed_score.is_none()
            && agg.match_.pending_score.is_none()
        {
            return Ok(UpdateMatchResponse::ValidationError(PlainText(
                "a completed match needs a score".into(),
            )));
        }

        // A supplied score creates a new submission only when it differs from
        // the current confirmed score. For a not-yet-played match, a new score
        // also completes it.
        let mut status_override: Option<&str> = input.status.as_ref().map(match_status_str);

        // A score submitted here is a PENDING submission, not a confirmed one:
        // it awaits the other side(s)' confirmation via
        // `POST /matches/:id/score-submissions/:sid/respond`, exactly like a
        // create-time score (mirrors `create_match`/`respond_to_score_submission`).
        // This is what makes a resubmission after a dispute require fresh
        // approval instead of silently overriding the rejection.
        let mut pending_score: Option<dao::records::PendingScoreRecord> = None;
        // Set when a match admin who isn't an assigned participant submits the
        // score directly below — their authority over the match substitutes
        // for the per-side confirmation dance, so it lands as confirmed right
        // away instead of becoming a pending submission.
        let mut confirmed_score_override: Option<dao::records::ConfirmedScoreRecord> = None;
        let mut clear_pending_score = false;

        if let Some(score) = effective_score {
            // Validate every scored side exists on the match.
            let score_sides = score_side_ids(score);
            if score_sides.iter().any(|sid| !valid_sides.contains(sid)) {
                return Ok(UpdateMatchResponse::ValidationError(PlainText(
                    "score references a side that is not part of this match".into(),
                )));
            }

            let side_ids: Vec<_> = agg.sides.iter().map(|s| s.side_id.clone()).collect();
            let effective_winner_side_id =
                submitted_winner(score, &side_ids, input.winner_side_id.clone());
            let new_record = score_to_record(score);
            let differs = agg
                .match_
                .confirmed_score
                .as_ref()
                .map(|cs| cs.score != new_record || cs.winner_side_id != effective_winner_side_id)
                .unwrap_or(true);

            if differs {
                // The submission is attributed to the caller's own player/side
                // (needed so their side can be pre-confirmed, same as at
                // create time). A `SideAdmin` with no player row of their own
                // is attributed to the side their grant names instead (using
                // their user id in place of a player id — they need not be on
                // the roster at all). Only a caller with *no* side of their
                // own this way — a full match `Owner`/`Admin`, per the gate
                // above `update_match` — has their authority settle the
                // result outright instead of going through per-side
                // confirmation.
                let caller_player = agg
                    .players
                    .iter()
                    .find(|p| p.user_id.as_deref() == Some(uid.as_str()));
                let caller_side = caller_player
                    .and_then(|p| {
                        p.side_id
                            .as_ref()
                            .map(|sid| (p.player_id.clone(), sid.clone()))
                    })
                    .or_else(|| {
                        // Only a `SideAdmin`'s own side stands in for a
                        // player row here.
                        (!caller_is_admin)
                            .then(|| caller_side_admin_side.clone())
                            .flatten()
                            .map(|side_id| (uid.clone(), side_id))
                    });

                // A full match `Owner`/`Admin` settles the result outright,
                // even when they are on a side themselves.
                let caller_side = if caller_is_admin { None } else { caller_side };
                match caller_side {
                    Some((caller_player_id, caller_side_id)) => {
                        let submission_id = new_id();
                        let submitted_at = now_iso();
                        let confirmation = dao::records::ScoreConfirmationRecord {
                            side_id: caller_side_id.clone(),
                            confirmed_by_player_id: caller_player_id.clone(),
                            confirmed_at: submitted_at.clone(),
                        };
                        let pending = dao::records::PendingScoreRecord {
                            submission_id: submission_id.clone(),
                            score: new_record.clone(),
                            winner_side_id: effective_winner_side_id.clone(),
                            confirmations: vec![confirmation],
                        };
                        let submission = dao::records::ScoreSubmissionRecord {
                            submission_id,
                            score: new_record,
                            winner_side_id: effective_winner_side_id.clone(),
                            status: String::from("pending"),
                            submitted_by_player_id: caller_player_id.clone(),
                            submitted_at: submitted_at.clone(),
                            // Seed the submitter's side as confirmed, so once the other
                            // side(s) confirm, the submission becomes fully confirmed.
                            responses: vec![dao::records::ScoreResponseRecord {
                                side_id: caller_side_id,
                                responded_by_player_id: caller_player_id,
                                response: String::from("confirm"),
                                responded_at: submitted_at,
                            }],
                        };
                        dao.put_score_submission(&match_id, &submission)
                            .await
                            .map_err(dao_internal)?;

                        pending_score = Some(pending);
                    }
                    None => {
                        confirmed_score_override = Some(dao::records::ConfirmedScoreRecord {
                            score: new_record,
                            winner_side_id: effective_winner_side_id.clone(),
                        });
                        // Supersede any still-open submission from an
                        // earlier, undecided report now that an admin has
                        // settled the result directly.
                        clear_pending_score = true;
                    }
                }

                // A not-yet-played match becomes Completed when first scored.
                if status_override.is_none() && agg.match_.status != "completed" {
                    status_override = Some("completed");
                }
            }
        }

        // Persist a manually-supplied live-scoring record (a match entered
        // directly, without live scoring). For a live-scored match, there's
        // nothing to do here even at completion: `GET /matches/:id/score`
        // reads the same record live scoring has been keeping incrementally
        // up to date all along (see `append_live_events`), so completing the
        // match is just the status flip below.
        if let Some(ds) = &input.detailed_score {
            let record = match_score_to_record(ds, None);
            dao.put_match_score(&match_id, &record)
                .await
                .map_err(dao_internal)?;
        }

        // Side renames, validated above — folded into the same `UpdateItem`
        // call as the rest of the metadata below so the two are atomic
        // together (both land, or neither does).
        let side_name_updates: Vec<(String, Option<String>)> = input
            .side_names
            .iter()
            .flatten()
            .map(|r| (r.side_id.clone(), r.name.clone()))
            .collect();

        let side_colour_updates: Vec<(String, Option<String>)> = input
            .side_colours
            .iter()
            .flatten()
            .map(|r| (r.side_id.clone(), r.colour.clone()))
            .collect();

        // Apply metadata + resolved score + side renames/recolours in one update.
        dao.update_match_meta(
            &match_id,
            input.name.as_deref(),
            input.description.as_deref(),
            status_override,
            resulting_starts_at.as_deref(),
            confirmed_score_override,
            if clear_pending_score {
                Some(None)
            } else {
                pending_score.map(Some)
            },
            header_photos,
            input.format.as_ref().map(match_format_to_record),
            input.location.as_ref().map(location_to_record),
            ranked_change,
            &side_name_updates,
            &side_colour_updates,
        )
        .await
        .map_err(|e| match e {
            dao::DaoError::NotFound(_) => {
                Error::from_string("match not found", StatusCode::NOT_FOUND)
            }
            other => dao_internal(other),
        })?;

        // Join settings — validated and admin-gated above. Its own call
        // rather than folded into `update_match_meta`: unlike the side
        // renames above, these aren't coupled to the rest of that update, so
        // no atomicity is lost by it being separate.
        if input.allow_unassigned.is_some() || !side_join_settings.is_empty() {
            dao.update_match_join_settings(&match_id, input.allow_unassigned, &side_join_settings)
                .await
                .map_err(|e| match e {
                    dao::DaoError::NotFound(_) => {
                        Error::from_string("match not found", StatusCode::NOT_FOUND)
                    }
                    other => dao_internal(other),
                })?;
        }

        // Roster: add ad-hoc players (no invitation) then apply side reassigns.
        if let Some(added) = &input.added_players {
            for p in added {
                let player = dao::records::MatchPlayerRecord {
                    player_id: new_id(),
                    user_id: p.user_id.clone(),
                    display_name: p.display_name.clone(),
                    side_id: p.side_id.clone(),
                    is_member_of_team: None,
                    invitation: None,
                    joined_via: None,
                };
                dao.add_match_player_tx(&match_id, &player)
                    .await
                    .map_err(dao_internal)?;
            }
        }
        if let Some(removed_ids) = &input.removed_player_ids {
            let removed: Vec<dao::records::MatchPlayerRecord> = agg
                .players
                .iter()
                .filter(|p| removed_ids.contains(&p.player_id))
                .cloned()
                .collect();
            dao.remove_match_players(&match_id, &removed)
                .await
                .map_err(dao_internal)?;
        }
        if let Some(assignments) = &input.side_assignments {
            // Reassign an existing player's side. Fetch current roster (after
            // any adds/removes above) to preserve the player's other fields.
            let current = dao.get_match(&match_id).await.map_err(dao_internal)?;
            if let Some(agg) = current {
                for a in assignments {
                    if let Some(existing) = agg.players.iter().find(|p| p.player_id == a.player_id)
                    {
                        let old_side_id = existing.side_id.clone();
                        let user_id = existing.user_id.clone();
                        let mut updated = existing.clone();
                        updated.side_id = a.side_id.clone();
                        dao.reassign_match_player_tx(&match_id, &updated, old_side_id.as_deref())
                            .await
                            .map_err(dao_internal)?;

                        // Moving off a side revokes any `SideAdmin` grant for
                        // the side they left, by default — see
                        // `MatchRecord::side_authority`'s doc comment.
                        if old_side_id != updated.side_id
                            && let (Some(old_side_id), Some(user_id)) = (&old_side_id, &user_id)
                            && let Some(admins) = agg.match_.side_authority.get(old_side_id)
                            && admins.iter().any(|u| u == user_id)
                        {
                            let remaining: Vec<String> =
                                admins.iter().filter(|u| *u != user_id).cloned().collect();
                            dao.set_side_admins(&match_id, old_side_id, &remaining)
                                .await
                                .map_err(dao_internal)?;
                        }
                    }
                }
            }
        }
        // A roster change can move players between sides (or add/remove them) —
        // refresh each side's cached roster preview once from the now-current
        // roster, rather than per player_id above. (Headcounts themselves are
        // already right: `add_match_player_tx`/`reassign_match_player_tx`/
        // `remove_match_players` each maintain them atomically alongside their
        // own write, above.)
        if input.added_players.is_some()
            || input.side_assignments.is_some()
            || input.removed_player_ids.is_some()
        {
            dao.refresh_side_roster_previews(&match_id)
                .await
                .map_err(dao_internal)?;
        }

        // Return the updated aggregate.
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(UpdateMatchResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        let i_liked = dao
            .has_liked_match(&match_id, &uid)
            .await
            .map_err(dao_internal)?;
        let tournaments = tournaments_for_matches(dao, [&agg.match_]).await?;
        let mut m =
            match_from_records(&agg.match_, &agg.sides, &agg.players, i_liked, &tournaments);
        m.viewer_role =
            caller_match_authority_role(&agg.match_, &uid).map(match_player_role_from_record);
        sign_match_headers(assets, &mut m);
        let m = self.hydrate_match(dao, m).await?;
        Ok(UpdateMatchResponse::Match(Json(m)))
    }

    /// Create a recurring match series: a template plus a cadence. Writes
    /// the series record and its first occurrence (an ordinary match,
    /// through the same `Dao::create_match` path `POST /matches` uses)
    /// synchronously, then returns both. The series' remaining occurrences
    /// are generated asynchronously by the `materialize_series` Temporal
    /// workflow, started reactively off the series-creation DynamoDB stream
    /// event — this handler never starts a workflow itself (same
    /// stream-reactive pattern as fan-out/accept). See
    /// `GET /match-series/:id`'s `status`/`occurrences_generated` to watch
    /// that progress.
    ///
    /// Deliberately a narrower input than `CreateMatchInput`: a series
    /// template carries no player/roster/invite fields at all (there's no
    /// invite-list support for a series yet), and every side must be
    /// team-linked (no ad-hoc/named-only sides in a series template).
    ///
    /// Both bounded series (`ends: OnDate`/`AfterN`, at least 1 occurrence,
    /// no upper bound) and indefinite series (`ends: Never`) can be created
    /// here — see `CreateMatchSeriesEndInput`.
    ///
    /// Known limitation, not solved here: if `create_series` succeeds but
    /// the following `create_match` fails, the series record is left behind
    /// with no occurrences. Fixing that would need a transaction spanning
    /// two independent `create_*` calls, which is out of scope for this
    /// change.
    #[oai(path = "/match-series", method = "post")]
    async fn create_match_series(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateMatchSeriesInput>,
    ) -> Result<CreateMatchSeriesResponse> {
        info!("Creating match series {}", input.name);
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        if input.sides.len() < 2 {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                "a match series must have at least two sides".to_string(),
            )));
        }

        // A series only supports team-linked sides (no invite-list support
        // for a series template yet), so every side needs a real team_id —
        // the input type requires the field, but an empty string would
        // technically satisfy that without actually naming a team.
        for side in &input.sides {
            if side.team_id.trim().is_empty() {
                return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                    format!(
                        "side `{}` needs a team_id — a recurring series only supports team-linked sides",
                        side.client_id
                    ),
                )));
            }
        }

        if let Some(msg) =
            tournament_team_side_refusal(dao, input.sides.iter().map(|s| s.team_id.clone())).await?
        {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(msg)));
        }

        // `name`/`colour` are derby overrides, same exception
        // `CreateMatchSideInput`'s own fields document: only valid when
        // another side in the template shares the same team.
        for side in &input.sides {
            let team_shared = input
                .sides
                .iter()
                .any(|other| other.client_id != side.client_id && other.team_id == side.team_id);
            if side.name.is_some() && !team_shared {
                return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                    format!(
                        "side `{}` can't have a name unless another side shares its team",
                        side.client_id
                    ),
                )));
            }
            if side.colour.is_some() && !team_shared {
                return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                    format!(
                        "side `{}` can't have a colour unless another side shares its team",
                        side.client_id
                    ),
                )));
            }
        }

        // Ranked needs a ladder to rate into, the same check `create_match`
        // makes and sharing its message. Nothing else is checked here: a
        // series template has no invite list and no ad-hoc sides, so there is
        // no guest for a ranked series to be unable to rate — see
        // `CreateMatchSeriesInput::ranked`.
        if input.ranked == Some(true)
            && let Some(reason) = unrankable_sport_reason(match_type_tag(&input.match_type))
        {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                reason,
            )));
        }

        if !matches!(
            input.frequency.as_str(),
            "weekly" | "fortnightly" | "monthly" | "yearly"
        ) {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                format!(
                    "frequency `{}` must be one of weekly, fortnightly, monthly, yearly",
                    input.frequency
                ),
            )));
        }
        if input.weekday > 6 {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                "weekday must be 0..=6 (0 = Sunday .. 6 = Saturday)".to_string(),
            )));
        }
        let Ok(timezone) = input.timezone.parse::<chrono_tz::Tz>() else {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                format!(
                    "timezone `{}` is not a recognised IANA timezone name",
                    input.timezone
                ),
            )));
        };
        // The first occurrence IS `starts_at`, so it has to actually fall on
        // the configured recurrence day — otherwise "every Tuesday" would
        // start on a Wednesday. Checked in `timezone`, not UTC: that's the
        // calendar day the series creator actually picked, and the two can
        // disagree near midnight.
        use chrono::Datelike;
        let first_local = input.starts_at.with_timezone(&timezone);
        let starts_at_weekday = first_local.weekday().num_days_from_sunday() as u8;
        if starts_at_weekday != input.weekday {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                format!(
                    "starts_at falls on weekday {starts_at_weekday}, not the configured weekday {}",
                    input.weekday
                ),
            )));
        }
        let now_ts = chrono::Utc::now();
        if input.starts_at <= now_ts {
            return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                "a series' first occurrence must be in the future".to_string(),
            )));
        }

        // A bounded `ends` must imply at least one occurrence — direct for
        // `AfterN`, computed from the recurrence for `OnDate`. No upper
        // bound: `materialize_series` generates a bounded series the same
        // windowed way as an indefinite one, so there's nothing a large
        // total would ever generate all at once. `Never` has no count at
        // all: an indefinite series just keeps recurring until something
        // pauses/ends it.
        let first_date = first_local.date_naive();
        let weekday = first_local.weekday();
        match &input.ends {
            CreateMatchSeriesEndInput::Never(_) => {}
            CreateMatchSeriesEndInput::AfterN(n) => {
                if n.count == 0 {
                    return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                        "a series must have at least 1 occurrence".to_string(),
                    )));
                }
            }
            CreateMatchSeriesEndInput::OnDate(d) => {
                let Ok(end_date) = chrono::NaiveDate::parse_from_str(&d.date, "%Y-%m-%d") else {
                    return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                        "ends.date must be YYYY-MM-DD".to_string(),
                    )));
                };
                let occurrence_count = agon_services_core::series::count_occurrences_through(
                    first_date,
                    &input.frequency,
                    weekday,
                    end_date,
                );
                if occurrence_count == 0 {
                    return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(
                        "a series must have at least 1 occurrence — ends.date falls before starts_at".to_string(),
                    )));
                }
            }
        }

        let now = now_iso();
        let series_id = new_id();

        let series_record = dao::records::SeriesRecord {
            id: series_id.clone(),
            created_by_user_id: uid.clone(),
            match_type: match_type_tag(&input.match_type).to_string(),
            name: input.name.clone(),
            description: input.description.clone(),
            location: input.location.as_ref().map(location_to_record),
            frequency: input.frequency.clone(),
            weekday: input.weekday,
            first_occurrence_starts_at: input
                .starts_at
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            timezone: input.timezone.clone(),
            ends: series_end_record_from_input(&input.ends),
            sides: input
                .sides
                .iter()
                .map(|s| dao::records::SeriesSideRecord {
                    client_id: s.client_id.clone(),
                    team_id: s.team_id.clone(),
                    name: s.name.clone(),
                    colour: s.colour.clone(),
                    max_players: s.max_players,
                })
                .collect(),
            // Friendly unless the organiser asked for ranked, matching
            // `create_match`'s own default. Carried on the series so every
            // occurrence `materialize_series` generates later inherits it —
            // the record is the only thing that outlives this request.
            ranked: input.ranked.unwrap_or(false),
            // No admins at creation — granted afterwards via `POST
            // /match-series/:series_id/users/:user_id/role`.
            authority: std::collections::HashMap::new(),
            // The first occurrence is created synchronously right below, so
            // it already counts as generated.
            status: "generating".to_string(),
            occurrences_generated: 1,
            created_at: now.clone(),
        };

        match dao.create_series(&series_record).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        // Claim the first occurrence's generation slot before creating its
        // match — same `Dao::claim_series_occurrence` mechanism
        // `materialize_series` uses for every later occurrence (see
        // `agon_services_core::dao::series_ops`'s doc comment), so `GET
        // /match-series/:id/occurrences` has one consistent item collection
        // to list across the whole series, not just the generated tail.
        let occurrence = dao::records::SeriesOccurrenceRecord {
            series_id: series_id.clone(),
            index: 0,
            starts_at: series_record.first_occurrence_starts_at.clone(),
            match_id: new_id(),
            created_at: now.clone(),
        };
        let occurrence = dao
            .claim_series_occurrence(&occurrence)
            .await
            .map_err(dao_internal)?;

        // The first occurrence is the template itself, created exactly like
        // any other match — but with no invited players: a series only
        // configures a team per side, roster join happens per-occurrence via
        // each side's own team (no invite-list support for a series yet),
        // so `team_join_enabled` has to be on or nobody can ever get in.
        let match_id = occurrence.match_id;
        let mut sides: std::collections::HashMap<String, dao::records::MatchSideRecord> =
            Default::default();
        for side in &input.sides {
            let side_id = new_id();
            sides.insert(
                side_id.clone(),
                dao::records::MatchSideRecord {
                    side_id,
                    team_id: Some(side.team_id.clone()),
                    name: side.name.clone(),
                    colour: side.colour.clone(),
                    max_players: side.max_players,
                    team_join_enabled: true,
                    open_join_enabled: false,
                    open_join: None,
                    max_open_spots: None,
                    open_joined_count: 0,
                    player_count: 0,
                    roster_preview: Vec::new(),
                },
            );
        }
        // The organiser never plays in a series template — there's no
        // `creator_side_client_id` concept for one — but every match gets
        // its creator `Owner` in `authority` regardless (see that field's
        // doc comment), so this never needs a roster row for them: never a
        // participant, so this never touches stats, ratings, headcounts or
        // the feed.
        let match_record = dao::records::MatchRecord {
            id: match_id.clone(),
            created_by_user_id: uid.clone(),
            name: input.name,
            description: input.description,
            match_type: match_type_tag(&input.match_type).to_string(),
            status: "scheduled".to_string(),
            starts_at: input
                .starts_at
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            allow_unassigned: true,
            total_player_count: 0,
            location: input.location.as_ref().map(location_to_record),
            series_id: Some(series_id.clone()),
            tournament_id: None,
            tournament_round: None,
            header_photos: Vec::new(),
            sides,
            confirmed_score: None,
            pending_score: None,
            like_count: 0,
            comment_count: 0,
            live_seq: 0,
            live_tip_seq: None,
            format: None,
            // Inherited from the series, like every other template value
            // here — read from the record rather than the input so this
            // occurrence and the ones `materialize_series` generates later
            // can't disagree about it.
            ranked: series_record.ranked,
            authority: std::collections::HashMap::from([(
                uid.clone(),
                dao::records::MatchPlayerRole::Owner,
            )]),
            side_authority: std::collections::HashMap::new(),
            open_join: None,
            open_joined_count: 0,
            created_at: now,
        };

        match dao.create_match(&match_record, &[]).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(CreateMatchSeriesResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        Ok(CreateMatchSeriesResponse::Series(Json(
            CreateMatchSeriesResult {
                series: match_series_from_record(&series_record),
                first_match_id: match_id,
            },
        )))
    }

    /// Fetch a recurring match series by id: its template fields plus
    /// generation progress (`status`/`occurrences_generated`). Read-only, no
    /// authority check — any authenticated caller may read any series, the
    /// same posture as `GET /teams/:team_id`.
    #[oai(path = "/match-series/:series_id", method = "get")]
    async fn get_match_series(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(series_id): Path<String>,
    ) -> Result<GetMatchSeriesResponse> {
        info!("Getting match series {series_id}");
        self.require_uid(dao, &jwt_data).await?;
        match dao.get_series(&series_id).await.map_err(dao_internal)? {
            Some(series) => Ok(GetMatchSeriesResponse::Series(Json(
                match_series_from_record(&series),
            ))),
            None => Ok(GetMatchSeriesResponse::NotFound(PlainText(
                "series not found".into(),
            ))),
        }
    }

    /// List a series' generated occurrences (including the first, created
    /// synchronously at series-creation time), ordered by `starts_at`,
    /// paginated. Occurrences are claimed via their own item collection
    /// (`Dao::claim_series_occurrence`/`list_series_occurrences`) rather
    /// than only being derivable by formula — see
    /// `agon_services_core::dao::series_ops`'s doc comment. Paginated because that
    /// collection has no ceiling: an indefinite (`Never`) series keeps
    /// generating claims for as long as it runs, and a bounded series' claims
    /// are never pruned either, so a long-lived series' occurrence count can
    /// grow arbitrarily large.
    #[oai(path = "/match-series/:series_id/occurrences", method = "get")]
    async fn list_match_series_occurrences(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(series_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListMatchSeriesOccurrencesResponse> {
        info!("Listing occurrences of match series {series_id}");
        self.require_uid(dao, &jwt_data).await?;
        if dao
            .get_series(&series_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListMatchSeriesOccurrencesResponse::NotFound(PlainText(
                "series not found".into(),
            )));
        }
        let page = match dao
            .list_series_occurrences(&series_id, cursor.as_deref(), page_limit(limit))
            .await
        {
            Ok(p) => p,
            Err(dao::DaoError::Malformed(_)) => {
                return Ok(ListMatchSeriesOccurrencesResponse::ValidationError(
                    PlainText("Invalid cursor".to_string()),
                ));
            }
            Err(e) => return Err(dao_internal(e)),
        };
        let match_ids: Vec<String> = page.items.iter().map(|o| o.match_id.clone()).collect();
        let metas = dao
            .batch_get_match_metas(&match_ids)
            .await
            .map_err(dao_internal)?;
        let tournaments = tournaments_for_matches(dao, metas.values()).await?;
        let items = page
            .items
            .iter()
            .map(|o| {
                let tournament = metas
                    .get(&o.match_id)
                    .and_then(|m| m.tournament_id.as_ref())
                    .and_then(|id| tournaments.get(id));
                match_series_occurrence_from_record(o, tournament)
            })
            .collect();
        Ok(ListMatchSeriesOccurrencesResponse::Occurrences(Json(
            MatchSeriesOccurrencePage {
                items,
                next_cursor: page.next_cursor,
            },
        )))
    }

    /// Pause, resume, or end a recurring series early. Creator-only (same
    /// authority as the series itself — there's no separate series
    /// organizer/admin concept yet).
    ///
    /// `Paused` stops the series from generating any further occurrences —
    /// `materialize_series` checks a series' status every cycle and skips
    /// generation while it reads `"paused"`, for both bounded and indefinite
    /// series. `Active` resumes a paused series.
    ///
    /// `Ended` stops the series permanently (no resuming from it) and
    /// cancels every already-generated occurrence that hasn't started yet —
    /// the occurrences' own matches are otherwise untouched, including ones
    /// already in progress or completed.
    #[oai(path = "/match-series/:series_id", method = "patch")]
    async fn update_match_series(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(series_id): Path<String>,
        input: Json<UpdateMatchSeriesInput>,
    ) -> Result<UpdateMatchSeriesResponse> {
        info!("Updating match series {series_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;

        let series = match dao.get_series(&series_id).await.map_err(dao_internal)? {
            Some(s) => s,
            None => {
                return Ok(UpdateMatchSeriesResponse::NotFound(PlainText(
                    "series not found".into(),
                )));
            }
        };
        if !caller_is_series_admin(&series, &uid) {
            return Ok(UpdateMatchSeriesResponse::Forbidden(PlainText(
                "only the series' owner or an admin can pause, resume, or end it".into(),
            )));
        }

        let current = series.status.as_str();
        let target = match_series_status_str(&input.0.status);
        if !agon_services_core::series::series_status_transition_allowed(current, target) {
            return Ok(UpdateMatchSeriesResponse::ValidationError(PlainText(
                format!("a series cannot move from `{current}` to `{target}`"),
            )));
        }

        dao.update_series_status(&series_id, current, target)
            .await
            .map_err(dao_internal)?;

        // Ending a series cancels its already-generated future occurrences —
        // matches that haven't started yet, and are still `scheduled`
        // (never touches one that's in progress, completed, or already
        // cancelled).
        if target == "ended" {
            let now = chrono::Utc::now();
            let mut cursor: Option<String> = None;
            loop {
                let page = dao
                    .list_series_occurrences(&series_id, cursor.as_deref(), MAX_PAGE_LIMIT)
                    .await
                    .map_err(dao_internal)?;

                for occurrence in page.items {
                    let starts_in_future =
                        chrono::DateTime::parse_from_rfc3339(&occurrence.starts_at)
                            .is_ok_and(|starts_at| starts_at.with_timezone(&chrono::Utc) > now);
                    if !starts_in_future {
                        continue;
                    }
                    let Some(agg) = dao
                        .get_match(&occurrence.match_id)
                        .await
                        .map_err(dao_internal)?
                    else {
                        continue;
                    };
                    if agg.match_.status != "scheduled" {
                        continue;
                    }
                    dao.update_match_meta(
                        &occurrence.match_id,
                        None,
                        None,
                        Some("cancelled"),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        &[],
                        &[],
                    )
                    .await
                    .map_err(dao_internal)?;
                }

                match page.next_cursor {
                    Some(next) => cursor = Some(next),
                    None => break,
                }
            }
        }

        let updated = dao
            .get_series(&series_id)
            .await
            .map_err(dao_internal)?
            .ok_or_else(|| Error::from_string("series not found", StatusCode::NOT_FOUND))?;
        Ok(UpdateMatchSeriesResponse::Series(Json(
            match_series_from_record(&updated),
        )))
    }

    /// Promote a user to series admin, or demote one back to an ordinary
    /// (non-admin) user.
    ///
    /// Series-admin only (see `caller_is_series_admin`). `user_id` need not
    /// be a player on any occurrence — a series admin doesn't have to play
    /// in the series, same as the series' own creator. Can't be used to set
    /// the `Owner` or `SideAdmin` roles: a series has exactly one permanent
    /// owner (`created_by_user_id`, no transfer) and no sides of its own.
    #[oai(path = "/match-series/:series_id/users/:user_id/role", method = "post")]
    async fn set_series_user_role(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(series_id): Path<String>,
        Path(user_id): Path<String>,
        input: Json<SetSeriesUserRoleInput>,
    ) -> Result<SetSeriesUserRoleResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        let role = input.0.role;

        let series = match dao.get_series(&series_id).await.map_err(dao_internal)? {
            Some(s) => s,
            None => {
                return Ok(SetSeriesUserRoleResponse::NotFound(PlainText(
                    "series not found".into(),
                )));
            }
        };
        if !caller_is_series_admin(&series, &uid) {
            return Ok(SetSeriesUserRoleResponse::Forbidden(PlainText(
                "only the series' owner or an admin can change a user's role".into(),
            )));
        }
        if role != MatchPlayerRole::Admin && role != MatchPlayerRole::Player {
            return Ok(SetSeriesUserRoleResponse::ValidationError(PlainText(
                "a series only supports the admin and player roles".into(),
            )));
        }
        if series.created_by_user_id == user_id {
            return Ok(SetSeriesUserRoleResponse::ValidationError(PlainText(
                "the series' creator is always its owner".into(),
            )));
        }

        let new_role = match role {
            MatchPlayerRole::Admin => Some(dao::records::MatchPlayerRole::Admin),
            _ => None,
        };
        dao.set_series_user_role(&series_id, &user_id, new_role)
            .await
            .map_err(dao_internal)?;
        Ok(SetSeriesUserRoleResponse::Ok)
    }

    /// Create a tournament. Entries are added afterwards (`POST
    /// /tournaments/:id/entries`, organiser-direct-add only in v1) and the
    /// match list is generated once the organiser calls `start`. v1 only
    /// supports `entry_audience: "teams"` — see `CreateTournamentInput`'s
    /// doc comment.
    #[oai(path = "/tournaments", method = "post")]
    async fn create_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateTournamentInput>,
    ) -> Result<CreateTournamentResponse> {
        info!("Creating tournament {}", input.name);
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        let format = match input.format {
            TournamentFormat::Knockout => dao::records::TournamentFormatRecord::Knockout,
            TournamentFormat::League => dao::records::TournamentFormatRecord::League,
            TournamentFormat::Rotating => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    "a rotating tournament is created by splitting a live match, not directly"
                        .into(),
                )));
            }
        };
        // A supplied match_format must be for this tournament's own sport —
        // same check as `CreateMatchInput.format`.
        if let Some(fmt) = &input.match_format {
            let tag = match_format_sport_tag(fmt);
            if tag != match_type_tag(&input.match_type) {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    format!(
                        "match_format is for `{tag}` but tournament is `{}`",
                        match_type_tag(&input.match_type)
                    ),
                )));
            }
        }
        let entry_audience = match input.entry_audience {
            TournamentEntryAudience::Teams => dao::records::TournamentEntryAudienceRecord::Teams,
            TournamentEntryAudience::Players => {
                dao::records::TournamentEntryAudienceRecord::Players
            }
        };
        // A teamless tournament's squads are fixed once, manually, before
        // `start` — the same shape as `MatchRecord::allow_unassigned`:
        // entrants join with no squad, the organiser assigns one via `POST
        // /tournaments/:id/entries/:entrant_id/squad`, and `start` requires
        // every accepted entry to have one. `Auto` (balance by rating/
        // games_played/wins) is designed but not built yet — refused up
        // front rather than accepted and stuck forever in `"open"`.
        let team_formation = match (entry_audience, input.team_formation.as_deref()) {
            (dao::records::TournamentEntryAudienceRecord::Teams, None) => None,
            (dao::records::TournamentEntryAudienceRecord::Teams, Some(_)) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    "team_formation only applies when entry_audience is `players`".into(),
                )));
            }
            (dao::records::TournamentEntryAudienceRecord::Players, Some("manual")) => {
                Some(dao::records::TournamentTeamFormationRecord::Manual)
            }
            (dao::records::TournamentEntryAudienceRecord::Players, _) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    "a teamless tournament needs team_formation: \"manual\" — \"auto\" isn't supported yet"
                        .into(),
                )));
            }
        };
        if team_formation.is_some() && input.team_formation_auto_by.is_some() {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "team_formation_auto_by only applies to team_formation: \"auto\", which isn't supported yet"
                    .into(),
            )));
        }
        if entry_audience == dao::records::TournamentEntryAudienceRecord::Teams
            && input.squad_size.is_some()
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "squad_size only applies when entry_audience is `players`".into(),
            )));
        }
        // A squad has no single seed of its own (its members might each
        // have one, but that doesn't resolve to a squad order) — manual
        // seeding only makes sense for `Teams`.
        if entry_audience == dao::records::TournamentEntryAudienceRecord::Players
            && input.seeding == TournamentSeeding::Manual
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "a teamless tournament only supports seeding: \"random\" — squads have no single seed"
                    .into(),
            )));
        }
        if let Some(frequency) = &input.frequency
            && !matches!(
                frequency.as_str(),
                "weekly" | "fortnightly" | "monthly" | "yearly"
            )
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "frequency `{frequency}` must be one of weekly, fortnightly, monthly, yearly"
                ),
            )));
        }
        if let Some(weekday) = input.weekday
            && weekday > 6
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "weekday must be 0..=6 (0 = Sunday .. 6 = Saturday)".to_string(),
            )));
        }
        let Ok(timezone) = input.timezone.parse::<chrono_tz::Tz>() else {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "timezone `{}` is not a recognised IANA timezone name",
                    input.timezone
                ),
            )));
        };
        use chrono::Datelike;
        let first_local = input.first_round_starts_at.with_timezone(&timezone);
        let starts_at_weekday = first_local.weekday().num_days_from_sunday() as u8;
        if let Some(weekday) = input.weekday
            && starts_at_weekday != weekday
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "first_round_starts_at falls on weekday {starts_at_weekday}, not the configured weekday {weekday}"
                ),
            )));
        }
        if input.first_round_starts_at <= chrono::Utc::now() - MAX_SCHEDULED_START_IN_PAST {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                format!(
                    "first_round_starts_at can't be more than {} hours in the past",
                    MAX_SCHEDULED_START_IN_PAST.num_hours()
                ),
            )));
        }
        if input.min_teams < 2 {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "min_teams must be at least 2".to_string(),
            )));
        }
        if let Some(max) = input.max_teams
            && max < input.min_teams
        {
            return Ok(CreateTournamentResponse::ValidationError(PlainText(
                "max_teams can't be less than min_teams".to_string(),
            )));
        }
        // `generation` only applies to League — Knockout always
        // auto-generates its bracket, so there's nothing for it to choose
        // (James, 2026-11-09: "for knockout we can keep it as is").
        let generation = match (format, &input.generation) {
            (dao::records::TournamentFormatRecord::Rotating, _) => unreachable!(
                "a rotating tournament is rejected above, before generation is resolved"
            ),
            (dao::records::TournamentFormatRecord::Knockout, None) => {
                dao::records::TournamentGenerationRecord::RoundRobin { times: 1 }
            }
            (dao::records::TournamentFormatRecord::Knockout, Some(_)) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(
                    "generation only applies to a league tournament — a knockout tournament always generates its bracket automatically"
                        .into(),
                )));
            }
            (dao::records::TournamentFormatRecord::League, None) => {
                dao::records::TournamentGenerationRecord::RoundRobin { times: 1 }
            }
            (
                dao::records::TournamentFormatRecord::League,
                Some(TournamentGenerationInput::Manual(_)),
            ) => dao::records::TournamentGenerationRecord::Manual,
            (
                dao::records::TournamentFormatRecord::League,
                Some(TournamentGenerationInput::RoundRobin(r)),
            ) => {
                if r.times < 1 {
                    return Ok(CreateTournamentResponse::ValidationError(PlainText(
                        "generation.times must be at least 1".into(),
                    )));
                }
                dao::records::TournamentGenerationRecord::RoundRobin { times: r.times }
            }
        };
        let now = now_iso();
        let tournament_id = new_id();
        let tournament = dao::records::TournamentRecord {
            id: tournament_id,
            created_by_user_id: uid.clone(),
            name: input.name,
            description: input.description,
            match_type: match_type_tag(&input.match_type).to_string(),
            format,
            match_format: input.match_format.as_ref().map(match_format_to_record),
            status: "open".to_string(),
            entry_audience,
            team_formation,
            squad_size: input.squad_size,
            min_teams: input.min_teams,
            max_teams: input.max_teams,
            location: input.location.as_ref().map(location_to_record),
            frequency: input.frequency.unwrap_or_else(|| "weekly".to_string()),
            weekday: input.weekday.unwrap_or(starts_at_weekday),
            first_round_starts_at: input
                .first_round_starts_at
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            timezone: input.timezone,
            points_win: input.points_win.unwrap_or(3),
            points_draw: input.points_draw.unwrap_or(0),
            points_loss: input.points_loss.unwrap_or(0),
            seeding: match input.seeding {
                TournamentSeeding::Random => dao::records::TournamentSeedingRecord::Random,
                TournamentSeeding::Manual => dao::records::TournamentSeedingRecord::Manual,
            },
            generation,
            entry_count: 0,
            authority: std::collections::HashMap::from([(
                uid,
                dao::records::MatchPlayerRole::Owner,
            )]),
            squad_labels: std::collections::HashMap::new(),
            created_at: now,
        };

        match dao.create_tournament(&tournament).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(CreateTournamentResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        Ok(CreateTournamentResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// Fetch a tournament by id. Read-only, no authority check — same
    /// posture as `GET /match-series/:id`.
    #[oai(path = "/tournaments/:tournament_id", method = "get")]
    async fn get_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<GetTournamentResponse> {
        info!("Getting tournament {tournament_id}");
        self.require_uid(dao, &jwt_data).await?;
        match dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        {
            Some(t) => Ok(GetTournamentResponse::Tournament(Json(
                tournament_from_record(&t),
            ))),
            None => Ok(GetTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            ))),
        }
    }

    /// List a tournament's entries, paginated. Read-only, no authority check.
    #[oai(path = "/tournaments/:tournament_id/entries", method = "get")]
    async fn list_tournament_entries(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTournamentEntriesResponse> {
        info!("Listing entries of tournament {tournament_id}");
        self.require_uid(dao, &jwt_data).await?;
        if dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListTournamentEntriesResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        }
        let page = dao
            .list_tournament_entries(&tournament_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        Ok(ListTournamentEntriesResponse::Entries(Json(
            TournamentEntryPage {
                items: page
                    .items
                    .iter()
                    .map(tournament_entry_from_record)
                    .collect(),
                next_cursor: page.next_cursor,
            },
        )))
    }

    /// The organiser directly adds an entrant (v1 has no request/approve
    /// flow — see `AddTournamentEntryInput`'s doc comment). Only while the
    /// tournament is still `"open"`.
    #[oai(path = "/tournaments/:tournament_id/entries", method = "post")]
    async fn add_tournament_entry(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        input: Json<AddTournamentEntryInput>,
    ) -> Result<AddTournamentEntryResponse> {
        info!(
            "Adding entry {} to tournament {tournament_id}",
            input.entrant_id
        );
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AddTournamentEntryResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(AddTournamentEntryResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can add entries".into(),
            )));
        }
        if tournament.status != "open" {
            return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        if tournament.seeding == dao::records::TournamentSeedingRecord::Manual
            && input.seed.is_none()
        {
            return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                "this tournament uses manual seeding — seed is required".into(),
            )));
        }
        if let Some(max) = tournament.max_teams
            && tournament.entry_count >= max as u64
        {
            return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                format!("tournament is already full ({max} entries)"),
            )));
        }
        if tournament.entry_audience == dao::records::TournamentEntryAudienceRecord::Teams {
            match dao
                .get_team_meta(&input.entrant_id)
                .await
                .map_err(dao_internal)?
            {
                None => {
                    return Ok(AddTournamentEntryResponse::NotFound(PlainText(
                        "team not found".into(),
                    )));
                }
                // A squad's team only plays in the tournament that made it.
                Some(team) if team.is_tournament_team() => {
                    return Ok(AddTournamentEntryResponse::ValidationError(PlainText(
                        "a tournament squad's team can't enter another tournament".into(),
                    )));
                }
                Some(_) => {}
            }
        }

        let entry = dao::records::TournamentEntryRecord {
            tournament_id: tournament_id.clone(),
            entrant_id: input.entrant_id,
            status: "accepted".to_string(),
            seed: input.seed,
            // Unassigned until the organiser calls the squad endpoint below
            // — only meaningful on a teamless tournament.
            squad: None,
            added_by_user_id: uid,
            created_at: now_iso(),
        };
        match dao.create_tournament_entry(&entry).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(AddTournamentEntryResponse::Conflict(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        Ok(AddTournamentEntryResponse::Entry(Json(
            tournament_entry_from_record(&entry),
        )))
    }

    /// Assign (or reassign) which fixed squad a teamless entrant plays in —
    /// same shape as assigning an unassigned player to a side in an
    /// ordinary match. Organiser-only, and only while the tournament is
    /// still `"open"`; `start` requires every accepted entry to have one.
    #[oai(
        path = "/tournaments/:tournament_id/entries/:entrant_id/squad",
        method = "post"
    )]
    async fn assign_tournament_entry_squad(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(entrant_id): Path<String>,
        input: Json<AssignTournamentEntrySquadInput>,
    ) -> Result<AssignTournamentEntrySquadResponse> {
        info!(
            "Assigning entry {entrant_id} in tournament {tournament_id} to squad {}",
            input.squad
        );
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AssignTournamentEntrySquadResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(AssignTournamentEntrySquadResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can assign squads".into(),
            )));
        }
        if tournament.entry_audience != dao::records::TournamentEntryAudienceRecord::Players {
            return Ok(AssignTournamentEntrySquadResponse::ValidationError(
                PlainText("squads only apply to a teamless tournament".into()),
            ));
        }
        if tournament.status != "open" {
            return Ok(AssignTournamentEntrySquadResponse::ValidationError(
                PlainText(format!("tournament is `{}`, not `open`", tournament.status)),
            ));
        }
        let Some(mut entry) = dao
            .get_tournament_entry(&tournament_id, &entrant_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(AssignTournamentEntrySquadResponse::NotFound(PlainText(
                "entry not found".into(),
            )));
        };
        dao.set_tournament_entry_squad(&tournament_id, &entrant_id, input.squad)
            .await
            .map_err(dao_internal)?;
        entry.squad = Some(input.squad);
        Ok(AssignTournamentEntrySquadResponse::Entry(Json(
            tournament_entry_from_record(&entry),
        )))
    }

    /// Set (or replace) a squad's name/colour, same idea as naming/colouring
    /// an ad-hoc match side — purely organisational, no existence check on
    /// the squad itself (a squad is just an index an entry's `squad` field
    /// points at). While the tournament is `"open"` it only sets the label,
    /// which `start` requires for every squad and copies onto the squad's
    /// tournament team. While it's `"in_progress"` it also renames that team,
    /// so every match shows the new name and colour.
    #[oai(path = "/tournaments/:tournament_id/squads/:squad", method = "put")]
    async fn set_tournament_squad_label(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(squad): Path<u32>,
        input: Json<SetSquadLabelInput>,
    ) -> Result<SetSquadLabelResponse> {
        info!("Setting squad {squad} label in tournament {tournament_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(mut tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(SetSquadLabelResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(SetSquadLabelResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can name squads".into(),
            )));
        }
        if tournament.entry_audience != dao::records::TournamentEntryAudienceRecord::Players {
            return Ok(SetSquadLabelResponse::ValidationError(PlainText(
                "squads only apply to a teamless tournament".into(),
            )));
        }
        if tournament.status != "open" && tournament.status != "in_progress" {
            return Ok(SetSquadLabelResponse::ValidationError(PlainText(format!(
                "tournament is `{}`; squads can only be renamed while it's open or in progress",
                tournament.status
            ))));
        }
        let label = dao::records::SquadLabelRecord {
            name: input.name.clone(),
            colour: input.colour.clone(),
        };
        // Once started, each squad is a tournament team and its matches show
        // the team's name and colour, so renaming the team renames the squad
        // everywhere. The label is kept in step for the entries page.
        if tournament.status == "in_progress" {
            match dao
                .set_tournament_team_label(
                    &dao::records::squad_team_id(&tournament_id, squad),
                    &label.name,
                    &label.colour,
                )
                .await
            {
                Ok(()) => {}
                Err(dao::DaoError::NotFound(_)) => {
                    return Ok(SetSquadLabelResponse::ValidationError(PlainText(format!(
                        "squad {} isn't playing in this tournament",
                        squad + 1
                    ))));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        }
        dao.set_tournament_squad_label(&tournament_id, squad, &label)
            .await
            .map_err(dao_internal)?;
        tournament.squad_labels.insert(squad.to_string(), label);
        Ok(SetSquadLabelResponse::Tournament(Json(
            mapping::tournament_from_record(&tournament),
        )))
    }

    /// Withdraw an entry (organiser-only in v1). Only while the tournament
    /// is still `"open"` — once `start` has generated matches, an entrant's
    /// place in the bracket/fixture list can't be pulled back out.
    #[oai(
        path = "/tournaments/:tournament_id/entries/:entrant_id",
        method = "delete"
    )]
    async fn withdraw_tournament_entry(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        Path(entrant_id): Path<String>,
    ) -> Result<WithdrawTournamentEntryResponse> {
        info!("Withdrawing entry {entrant_id} from tournament {tournament_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(WithdrawTournamentEntryResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(WithdrawTournamentEntryResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can withdraw entries".into(),
            )));
        }
        if tournament.status != "open" {
            return Ok(WithdrawTournamentEntryResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        if dao
            .get_tournament_entry(&tournament_id, &entrant_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(WithdrawTournamentEntryResponse::NotFound(PlainText(
                "entry not found".into(),
            )));
        }
        dao.delete_tournament_entry(&tournament_id, &entrant_id)
            .await
            .map_err(dao_internal)?;
        Ok(WithdrawTournamentEntryResponse::Ok)
    }

    /// Generate every match upfront from the accepted entry list (knockout
    /// bracket or league fixture list — see `agon_services_core::tournament`) and
    /// flip the tournament to `"in_progress"`. Synchronous: real tournament
    /// sizes are small (tens of matches at most), so this doesn't need the
    /// rolling-window async machinery `agon_worker`'s `materialize_series`
    /// uses for an open-ended series.
    #[oai(path = "/tournaments/:tournament_id/start", method = "post")]
    async fn start_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<StartTournamentResponse> {
        info!("Starting tournament {tournament_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(StartTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(StartTournamentResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can start it".into(),
            )));
        }
        if tournament.status != "open" {
            return Ok(StartTournamentResponse::ValidationError(PlainText(
                format!("tournament is `{}`, not `open`", tournament.status),
            )));
        }
        let mut entries: Vec<dao::records::TournamentEntryRecord> = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = dao
                .list_tournament_entries(&tournament_id, cursor.as_deref(), 50)
                .await
                .map_err(dao_internal)?;
            entries.extend(page.items.into_iter().filter(|e| e.status == "accepted"));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }

        // Filled only for a teamless tournament: each squad's team (see
        // `squad_team_id`), keyed by team id, with its member user ids. The
        // teams are created below, once every squad has validated.
        let mut squad_teams: Vec<(dao::records::TeamRecord, Vec<String>)> = Vec::new();

        let ordered: Vec<String> = match tournament.entry_audience {
            dao::records::TournamentEntryAudienceRecord::Teams => {
                if (entries.len() as u32) < tournament.min_teams {
                    return Ok(StartTournamentResponse::ValidationError(PlainText(
                        format!(
                            "need at least {} accepted entries to start (have {})",
                            tournament.min_teams,
                            entries.len()
                        ),
                    )));
                }
                if tournament.seeding == dao::records::TournamentSeedingRecord::Manual {
                    if entries.iter().any(|e| e.seed.is_none()) {
                        return Ok(StartTournamentResponse::ValidationError(PlainText(
                            "manual seeding requires every accepted entry to have a seed".into(),
                        )));
                    }
                    let mut sorted = entries;
                    sorted.sort_by_key(|e| e.seed.unwrap());
                    sorted.into_iter().map(|e| e.entrant_id).collect()
                } else {
                    let ids: Vec<String> = entries.into_iter().map(|e| e.entrant_id).collect();
                    agon_services_core::tournament::random_seed_order(&ids)
                }
            }
            // A teamless tournament's squads are fixed once, manually (see
            // `AssignTournamentEntrySquadInput`), then run through the same
            // generation as a team-entry tournament, knockout or league
            // alike. A squad's roster carries forward through the bracket
            // via `agon_worker::handlers::tournament`'s
            // `fill_tournament_bracket_squad_side` path (there's no real
            // team to auto-join from, so it copies the actual players
            // across explicitly).
            dao::records::TournamentEntryAudienceRecord::Players => {
                if entries.iter().any(|e| e.squad.is_none()) {
                    return Ok(StartTournamentResponse::ValidationError(PlainText(
                        "every accepted entry needs a squad assignment before starting".into(),
                    )));
                }
                let mut by_squad: std::collections::BTreeMap<u32, Vec<String>> = Default::default();
                for e in entries {
                    by_squad
                        .entry(e.squad.unwrap())
                        .or_default()
                        .push(e.entrant_id);
                }
                if (by_squad.len() as u32) < tournament.min_teams {
                    return Ok(StartTournamentResponse::ValidationError(PlainText(
                        format!(
                            "need at least {} squads to start (have {})",
                            tournament.min_teams,
                            by_squad.len()
                        ),
                    )));
                }
                let now = now_iso();
                for (squad_num, members) in by_squad {
                    let Some(label) = tournament.squad_label(squad_num) else {
                        return Ok(StartTournamentResponse::ValidationError(PlainText(
                            format!(
                                "squad {} has no name/colour yet — set it on the entries page",
                                squad_num + 1
                            ),
                        )));
                    };
                    let team = dao::records::TeamRecord {
                        id: dao::records::squad_team_id(&tournament_id, squad_num),
                        name: label.name.clone(),
                        logo_url: None,
                        invite_token: None,
                        follower_count: 0,
                        created_at: now.clone(),
                        colour: Some(label.colour.clone()),
                        tournament_id: Some(tournament_id.clone()),
                    };
                    squad_teams.push((team, members));
                }
                // `seeding` is forced to `"random"` for a teamless
                // tournament at creation — a squad has no single seed.
                let ids: Vec<String> = squad_teams.iter().map(|(t, _)| t.id.clone()).collect();
                agon_services_core::tournament::random_seed_order(&ids)
            }
        };

        // Each squad becomes a tournament team (hidden outside the
        // tournament; see `Dao::create_tournament_team`). The ids are
        // deterministic, so a start retried after a partial failure finds the
        // teams already there and reuses them.
        for (team, members) in &squad_teams {
            let now = now_iso();
            let records: Vec<dao::records::TeamMemberRecord> = members
                .iter()
                .map(|user_id| dao::records::TeamMemberRecord {
                    team_id: team.id.clone(),
                    membership_id: new_id(),
                    user_id: Some(user_id.clone()),
                    display_name: None,
                    role: "member".into(),
                    invitation: None,
                    created_at: now.clone(),
                })
                .collect();
            let created = dao
                .create_tournament_team(team, &records)
                .await
                .map_err(dao_internal)?;
            if !created {
                info!("squad team {} already exists; reusing it", team.id);
            }
        }
        let squad_members: HashMap<String, Vec<String>> = squad_teams
            .into_iter()
            .map(|(team, members)| (team.id, members))
            .collect();

        let first_round_starts_at = mapping::parse_ts(&tournament.first_round_starts_at);

        // Every generated match starts at the same time for now — picking a
        // real per-round/per-matchday cadence (recurring weekly slots, or
        // auto-filling a day's available window) is still being designed
        // (2026-11-09, "how do you create a tournament" thread); until then
        // the organiser nudges each match's actual time on the existing
        // edit-match page as the tournament is played.
        let round_starts_at = |_round: u32| -> String {
            first_round_starts_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };

        let team_side = |team_id: &str| -> dao::records::MatchSideRecord {
            dao::records::MatchSideRecord {
                side_id: new_id(),
                team_id: Some(team_id.to_string()),
                name: None,
                colour: None,
                max_players: None,
                team_join_enabled: true,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                player_count: 0,
                roster_preview: Vec::new(),
            }
        };
        let tbd_side = || -> dao::records::MatchSideRecord {
            dao::records::MatchSideRecord {
                side_id: new_id(),
                team_id: None,
                name: Some("TBD".to_string()),
                colour: None,
                max_players: None,
                team_join_enabled: false,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                player_count: 0,
                roster_preview: Vec::new(),
            }
        };
        // A match's two sides, plus the roster players to seed it with —
        // shared by both knockout and league generation below. For `Teams`,
        // a side joins via its own real team (no player records needed up
        // front — same as every other team-linked side). For a teamless
        // tournament's fixed squad, there's no real team to auto-join from,
        // so its members are added directly, same shape as an organiser
        // adding a player to an ordinary match (`invitation: None` —
        // already in, no accept step).
        let make_entrant_side = |entrant_id: &str| -> (
            dao::records::MatchSideRecord,
            Vec<dao::records::MatchPlayerRecord>,
        ) {
            match tournament.entry_audience {
                dao::records::TournamentEntryAudienceRecord::Teams => {
                    (team_side(entrant_id), Vec::new())
                }
                dao::records::TournamentEntryAudienceRecord::Players => {
                    // The squad's tournament team. Its name and colour come
                    // from the team at read time, so renaming the squad
                    // later updates every match. Team join stays off: the
                    // roster is the squad's members, added below.
                    let side = dao::records::MatchSideRecord {
                        side_id: new_id(),
                        team_id: Some(entrant_id.to_string()),
                        name: None,
                        colour: None,
                        max_players: None,
                        team_join_enabled: false,
                        open_join_enabled: false,
                        open_join: None,
                        max_open_spots: None,
                        open_joined_count: 0,
                        player_count: 0,
                        roster_preview: Vec::new(),
                    };
                    let players = squad_members
                        .get(entrant_id)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|user_id| dao::records::MatchPlayerRecord {
                            player_id: new_id(),
                            user_id: Some(user_id),
                            display_name: None,
                            side_id: Some(side.side_id.clone()),
                            is_member_of_team: None,
                            invitation: None,
                            joined_via: None,
                        })
                        .collect();
                    (side, players)
                }
            }
        };

        let build_match =
            |match_id: String,
             round: u32,
             slot: u32,
             sides: std::collections::HashMap<String, dao::records::MatchSideRecord>|
             -> dao::records::MatchRecord {
                dao::records::MatchRecord {
                    id: match_id,
                    created_by_user_id: uid.clone(),
                    name: tournament.name.clone(),
                    description: tournament.description.clone(),
                    match_type: tournament.match_type.clone(),
                    status: "scheduled".to_string(),
                    starts_at: round_starts_at(round),
                    allow_unassigned: true,
                    total_player_count: 0,
                    location: tournament.location.clone(),
                    series_id: None,
                    tournament_id: Some(tournament_id.clone()),
                    tournament_round: Some(dao::records::TournamentRoundInfo { round, slot }),
                    header_photos: Vec::new(),
                    sides,
                    confirmed_score: None,
                    pending_score: None,
                    like_count: 0,
                    comment_count: 0,
                    live_seq: 0,
                    live_tip_seq: None,
                    format: tournament.match_format.clone(),
                    ranked: false,
                    authority: tournament.authority.clone(),
                    side_authority: std::collections::HashMap::new(),
                    open_join: None,
                    open_joined_count: 0,
                    created_at: now_iso(),
                }
            };

        let knockout_side_record = |side: &agon_services_core::tournament::KnockoutSide| match side
        {
            agon_services_core::tournament::KnockoutSide::Entrant(entrant_id) => {
                make_entrant_side(entrant_id)
            }
            agon_services_core::tournament::KnockoutSide::Tbd(_) => (tbd_side(), Vec::new()),
        };

        match tournament.format {
            dao::records::TournamentFormatRecord::Knockout => {
                let plan = agon_services_core::tournament::plan_knockout_bracket(&ordered);
                let minted: HashMap<String, String> = plan
                    .matches
                    .iter()
                    .map(|m| (m.id.clone(), new_id()))
                    .collect();
                let resolved =
                    agon_services_core::tournament::knockout_placeholder_to_real_id(&plan, &minted);

                let mut side_ids_by_match: HashMap<String, (String, String)> = HashMap::new();
                for m in &resolved.matches {
                    let (side_a, players_a) = knockout_side_record(&m.side_a);
                    let (side_b, players_b) = knockout_side_record(&m.side_b);
                    side_ids_by_match.insert(
                        m.id.clone(),
                        (side_a.side_id.clone(), side_b.side_id.clone()),
                    );
                    let mut sides = std::collections::HashMap::new();
                    sides.insert(side_a.side_id.clone(), side_a);
                    sides.insert(side_b.side_id.clone(), side_b);
                    let mut players = players_a;
                    players.extend(players_b);
                    let match_record = build_match(m.id.clone(), m.round, m.slot, sides);
                    match dao.create_match(&match_record, &players).await {
                        Ok(()) => {}
                        Err(dao::DaoError::Conflict(msg)) => {
                            return Ok(StartTournamentResponse::ValidationError(PlainText(msg)));
                        }
                        Err(e) => return Err(dao_internal(e)),
                    }
                }
                for (from, into, side_char) in &resolved.edges {
                    let (side_id_a, side_id_b) = side_ids_by_match
                        .get(into)
                        .expect("every edge target was just created above");
                    let target_side_id = if *side_char == 'A' {
                        side_id_a.clone()
                    } else {
                        side_id_b.clone()
                    };
                    dao.create_tournament_bracket_edge(
                        &dao::records::TournamentBracketEdgeRecord {
                            tournament_id: tournament_id.clone(),
                            match_id: from.clone(),
                            winner_feeds_into_match_id: Some(into.clone()),
                            winner_feeds_into_side: Some(target_side_id),
                        },
                    )
                    .await
                    .map_err(dao_internal)?;
                }
            }
            // Created already `in_progress` by splitting a match, so the
            // `open` check above has turned it away before it gets here.
            dao::records::TournamentFormatRecord::Rotating => {}
            dao::records::TournamentFormatRecord::League => {
                // `Manual` creates nothing here, or ever afterwards — every
                // match is added by hand via `POST /matches` with
                // `tournament_id` set (see `create_match`'s tournament-match
                // handling). `RoundRobin { times }` generates the ordinary
                // round-robin fixture list, repeated `times` times with each
                // repeat's rounds offset so they don't collide with the
                // previous pass's.
                let times = match tournament.generation {
                    dao::records::TournamentGenerationRecord::Manual => 0,
                    dao::records::TournamentGenerationRecord::RoundRobin { times } => times,
                };
                let fixtures = agon_services_core::tournament::round_robin_fixtures(ordered.len());
                for rep in 0..times {
                    for (round_offset, matchday) in fixtures.iter().enumerate() {
                        let round = rep * fixtures.len() as u32 + round_offset as u32;
                        for (slot, (a_idx, b_idx)) in matchday.iter().enumerate() {
                            let (side_a, players_a) = make_entrant_side(&ordered[*a_idx]);
                            let (side_b, players_b) = make_entrant_side(&ordered[*b_idx]);
                            let mut sides = std::collections::HashMap::new();
                            sides.insert(side_a.side_id.clone(), side_a);
                            sides.insert(side_b.side_id.clone(), side_b);
                            let mut players = players_a;
                            players.extend(players_b);
                            let match_record = build_match(new_id(), round, slot as u32, sides);
                            match dao.create_match(&match_record, &players).await {
                                Ok(()) => {}
                                Err(dao::DaoError::Conflict(msg)) => {
                                    return Ok(StartTournamentResponse::ValidationError(
                                        PlainText(msg),
                                    ));
                                }
                                Err(e) => return Err(dao_internal(e)),
                            }
                        }
                    }
                }
            }
        }

        dao.set_tournament_status(&tournament_id, "open", "in_progress")
            .await
            .map_err(dao_internal)?;
        let tournament = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .unwrap_or(tournament);
        Ok(StartTournamentResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// League standings, computed on read from the tournament's generated
    /// matches (via their GSI1 `TMATCHES#<id>` projection — see
    /// `Dao::list_tournament_matches`) rather than denormalized: a
    /// tournament has at most a few dozen matches, so summing on every read
    /// is cheap and can never drift from the matches themselves. Every
    /// confirmed match counts, win/draw/loss read straight off
    /// `MatchRecord::confirmed_score::winner_side_id` (no side is
    /// unaccounted for, since every tournament side is team-linked).
    #[oai(path = "/tournaments/:tournament_id/standings", method = "get")]
    async fn get_tournament_standings(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<GetTournamentStandingsResponse> {
        info!("Getting standings for tournament {tournament_id}");
        self.require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(GetTournamentStandingsResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if tournament.format == dao::records::TournamentFormatRecord::Knockout {
            return Ok(GetTournamentStandingsResponse::ValidationError(PlainText(
                "standings only apply to a league or rotating tournament".into(),
            )));
        }
        let rotating = tournament.format == dao::records::TournamentFormatRecord::Rotating;

        let mut rows: HashMap<String, TournamentStandingsRow> = HashMap::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = dao
                .list_tournament_matches(&tournament_id, cursor.as_deref(), 50)
                .await
                .map_err(dao_internal)?;
            for m in &page.items {
                let Some(confirmed) = &m.confirmed_score else {
                    continue;
                };
                // A league standing is per team. A rotating tournament has
                // no teams, so each row is a player (`entrant_id` is their
                // user id) credited with their side's result in every round
                // they played.
                let team_ids: Vec<(String, String)> = if rotating {
                    dao.get_match(&m.id)
                        .await
                        .map_err(dao_internal)?
                        .map(|agg| {
                            agg.players
                                .iter()
                                .filter(|p| p.invitation.is_none())
                                .filter_map(|p| Some((p.side_id.clone()?, p.user_id.clone()?)))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    m.sides
                        .values()
                        .filter_map(|s| s.team_id.as_ref().map(|t| (s.side_id.clone(), t.clone())))
                        .collect()
                };
                for (_, team_id) in &team_ids {
                    rows.entry(team_id.clone())
                        .or_insert(TournamentStandingsRow {
                            entrant_id: team_id.clone(),
                            played: 0,
                            won: 0,
                            drawn: 0,
                            lost: 0,
                            points: 0,
                        });
                }
                match &confirmed.winner_side_id {
                    Some(winner_side_id) => {
                        for (side_id, team_id) in &team_ids {
                            let row = rows.get_mut(team_id).unwrap();
                            row.played += 1;
                            if side_id == winner_side_id {
                                row.won += 1;
                                row.points += tournament.points_win;
                            } else {
                                row.lost += 1;
                                row.points += tournament.points_loss;
                            }
                        }
                    }
                    None => {
                        for (_, team_id) in &team_ids {
                            let row = rows.get_mut(team_id).unwrap();
                            row.played += 1;
                            row.drawn += 1;
                            row.points += tournament.points_draw;
                        }
                    }
                }
            }
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }

        let mut rows: Vec<TournamentStandingsRow> = rows.into_values().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.points));
        Ok(GetTournamentStandingsResponse::Standings(Json(
            TournamentStandings { rows },
        )))
    }

    /// List a tournament's generated matches (knockout bracket or league
    /// fixtures), via their GSI1 `TMATCHES#<id>` projection — same source
    /// `get_tournament_standings` sums over, just returned per-match instead
    /// of aggregated. Each match's full detail (roster, live scoring, …) is
    /// still at `GET /matches/{id}`; this is only what a bracket/fixtures
    /// list view needs. Read-only, no authority check.
    #[oai(path = "/tournaments/:tournament_id/matches", method = "get")]
    async fn list_tournament_matches(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTournamentMatchesResponse> {
        info!("Listing matches of tournament {tournament_id}");
        self.require_uid(dao, &jwt_data).await?;
        if dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListTournamentMatchesResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        }
        let page = dao
            .list_tournament_matches(&tournament_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        // Sides refer to teams (and squads to their tournament teams) by id,
        // so fill in names, logos and colours the same way match views do.
        let team_ids: Vec<String> = page
            .items
            .iter()
            .flat_map(|m| m.sides.values().filter_map(|s| s.team_id.clone()))
            .collect();
        let team_metas = self.batch_team_metas(dao, &team_ids).await?;
        let items = page
            .items
            .iter()
            .map(|m| {
                let mut summary = tournament_match_summary_from_record(m);
                for side in &mut summary.sides {
                    Self::hydrate_side_team(side, &team_metas);
                }
                summary
            })
            .collect();
        Ok(ListTournamentMatchesResponse::Matches(Json(
            TournamentMatchPage {
                items,
                next_cursor: page.next_cursor,
            },
        )))
    }

    /// Cancel a tournament (organiser-only). Doesn't touch any already-generated
    /// matches — same posture as cancelling a series' remaining occurrences
    /// without retracting the ones already created.
    #[oai(path = "/tournaments/:tournament_id/cancel", method = "post")]
    async fn cancel_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(tournament_id): Path<String>,
    ) -> Result<CancelTournamentResponse> {
        info!("Cancelling tournament {tournament_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(tournament) = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(CancelTournamentResponse::NotFound(PlainText(
                "tournament not found".into(),
            )));
        };
        if !caller_is_tournament_admin(&tournament, &uid) {
            return Ok(CancelTournamentResponse::Forbidden(PlainText(
                "only the tournament's owner or an admin can cancel it".into(),
            )));
        }
        if !matches!(tournament.status.as_str(), "open" | "in_progress") {
            return Ok(CancelTournamentResponse::ValidationError(PlainText(
                format!("tournament is already `{}`", tournament.status),
            )));
        }
        dao.set_tournament_status(&tournament_id, &tournament.status, "cancelled")
            .await
            .map_err(dao_internal)?;
        let tournament = dao
            .get_tournament(&tournament_id)
            .await
            .map_err(dao_internal)?
            .unwrap_or(tournament);
        Ok(CancelTournamentResponse::Tournament(Json(
            tournament_from_record(&tournament),
        )))
    }

    /// Get a match's current score.
    ///
    /// Both sports' persisted records are kept incrementally correct by
    /// every live-scoring append (see `apply_live_events_incrementally`), so
    /// this trusts the persisted record directly, with a full refold only as
    /// a recovery path for a missing record. Manual entry (no live log at
    /// all) always reads the persisted record too — there's nothing else
    /// for it to be caught up with. Not status-gated: this serves the same
    /// `Score` whether the match is still being scored or long finished.
    #[oai(path = "/matches/:match_id/score", method = "get")]
    async fn get_match_score(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<GetMatchScoreResponse> {
        // This handler never needed require_uid's uid resolution (no
        // per-caller permission check — see the doc comment above), so it's
        // the one live-scoring endpoint that checks scope directly rather
        // than through require_uid_scoped.
        check_scope(&jwt_data, Some(SCOPE_LIVE_SCORING))?;
        info!("Getting score for match {match_id}");

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(GetMatchScoreResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };
        let sport = agg.match_.match_type.as_str();

        let record = dao
            .get_match_score(&match_id, sport)
            .await
            .map_err(dao_internal)?;
        let mut score = match record {
            Some(record) => match_score_from_record(&record),
            None => {
                // No persisted record — recover by folding the event log, if
                // there is one (e.g. a live-scored match whose record was
                // somehow missing). Persist the result so subsequent reads,
                // and the next incremental append, have a fresh checkpoint
                // to build on.
                let records = dao
                    .list_live_events(&match_id)
                    .await
                    .map_err(dao_internal)?;
                if records.is_empty() {
                    return Ok(GetMatchScoreResponse::NotFound(Json(ErrorMessage {
                        message: "match has no score".into(),
                    })));
                }
                let Some(score) = derive_live_score(sport, &records, agg.match_.format.as_ref())
                else {
                    return Ok(GetMatchScoreResponse::NotFound(Json(ErrorMessage {
                        message: "match has no score".into(),
                    })));
                };
                // `agg.match_.live_seq`, not `max(records.seq)` — see
                // `derive_live_snapshot`'s doc comment for why the latter can
                // undercount once an undo has removed the log's former tip.
                self.persist_score(dao, &match_id, &score, Some(agg.match_.live_seq))
                    .await;
                score
            }
        };

        self.hydrate_score_players(dao, &match_id, &mut score)
            .await?;
        Ok(GetMatchScoreResponse::Score(Json(score)))
    }

    /// Resolve live name/avatar for every player id referenced anywhere in a
    /// cricket or football score (`CricketScore.players`/
    /// `FootballScore.players`) — striker/non-striker/bowler, batting/
    /// bowling cards, goal scorers/assists, cards, substitutions, and so on
    /// (see [`score_player_ids`]). One targeted `BatchGetItem` for exactly
    /// those ids (`Dao::batch_get_match_players`) — not the full roster
    /// `Query` `Match.players` needs — plus `batch_get_users` for whichever
    /// are linked accounts, same "live name/avatar over stored" rule
    /// `feed_roster_preview` uses. No-op for `Score::Simple`/`Score::Sets`
    /// (neither references players by id) or once a score references no
    /// players at all.
    async fn hydrate_score_players(
        &self,
        dao: &dao::Dao,
        match_id: &str,
        score: &mut Score,
    ) -> Result<()> {
        let player_ids = score_player_ids(score);
        if player_ids.is_empty() {
            return Ok(());
        }

        let match_players = dao
            .batch_get_match_players(match_id, &player_ids)
            .await
            .map_err(dao_internal)?;
        let user_ids: Vec<String> = match_players
            .values()
            .filter_map(|p| p.user_id.clone())
            .collect();
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

        let resolved: HashMap<String, RosterPreviewPlayer> = match_players
            .iter()
            .map(|(id, p)| {
                (
                    id.clone(),
                    roster_preview_player(p.user_id.as_deref(), p.display_name.as_deref(), &users),
                )
            })
            .collect();
        set_score_players(score, resolved);
        Ok(())
    }

    /// Resolve `players` on every match's `confirmed_score`/`pending_score`
    /// across a whole feed/search page in one shot — the completed/disputed-
    /// result counterpart to [`Self::hydrate_score_players`] (which handles
    /// a single match's *live* score, `GET /matches/:id/score`). Doing this
    /// per match here would reintroduce the exact per-page-size cost this
    /// whole endpoint was rewritten to avoid (see `batch_get_match_summaries`'s
    /// doc comment), so instead every match's referenced player ids
    /// (`score_player_ids`, paired with that match's own id) go into one
    /// cross-match `BatchGetItem` (`Dao::batch_get_players_across_matches`)
    /// regardless of how many distinct matches are on the page.
    async fn hydrate_confirmed_pending_score_players(
        &self,
        dao: &dao::Dao,
        matches: &mut [(&str, &mut Option<ConfirmedScore>, &mut Option<PendingScore>)],
    ) -> Result<()> {
        let mut keys: Vec<(String, String)> = Vec::new();
        for (match_id, confirmed, pending) in matches.iter() {
            if let Some(cs) = confirmed {
                keys.extend(
                    score_player_ids(&cs.score)
                        .into_iter()
                        .map(|pid| (match_id.to_string(), pid)),
                );
            }
            if let Some(ps) = pending {
                keys.extend(
                    score_player_ids(&ps.score)
                        .into_iter()
                        .map(|pid| (match_id.to_string(), pid)),
                );
            }
        }
        if keys.is_empty() {
            return Ok(());
        }

        let match_players = dao
            .batch_get_players_across_matches(&keys)
            .await
            .map_err(dao_internal)?;
        let user_ids: Vec<String> = match_players
            .values()
            .filter_map(|p| p.user_id.clone())
            .collect();
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

        for (match_id, confirmed, pending) in matches.iter_mut() {
            if let Some(cs) = confirmed {
                resolve_score_players_for_match(&mut cs.score, match_id, &match_players, &users);
            }
            if let Some(ps) = pending {
                resolve_score_players_for_match(&mut ps.score, match_id, &match_players, &users);
            }
        }
        Ok(())
    }

    /// Append live-scoring events.
    ///
    /// Append a batch of live-scoring events (1 to
    /// [`dao::live_score_ops::MAX_LIVE_EVENTS_PER_BATCH`]) to a match's live
    /// event log, atomically. `expected_last_seq` gates ordering and
    /// idempotency: a device with an offline backlog resubmits with whatever
    /// tip it last saw, and a mismatch (another device moved the log on, or
    /// this is a stale retry) comes back as `409 Conflict` rather than
    /// silently reordering or duplicating events.
    #[oai(path = "/matches/:match_id/live/events", method = "post")]
    async fn append_live_events(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<AppendLiveEventsInput>,
    ) -> Result<AppendLiveEventsResponse> {
        // The one endpoint device pairing exists for — scoped so a paired
        // watch can actually call it (see docs/garmin-live-scoring.md).
        let uid = self
            .require_uid_scoped(dao, device_touch, &jwt_data, SCOPE_LIVE_SCORING)
            .await?;
        let input = input.0;
        info!(
            "Appending {} live event(s) to match {match_id} from seq {}",
            input.events.len(),
            input.expected_last_seq
        );

        if input.events.is_empty() {
            return Ok(AppendLiveEventsResponse::ValidationError(Json(
                ErrorMessage {
                    message: "events must not be empty".into(),
                },
            )));
        }
        if input.events.len() > dao::live_score_ops::MAX_LIVE_EVENTS_PER_BATCH {
            return Ok(AppendLiveEventsResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!(
                        "batch of {} exceeds the {}-event limit per request; split larger \
                         offline backlogs into multiple calls",
                        input.events.len(),
                        dao::live_score_ops::MAX_LIVE_EVENTS_PER_BATCH
                    ),
                },
            )));
        }

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(AppendLiveEventsResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };

        // Only a match admin may record live events — same gate as editing
        // the match (`update_match`). Confirmation now covers the detail
        // these events fold into, so a non-admin writing them isn't just
        // noise, it's data someone else's confirmation would vouch for.
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(AppendLiveEventsResponse::Forbidden(Json(ErrorMessage {
                message: "only a match admin can record live events for this match".into(),
            })));
        }

        let sport = agg.match_.match_type.clone();

        // Every event in the batch must match the match's own sport — a
        // client bug (or stale roster) shouldn't be able to write a football
        // event onto a cricket match's log.
        for (i, e) in input.events.iter().enumerate() {
            let tag = mapping::live_event_sport_tag(&e.event);
            if tag != sport {
                return Ok(AppendLiveEventsResponse::ValidationError(Json(
                    ErrorMessage {
                        message: format!("event {i} has sport `{tag}` but match is `{sport}`"),
                    },
                )));
            }
        }

        let recorded_at = now_iso();
        let new_events: Vec<dao::live_score_ops::NewLiveEvent> = input
            .events
            .iter()
            .map(|e| new_live_event_to_dao(e, &uid, &recorded_at))
            .collect();

        let new_last_seq = match dao
            .append_live_events(&match_id, input.expected_last_seq, &new_events)
            .await
        {
            Ok(new_last_seq) => new_last_seq,
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(AppendLiveEventsResponse::Conflict(Json(ErrorMessage {
                    message: msg,
                })));
            }
            Err(e) => return Err(dao_internal(e)),
        };

        // Recording a live event is what "starting" a match means, whatever
        // the sport (kickoff for football, the first ball for cricket) — flip
        // a still-scheduled match to `in_progress` here rather than relying
        // on each sport's client to remember a separate status PATCH.
        if agg.match_.status == "scheduled" {
            dao.update_match_meta(
                &match_id,
                None,
                None,
                Some("in_progress"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                &[],
                &[],
            )
            .await
            .map_err(dao_internal)?;
        }

        // Applies just the new events to the last-known checkpoint, whatever
        // the sport — falls back to a full refold itself if the checkpoint
        // is missing or behind (e.g. this is the match's first event, or a
        // correction landed between the last append and this one).
        let snapshot = match self
            .apply_live_events_incrementally(
                dao,
                &match_id,
                &sport,
                agg.match_.format.as_ref(),
                &input.events,
                input.expected_last_seq,
                new_last_seq,
            )
            .await?
        {
            Some(snapshot) => Some(snapshot),
            None => {
                self.derive_live_snapshot(
                    dao,
                    &match_id,
                    &sport,
                    agg.match_.format.as_ref(),
                    new_last_seq,
                )
                .await?
            }
        };

        match snapshot {
            Some(snapshot) => Ok(AppendLiveEventsResponse::Ok(Json(snapshot))),
            None => Ok(AppendLiveEventsResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!("sport `{sport}` does not support live scoring"),
                },
            ))),
        }
    }

    /// Append a batch of wearable-metric samples (heart rate today) for the
    /// calling device's own paired account, during a match.
    ///
    /// Scoped like `append_live_events` (the same paired-device identity —
    /// see `docs/garmin-live-scoring.md`), but with no match-admin check:
    /// unlike recording a goal, posting your own heart rate isn't an
    /// organiser action, and there's nothing to authorize beyond "this is
    /// really this account's own device" — `caller_uid` from the scoped
    /// token *is* the `user_id` samples are attributed to, never a
    /// caller-supplied id, so there's no way to post on anyone else's
    /// behalf.
    #[oai(path = "/matches/:match_id/metrics", method = "post")]
    async fn append_metric_batch(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<AppendMetricBatchInput>,
    ) -> Result<AppendMetricBatchResponse> {
        let caller_uid = self
            .require_uid_scoped(dao, device_touch, &jwt_data, SCOPE_LIVE_SCORING)
            .await?;

        let (started_at, samples) = match input.0 {
            AppendMetricBatchInput::HeartRate(b) => (
                b.started_at,
                dao::records::MetricSamplesRecord::HeartRate(
                    b.samples
                        .into_iter()
                        .map(|s| dao::records::HeartRateSampleRecord {
                            offset_s: s.offset_s,
                            bpm: s.bpm,
                        })
                        .collect(),
                ),
            ),
            AppendMetricBatchInput::Distance(b) => (
                b.started_at,
                dao::records::MetricSamplesRecord::Distance(
                    b.samples
                        .into_iter()
                        .map(|s| dao::records::DistanceSampleRecord {
                            offset_s: s.offset_s,
                            metres: s.metres,
                        })
                        .collect(),
                ),
            ),
            AppendMetricBatchInput::Gps(b) => (
                b.started_at,
                dao::records::MetricSamplesRecord::Gps(
                    b.samples
                        .into_iter()
                        .map(|s| dao::records::GpsSampleRecord {
                            offset_s: s.offset_s,
                            lat: s.lat,
                            lng: s.lng,
                            quality: s.quality,
                        })
                        .collect(),
                ),
            ),
        };

        let invalid = match &samples {
            dao::records::MetricSamplesRecord::HeartRate(_) => false,
            dao::records::MetricSamplesRecord::Distance(s) => {
                s.iter().any(|x| !x.metres.is_finite())
            }
            dao::records::MetricSamplesRecord::Gps(s) => s.iter().any(|x| {
                !(-90.0..=90.0).contains(&x.lat)
                    || !(-180.0..=180.0).contains(&x.lng)
                    || x.quality > 4
            }),
        };
        if invalid {
            return Ok(AppendMetricBatchResponse::ValidationError(Json(
                ErrorMessage {
                    message: "sample values out of range".into(),
                },
            )));
        }
        if samples.is_empty() {
            return Ok(AppendMetricBatchResponse::ValidationError(Json(
                ErrorMessage {
                    message: "samples must not be empty".into(),
                },
            )));
        }
        if samples.len() > MAX_METRIC_SAMPLES_PER_BATCH {
            return Ok(AppendMetricBatchResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!(
                        "batch of {} exceeds the {MAX_METRIC_SAMPLES_PER_BATCH}-sample limit per request",
                        samples.len()
                    ),
                },
            )));
        }

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(AppendMetricBatchResponse::NotFound(Json(ErrorMessage {
                message: "match not found".into(),
            })));
        };
        // Metrics are the caller's own, so they must be on the roster.
        if !agg
            .players
            .iter()
            .any(|p| p.user_id.as_deref() == Some(caller_uid.as_str()) && p.occupies_slot())
        {
            return Ok(AppendMetricBatchResponse::Forbidden(Json(ErrorMessage {
                message: "only players in the match can record metrics for it".into(),
            })));
        }

        let started_at = started_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let recorded_at = now_iso();
        dao.append_metric_batch(&match_id, &caller_uid, &started_at, samples, &recorded_at)
            .await
            .map_err(dao_internal)?;

        Ok(AppendMetricBatchResponse::Ok)
    }

    /// Heart rate and distance summaries for every player in a match whose
    /// watch recorded them.
    #[oai(path = "/matches/:match_id/metrics/summary", method = "get")]
    async fn get_match_metrics_summary(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<Json<MatchMetricsSummary>> {
        let players = dao
            .list_metrics_summaries(&match_id)
            .await
            .map_err(dao_internal)?
            .into_iter()
            .map(player_metrics_summary)
            .collect();
        Ok(Json(MatchMetricsSummary { players }))
    }

    /// One player's metrics summary for a match. All fields are empty when
    /// their watch recorded nothing.
    #[oai(
        path = "/matches/:match_id/players/:user_id/metrics/summary",
        method = "get"
    )]
    async fn get_player_metrics_summary(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<Json<PlayerMetricsSummary>> {
        let summary = dao
            .get_metrics_summary(&match_id, &user_id)
            .await
            .map_err(dao_internal)?;
        Ok(Json(match summary {
            Some(w) => player_metrics_summary(w),
            None => PlayerMetricsSummary {
                user_id,
                max_heart_rate_bpm: None,
                avg_heart_rate_bpm: None,
                distance_m: None,
                gps_heat_map_available: false,
            },
        }))
    }

    /// One player's readings of a single metric for a match, each point with
    /// its own timestamp, for plotting. Ask for one metric at a time.
    /// `gps` is empty (`available: false`) unless the player's whole track is
    /// good enough for a heat map.
    #[oai(path = "/matches/:match_id/players/:user_id/metrics", method = "get")]
    async fn get_player_metric_series(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
        Query(metric): Query<MetricKind>,
    ) -> Result<Json<PlayerMetricSeries>> {
        let at = |started_at: &str, offset_s: i64| -> Result<chrono::DateTime<chrono::Utc>> {
            let start = chrono::DateTime::parse_from_rfc3339(started_at)
                .map_err(|e| dao_internal(dao::DaoError::Malformed(e.to_string())))?;
            Ok(start.with_timezone(&chrono::Utc) + chrono::Duration::seconds(offset_s))
        };

        let key = match metric {
            MetricKind::HeartRate => dao::keys::Metric::HeartRate,
            MetricKind::Distance => dao::keys::Metric::Distance,
            MetricKind::Gps => dao::keys::Metric::Gps,
        };
        if matches!(metric, MetricKind::Gps) {
            let eligible = dao
                .get_metrics_summary(&match_id, &user_id)
                .await
                .map_err(dao_internal)?
                .and_then(|w| w.gps)
                .is_some_and(|g| g.supports_heat_map());
            if !eligible {
                return Ok(Json(PlayerMetricSeries::Gps(GpsSeries {
                    available: false,
                    points: vec![],
                })));
            }
        }

        let batches = dao
            .list_metric_batches(&match_id, &user_id, key)
            .await
            .map_err(dao_internal)?;
        let mut heart_rate = Vec::new();
        let mut distance = Vec::new();
        let mut gps = Vec::new();
        for batch in batches {
            match batch.samples {
                dao::records::MetricSamplesRecord::HeartRate(samples) => {
                    for s in samples {
                        heart_rate.push(HeartRatePoint {
                            at: at(&batch.started_at, s.offset_s)?,
                            bpm: s.bpm,
                        });
                    }
                }
                dao::records::MetricSamplesRecord::Distance(samples) => {
                    for s in samples {
                        distance.push(DistancePoint {
                            at: at(&batch.started_at, s.offset_s)?,
                            metres: s.metres,
                        });
                    }
                }
                dao::records::MetricSamplesRecord::Gps(samples) => {
                    for s in samples
                        .into_iter()
                        .filter(|s| s.quality >= dao::metrics::GPS_QUALITY_GOOD)
                    {
                        gps.push(GpsPoint {
                            at: at(&batch.started_at, s.offset_s)?,
                            lat: s.lat,
                            lng: s.lng,
                        });
                    }
                }
            }
        }
        Ok(Json(match metric {
            MetricKind::HeartRate => {
                PlayerMetricSeries::HeartRate(HeartRateSeries { points: heart_rate })
            }
            MetricKind::Distance => {
                PlayerMetricSeries::Distance(DistanceSeries { points: distance })
            }
            MetricKind::Gps => PlayerMetricSeries::Gps(GpsSeries {
                available: true,
                points: gps,
            }),
        }))
    }

    /// The incremental fast path for an append, either sport: applies just
    /// the newly-appended events to the persisted checkpoint, rather than
    /// refolding the whole log. Returns `None` (meaning "fall back to a full
    /// refold") when there's no usable checkpoint to build on — missing,
    /// unparseable, or not caught up to exactly the start of this batch (a
    /// correction landing between the last append and this one, or the very
    /// first event this match has ever recorded).
    async fn apply_live_events_incrementally(
        &self,
        dao: &dao::Dao,
        match_id: &str,
        sport: &str,
        format: Option<&dao::records::MatchFormatRecord>,
        new_events: &[NewLiveEventInput],
        expected_last_seq: u32,
        new_last_seq: u32,
    ) -> Result<Option<LiveScoreSnapshot>> {
        let Some(record) = dao
            .get_match_score(match_id, sport)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(None);
        };
        if record.last_seq != Some(expected_last_seq) {
            return Ok(None);
        }
        let mut score = match_score_from_record(&record);

        if !apply_new_live_events(&mut score, new_events, format) {
            return Ok(None);
        }

        self.persist_score(dao, match_id, &score, Some(new_last_seq))
            .await;

        Ok(Some(LiveScoreSnapshot {
            last_seq: new_last_seq,
            score,
        }))
    }

    /// Get the match's live-scoring sequence counter.
    ///
    /// The match's current live-scoring counter — what a client with no
    /// cached mutation response should seed `expected_last_seq` from (a
    /// fresh page load, or a device that's never scored this match before).
    /// Reads `MatchRecord.live_seq` directly off the same `get_match` call
    /// every other match read already makes — no extra table read beyond
    /// that. Deliberately *not* derived from the physical event log's max
    /// seq the way `GET /matches/:match_id/live/events` would suggest:
    /// once any event has ever been undone, `live_seq` permanently outruns
    /// that log's own max (see `Dao::delete_live_event`'s doc comment), so
    /// a client that seeded its append token from the log instead would
    /// send a stale `expected_last_seq` on every append from then on and
    /// get rejected with `Conflict` forever.
    #[oai(path = "/matches/:match_id/live/seq", method = "get")]
    async fn get_live_seq(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<GetLiveSeqResponse> {
        // Scoped: exactly what a paired device seeds expected_last_seq
        // from before its first append (see the doc comment above).
        check_scope(&jwt_data, Some(SCOPE_LIVE_SCORING))?;
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(GetLiveSeqResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };
        Ok(GetLiveSeqResponse::Ok(Json(LiveSeq {
            last_seq: agg.match_.live_seq,
        })))
    }

    /// List a match's live event log.
    ///
    /// The raw live event log, oldest first — for reconstructing the full
    /// scorecard client-side (see `inningsDeliveriesFromEvents`, used by a
    /// completed match's run-progression graph) or for the scorer's own
    /// delete/amend picker. Paginated: a full multi-innings, unlimited-overs
    /// match can run to thousands of events, which is fine for the
    /// per-item-safe log itself but not something to ship as one response.
    #[oai(path = "/matches/:match_id/live/events", method = "get")]
    async fn list_live_events(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListLiveEventsResponse> {
        // Scoped, same as the rest of the live-scoring surface a paired
        // device can reach — the watch app's own undo feature drains
        // this to find the log's real physical tip (see
        // docs/garmin-live-scoring.md), the same reason `agon_ui`'s own
        // undo button already needs it.
        check_scope(&jwt_data, Some(SCOPE_LIVE_SCORING))?;
        if dao
            .get_match(&match_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListLiveEventsResponse::NotFound(Json(ErrorMessage {
                message: "match not found".into(),
            })));
        }

        let page = dao
            .list_live_events_page(&match_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let items: Vec<LiveEvent> = page.items.iter().map(live_event_from_record).collect();
        Ok(ListLiveEventsResponse::Events(Json(LiveEventPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    /// Delete the most recent live event.
    ///
    /// Delete a single live event outright — but only the current tip
    /// ("undo the last thing I recorded"). An arbitrary-position delete
    /// would need real conflict resolution to reconcile against a device's
    /// own offline queue (see `live_score`'s module docs); undoing only the
    /// tip doesn't, since there's nothing downstream of it that could have
    /// been built on the thing being removed. History is genuinely removed,
    /// not marked; the returned detail reflects the log as if the event had
    /// never been recorded.
    ///
    /// The tip check itself now lives entirely in `Dao::delete_live_event`
    /// (atomic against the live `live_seq` counter, not a value read a
    /// moment earlier here) — a `Conflict` back from it means `seq` wasn't
    /// the tip at commit time, surfaced the same way as any other "the log
    /// moved on" case.
    #[oai(path = "/matches/:match_id/live/events/:seq", method = "delete")]
    async fn delete_live_event(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(seq): Path<u32>,
    ) -> Result<DeleteLiveEventResponse> {
        // Scoped, same as append_live_events — undo is still live scoring.
        let uid = self
            .require_uid_scoped(dao, device_touch, &jwt_data, SCOPE_LIVE_SCORING)
            .await?;
        info!("Deleting live event {seq} on match {match_id}");

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(DeleteLiveEventResponse::NotFound(Json(ErrorMessage {
                    message: "match not found".into(),
                })));
            }
        };

        // Same gate as recording the event in the first place.
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(DeleteLiveEventResponse::Forbidden(Json(ErrorMessage {
                message: "only a match admin can undo a live event for this match".into(),
            })));
        }

        let deleted = match dao.delete_live_event(&match_id, seq).await {
            Ok(deleted) => deleted,
            Err(dao::DaoError::NotFound(_)) => {
                return Ok(DeleteLiveEventResponse::NotFound(Json(ErrorMessage {
                    message: "live event not found".into(),
                })));
            }
            Err(dao::DaoError::Conflict(_)) => {
                return Ok(DeleteLiveEventResponse::ValidationError(Json(
                    ErrorMessage {
                        message: "only the most recently recorded event can be undone".into(),
                    },
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        };

        // Undoing a match's only recorded event leaves its live log empty —
        // the same state it was in before the first event ever auto-promoted
        // it to `in_progress` (see `append_live_events`), so reverse that
        // promotion rather than leaving the match stuck "live" with nothing
        // in its log. Skipped once a score has actually been confirmed
        // (finishing a live-scored match, or a later manual score edit),
        // since that's a real result to preserve, not a promotion to undo.
        if deleted.log_now_empty
            && agg.match_.status == "in_progress"
            && agg.match_.confirmed_score.is_none()
        {
            dao.update_match_meta(
                &match_id,
                None,
                None,
                Some("scheduled"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                &[],
                &[],
            )
            .await
            .map_err(dao_internal)?;
        }

        match self
            .derive_live_snapshot(
                dao,
                &match_id,
                &agg.match_.match_type,
                agg.match_.format.as_ref(),
                // The DAO's freshly-bumped counter, not `agg.match_.live_seq`
                // (fetched before the delete — now stale, since the delete
                // itself advances the counter).
                deleted.new_tip,
            )
            .await?
        {
            Some(snapshot) => Ok(DeleteLiveEventResponse::Ok(Json(snapshot))),
            None => Ok(DeleteLiveEventResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!(
                        "sport `{}` does not support live scoring",
                        agg.match_.match_type
                    ),
                },
            ))),
        }
    }

    /// Amend a live event (unsupported).
    ///
    /// Amending an event in place isn't supported: it would need real
    /// conflict resolution to reconcile against a device's own offline
    /// queue, the way appends and tip-only deletes don't. The correction
    /// path for "recorded the wrong facts" is delete-and-reappend, currently
    /// restricted to the tip — see `delete_live_event`.
    #[oai(path = "/matches/:match_id/live/events/:seq", method = "patch")]
    async fn amend_live_event(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(seq): Path<u32>,
        input: Json<LiveEventInput>,
    ) -> Result<AmendLiveEventResponse> {
        self.require_uid(dao, &jwt_data).await?;
        let _ = (match_id, seq, input);
        Ok(AmendLiveEventResponse::ValidationError(PlainText(
            "amending a live event in place isn't supported; delete and re-append instead \
             (only the most recently recorded event can be deleted)"
                .into(),
        )))
    }

    /// Derives the current score by folding the full event log — the slow
    /// path: bootstrapping a match's first live-scoring record, recovering
    /// from a missing persisted record, and rebuilding after an undo
    /// (removing the tip isn't a single incremental step the way appending
    /// is — see `apply_live_events_incrementally` for that fast path).
    /// Persists the result so subsequent reads and the next incremental
    /// append have a fresh checkpoint to build on. Returns `None` if `sport`
    /// doesn't support live scoring.
    ///
    /// `live_seq` is the authoritative tip — the match's `live_seq` counter —
    /// and must come from the caller rather than be recomputed as
    /// `max(records.seq)` here. An append and a delete (see
    /// `Dao::delete_live_event`) both advance the real counter without
    /// necessarily leaving a matching physical event at every number (a
    /// delete's own seq, and the number it bumps past, are both permanently
    /// skipped), so the physical log's max can lag behind it. Persisting
    /// that lower, recomputed value as the checkpoint's `last_seq` — the
    /// same value the client then caches as its next `expected_last_seq` —
    /// would desync it from the real counter, so every subsequent append's
    /// conditional update would fail with a `Conflict` (see
    /// `append_live_events`'s `live_seq = :expected` check).
    async fn derive_live_snapshot(
        &self,
        dao: &dao::Dao,
        match_id: &str,
        sport: &str,
        format: Option<&dao::records::MatchFormatRecord>,
        live_seq: u32,
    ) -> Result<Option<LiveScoreSnapshot>> {
        let records = dao.list_live_events(match_id).await.map_err(dao_internal)?;

        let Some(score) = derive_live_score(sport, &records, format) else {
            return Ok(None);
        };

        self.persist_score(dao, match_id, &score, Some(live_seq))
            .await;

        Ok(Some(LiveScoreSnapshot {
            last_seq: live_seq,
            score,
        }))
    }

    /// Best-effort persisted-record write, shared by the incremental append
    /// path and the full-refold path — never fails the caller's request;
    /// the record is always safely recomputable from the event log if this
    /// write is lost or the record goes stale.
    async fn persist_score(
        &self,
        dao: &dao::Dao,
        match_id: &str,
        score: &Score,
        last_seq: Option<u32>,
    ) {
        let record = match_score_to_record(score, last_seq);
        if let Err(e) = dao.put_match_score(match_id, &record).await {
            error!("Failed to persist live-scoring record for match {match_id}: {e}");
        }
    }

    #[oai(path = "/matches/:match_id/score-submissions", method = "get")]
    async fn list_score_submissions(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListScoreSubmissionsResponse> {
        info!("Listing score submissions for match {match_id}");

        // 404 if the match itself is missing.
        if dao
            .get_match(&match_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListScoreSubmissionsResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        }

        // Full history (newest first). The endpoint is not paginated, so drain
        // the pages.
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = dao
                .list_score_submissions(&match_id, cursor.as_deref(), MAX_PAGE_LIMIT)
                .await
                .map_err(dao_internal)?;
            items.extend(page.items.iter().map(score_submission_from_record));
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        // Stored oldest-first; present newest-first.
        items.reverse();
        Ok(ListScoreSubmissionsResponse::Submissions(Json(items)))
    }

    #[oai(
        path = "/matches/:match_id/score-submissions/:submission_id/respond",
        method = "post"
    )]
    async fn respond_to_score_submission(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(submission_id): Path<String>,
        input: Json<RespondToScoreInput>,
    ) -> Result<RespondToScoreResponse> {
        info!(
            "Responding to score submission {submission_id} on match {match_id}: {:?}",
            input.response
        );

        let uid = self.require_uid(dao, &jwt_data).await?;
        // The match tells us the sides and which side the caller plays for.
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(RespondToScoreResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        // Caller's player row (by linked user id), and the side they're on.
        let caller_player = agg
            .players
            .iter()
            .find(|p| p.user_id.as_deref() == Some(uid.as_str()));
        let (caller_player_id, caller_side_id) = match caller_player.and_then(|p| {
            p.side_id
                .as_ref()
                .map(|sid| (p.player_id.clone(), sid.clone()))
        }) {
            Some(pair) => pair,
            None => {
                return Ok(RespondToScoreResponse::Forbidden(PlainText(
                    "only an assigned participant may respond to the score".into(),
                )));
            }
        };

        let mut submission = match dao
            .get_score_submission(&match_id, &submission_id)
            .await
            .map_err(dao_internal)?
        {
            Some(s) => s,
            None => {
                return Ok(RespondToScoreResponse::NotFound(PlainText(
                    "score submission not found".into(),
                )));
            }
        };
        // Can only respond to a pending submission.
        if submission.status != "pending" {
            return Ok(RespondToScoreResponse::Forbidden(PlainText(
                "this submission is no longer pending".into(),
            )));
        }

        let now = now_iso();
        match input.0.response {
            ScoreResponseKind::Dispute => {
                submission
                    .responses
                    .push(dao::records::ScoreResponseRecord {
                        side_id: caller_side_id,
                        responded_by_player_id: caller_player_id,
                        response: String::from("dispute"),
                        responded_at: now.clone(),
                    });
                submission.status = String::from("disputed");
                dao.put_score_submission(&match_id, &submission)
                    .await
                    .map_err(dao_internal)?;
                // A disputed submission clears the pending score on the match.
                dao.update_match_meta(
                    &match_id,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(None),
                    None,
                    None,
                    None,
                    None,
                    &[],
                    &[],
                )
                .await
                .map_err(dao_internal)?;
            }
            ScoreResponseKind::Confirm => {
                // Record this side's confirmation (idempotent per side).
                if !submission
                    .responses
                    .iter()
                    .any(|r| r.side_id == caller_side_id)
                {
                    submission
                        .responses
                        .push(dao::records::ScoreResponseRecord {
                            side_id: caller_side_id.clone(),
                            responded_by_player_id: caller_player_id,
                            response: String::from("confirm"),
                            responded_at: now.clone(),
                        });
                }
                // Every side except the submitter's must confirm. The submitter's
                // side counts as implicitly confirmed (they proposed it).
                let confirmed_sides: std::collections::HashSet<&str> = submission
                    .responses
                    .iter()
                    .filter(|r| r.response == "confirm")
                    .map(|r| r.side_id.as_str())
                    .collect();
                let all_confirmed = agg
                    .sides
                    .iter()
                    .all(|side| confirmed_sides.contains(side.side_id.as_str()));

                if all_confirmed {
                    submission.status = String::from("confirmed");
                }
                dao.put_score_submission(&match_id, &submission)
                    .await
                    .map_err(dao_internal)?;

                if all_confirmed {
                    // Promote to the match's confirmed score and clear pending.
                    let confirmed = dao::records::ConfirmedScoreRecord {
                        score: submission.score.clone(),
                        winner_side_id: submission.winner_side_id.clone(),
                    };
                    dao.update_match_meta(
                        &match_id,
                        None,
                        None,
                        None,
                        None,
                        Some(confirmed),
                        Some(None),
                        None,
                        None,
                        None,
                        None,
                        &[],
                        &[],
                    )
                    .await
                    .map_err(dao_internal)?;
                }
            }
        }

        Ok(RespondToScoreResponse::Submission(Json(
            score_submission_from_record(&submission),
        )))
    }

    #[oai(path = "/matches/:match_id/likes", method = "post")]
    async fn like_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<LikeResponse> {
        info!("Liking match {match_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        // Idempotent create of the caller -> match like edge (bumps like_count).
        dao.like_match(&match_id, &uid, &now_iso())
            .await
            .map_err(dao_internal)?;
        Ok(LikeResponse::Ok)
    }

    #[oai(path = "/matches/:match_id/likes", method = "delete")]
    async fn unlike_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<LikeResponse> {
        info!("Unliking match {match_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        // Idempotent removal of the caller -> match like edge.
        dao.unlike_match(&match_id, &uid)
            .await
            .map_err(dao_internal)?;
        Ok(LikeResponse::Ok)
    }

    #[oai(path = "/matches/:match_id/likes", method = "get")]
    async fn list_match_likes(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListLikesResponse> {
        info!("Listing likes for match {match_id}");
        let page = dao
            .list_match_likes(&match_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|l| l.user_id).collect();
        let items = self.hydrate_user_profiles(dao, &ids, None).await?;
        Ok(ListLikesResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/matches/:match_id/comments", method = "get")]
    async fn list_match_comments(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListCommentsResponse> {
        info!("Listing comments for match {match_id}");
        let page = dao
            .list_comments(&match_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let items = self.hydrate_comments(dao, page.items).await?;
        Ok(ListCommentsResponse::Comments(Json(CommentPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/matches/:match_id/comments", method = "post")]
    async fn create_match_comment(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<CreateCommentInput>,
    ) -> Result<CreateCommentResponse> {
        info!("Creating comment on match {match_id}");
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;
        if input.text.trim().is_empty() {
            return Ok(CreateCommentResponse::ValidationError(PlainText(
                "comment text must not be empty".into(),
            )));
        }

        let record = dao::records::CommentRecord {
            comment_id: new_id(),
            match_id: match_id.clone(),
            parent_id: input.parent_id.clone(),
            author_user_id: Some(uid.clone()),
            text: Some(input.text),
            created_at: now_iso(),
            edited_at: None,
            deleted_at: None,
            reply_count: 0,
        };

        // A reply targets a top-level comment: validate the parent exists and is
        // itself top-level (no replying to a reply). A top-level comment lives at
        // `COMMENT#<id>`; a reply at `REPLY#<id>`. If the parent id resolves to a
        // reply, it's a (rejected) second-level reply; if it resolves to neither,
        // the parent doesn't exist.
        if let Some(parent_id) = &input.parent_id {
            if dao
                .get_comment(&match_id, parent_id)
                .await
                .map_err(dao_internal)?
                .is_none()
            {
                // Not a top-level comment. Is it a reply (→ 400) or absent (→ 404)?
                if dao
                    .get_reply(&match_id, parent_id)
                    .await
                    .map_err(dao_internal)?
                    .is_some()
                {
                    return Ok(CreateCommentResponse::ValidationError(PlainText(
                        "cannot reply to a reply".into(),
                    )));
                }
                return Ok(CreateCommentResponse::NotFound(PlainText(
                    "parent comment not found".into(),
                )));
            }
            dao.create_reply(&record).await.map_err(dao_internal)?;
        } else {
            dao.create_comment(&record).await.map_err(dao_internal)?;
        }

        // Author is the caller.
        let author = self.try_user_profile(dao, &uid).await?;
        Ok(CreateCommentResponse::Comment(Json(comment_from_record(
            &record, author,
        ))))
    }

    #[oai(
        path = "/matches/:match_id/comments/:comment_id/replies",
        method = "get"
    )]
    async fn list_comment_replies(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(comment_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListCommentsResponse> {
        info!("Listing replies to comment {comment_id} on match {match_id}");
        let page = dao
            .list_replies(&comment_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let items = self.hydrate_comments(dao, page.items).await?;
        Ok(ListCommentsResponse::Comments(Json(CommentPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/matches/:match_id/comments/:comment_id", method = "patch")]
    async fn update_match_comment(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(comment_id): Path<String>,
        input: Json<UpdateCommentInput>,
    ) -> Result<UpdateCommentResponse> {
        info!("Updating comment {comment_id} on match {match_id}");
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;
        if input.text.trim().is_empty() {
            return Ok(UpdateCommentResponse::ValidationError(PlainText(
                "comment text must not be empty".into(),
            )));
        }

        let existing = match dao
            .get_comment(&match_id, &comment_id)
            .await
            .map_err(dao_internal)?
        {
            Some(c) => c,
            None => {
                return Ok(UpdateCommentResponse::NotFound(PlainText(
                    "comment not found".into(),
                )));
            }
        };
        if existing.author_user_id.as_deref() != Some(uid.as_str()) {
            return Ok(UpdateCommentResponse::Forbidden(PlainText(
                "only the author can edit this comment".into(),
            )));
        }

        let edited_at = now_iso();
        dao.edit_comment(&match_id, &comment_id, &input.text, &edited_at)
            .await
            .map_err(dao_internal)?;

        let mut updated = existing;
        updated.text = Some(input.text);
        updated.edited_at = Some(edited_at);
        let author = self.try_user_profile(dao, &uid).await?;
        Ok(UpdateCommentResponse::Comment(Json(comment_from_record(
            &updated, author,
        ))))
    }

    #[oai(path = "/matches/:match_id/comments/:comment_id", method = "delete")]
    async fn delete_match_comment(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(comment_id): Path<String>,
    ) -> Result<DeleteCommentResponse> {
        info!("Deleting comment {comment_id} on match {match_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        let existing = match dao
            .get_comment(&match_id, &comment_id)
            .await
            .map_err(dao_internal)?
        {
            Some(c) => c,
            None => {
                return Ok(DeleteCommentResponse::NotFound(PlainText(
                    "comment not found".into(),
                )));
            }
        };
        if existing.author_user_id.as_deref() != Some(uid.as_str()) {
            return Ok(DeleteCommentResponse::Forbidden(PlainText(
                "only the author can delete this comment".into(),
            )));
        }

        // Tombstone if it has replies (keep the thread); hard-delete otherwise.
        if existing.reply_count > 0 {
            dao.tombstone_comment(&match_id, &comment_id, &now_iso())
                .await
                .map_err(dao_internal)?;
        } else {
            match dao.delete_comment_hard(&match_id, &comment_id).await {
                Ok(()) => {}
                // Deleted by a concurrent request between the check above and
                // here.
                Err(dao::DaoError::NotFound(_)) => {
                    return Ok(DeleteCommentResponse::NotFound(PlainText(
                        "comment not found".into(),
                    )));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        }
        Ok(DeleteCommentResponse::Ok)
    }

    #[oai(path = "/users/me/teams", method = "get")]
    async fn list_my_teams(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTeamsResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Listing teams for {uid}");
        let page = dao
            .list_user_teams(&uid, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;

        // Each membership row carries its team_id; hydrate the team meta for the
        // display name + follower count. TODO: BatchGet these (N+1 for now).
        let is_following = false; // being a member doesn't imply following
        let mut items = Vec::with_capacity(page.items.len());
        for membership in page.items {
            if let Some(team) = dao
                .get_team_meta(&membership.team_id)
                .await
                .map_err(dao_internal)?
            {
                items.push(team_list_item_from_record(&team, is_following));
            }
        }
        Ok(ListTeamsResponse::Teams(Json(TeamPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/teams/search", method = "get")]
    async fn search_teams(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(stats): Data<&crate::team_stats::StatsStore>,
        AuthSchema(_jwt_data): AuthSchema,
        #[oai(name = "q")] Query(query): Query<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTeamsResponse> {
        info!("Searching teams with query: {query}");

        let offset = match search_offset(cursor.as_deref()) {
            Ok(o) => o,
            Err(()) => {
                return Ok(ListTeamsResponse::Teams(Json(TeamPage {
                    items: vec![],
                    next_cursor: None,
                })));
            }
        };
        let limit = page_limit(limit);
        let os = crate::team_stats::store(stats);
        let (ids, total) =
            agon_services_core::opensearch::search_teams(os, Some(&query), offset, limit)
                .await
                .map_err(opensearch_internal)?;
        let consumed = offset.saturating_add(ids.len() as u32);
        let next_offset = (u64::from(consumed) < total && !ids.is_empty()).then_some(consumed);

        // Hydrate team meta (name + follower count) for each hit. Being able to
        // find a team via search doesn't imply the caller follows it.
        // TODO: BatchGet these (N+1 for now).
        let mut items = Vec::with_capacity(ids.len());
        for id in &ids {
            if let Some(team) = dao.get_team_meta(id).await.map_err(dao_internal)? {
                items.push(team_list_item_from_record(&team, false));
            }
        }
        Ok(ListTeamsResponse::Teams(Json(TeamPage {
            items,
            next_cursor: search_cursor(next_offset),
        })))
    }

    #[oai(path = "/teams", method = "post")]
    async fn create_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateTeamInput>,
    ) -> Result<CreateTeamResponse> {
        info!("Creating team {}", input.name);
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;

        // Resolve the attached asset (must be Uploaded, owned by the caller, and
        // of `team_logo` purpose) to its stored URL — same check `PATCH
        // /users/me` runs for a profile picture.
        let logo_url = match &input.logo_asset_id {
            Some(asset_id) => {
                let ids = std::slice::from_ref(asset_id);
                match resolve_asset_urls(dao, &uid, "team_logo", ids).await? {
                    Ok(resolved) => resolved.into_iter().next().map(|(_, url)| url),
                    Err(msg) => {
                        return Ok(CreateTeamResponse::ValidationError(PlainText(msg)));
                    }
                }
            }
            None => None,
        };

        let now = now_iso();
        let team = dao::records::TeamRecord {
            id: new_id(),
            name: input.name,
            logo_url,
            invite_token: Some(new_id()),
            follower_count: 0,
            created_at: now.clone(),
            colour: None,
            tournament_id: None,
        };
        // The creator becomes the first member with the Owner role (already
        // an Agon user, so no invitation to accept) — permanent, since
        // there's no ownership-transfer flow yet.
        let creator = dao::records::TeamMemberRecord {
            team_id: team.id.clone(),
            membership_id: new_id(),
            user_id: Some(uid.clone()),
            display_name: None,
            role: String::from("owner"),
            invitation: None,
            created_at: now,
        };
        // Creates the team, the creator's membership, and the follow that
        // membership implies (see `Dao::create_team`'s doc comment), all in
        // one transaction.
        match dao.create_team(&team, &creator).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(msg)) => {
                return Ok(CreateTeamResponse::ValidationError(PlainText(msg)));
            }
            Err(e) => return Err(dao_internal(e)),
        }

        // Bundle initial invites into creation — each invitee gets a pending
        // roster slot + standalone invitation, exactly like a later `POST
        // /teams/:team_id/invitations` call (see `invite_to_team`). The
        // response is team meta only (see `Team`'s doc comment), so — unlike
        // before members moved to their own paginated endpoint — nothing
        // here needs to re-fetch the roster just to build it.
        if !input.invited_user_ids.is_empty() || !input.invited_external_names.is_empty() {
            let role = input
                .invited_role
                .as_ref()
                .map_or("member", assignable_team_role_str);
            self.invite_to_team(
                dao,
                &team.id,
                &team.name,
                &uid,
                &input.invited_user_ids,
                &input.invited_external_names,
                role,
            )
            .await?;
        }

        Ok(CreateTeamResponse::Team(Json(team_from_records(
            &team, false,
        ))))
    }

    #[oai(path = "/teams/:team_id", method = "get")]
    async fn get_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<GetTeamResponse> {
        info!("Getting team {team_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        match dao.get_team_meta(&team_id).await.map_err(dao_internal)? {
            Some(meta) => {
                let is_followed_by_me = dao
                    .is_following_team(&uid, &team_id)
                    .await
                    .map_err(dao_internal)?;
                Ok(GetTeamResponse::Team(Json(team_from_records(
                    &meta,
                    is_followed_by_me,
                ))))
            }
            None => Ok(GetTeamResponse::NotFound(PlainText(
                "team not found".into(),
            ))),
        }
    }

    /// List a team's members.
    ///
    /// A team's members, paginated (`Dao::list_team_members`, a
    /// `begins_with(SK, "MEMBER#")` range query on the team's own partition).
    /// Split out from `Team` itself (see its doc comment) so a large roster
    /// doesn't grow the team response unboundedly, and so a client can page
    /// through it the same way it already does a user's followers.
    #[oai(path = "/teams/:team_id/members", method = "get")]
    async fn list_team_members(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListTeamMembersResponse> {
        info!("Listing members of team {team_id}");
        if dao
            .get_team_meta(&team_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListTeamMembersResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        }
        let page = dao
            .list_team_members(&team_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let items = self
            .hydrate_team_members(
                dao,
                page.items.iter().map(team_member_from_record).collect(),
            )
            .await?;
        Ok(ListTeamMembersResponse::Members(Json(TeamMemberPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/teams/:team_id/members", method = "post")]
    async fn add_team_members(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<AddTeamMembersInput>,
    ) -> Result<AddTeamMembersResponse> {
        info!("Adding {} members to team {team_id}", input.user_ids.len());
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(AddTeamMembersResponse::Forbidden(PlainText(msg)));
        }

        // Team must exist, and the caller must be its owner or an admin.
        // Keep the meta — adding members doesn't change it, so the same read
        // serves the response too (members are no longer embedded, see
        // `Team`'s doc comment, so there's nothing else to re-fetch).
        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(AddTeamMembersResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(AddTeamMembersResponse::Forbidden(PlainText(
                "only the team's owner or an admin can add members".into(),
            )));
        }

        // Add each user as a Member (no invitation — ad-hoc add).
        let now = now_iso();
        for user_id in &input.0.user_ids {
            let member = dao::records::TeamMemberRecord {
                team_id: team_id.clone(),
                membership_id: new_id(),
                user_id: Some(user_id.clone()),
                display_name: None,
                role: String::from("member"),
                invitation: None,
                created_at: now.clone(),
            };
            // Adds the member and the follow that membership implies (see
            // `Dao::add_team_member`'s doc comment) in one transaction.
            dao.add_team_member(&team_id, &member, &now)
                .await
                .map_err(dao_internal)?;
        }

        Ok(AddTeamMembersResponse::Team(Json(team_from_records(
            &agg.team, false,
        ))))
    }

    #[oai(path = "/teams/:team_id", method = "patch")]
    async fn update_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<UpdateTeamInput>,
    ) -> Result<UpdateTeamResponse> {
        info!("Updating team {team_id}");
        let input = input.0;
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(UpdateTeamResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(UpdateTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(UpdateTeamResponse::Forbidden(PlainText(
                "only the team's owner or an admin can update it".into(),
            )));
        }

        // Some(Some(url)) = set a new logo; Some(None) is never produced here
        // (there's no "clear logo" input yet — a fresh asset is the only way
        // to change it); None = leave the logo unchanged.
        let resolved_logo: Option<Option<String>> = match &input.logo_asset_id {
            Some(asset_id) => {
                let ids = std::slice::from_ref(asset_id);
                match resolve_asset_urls(dao, &uid, "team_logo", ids).await? {
                    Ok(resolved) => Some(resolved.into_iter().next().map(|(_, url)| url)),
                    Err(msg) => {
                        return Ok(UpdateTeamResponse::ValidationError(PlainText(msg)));
                    }
                }
            }
            None => None,
        };

        match dao
            .update_team(
                &team_id,
                input.name.as_deref(),
                resolved_logo.as_ref().map(|o| o.as_deref()),
            )
            .await
        {
            Ok(()) => {}
            Err(dao::DaoError::NotFound(_)) => {
                return Ok(UpdateTeamResponse::NotFound(PlainText(
                    "team not found".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }
        match dao.get_team_meta(&team_id).await.map_err(dao_internal)? {
            Some(meta) => Ok(UpdateTeamResponse::Team(Json(team_from_records(
                &meta, false,
            )))),
            None => Ok(UpdateTeamResponse::NotFound(PlainText(
                "team not found".into(),
            ))),
        }
    }

    #[oai(path = "/teams/:team_id/members/:member_id", method = "delete")]
    async fn remove_team_member(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        Path(member_id): Path<String>,
    ) -> Result<RemoveTeamMemberResponse> {
        info!("Removing member {member_id} from team {team_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(RemoveTeamMemberResponse::Forbidden(PlainText(msg)));
        }

        // Team must exist, and the caller must be its owner or an admin.
        // Keep the aggregate — removing a member doesn't change the meta, so
        // `agg.team` serves the response too.
        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(RemoveTeamMemberResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(RemoveTeamMemberResponse::Forbidden(PlainText(
                "only the team's owner or an admin can remove members".into(),
            )));
        }
        // The owner can never be removed via this endpoint — an admin
        // kicking the owner (or the owner kicking themselves) would leave
        // the team permanently adminless-of-owners, since there's no
        // ownership-transfer flow to recover with. Deleting the whole team
        // is the owner's only way out.
        if agg
            .members
            .iter()
            .any(|m| m.membership_id == member_id && m.role == "owner")
        {
            return Ok(RemoveTeamMemberResponse::Forbidden(PlainText(
                "the team's owner can't be removed".into(),
            )));
        }

        match dao.remove_team_member(&team_id, &member_id).await {
            Ok(()) => {}
            Err(dao::DaoError::NotFound(_)) => {
                return Ok(RemoveTeamMemberResponse::NotFound(PlainText(
                    "member not found".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }
        Ok(RemoveTeamMemberResponse::Team(Json(team_from_records(
            &agg.team, false,
        ))))
    }

    /// Change a team member's role.
    ///
    /// Change a member's role between `admin` and `member` — never `owner`,
    /// which is permanent (see `AssignableTeamRole`'s doc comment). Owner or
    /// admin may call this; the target can't be the team's owner (their role
    /// can't be changed by anyone, including themselves).
    #[oai(path = "/teams/:team_id/members/:member_id", method = "patch")]
    async fn update_team_member_role(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        Path(member_id): Path<String>,
        input: Json<UpdateTeamMemberRoleInput>,
    ) -> Result<UpdateTeamMemberRoleResponse> {
        info!("Setting role of member {member_id} on team {team_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(UpdateTeamMemberRoleResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(UpdateTeamMemberRoleResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(UpdateTeamMemberRoleResponse::Forbidden(PlainText(
                "only the team's owner or an admin can change a member's role".into(),
            )));
        }
        let Some(target) = agg.members.iter().find(|m| m.membership_id == member_id) else {
            return Ok(UpdateTeamMemberRoleResponse::NotFound(PlainText(
                "member not found".into(),
            )));
        };
        if target.role == "owner" {
            return Ok(UpdateTeamMemberRoleResponse::Forbidden(PlainText(
                "the team's owner's role can't be changed".into(),
            )));
        }

        dao.update_team_member_role(&team_id, &member_id, assignable_team_role_str(&input.role))
            .await
            .map_err(dao_internal)?;
        Ok(UpdateTeamMemberRoleResponse::Ok)
    }

    /// Delete a team.
    ///
    /// Permanently delete a team — owner-only. Cascades: every membership and
    /// follow edge in the team's partition is deleted along with it
    /// (`Dao::delete_team`), not just the team's own meta item.
    #[oai(path = "/teams/:team_id", method = "delete")]
    async fn delete_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<DeleteTeamResponse> {
        info!("Deleting team {team_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(DeleteTeamResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(DeleteTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_is_team_owner(&agg, &uid) {
            return Ok(DeleteTeamResponse::Forbidden(PlainText(
                "only the team's owner can delete it".into(),
            )));
        }

        dao.delete_team(&team_id).await.map_err(dao_internal)?;
        Ok(DeleteTeamResponse::Ok)
    }

    /// Leave a team.
    ///
    /// Leave a team the caller is an accepted member of. The owner can't
    /// leave this way — `POST /teams/:team_id/transfer-ownership` first,
    /// which hands the role to someone else and demotes the caller to admin,
    /// at which point this works. Without that block a leaving owner would
    /// take the role with them, leaving the team permanently ownerless (no
    /// transfer flow to recover with once nobody holds it).
    #[oai(path = "/teams/:team_id/leave", method = "post")]
    async fn leave_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<LeaveTeamResponse> {
        info!("Leaving team {team_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(LeaveTeamResponse::ValidationError(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(LeaveTeamResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        let Some(membership) = caller_team_membership(&agg, &uid) else {
            return Ok(LeaveTeamResponse::NotFound(PlainText(
                "you're not a member of this team".into(),
            )));
        };
        if membership.role == "owner" {
            return Ok(LeaveTeamResponse::ValidationError(PlainText(
                "transfer ownership to someone else before leaving".into(),
            )));
        }

        dao.remove_team_member(&team_id, &membership.membership_id)
            .await
            .map_err(dao_internal)?;
        Ok(LeaveTeamResponse::Ok)
    }

    /// Transfer team ownership.
    ///
    /// Hand the `owner` role to another accepted member; the caller (the
    /// current owner) becomes an admin. Owner-only — including the fact that
    /// there's no other way to become the target of this: an admin can't
    /// promote themselves to owner via `PATCH .../members/:member_id` either
    /// (`AssignableTeamRole` excludes `Owner` entirely), so this endpoint is
    /// the only path ownership ever moves through.
    #[oai(path = "/teams/:team_id/transfer-ownership", method = "post")]
    async fn transfer_team_ownership(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<TransferTeamOwnershipInput>,
    ) -> Result<TransferTeamOwnershipResponse> {
        info!("Transferring ownership of team {team_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(TransferTeamOwnershipResponse::Forbidden(PlainText(msg)));
        }

        let Some(agg) = dao.get_team(&team_id).await.map_err(dao_internal)? else {
            return Ok(TransferTeamOwnershipResponse::NotFound(PlainText(
                "team not found".into(),
            )));
        };
        if !caller_is_team_owner(&agg, &uid) {
            return Ok(TransferTeamOwnershipResponse::Forbidden(PlainText(
                "only the team's owner can transfer ownership".into(),
            )));
        }
        // Always `Some` here — `caller_is_team_owner` already confirmed it.
        let from = caller_team_membership(&agg, &uid).expect("caller is the owner, just checked");
        let Some(to) = agg
            .members
            .iter()
            .find(|m| m.membership_id == input.member_id)
        else {
            return Ok(TransferTeamOwnershipResponse::NotFound(PlainText(
                "member not found".into(),
            )));
        };
        if to.membership_id == from.membership_id {
            return Ok(TransferTeamOwnershipResponse::ValidationError(PlainText(
                "already the owner".into(),
            )));
        }
        let to_is_accepted = to.user_id.is_some()
            && to
                .invitation
                .as_ref()
                .is_none_or(|inv| inv.status == "accepted");
        if !to_is_accepted {
            return Ok(TransferTeamOwnershipResponse::ValidationError(PlainText(
                "ownership can only go to an accepted member".into(),
            )));
        }

        dao.transfer_team_ownership(&team_id, &from.membership_id, &to.membership_id)
            .await
            .map_err(dao_internal)?;
        Ok(TransferTeamOwnershipResponse::Ok)
    }

    #[oai(path = "/matches/:match_id/invitations", method = "post")]
    async fn add_match_invitations(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<AddInvitationsInput>,
    ) -> Result<AddInvitationsResponse> {
        info!("Inviting to match {match_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        // Match must exist.
        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(AddInvitationsResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        // Joining your own match goes through the join endpoint, not an invite.
        if input.invited_user_ids.contains(&uid) {
            return Ok(AddInvitationsResponse::BadRequest(PlainText(
                "you can't invite yourself to a match; join it instead".into(),
            )));
        }

        // A match admin may invite anyone, to any side (or unassigned); a
        // side admin may only invite to their own side.
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            let own_side = caller_side_admin_side_id(&agg.match_, &uid);
            if own_side.is_none() || input.side_id.as_deref() != own_side {
                return Ok(AddInvitationsResponse::Forbidden(PlainText(
                    "only a match admin, or a side admin inviting to their own side, can invite \
                     people to this match"
                        .into(),
                )));
            }
        }

        // If a side was named, it must be one of this match's sides.
        if let Some(side_id) = &input.side_id
            && !agg.sides.iter().any(|s| &s.side_id == side_id)
        {
            return Ok(AddInvitationsResponse::NotFound(PlainText(
                "side is not part of this match".into(),
            )));
        }

        // Each invitee gets both a roster slot (with an embedded invitation) and
        // a standalone invitation, exactly like a create-time invite — so they
        // show up on the match roster immediately, pre-assigned to `side_id` if
        // given. `build_invited_player` mints the ids and tokens.
        let now = now_iso();
        let invitees = input
            .invited_user_ids
            .iter()
            .map(|u| (Some(u.clone()), None))
            .chain(
                input
                    .invited_external_names
                    .iter()
                    .map(|n| (None, Some(n.clone()))),
            );

        let reserve_spot = input.reserve_spot.unwrap_or(false);
        let mut created = Vec::new();
        for (user_id, display_name) in invitees {
            let (player, invitation) = build_invited_player(
                &match_id,
                &agg.match_.name,
                &uid,
                input.side_id.clone(),
                user_id,
                display_name,
                reserve_spot,
                &now,
            );
            // A reserving invite takes a roster spot immediately, so it needs
            // the same headcount bump an ad-hoc organiser add gets — uncapped,
            // same as that add (see `Dao::add_match_player_tx`'s doc comment).
            // A non-reserving invite is unchanged: a bare put, no spot taken.
            if reserve_spot {
                dao.add_match_player_tx(&match_id, &player)
                    .await
                    .map_err(dao_internal)?;
            } else {
                dao.put_match_player(&match_id, &player)
                    .await
                    .map_err(dao_internal)?;
            }
            dao.create_invitation(&invitation)
                .await
                .map_err(dao_internal)?;
            created.push(invitation_from_record(&invitation));
        }
        // New roster slots move players onto sides — refresh each side's
        // cached roster preview (see `PATCH /matches/:match_id`'s roster
        // block for the same call).
        if !created.is_empty() {
            dao.refresh_side_roster_previews(&match_id)
                .await
                .map_err(dao_internal)?;
        }

        // Roster/player writes don't trigger the stream (only `#META` does), so
        // touch the match meta to re-run fan-out / search indexing with the new
        // roster. Re-writing `name` to its current value is a real write to the
        // item (an all-`None` update would no-op), so it emits a stream record.
        if !created.is_empty() {
            dao.update_match_meta(
                &match_id,
                Some(&agg.match_.name),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                &[],
                &[],
            )
            .await
            .map_err(dao_internal)?;
        }

        Ok(AddInvitationsResponse::Invitations(Json(created)))
    }

    /// Create a match join link.
    ///
    /// Mint a shareable, many-use join link for a match. Unlike
    /// `POST /matches/:id/invitations` (single-use, pre-bound to one named
    /// person), the same link's token may be used by any number of different
    /// people, bounded only by the match's own capacity — see
    /// `POST /matches/:id/join`.
    #[oai(path = "/matches/:match_id/join-links", method = "post")]
    async fn create_join_link(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<CreateJoinLinkInput>,
    ) -> Result<CreateJoinLinkResponse> {
        info!("Creating join link for match {match_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(CreateJoinLinkResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(CreateJoinLinkResponse::Forbidden(PlainText(
                "only a match admin can create a join link".into(),
            )));
        }

        if let Some(ids) = &input.scope.side_ids {
            if let Some(bad) = ids
                .iter()
                .find(|sid| !agg.sides.iter().any(|s| &s.side_id == *sid))
            {
                return Ok(CreateJoinLinkResponse::ValidationError(PlainText(format!(
                    "side `{bad}` is not part of this match"
                ))));
            }
            // An empty list means "no side is allowed" (force-unassigned —
            // see `JoinLinkScope`'s doc comment); without unassigned also
            // available, this link could never resolve to anything. Checked
            // against the *effective* (match-capped) availability, not just
            // this link's own `allow_unassigned` — a link that only declares
            // it truthfully but the match's own `allow_unassigned` caps away
            // would be just as dead-on-arrival, silently.
            if ids.is_empty() && !(input.scope.allow_unassigned && agg.match_.allow_unassigned) {
                return Ok(CreateJoinLinkResponse::ValidationError(PlainText(
                    "this link would never be joinable — allow at least one side, or unassigned \
                     (the match itself must also allow unassigned)"
                        .into(),
                )));
            }
        }

        let now = now_iso();
        let link = dao::records::JoinLinkRecord {
            id: new_id(),
            token: new_id(),
            context: dao::records::InvitationContextRecord::Match {
                match_id: match_id.clone(),
                match_name: agg.match_.name.clone(),
            },
            scope: join_link_scope_to_record(&input.scope),
            created_by_user_id: uid,
            created_at: now,
            revoked_at: None,
        };
        dao.create_join_link(&link).await.map_err(dao_internal)?;

        Ok(CreateJoinLinkResponse::JoinLink(Json(
            join_link_from_record(&link),
        )))
    }

    /// List a match's join links, newest first.
    #[oai(path = "/matches/:match_id/join-links", method = "get")]
    async fn list_join_links(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListJoinLinksResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(ListJoinLinksResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(ListJoinLinksResponse::Forbidden(PlainText(
                "only a match admin can list this match's join links".into(),
            )));
        }

        // A single page is plenty — a match realistically has a handful of
        // links at most; add cursor pagination to the response if that stops
        // holding.
        let page = dao
            .list_match_join_links(&match_id, None, 100)
            .await
            .map_err(dao_internal)?;
        Ok(ListJoinLinksResponse::JoinLinks(Json(
            page.items.iter().map(join_link_from_record).collect(),
        )))
    }

    /// Revoke a join link.
    ///
    /// Soft — the link stops accepting new joins, but players who already
    /// joined through it stay on the roster.
    #[oai(
        path = "/matches/:match_id/join-links/:join_link_id",
        method = "delete"
    )]
    async fn revoke_join_link(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(join_link_id): Path<String>,
    ) -> Result<RevokeJoinLinkResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(RevokeJoinLinkResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(RevokeJoinLinkResponse::Forbidden(PlainText(
                "only a match admin can revoke this match's join links".into(),
            )));
        }

        match dao
            .get_join_link(&join_link_id)
            .await
            .map_err(dao_internal)?
        {
            Some(link) if matches!(&link.context, dao::records::InvitationContextRecord::Match { match_id: m, .. } if m == &match_id) =>
                {}
            _ => {
                return Ok(RevokeJoinLinkResponse::NotFound(PlainText(
                    "join link not found".into(),
                )));
            }
        }

        dao.revoke_join_link(&join_link_id, &now_iso())
            .await
            .map_err(|e| match e {
                dao::DaoError::NotFound(_) => {
                    Error::from_string("join link not found", StatusCode::NOT_FOUND)
                }
                other => dao_internal(other),
            })?;
        Ok(RevokeJoinLinkResponse::Ok)
    }

    /// Preview a join link by token.
    ///
    /// Public, unauthenticated preview of a join link — same shape of
    /// exception as `GET /invitations/by-token/:token`: a link has to be
    /// previewable before the holder has signed in. Enough for a client to
    /// render "Join Sunday 5-a-side (Team A) — 6/10 joined".
    #[oai(path = "/join-links/by-token/:token", method = "get")]
    async fn get_join_link_preview(
        &self,
        Data(dao): Data<&dao::Dao>,
        Path(token): Path<String>,
    ) -> Result<GetJoinLinkPreviewResponse> {
        let link = match dao
            .get_join_link_by_token(&token)
            .await
            .map_err(dao_internal)?
        {
            Some(l) if l.revoked_at.is_none() => l,
            _ => {
                return Ok(GetJoinLinkPreviewResponse::NotFound(PlainText(
                    "no join link matches that token".into(),
                )));
            }
        };
        let dao::records::InvitationContextRecord::Match {
            match_id,
            match_name,
        } = &link.context
        else {
            return Ok(GetJoinLinkPreviewResponse::NotFound(PlainText(
                "no join link matches that token".into(),
            )));
        };
        let Some(agg) = dao.get_match(match_id).await.map_err(dao_internal)? else {
            return Ok(GetJoinLinkPreviewResponse::NotFound(PlainText(
                "no join link matches that token".into(),
            )));
        };

        Ok(GetJoinLinkPreviewResponse::Preview(Json(JoinLinkPreview {
            match_id: match_id.clone(),
            match_name: match_name.clone(),
            starts_at: mapping::parse_ts(&agg.match_.starts_at),
            scope: join_link_scope_from_record(&link.scope),
            total_player_count: agg.match_.total_player_count as u32,
            max_players: agg.effective_max_players(),
            ranked: agg.match_.ranked,
            rating_ladder: rating_ladder(&agg.match_),
        })))
    }

    /// Join a match.
    ///
    /// Join a match — via a join link's token, or (omitting `token`)
    /// team-roster self-join, resolved via `caller_team_join_sides`. Both
    /// branches share this same capacity-checked primitive from here on.
    #[oai(path = "/matches/:match_id/join", method = "post")]
    async fn join_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<JoinMatchInput>,
    ) -> Result<JoinMatchResponse> {
        info!("Joining match {match_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(JoinMatchResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        if caller_is_participant(&agg.players, &uid) {
            return Ok(JoinMatchResponse::Conflict(Json(
                RosterConflict::already_on_roster("you're already on this match's roster"),
            )));
        }

        // Two ways in: a join-link token, or (no token) team self-join —
        // an accepted member of a side's team, where that side has opted
        // into it (`MatchSide.team_join_enabled`). Either way resolves to
        // the same `JoinScope`, so everything from here on (side
        // resolution, capacity, the actual write) is shared.
        let (scope, joined_via) = match &input.token {
            Some(token) => {
                let link = match dao
                    .get_join_link_by_token(token)
                    .await
                    .map_err(dao_internal)?
                {
                    Some(l) if l.revoked_at.is_none() => l,
                    _ => {
                        return Ok(JoinMatchResponse::NotFound(PlainText(
                            "join link not found".into(),
                        )));
                    }
                };
                match &link.context {
                    dao::records::InvitationContextRecord::Match { match_id: m, .. }
                        if m == &match_id => {}
                    _ => {
                        return Ok(JoinMatchResponse::NotFound(PlainText(
                            "join link not found".into(),
                        )));
                    }
                }
                let scope = join_scope_from_link(&link, agg.match_.allow_unassigned);
                let joined_via = dao::records::JoinSourceRecord::Link {
                    link_id: link.id.clone(),
                };
                (scope, joined_via)
            }
            None => {
                let eligible = caller_team_join_sides(dao, &agg, &uid).await?;
                if !eligible.is_empty() {
                    let scope = JoinScope {
                        allowed_side_ids: Some(eligible),
                        allow_unassigned: agg.match_.allow_unassigned,
                    };
                    (scope, dao::records::JoinSourceRecord::SelfServe)
                } else if let Some(scope) = open_join_individual_scope(&agg) {
                    (scope, dao::records::JoinSourceRecord::Open)
                } else {
                    return Ok(JoinMatchResponse::ValidationError(PlainText(
                        "you're not eligible to join this match directly — ask for a join link \
                         or invite instead"
                            .into(),
                    )));
                }
            }
        };
        let is_open_join = matches!(joined_via, dao::records::JoinSourceRecord::Open);

        let target_side_id = match resolve_join_target(&scope, input.side_id.as_deref(), &agg.sides)
        {
            Ok(t) => t,
            Err(msg) => return Ok(JoinMatchResponse::ValidationError(PlainText(msg))),
        };

        if is_open_join {
            // `open_join_individual_scope` only ever offers a target
            // (side or unassigned) that has an effective policy, so this
            // is safe. Checked against the *resolved* target rather than
            // up front, since under `PerSide` each candidate side can carry
            // different rules/approval.
            let policy = open_join_effective_policy(&agg, target_side_id.as_deref())
                .expect("a resolved open-join target always has an effective policy");
            if policy.requires_approval {
                return Ok(JoinMatchResponse::ValidationError(PlainText(
                    "this match asks you to request to join first — see \
                     POST /matches/:match_id/join-requests"
                        .into(),
                )));
            }
            if let Some(reason) =
                caller_meets_eligibility_rules(dao, policy.rules, &agg, &uid).await?
            {
                return Ok(JoinMatchResponse::ValidationError(PlainText(reason)));
            }
        }

        // Capacity, checked here for a precise error; `Dao::join_match_tx`/
        // `Dao::join_open_match_tx` re-checks atomically as the last-moment
        // race guard (its own doc comment covers why the split). An open
        // join additionally respects the open/ringer-specific caps, via
        // `open_full_reason`.
        let effective_max = agg.effective_max_players();
        let full = if is_open_join {
            let max_open_spots = agg.match_.open_join.as_ref().map(open_join_max_open_spots);
            open_full_reason(&agg, target_side_id.as_deref(), max_open_spots.flatten())
        } else {
            full_reason(&agg, target_side_id.as_deref())
        };
        if let Some((kind, message)) = full {
            return Ok(JoinMatchResponse::Conflict(Json(RosterConflict {
                kind,
                message: message.into(),
            })));
        }

        let target_side = target_side_id
            .as_ref()
            .and_then(|sid| agg.sides.iter().find(|s| &s.side_id == sid));

        let player = dao::records::MatchPlayerRecord {
            player_id: new_id(),
            user_id: Some(uid.clone()),
            display_name: None,
            side_id: target_side_id.clone(),
            is_member_of_team: None,
            invitation: None,
            joined_via: Some(joined_via),
        };

        let join_result = if is_open_join {
            let max_open_spots = agg
                .match_
                .open_join
                .as_ref()
                .and_then(open_join_max_open_spots);
            let side_max_open_spots = target_side.and_then(|s| s.max_open_spots);
            dao.join_open_match_tx(
                &match_id,
                &player,
                target_side.and_then(|s| s.max_players),
                effective_max,
                side_max_open_spots,
                max_open_spots,
                &agg.match_.starts_at,
                &now_iso(),
            )
            .await
        } else {
            dao.join_match_tx(
                &match_id,
                &player,
                target_side.and_then(|s| s.max_players),
                effective_max,
                &agg.match_.starts_at,
                &now_iso(),
            )
            .await
        };
        if let Err(e) = join_result {
            return match e {
                // The atomic guard caught a race the pre-check above missed —
                // capacity changed underneath it (the player put's own
                // condition, keyed on a fresh id, effectively never fails, so
                // this is always the cap `ADD` guard). Re-classify from a
                // fresh read rather than guessing; `MatchFull` is the honest
                // fallback if the match vanished entirely in between.
                dao::DaoError::Conflict(_) => {
                    let fresh = dao.get_match(&match_id).await.map_err(dao_internal)?;
                    let (kind, message) = fresh
                        .as_ref()
                        .and_then(|agg| match (is_open_join, agg.match_.open_join.as_ref()) {
                            (true, Some(scope)) => open_full_reason(
                                agg,
                                target_side_id.as_deref(),
                                open_join_max_open_spots(scope),
                            ),
                            (true, None) => None,
                            (false, _) => full_reason(agg, target_side_id.as_deref()),
                        })
                        .unwrap_or((RosterConflictKind::MatchFull, "this match is full"));
                    Ok(JoinMatchResponse::Conflict(Json(RosterConflict {
                        kind,
                        message: message.into(),
                    })))
                }
                other => Err(dao_internal(other)),
            };
        }

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(JoinMatchResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        let tournaments = tournaments_for_matches(dao, [&agg.match_]).await?;
        let mut m = match_from_records(&agg.match_, &agg.sides, &agg.players, false, &tournaments);
        m.viewer_role =
            caller_match_authority_role(&agg.match_, &uid).map(match_player_role_from_record);
        sign_match_headers(assets, &mut m);
        let m = self.hydrate_match(dao, m).await?;
        Ok(JoinMatchResponse::Match(Json(m)))
    }

    /// Transfer match ownership.
    ///
    /// Transfer match ownership — owner-only, mirrors `POST
    /// /teams/:team_id/transfer-ownership` exactly. Ownership can only
    /// transfer *to* an accepted roster player (never to a non-playing
    /// organiser). `created_by_user_id` is unaffected — see its own doc
    /// comment for why it's a separate, immutable concept.
    #[oai(path = "/matches/:match_id/transfer-ownership", method = "post")]
    async fn transfer_match_ownership(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<TransferMatchOwnershipInput>,
    ) -> Result<TransferMatchOwnershipResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(TransferMatchOwnershipResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_owner(&agg, &uid) {
            return Ok(TransferMatchOwnershipResponse::Forbidden(PlainText(
                "only the current owner can transfer ownership".into(),
            )));
        }
        let Some(to) = agg.players.iter().find(|p| p.player_id == input.player_id) else {
            return Ok(TransferMatchOwnershipResponse::NotFound(PlainText(
                "player not found".into(),
            )));
        };
        if to.user_id.as_deref() == Some(uid.as_str()) {
            return Ok(TransferMatchOwnershipResponse::ValidationError(PlainText(
                "already the owner".into(),
            )));
        }
        let to_is_accepted = to.user_id.is_some()
            && to
                .invitation
                .as_ref()
                .is_none_or(|inv| inv.status == "accepted");
        if !to_is_accepted {
            return Ok(TransferMatchOwnershipResponse::ValidationError(PlainText(
                "ownership can only go to an accepted player".into(),
            )));
        }
        // `to_is_accepted` guarantees `to.user_id` is `Some` — `authority` is
        // keyed by user id, so a transfer target always needs one.
        let to_uid = to.user_id.clone().expect("to_is_accepted checked this");

        dao.transfer_match_ownership(&match_id, &uid, &to_uid)
            .await
            .map_err(dao_internal)?;
        Ok(TransferMatchOwnershipResponse::Ok)
    }

    /// Promote a player to admin, or demote an admin back to a plain player.
    ///
    /// Match-admin only (see `caller_is_match_admin`). Can't be used to set
    /// or remove the `Owner` role, or to change the current owner's own
    /// role — `POST /matches/:match_id/transfer-ownership` is the only way
    /// either of those moves.
    #[oai(path = "/matches/:match_id/players/:player_id/role", method = "post")]
    async fn set_match_player_role(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(player_id): Path<String>,
        input: Json<SetMatchPlayerRoleInput>,
    ) -> Result<SetMatchPlayerRoleResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        let role = input.0.role;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetMatchPlayerRoleResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(SetMatchPlayerRoleResponse::Forbidden(PlainText(
                "only a match admin can change a player's role".into(),
            )));
        }
        if role == MatchPlayerRole::Owner {
            return Ok(SetMatchPlayerRoleResponse::ValidationError(PlainText(
                "transfer ownership instead of setting the owner role here".into(),
            )));
        }
        let Some(target) = agg.players.iter().find(|p| p.player_id == player_id) else {
            return Ok(SetMatchPlayerRoleResponse::NotFound(PlainText(
                "player not found".into(),
            )));
        };
        let Some(target_uid) = target.user_id.as_deref() else {
            return Ok(SetMatchPlayerRoleResponse::ValidationError(PlainText(
                "this player isn't linked to an account, so they can't hold a role".into(),
            )));
        };
        if caller_match_authority_role(&agg.match_, target_uid)
            == Some(dao::records::MatchPlayerRole::Owner)
        {
            return Ok(SetMatchPlayerRoleResponse::ValidationError(PlainText(
                "transfer ownership instead of changing the owner's role".into(),
            )));
        }

        let new_role = match role {
            MatchPlayerRole::Admin => Some(dao::records::MatchPlayerRole::Admin),
            _ => None,
        };
        dao.set_match_player_role(&match_id, target_uid, new_role)
            .await
            .map_err(dao_internal)?;
        Ok(SetMatchPlayerRoleResponse::Ok)
    }

    /// Set a match's open-join ("ringers") scope.
    ///
    /// Match-admin only. Replaces any existing scope wholesale — see
    /// `OpenJoinScopeInput`'s doc comment for what each mode means.
    ///
    /// Under `match_wide`, opening a match this way doesn't by itself make
    /// any side joinable: `PUT /matches/:match_id/sides/:side_id/open-join`
    /// still has to enable ringers on at least one side (or the match has to
    /// allow unassigned) for `audience: individuals`/`both` to have any
    /// effect. Under `per_side`, the same endpoint sets each side's own
    /// policy directly instead.
    #[oai(path = "/matches/:match_id/open-join", method = "put")]
    async fn set_open_join_policy(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<OpenJoinScopeInput>,
    ) -> Result<SetOpenJoinPolicyResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetOpenJoinPolicyResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(SetOpenJoinPolicyResponse::Forbidden(PlainText(
                "only a match admin can set the open-join scope".into(),
            )));
        }

        let record = match (input.mode, input.policy) {
            (OpenJoinScopeKind::MatchWide, Some(policy)) => {
                dao::records::OpenJoinScopeRecord::MatchWide(mapping::open_join_policy_to_record(
                    &policy,
                ))
            }
            (OpenJoinScopeKind::MatchWide, None) => {
                return Ok(SetOpenJoinPolicyResponse::ValidationError(PlainText(
                    "mode: match_wide needs a policy".into(),
                )));
            }
            (OpenJoinScopeKind::PerSide, _) => dao::records::OpenJoinScopeRecord::PerSide,
        };
        dao.set_match_open_join_policy(&match_id, Some(&record))
            .await
            .map_err(dao_internal)?;
        Ok(SetOpenJoinPolicyResponse::Scope(Json(
            mapping::open_join_scope_from_record(&record),
        )))
    }

    /// Close a match back to invite/link/team-only.
    ///
    /// Match-admin only. Idempotent — clearing an already-closed match is a
    /// no-op success. Doesn't touch any side's ringer settings or disturb
    /// anyone already seated via the open-join path; it only stops new
    /// open/ringer arrivals.
    #[oai(path = "/matches/:match_id/open-join", method = "delete")]
    async fn clear_open_join_policy(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ClearOpenJoinPolicyResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(ClearOpenJoinPolicyResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(ClearOpenJoinPolicyResponse::Forbidden(PlainText(
                "only a match admin can clear the open-join policy".into(),
            )));
        }

        dao.set_match_open_join_policy(&match_id, None)
            .await
            .map_err(dao_internal)?;
        Ok(ClearOpenJoinPolicyResponse::Ok)
    }

    /// Open or close one side to individual ringers.
    ///
    /// Match-admin only. See `SideOpenJoinInput`'s doc comment — settable
    /// independently of the match's own open-join scope, but which of
    /// `enabled`/`side_policy` applies depends on that scope (`match_wide`
    /// or `per_side`).
    #[oai(path = "/matches/:match_id/sides/:side_id/open-join", method = "put")]
    async fn set_side_open_join(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(side_id): Path<String>,
        input: Json<SideOpenJoinInput>,
    ) -> Result<SetSideOpenJoinResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetSideOpenJoinResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_can_manage_side(dao, &agg, &side_id, &uid).await? {
            return Ok(SetSideOpenJoinResponse::Forbidden(PlainText(
                "only a match admin, or this side's own admin, can change its ringer settings"
                    .into(),
            )));
        }
        if !agg.sides.iter().any(|s| s.side_id == side_id) {
            return Ok(SetSideOpenJoinResponse::NotFound(PlainText(
                "side not found".into(),
            )));
        }

        let per_side_policy = input
            .side_policy
            .as_ref()
            .map(mapping::side_open_join_policy_to_record);
        let setting = match agg.match_.open_join.as_ref() {
            Some(dao::records::OpenJoinScopeRecord::PerSide) => {
                dao::open_join::SideOpenJoinSetting::Policy(per_side_policy.as_ref())
            }
            _ => dao::open_join::SideOpenJoinSetting::Enabled(input.enabled),
        };
        dao.set_side_open_join_settings(&match_id, &side_id, setting, input.max_open_spots)
            .await
            .map_err(dao_internal)?;
        Ok(SetSideOpenJoinResponse::Ok)
    }

    /// Replace the set of `MatchPlayerRole::SideAdmin` grants for one side.
    ///
    /// Match-admin only — granting the role itself isn't delegated to a
    /// side admin, unlike the side's own ringer settings and invites (see
    /// `caller_can_manage_side`). A granted user doesn't need to be on the
    /// side, or on the roster at all — see `MatchRecord::side_authority`'s
    /// doc comment.
    #[oai(path = "/matches/:match_id/sides/:side_id/admins", method = "put")]
    async fn set_side_admins(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(side_id): Path<String>,
        input: Json<SetSideAdminsInput>,
    ) -> Result<SetSideAdminsResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(SetSideAdminsResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(SetSideAdminsResponse::Forbidden(PlainText(
                "only a match admin can change a side's admins".into(),
            )));
        }
        if !agg.sides.iter().any(|s| s.side_id == side_id) {
            return Ok(SetSideAdminsResponse::NotFound(PlainText(
                "side not found".into(),
            )));
        }

        dao.set_side_admins(&match_id, &side_id, &input.user_ids)
            .await
            .map_err(dao_internal)?;
        Ok(SetSideAdminsResponse::Ok)
    }

    /// Request to join a match through its open-join policy.
    ///
    /// Only for a match whose policy has `requires_approval: true` —
    /// otherwise `POST /matches/:match_id/join` seats the caller directly,
    /// same eligibility rules either way. An admin later approves or
    /// declines via `POST .../join-requests/:user_id/approve|decline`.
    #[oai(path = "/matches/:match_id/join-requests", method = "post")]
    async fn create_join_request(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<JoinRequestInput>,
    ) -> Result<CreateJoinRequestResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(CreateJoinRequestResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if caller_is_participant(&agg.players, &uid) {
            return Ok(CreateJoinRequestResponse::Conflict(PlainText(
                "you're already on this match's roster".into(),
            )));
        }
        let Some(scope) = open_join_individual_scope(&agg) else {
            return Ok(CreateJoinRequestResponse::ValidationError(PlainText(
                "this match isn't open for individuals to join".into(),
            )));
        };
        let side_id = match resolve_join_target(&scope, input.side_id.as_deref(), &agg.sides) {
            Ok(t) => t,
            Err(msg) => return Ok(CreateJoinRequestResponse::ValidationError(PlainText(msg))),
        };
        // Checked against the *resolved* target, not up front — under
        // `PerSide` each candidate side can carry different rules/approval.
        let policy = open_join_effective_policy(&agg, side_id.as_deref())
            .expect("a resolved open-join target always has an effective policy");
        if !policy.requires_approval {
            return Ok(CreateJoinRequestResponse::ValidationError(PlainText(
                "this match doesn't need a request — join it directly instead".into(),
            )));
        }
        if let Some(reason) = caller_meets_eligibility_rules(dao, policy.rules, &agg, &uid).await? {
            return Ok(CreateJoinRequestResponse::ValidationError(PlainText(
                reason,
            )));
        }

        let request = dao::records::MatchJoinRequestRecord {
            user_id: uid.clone(),
            side_id,
            requested_at: now_iso(),
            status: "pending".into(),
            decided_at: None,
            decided_by_user_id: None,
        };
        if let Err(e) = dao.create_join_request_tx(&match_id, &request).await {
            return match e {
                dao::DaoError::Conflict(msg) => {
                    Ok(CreateJoinRequestResponse::Conflict(PlainText(msg)))
                }
                other => Err(dao_internal(other)),
            };
        }

        let users = dao
            .batch_get_users(std::slice::from_ref(&uid))
            .await
            .map_err(dao_internal)?;
        Ok(CreateJoinRequestResponse::Request(Json(
            mapping::join_request_response(&request, &users),
        )))
    }

    /// List a match's join requests, oldest-requested first.
    ///
    /// Match-admin only.
    #[oai(path = "/matches/:match_id/join-requests", method = "get")]
    async fn list_join_requests(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListJoinRequestsResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(ListJoinRequestsResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(ListJoinRequestsResponse::Forbidden(PlainText(
                "only a match admin can see this match's join requests".into(),
            )));
        }

        let requests = dao
            .list_join_requests(&match_id)
            .await
            .map_err(dao_internal)?;
        let user_ids: Vec<String> = requests.iter().map(|r| r.user_id.clone()).collect();
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;
        let out = requests
            .iter()
            .map(|r| mapping::join_request_response(r, &users))
            .collect();
        Ok(ListJoinRequestsResponse::Requests(Json(out)))
    }

    /// Approve a pending join request.
    ///
    /// Match-admin only. Seats the requester atomically with marking the
    /// request `Approved` — see `Dao::approve_join_request_tx`'s doc
    /// comment. `Conflict` if a cap has been reached since the caller's own
    /// read, or the request is no longer pending.
    #[oai(
        path = "/matches/:match_id/join-requests/:user_id/approve",
        method = "post"
    )]
    async fn approve_join_request(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<DecideJoinRequestResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(DecideJoinRequestResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(DecideJoinRequestResponse::Forbidden(PlainText(
                "only a match admin can decide a join request".into(),
            )));
        }
        let Some(request) = dao
            .get_join_request(&match_id, &user_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(DecideJoinRequestResponse::NotFound(PlainText(
                "no such join request".into(),
            )));
        };
        if request.status != "pending" {
            return Ok(DecideJoinRequestResponse::Conflict(Json(
                RosterConflict::already_on_roster("this request is no longer pending"),
            )));
        }

        let max_open_spots = agg
            .match_
            .open_join
            .as_ref()
            .and_then(open_join_max_open_spots);
        if let Some((kind, message)) =
            open_full_reason(&agg, request.side_id.as_deref(), max_open_spots)
        {
            return Ok(DecideJoinRequestResponse::Conflict(Json(RosterConflict {
                kind,
                message: message.into(),
            })));
        }
        // Nothing is gated on rating consent any more (see
        // `move_in_from_waitlist`'s own comment on this), and a join
        // request always names a real account
        // (`MatchJoinRequestRecord`'s doc comment), so the one rule that
        // survives elsewhere — no guests in a ranked match — cannot fire
        // here either.

        let target_side = request
            .side_id
            .as_ref()
            .and_then(|sid| agg.sides.iter().find(|s| &s.side_id == sid));
        let player = dao::records::MatchPlayerRecord {
            player_id: new_id(),
            user_id: Some(request.user_id.clone()),
            display_name: None,
            side_id: request.side_id.clone(),
            is_member_of_team: None,
            invitation: None,
            joined_via: Some(dao::records::JoinSourceRecord::Open),
        };
        let now = now_iso();
        if let Err(e) = dao
            .approve_join_request_tx(
                &match_id,
                &user_id,
                &uid,
                &now,
                &player,
                target_side.and_then(|s| s.max_players),
                agg.effective_max_players(),
                target_side.and_then(|s| s.max_open_spots),
                max_open_spots,
                &agg.match_.starts_at,
                &now,
            )
            .await
        {
            return match e {
                dao::DaoError::Conflict(_) => {
                    let fresh = dao.get_match(&match_id).await.map_err(dao_internal)?;
                    let (kind, message) = fresh
                        .as_ref()
                        .and_then(|agg| match agg.match_.open_join.as_ref() {
                            Some(scope) => open_full_reason(
                                agg,
                                request.side_id.as_deref(),
                                open_join_max_open_spots(scope),
                            ),
                            None => None,
                        })
                        .unwrap_or((RosterConflictKind::MatchFull, "this match is full"));
                    Ok(DecideJoinRequestResponse::Conflict(Json(RosterConflict {
                        kind,
                        message: message.into(),
                    })))
                }
                other => Err(dao_internal(other)),
            };
        }

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(DecideJoinRequestResponse::Ok)
    }

    /// Decline a pending join request.
    ///
    /// Match-admin only. A soft status update — same convention as
    /// revoking a join link.
    #[oai(
        path = "/matches/:match_id/join-requests/:user_id/decline",
        method = "post"
    )]
    async fn decline_join_request(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<DecideJoinRequestResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(DecideJoinRequestResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(DecideJoinRequestResponse::Forbidden(PlainText(
                "only a match admin can decide a join request".into(),
            )));
        }

        match dao
            .decline_join_request(&match_id, &user_id, &uid, &now_iso())
            .await
        {
            Ok(()) => Ok(DecideJoinRequestResponse::Ok),
            Err(dao::DaoError::Conflict(msg)) => Ok(DecideJoinRequestResponse::Conflict(Json(
                RosterConflict::already_on_roster(msg),
            ))),
            Err(other) => Err(dao_internal(other)),
        }
    }

    /// Leave a match.
    ///
    /// Leave a match the caller is an accepted player on. Mirrors `POST
    /// /teams/:team_id/leave` exactly: the owner can't leave this way —
    /// `POST /matches/:match_id/transfer-ownership` first, which hands the
    /// role to someone else and demotes the caller to admin, at which point
    /// this works. Without that block a leaving owner would take the role
    /// with them, leaving the match permanently ownerless. This is the one
    /// action left to a plain player once they're no longer able to edit the
    /// match, manage its roster, or record its result themselves.
    #[oai(path = "/matches/:match_id/leave", method = "post")]
    async fn leave_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<LeaveMatchResponse> {
        info!("Leaving match {match_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(LeaveMatchResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        let Some(player) = caller_match_membership(&agg.players, &uid) else {
            return Ok(LeaveMatchResponse::NotFound(PlainText(
                "you're not a player on this match".into(),
            )));
        };
        if caller_match_authority_role(&agg.match_, &uid)
            == Some(dao::records::MatchPlayerRole::Owner)
        {
            return Ok(LeaveMatchResponse::ValidationError(PlainText(
                "transfer ownership to someone else before leaving".into(),
            )));
        }

        dao.remove_match_players(&match_id, std::slice::from_ref(player))
            .await
            .map_err(dao_internal)?;
        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(LeaveMatchResponse::Ok)
    }

    /// Join a match's waitlist.
    ///
    /// Queue for a spot on a match/side that isn't free right now — see
    /// `WaitlistJoinResponse`'s doc comment.
    #[oai(path = "/matches/:match_id/waitlist/join", method = "post")]
    async fn waitlist_join(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<membership::JoinMatchInput>,
    ) -> Result<WaitlistJoinResponse> {
        info!("Joining match {match_id}'s waitlist");
        let uid = self.require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(WaitlistJoinResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        if caller_is_participant(&agg.players, &uid) {
            return Ok(WaitlistJoinResponse::Conflict(PlainText(
                "you're already on this match's roster".into(),
            )));
        }

        let now = now_iso();

        // A pending invitation to this match is accepted in the same step,
        // onto the invitation's own side — a token/side_id in the input is
        // only relevant for the self-serve path below.
        let pending_invite = agg.players.iter().find(|p| {
            p.user_id.as_deref() == Some(uid.as_str())
                && p.invitation
                    .as_ref()
                    .is_some_and(|inv| inv.status == "pending")
        });
        let entry = if let Some(player) = pending_invite {
            let invitation_id = player
                .invitation
                .as_ref()
                .expect("just matched Some")
                .id
                .clone();
            let entry = dao::records::MatchWaitlistEntryRecord {
                user_id: uid.clone(),
                side_id: player.side_id.clone(),
                waitlisted_at: now.clone(),
                invitation_id: Some(invitation_id.clone()),
            };
            match dao
                .accept_invitation_onto_waitlist_tx(&invitation_id, &uid, &now, &now, &entry)
                .await
            {
                Ok(_) => entry,
                Err(dao::DaoError::NotFound(_)) => {
                    return Ok(WaitlistJoinResponse::NotFound(PlainText(
                        "invitation not found".into(),
                    )));
                }
                Err(dao::DaoError::Conflict(msg)) => {
                    return Ok(WaitlistJoinResponse::Conflict(PlainText(msg)));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        } else {
            // Self-serve: the same join-link / team-eligibility scope
            // resolution `join_match` uses, minus the capacity check.
            let scope = match &input.token {
                Some(token) => {
                    let link = match dao
                        .get_join_link_by_token(token)
                        .await
                        .map_err(dao_internal)?
                    {
                        Some(l) if l.revoked_at.is_none() => l,
                        _ => {
                            return Ok(WaitlistJoinResponse::NotFound(PlainText(
                                "join link not found".into(),
                            )));
                        }
                    };
                    match &link.context {
                        dao::records::InvitationContextRecord::Match { match_id: m, .. }
                            if m == &match_id => {}
                        _ => {
                            return Ok(WaitlistJoinResponse::NotFound(PlainText(
                                "join link not found".into(),
                            )));
                        }
                    }
                    join_scope_from_link(&link, agg.match_.allow_unassigned)
                }
                None => {
                    let eligible = caller_team_join_sides(dao, &agg, &uid).await?;
                    if eligible.is_empty() {
                        return Ok(WaitlistJoinResponse::ValidationError(PlainText(
                            "you're not eligible to join this match directly — ask for a join \
                             link or invite instead"
                                .into(),
                        )));
                    }
                    JoinScope {
                        allowed_side_ids: Some(eligible),
                        allow_unassigned: agg.match_.allow_unassigned,
                    }
                }
            };
            let target_side_id =
                match resolve_join_target(&scope, input.side_id.as_deref(), &agg.sides) {
                    Ok(t) => t,
                    Err(msg) => return Ok(WaitlistJoinResponse::ValidationError(PlainText(msg))),
                };

            let entry = dao::records::MatchWaitlistEntryRecord {
                user_id: uid.clone(),
                side_id: target_side_id,
                waitlisted_at: now.clone(),
                invitation_id: None,
            };
            match dao.waitlist_join_tx(&match_id, &entry).await {
                Ok(()) => entry,
                Err(dao::DaoError::Conflict(msg)) => {
                    return Ok(WaitlistJoinResponse::Conflict(PlainText(msg)));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        };

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;

        let entries = dao.list_waitlist(&match_id).await.map_err(dao_internal)?;
        let position = waitlist_position(&entry, &entries);
        let users = dao
            .batch_get_users(std::slice::from_ref(&uid))
            .await
            .map_err(dao_internal)?;
        Ok(WaitlistJoinResponse::Entry(Json(waitlist_entry_response(
            &entry, position, &users,
        ))))
    }

    /// List a match's waitlist, longest-waiting first.
    #[oai(path = "/matches/:match_id/waitlist", method = "get")]
    async fn get_waitlist(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListWaitlistResponse> {
        self.require_uid(dao, &jwt_data).await?;
        if dao
            .get_match(&match_id)
            .await
            .map_err(dao_internal)?
            .is_none()
        {
            return Ok(ListWaitlistResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        }
        let entries = dao.list_waitlist(&match_id).await.map_err(dao_internal)?;
        let user_ids: Vec<String> = entries.iter().map(|e| e.user_id.clone()).collect();
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;
        let out = entries
            .iter()
            .map(|e| waitlist_entry_response(e, waitlist_position(e, &entries), &users))
            .collect();
        Ok(ListWaitlistResponse::Entries(Json(out)))
    }

    /// Leave a match's waitlist.
    ///
    /// The waiting player themselves, or a match admin, may cancel a
    /// waitlist entry. Idempotent, same as `POST /matches/:match_id/leave`.
    #[oai(path = "/matches/:match_id/waitlist/:user_id", method = "delete")]
    async fn leave_waitlist(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<LeaveWaitlistResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(LeaveWaitlistResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        if uid != user_id && !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(LeaveWaitlistResponse::Forbidden(PlainText(
                "only the waiting player or a match admin can remove a waitlist entry".into(),
            )));
        }

        dao.leave_waitlist(&match_id, &user_id)
            .await
            .map_err(dao_internal)?;
        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(LeaveWaitlistResponse::Ok)
    }

    /// Move a waitlisted player into a real roster spot.
    ///
    /// Admin-only, and only if one is actually free — see
    /// `MoveInFromWaitlistResponse`'s doc comment.
    #[oai(path = "/matches/:match_id/waitlist/:user_id/move-in", method = "post")]
    async fn move_in_from_waitlist(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<MoveInFromWaitlistResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(MoveInFromWaitlistResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(MoveInFromWaitlistResponse::Forbidden(PlainText(
                "only a match admin can move someone in off the waitlist".into(),
            )));
        }
        let Some(entry) = dao
            .get_waitlist_entry(&match_id, &user_id)
            .await
            .map_err(dao_internal)?
        else {
            return Ok(MoveInFromWaitlistResponse::NotFound(PlainText(
                "that user isn't on this match's waitlist".into(),
            )));
        };

        if let Some((kind, message)) = full_reason(&agg, entry.side_id.as_deref()) {
            return Ok(MoveInFromWaitlistResponse::Conflict(Json(RosterConflict {
                kind,
                message: message.into(),
            })));
        }

        // Moving a waiting player into a ranked match used to be refused
        // unless they had opted in, with a profile read of its own to find
        // out — an admin can't consent for somebody else, so an unconsented
        // player stayed waiting. Nothing is gated on consent now, and a
        // waitlist entry always names an account
        // (`MatchWaitlistEntryRecord`), so the only rule that survives
        // elsewhere — no guests in a ranked match — cannot fire here. The
        // check and its read are both gone.

        // A waitlisted player never has a roster row (a pending invitee's
        // placeholder gets deleted, not linked, the moment they land on the
        // waitlist — see `Dao::accept_invitation_items`'s `onto_waitlist`
        // branch) — self-served or invite-derived, moving in always means
        // creating one fresh, atomically with leaving the waitlist (see
        // `Dao::move_in_from_waitlist_tx`; the `full_reason` check just above
        // is the precise error, this is the atomic last-moment guard, same
        // split `join_match` uses).
        let target_side = entry
            .side_id
            .as_deref()
            .and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid));
        let player = dao::records::MatchPlayerRecord {
            player_id: new_id(),
            user_id: Some(entry.user_id.clone()),
            display_name: None,
            side_id: entry.side_id.clone(),
            is_member_of_team: None,
            invitation: None,
            joined_via: Some(dao::records::JoinSourceRecord::Waitlist),
        };
        if let Err(e) = dao
            .move_in_from_waitlist_tx(
                &match_id,
                &player,
                target_side.and_then(|s| s.max_players),
                agg.effective_max_players(),
                &agg.match_.starts_at,
                &now_iso(),
            )
            .await
        {
            return match e {
                dao::DaoError::Conflict(_) => {
                    Ok(MoveInFromWaitlistResponse::Conflict(Json(RosterConflict {
                        kind: RosterConflictKind::SideFull,
                        message: "no free spot".into(),
                    })))
                }
                other => Err(dao_internal(other)),
            };
        }

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(MoveInFromWaitlistResponse::Ok)
    }

    #[oai(path = "/teams/:team_id/invitations", method = "post")]
    async fn add_team_invitations(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        input: Json<AddInvitationsInput>,
    ) -> Result<AddInvitationsResponse> {
        info!("Inviting to team {team_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(AddInvitationsResponse::Forbidden(PlainText(msg)));
        }
        let agg = match dao.get_team(&team_id).await.map_err(dao_internal)? {
            Some(agg) => agg,
            None => {
                return Ok(AddInvitationsResponse::NotFound(PlainText(
                    "team not found".into(),
                )));
            }
        };
        if !caller_can_manage_team(&agg, &uid) {
            return Ok(AddInvitationsResponse::Forbidden(PlainText(
                "only the team's owner or an admin can invite people".into(),
            )));
        }
        let role = input
            .role
            .as_ref()
            .map_or("member", assignable_team_role_str);
        let created = self
            .invite_to_team(
                dao,
                &team_id,
                &agg.team.name,
                &uid,
                &input.invited_user_ids,
                &input.invited_external_names,
                role,
            )
            .await?;
        Ok(AddInvitationsResponse::Invitations(Json(created)))
    }

    /// Invite people to a team: each invitee gets both a pending roster slot
    /// (with an embedded invitation, via `build_invited_team_member`) and a
    /// standalone invitation — exactly like a match invite, so they show up
    /// on the team's member list immediately and `Dao::accept_invitation_tx`
    /// has a roster entry to link on acceptance. Shared by
    /// `add_team_invitations` and `create_team`'s bundled initial invites.
    async fn invite_to_team(
        &self,
        dao: &dao::Dao,
        team_id: &str,
        team_name: &str,
        inviter_id: &str,
        invited_user_ids: &[String],
        invited_external_names: &[String],
        role: &str,
    ) -> Result<Vec<Invitation>> {
        let now = now_iso();
        let invitees = invited_user_ids
            .iter()
            .map(|u| (Some(u.clone()), None))
            .chain(
                invited_external_names
                    .iter()
                    .map(|n| (None, Some(n.clone()))),
            );

        let mut created = Vec::new();
        for (user_id, display_name) in invitees {
            let (member, invitation) = build_invited_team_member(
                team_id,
                team_name,
                inviter_id,
                user_id,
                display_name,
                role,
                &now,
            );
            dao.put_team_member(team_id, &member)
                .await
                .map_err(dao_internal)?;
            dao.create_invitation(&invitation)
                .await
                .map_err(dao_internal)?;
            created.push(invitation_from_record(&invitation));
        }
        Ok(created)
    }

    #[oai(path = "/users/me/invitations", method = "get")]
    async fn list_my_invitations(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        /// Optionally filter to a single status (e.g. only `pending`).
        Query(status): Query<Option<InvitationStatus>>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListInvitationsResponse> {
        info!("Listing current user's invitations");
        let uid = self.require_uid(dao, &jwt_data).await?;
        let status_str = status.as_ref().map(invitation_status_str);
        let page = dao
            .list_user_invitations(&uid, status_str, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        // One batched read for the matches this page's invitations point at,
        // so each match context says whether the match is ranked as of now —
        // see `invitation_context_from_record`.
        let match_ids: Vec<String> = page
            .items
            .iter()
            .filter_map(|rec| invitation_context_match_id(&rec.context))
            .map(str::to_owned)
            .collect();
        let matches = dao
            .batch_get_match_metas(&match_ids)
            .await
            .map_err(dao_internal)?;
        let items = page
            .items
            .iter()
            .map(|rec| invitation_detail_from_record(rec, &matches))
            .collect();
        Ok(ListInvitationsResponse::Invitations(Json(InvitationPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/notifications", method = "get")]
    async fn list_notifications(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListNotificationsResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Listing notifications for {uid}");
        let page = dao
            .list_notifications(&uid, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;

        // Hydrate every actor profile (every current kind has one) with a
        // single batched lookup across the page, rather than one `get_user`
        // per notification.
        let actor_ids: Vec<String> = page
            .items
            .iter()
            .map(|rec| notification_actor_id(&rec.kind).to_string())
            .collect();
        let actor_records = dao
            .batch_get_users(&actor_ids)
            .await
            .map_err(dao_internal)?;

        // Likewise one batched read for the matches behind accepted-invitation
        // notifications: their context says whether the match is ranked, read
        // from the match as it is now (see `invitation_context_from_record`).
        // No request at all on a page without any.
        let match_ids: Vec<String> = page
            .items
            .iter()
            .filter_map(|rec| match &rec.kind {
                dao::records::NotificationKindRecord::InvitationAccepted { context, .. } => {
                    invitation_context_match_id(context)
                }
                _ => None,
            })
            .map(str::to_owned)
            .collect();
        let matches = dao
            .batch_get_match_metas(&match_ids)
            .await
            .map_err(dao_internal)?;

        let mut items = Vec::with_capacity(page.items.len());
        for rec in page.items {
            // A notification outlives its actor by design (see
            // `Notification`'s doc comment): the actor's account may since
            // have been deleted, so an id here with no matching profile is an
            // expected case to render, not an error to fail the page over.
            let actor_id = notification_actor_id(&rec.kind);
            let actor = match actor_records.get(actor_id) {
                Some(record) => user_profile_from_record(record, false),
                None => deleted_user_profile(actor_id),
            };
            items.push(notification_from_record(&rec, actor, &matches));
        }

        Ok(ListNotificationsResponse::Notifications(Json(
            NotificationPage {
                items,
                next_cursor: page.next_cursor,
            },
        )))
    }

    #[oai(path = "/notifications/unread-count", method = "get")]
    async fn notifications_unread_count(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<UnreadCountResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Getting unread notification count for {uid}");
        let count = dao
            .unread_notification_count(&uid)
            .await
            .map_err(dao_internal)?;
        Ok(UnreadCountResponse::Count(Json(UnreadCount {
            unread_count: count as u32,
        })))
    }

    #[oai(path = "/notifications/read", method = "post")]
    async fn mark_all_notifications_read(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<MarkNotificationReadResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Marking all notifications read for {uid}");
        dao.mark_all_notifications_read(&uid)
            .await
            .map_err(dao_internal)?;
        Ok(MarkNotificationReadResponse::Ok)
    }

    #[oai(path = "/notifications/:notification_id/read", method = "post")]
    async fn mark_notification_read(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(notification_id): Path<String>,
    ) -> Result<MarkNotificationReadResponse> {
        info!("Marking notification {notification_id} read");
        let uid = self.require_uid(dao, &jwt_data).await?;
        dao.mark_notification_read(&uid, &notification_id)
            .await
            .map_err(dao_internal)?;
        Ok(MarkNotificationReadResponse::Ok)
    }

    #[oai(path = "/devices", method = "post")]
    async fn register_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<RegisterDeviceInput>,
    ) -> Result<RegisterDeviceResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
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

    #[oai(path = "/devices/unregister", method = "post")]
    async fn unregister_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<UnregisterDeviceInput>,
    ) -> Result<UnregisterDeviceResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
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
    #[oai(path = "/devices/pairing-codes/:code/confirm", method = "post")]
    async fn confirm_device_pairing(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(code): Path<String>,
    ) -> Result<ConfirmDevicePairingResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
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
    #[oai(path = "/devices/pair", method = "post")]
    async fn pair_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_signer): Data<&Option<DeviceTokenSigner>>,
        input: Json<PairDeviceInput>,
    ) -> Result<PairDeviceResponse> {
        let Some(signer) = device_signer else {
            return Ok(PairDeviceResponse::NotConfigured(PlainText(
                "device pairing is not configured on this deployment".into(),
            )));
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
                Ok(PairDeviceResponse::Paired(Json(PairDeviceOutput {
                    access_token,
                })))
            }
            // No record exists yet — nobody's confirmed this code. Keep
            // polling; this is the expected steady state, not a failure.
            Err(dao::DaoError::NotFound(_)) => Ok(PairDeviceResponse::Pending),
            // A record exists but is already claimed or has expired since
            // being confirmed — terminal, unlike the above.
            Err(dao::DaoError::Conflict(_)) => Ok(PairDeviceResponse::InvalidCode(PlainText(
                "pairing code already used or expired".into(),
            ))),
            Err(e) => Err(dao_internal(e)),
        }
    }

    /// List the devices paired to the caller's account (see
    /// `dao::paired_device`) — the "manage paired devices" screen's data
    /// source. Full access only (`require_uid`, not `require_uid_scoped`):
    /// a paired device's own live-scoring-scoped token can't call this,
    /// only the real, logged-in account owner can see/manage what's
    /// paired to them.
    #[oai(path = "/devices/paired", method = "get")]
    async fn list_paired_devices(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<ListPairedDevicesResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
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
    #[oai(path = "/devices/paired/:device_sub", method = "delete")]
    async fn revoke_paired_device(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(device_sub): Path<String>,
    ) -> Result<RevokePairedDeviceResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Revoking paired device {device_sub} for {uid}");
        match dao.revoke_paired_device(&uid, &device_sub).await {
            Ok(()) => Ok(RevokePairedDeviceResponse::Ok),
            Err(dao::DaoError::NotFound(_)) => Ok(RevokePairedDeviceResponse::NotFound(PlainText(
                "device not paired to this account".into(),
            ))),
            Err(e) => Err(dao_internal(e)),
        }
    }

    #[oai(path = "/invitations/:invitation_id", method = "get")]
    async fn get_invitation(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(invitation_id): Path<String>,
    ) -> Result<GetInvitationResponse> {
        info!("Getting invitation {invitation_id}");
        match dao
            .get_invitation(&invitation_id)
            .await
            .map_err(dao_internal)?
        {
            Some(rec) => Ok(GetInvitationResponse::Invitation(Json(
                invitation_detail(dao, &rec).await?,
            ))),
            None => Ok(GetInvitationResponse::NotFound(PlainText(
                "invitation not found".into(),
            ))),
        }
    }

    /// Preview an invitation by token.
    ///
    /// Preview an invitation by its bearer token. Public (no auth): the token is
    /// itself the credential, so anyone holding an invite link can see what it is
    /// an invite *to* before signing in. Used by the invite-link landing/accept
    /// flow to render context and to know which match/team to open on acceptance.
    #[oai(path = "/invitations/by-token/:token", method = "get")]
    async fn get_invitation_by_token(
        &self,
        Data(dao): Data<&dao::Dao>,
        Path(token): Path<String>,
    ) -> Result<GetInvitationResponse> {
        info!("Getting invitation by token");
        match dao
            .get_invitation_by_token(&token)
            .await
            .map_err(dao_internal)?
        {
            Some(rec) => Ok(GetInvitationResponse::Invitation(Json(
                invitation_detail(dao, &rec).await?,
            ))),
            None => Ok(GetInvitationResponse::NotFound(PlainText(
                "invitation not found".into(),
            ))),
        }
    }

    #[oai(path = "/invitations/:invitation_id", method = "delete")]
    async fn revoke_invitation(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(invitation_id): Path<String>,
    ) -> Result<RevokeInvitationResponse> {
        info!("Revoking invitation {invitation_id}");
        let uid = self.require_uid(dao, &jwt_data).await?;
        let rec = match dao
            .get_invitation(&invitation_id)
            .await
            .map_err(dao_internal)?
        {
            None => {
                return Ok(RevokeInvitationResponse::NotFound(PlainText(
                    "invitation not found".into(),
                )));
            }
            Some(rec) if rec.invited_by_user_id != uid => {
                return Ok(RevokeInvitationResponse::Forbidden(PlainText(
                    "only the inviter can revoke this invitation".into(),
                )));
            }
            Some(rec) => rec,
        };
        match dao.delete_invitation(&invitation_id).await {
            Ok(()) => {
                // A revoked reserving invite was holding a roster slot —
                // free it now. Best-effort: the invitation itself is already
                // gone, so a failure here leaves a stale (but harmless to
                // discover and retry) over-count rather than undoing the
                // revoke.
                let now = now_iso();
                if let Err(e) = dao.release_reserved_match_slot(&rec, &now).await {
                    error!(
                        "Failed to release reserved slot for revoked invitation {invitation_id}: {e}"
                    );
                } else if let dao::records::InvitationContextRecord::Match { match_id, .. } =
                    &rec.context
                    && let Err(e) = dao.refresh_side_roster_previews(match_id).await
                {
                    error!(
                        "Failed to refresh roster previews after revoking invitation {invitation_id}: {e}"
                    );
                }
                Ok(RevokeInvitationResponse::Ok)
            }
            // Revoked by a concurrent request between the check above and here.
            Err(dao::DaoError::NotFound(_)) => Ok(RevokeInvitationResponse::NotFound(PlainText(
                "invitation not found".into(),
            ))),
            Err(e) => Err(dao_internal(e)),
        }
    }

    #[oai(path = "/invitations/:invitation_id/respond", method = "post")]
    async fn respond_to_invitation(
        &self,
        AuthSchema(jwt_data): AuthSchema,
        Path(invitation_id): Path<String>,
        Data(dao): Data<&dao::Dao>,
        input: Json<RespondToInvitationInput>,
    ) -> Result<RespondToInvitationResponse> {
        info!(
            "Responding to invitation {invitation_id}: {:?}",
            input.response
        );

        let uid = self.require_uid(dao, &jwt_data).await?;
        let rec = match dao
            .get_invitation(&invitation_id)
            .await
            .map_err(dao_internal)?
        {
            Some(r) => r,
            None => {
                return Ok(RespondToInvitationResponse::NotFound(PlainText(
                    "invitation not found".into(),
                )));
            }
        };
        // Only the targeted user may respond (user-kind invitation).
        if rec.invited_user_id.as_deref() != Some(uid.as_str()) {
            return Ok(RespondToInvitationResponse::Forbidden(PlainText(
                "this invitation is not addressed to you".into(),
            )));
        }

        let responded_at = now_iso();
        let status = match input.0.response {
            // Accept synchronously and atomically: bind the accepter to the
            // invitation, link the roster entry, and (match) write the accepter's
            // own feed row so the game is on their feed immediately. Follower
            // fan-out + notification happen async off the resulting stream event.
            membership::InvitationResponse::Accepted => {
                // One read of the match as it is now serves both checks below.
                let invited = invited_match(dao, &rec).await?;
                if let Some((kind, message)) = invited
                    .as_ref()
                    .and_then(|agg| invite_full_reason(agg, &rec))
                {
                    return Ok(RespondToInvitationResponse::Conflict(Json(
                        RosterConflict {
                            kind,
                            message: message.into(),
                        },
                    )));
                }
                let match_id = match dao
                    .accept_invitation_tx(&invitation_id, &uid, &responded_at, &responded_at)
                    .await
                {
                    Ok(match_id) => match_id,
                    Err(dao::DaoError::NotFound(_)) => {
                        return Err(Error::from_string("not found", StatusCode::NOT_FOUND));
                    }
                    Err(dao::DaoError::Conflict(_)) => {
                        return match reclassify_accept_conflict(dao, &invitation_id).await? {
                            AcceptConflictOutcome::NotFound => {
                                Err(Error::from_string("not found", StatusCode::NOT_FOUND))
                            }
                            AcceptConflictOutcome::Conflict(kind, message) => Ok(
                                RespondToInvitationResponse::Conflict(Json(RosterConflict {
                                    kind,
                                    message: message.into(),
                                })),
                            ),
                        };
                    }
                    Err(other) => return Err(dao_internal(other)),
                };
                // Accepting takes a roster spot — recompute the match's
                // headcounts from the now-accepted roster entry (see
                // `Dao::refresh_side_roster_previews`).
                if let Some(match_id) = match_id {
                    dao.refresh_side_roster_previews(&match_id)
                        .await
                        .map_err(dao_internal)?;
                }
                "accepted"
            }
            membership::InvitationResponse::Declined => {
                dao.respond_to_invitation(
                    &invitation_id,
                    "declined",
                    &responded_at,
                    &rec.invited_at,
                    true, // has a user inbox (GSI1) to realign
                )
                .await
                .map_err(|e| match e {
                    dao::DaoError::NotFound(_) => {
                        Error::from_string("not found", StatusCode::NOT_FOUND)
                    }
                    other => dao_internal(other),
                })?;
                // A declined reserving invite was holding a roster slot —
                // free it now. Best-effort, same as the notification flip
                // below: the decline itself already succeeded.
                if let Err(e) = dao.release_reserved_match_slot(&rec, &responded_at).await {
                    error!(
                        "Failed to release reserved slot for declined invitation {invitation_id}: {e}"
                    );
                } else if let dao::records::InvitationContextRecord::Match { match_id, .. } =
                    &rec.context
                    && let Err(e) = dao.refresh_side_roster_previews(match_id).await
                {
                    error!(
                        "Failed to refresh roster previews after declining invitation {invitation_id}: {e}"
                    );
                }
                "declined"
            }
        };

        // Best-effort: flip the invitee's own notification so the feed stops
        // offering Confirm/Decline for it. Never fails the response itself —
        // worst case the row keeps showing the (now stale) buttons, same as
        // before this existed.
        if let Err(e) = dao
            .mark_invitation_notification_actioned(&uid, &invitation_id, status)
            .await
        {
            error!(
                "Failed to mark invitation notification {invitation_id} actioned for {uid}: {e}"
            );
        }

        let mut invitation = invitation_from_record(&rec);
        invitation.status = invitation_status_from_str(status);
        invitation.responded_at = Some(mapping::parse_ts(&responded_at));
        Ok(RespondToInvitationResponse::Invitation(Json(invitation)))
    }

    #[oai(path = "/invitations/respond-by-token", method = "post")]
    async fn respond_to_invitation_by_token(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<RespondByTokenInput>,
    ) -> Result<RespondByTokenResponse> {
        info!("Responding to invitation by token: {:?}", input.response);
        let input = input.0;

        // The caller (holder of the invite link) becomes the accepting account.
        // Resolving their uid is what lets a bare-token invite be linked to a
        // real user — without it the acceptance can't be attributed and never
        // reaches the roster / feed / stats.
        let uid = self.require_uid(dao, &jwt_data).await?;

        let rec = match dao
            .get_invitation_by_token(&input.invite_token)
            .await
            .map_err(dao_internal)?
        {
            Some(r) => r,
            None => {
                return Ok(RespondByTokenResponse::NotFound(PlainText(
                    "no invitation matches that token".into(),
                )));
            }
        };

        let responded_at = now_iso();
        let status = match input.response {
            // Accept synchronously: bind this account onto the (previously
            // userless) token invitation, link the roster entry, and write the
            // accepter's own feed row. Follower fan-out follows async.
            membership::InvitationResponse::Accepted => {
                // As in `respond_to_invitation`. A token invitation is how an
                // external gets into a match, and this is where they stop being
                // one, so this is also the check that keeps players without an
                // account out of a ranked match's spots: whoever accepts has an
                // account, and consents here.
                let invited = invited_match(dao, &rec).await?;
                if let Some((kind, message)) = invited
                    .as_ref()
                    .and_then(|agg| invite_full_reason(agg, &rec))
                {
                    return Ok(RespondByTokenResponse::Conflict(Json(RosterConflict {
                        kind,
                        message: message.into(),
                    })));
                }
                let match_id = match dao
                    .accept_invitation_tx(&rec.id, &uid, &responded_at, &responded_at)
                    .await
                {
                    Ok(match_id) => match_id,
                    Err(dao::DaoError::NotFound(_)) => {
                        return Err(Error::from_string("not found", StatusCode::NOT_FOUND));
                    }
                    Err(dao::DaoError::Conflict(_)) => {
                        return match reclassify_accept_conflict(dao, &rec.id).await? {
                            AcceptConflictOutcome::NotFound => {
                                Err(Error::from_string("not found", StatusCode::NOT_FOUND))
                            }
                            AcceptConflictOutcome::Conflict(kind, message) => {
                                Ok(RespondByTokenResponse::Conflict(Json(RosterConflict {
                                    kind,
                                    message: message.into(),
                                })))
                            }
                        };
                    }
                    Err(other) => return Err(dao_internal(other)),
                };
                // Accepting takes a roster spot — recompute the match's
                // headcounts from the now-accepted roster entry (see
                // `Dao::refresh_side_roster_previews`).
                if let Some(match_id) = match_id {
                    dao.refresh_side_roster_previews(&match_id)
                        .await
                        .map_err(dao_internal)?;
                }
                "accepted"
            }
            membership::InvitationResponse::Declined => {
                dao.respond_to_invitation(
                    &rec.id,
                    "declined",
                    &responded_at,
                    &rec.invited_at,
                    false,
                )
                .await
                .map_err(|e| match e {
                    dao::DaoError::NotFound(_) => {
                        Error::from_string("not found", StatusCode::NOT_FOUND)
                    }
                    other => dao_internal(other),
                })?;
                // As in `respond_to_invitation`: free a reserved slot the
                // decline just gave up, best-effort.
                if let Err(e) = dao.release_reserved_match_slot(&rec, &responded_at).await {
                    error!(
                        "Failed to release reserved slot for declined invitation {}: {e}",
                        rec.id
                    );
                } else if let dao::records::InvitationContextRecord::Match { match_id, .. } =
                    &rec.context
                    && let Err(e) = dao.refresh_side_roster_previews(match_id).await
                {
                    error!(
                        "Failed to refresh roster previews after declining invitation {}: {e}",
                        rec.id
                    );
                }
                "declined"
            }
        };

        let mut invitation = invitation_from_record(&rec);
        invitation.status = invitation_status_from_str(status);
        invitation.responded_at = Some(mapping::parse_ts(&responded_at));
        Ok(RespondByTokenResponse::Invitation(Json(invitation)))
    }

    #[oai(path = "/users/:user_id/follow", method = "post")]
    async fn follow_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        if uid == user_id {
            return Ok(FollowResponse::BadRequest(PlainText(
                "you can't follow yourself".into(),
            )));
        }
        info!("User {uid} following user {user_id}");
        match dao.follow_user(&uid, &user_id, &now_iso()).await {
            Ok(()) => Ok(FollowResponse::Ok),
            Err(dao::DaoError::Conflict(msg)) => Ok(FollowResponse::NotFound(PlainText(msg))),
            Err(e) => Err(dao_internal(e)),
        }
    }

    #[oai(path = "/users/:user_id/follow", method = "delete")]
    async fn unfollow_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("User {uid} unfollowing user {user_id}");
        dao.unfollow_user(&uid, &user_id)
            .await
            .map_err(dao_internal)?;
        Ok(FollowResponse::Ok)
    }

    #[oai(path = "/users/:user_id/followers", method = "get")]
    async fn list_user_followers(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListFollowsResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Listing followers of user {user_id}");
        let page = dao
            .list_user_followers(&user_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|e| e.follower_id).collect();
        let items = self.hydrate_user_profiles(dao, &ids, Some(&uid)).await?;
        Ok(ListFollowsResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/users/:user_id/following", method = "get")]
    async fn list_user_following(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListFollowsResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Listing users that user {user_id} follows");
        let page = dao
            .list_user_following(&user_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|e| e.followee_id).collect();
        let items = self.hydrate_user_profiles(dao, &ids, Some(&uid)).await?;
        Ok(ListFollowsResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/teams/:team_id/follow", method = "post")]
    async fn follow_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(FollowResponse::NotFound(PlainText(msg)));
        }
        info!("User {uid} following team {team_id}");
        dao.follow_team(&uid, &team_id, &now_iso())
            .await
            .map_err(dao_internal)?;
        Ok(FollowResponse::Ok)
    }

    #[oai(path = "/teams/:team_id/follow", method = "delete")]
    async fn unfollow_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("User {uid} unfollowing team {team_id}");
        dao.unfollow_team(&uid, &team_id)
            .await
            .map_err(dao_internal)?;
        Ok(FollowResponse::Ok)
    }

    #[oai(path = "/teams/:team_id/followers", method = "get")]
    async fn list_team_followers(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListFollowsResponse> {
        let uid = self.require_uid(dao, &jwt_data).await?;
        info!("Listing followers of team {team_id}");
        let page = dao
            .list_team_followers(&team_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|e| e.follower_id).collect();
        let items = self.hydrate_user_profiles(dao, &ids, Some(&uid)).await?;
        Ok(ListFollowsResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    /// Hydrate a list of user ids into `UserProfile`s via two batched
    /// exact-key reads across the whole page: the profile items, and — for a
    /// signed-in viewer — which of them the viewer follows. Missing users are
    /// skipped. `is_followed_by_me` is left false when there's no viewer (a
    /// follow-list view rarely needs it per-row); compute it if a screen
    /// requires it.
    async fn hydrate_user_profiles(
        &self,
        dao: &dao::Dao,
        ids: &[String],
        viewer_uid: Option<&str>,
    ) -> Result<Vec<UserProfile>> {
        let records = dao.batch_get_users(ids).await.map_err(dao_internal)?;
        let followed = match viewer_uid {
            Some(viewer) => dao
                .batch_is_following_users(viewer, ids)
                .await
                .map_err(dao_internal)?,
            None => std::collections::HashSet::new(),
        };

        // Preserve the caller's ordering; skip ids with no profile (matches the
        // old per-id `get_user` returning `None`).
        let mut profiles = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(record) = records.get(id) {
                profiles.push(user_profile_from_record(record, followed.contains(id)));
            }
        }
        Ok(profiles)
    }

    /// Hydrate a single match — see `hydrate_matches`, which does the actual
    /// work; this just wraps/unwraps the one-match case.
    async fn hydrate_match(&self, dao: &dao::Dao, m: Match) -> Result<Match> {
        Ok(self.hydrate_matches(dao, vec![m]).await?.remove(0))
    }

    /// Hydrate every match in `matches` for one response: fill in each `User`
    /// player's `name`/`avatar_url` from their account, and each side's
    /// roster preview and team name/logo (see `hydrate_sides`). Resolved
    /// per-request rather than stored, so none of it can go stale. Player and
    /// team lookups are each batched exactly once across every match passed
    /// in, however many that is — a feed/list page hands over the whole page
    /// at once rather than calling this per match.
    async fn hydrate_matches(&self, dao: &dao::Dao, mut matches: Vec<Match>) -> Result<Vec<Match>> {
        let user_ids: Vec<String> = matches.iter().flat_map(Self::player_user_ids).collect();
        let user_records = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

        let team_ids: Vec<String> = matches
            .iter()
            .flat_map(|m| m.sides.iter().filter_map(|s| s.team_id.clone()))
            .collect();
        let team_metas = self.batch_team_metas(dao, &team_ids).await?;

        for m in &mut matches {
            Self::apply_player_profiles(m, &user_records);
            Self::hydrate_sides(m, &team_metas);
        }
        Ok(matches)
    }

    /// Every `User` match player's account id (external players carry their
    /// name inline already, so aren't included).
    fn player_user_ids(m: &Match) -> Vec<String> {
        m.players
            .iter()
            .filter_map(|p| match &p.member {
                Member::User(u) => Some(u.user_id.clone()),
                Member::External(_) => None,
            })
            .collect()
    }

    /// Fill in each `User` team member's `name`/`avatar_url` from their
    /// account — the team-side counterpart of `hydrate_matches`/
    /// `apply_player_profiles`. `team_member_from_record` (a pure DAO->API
    /// mapping, no DB access) can't do this itself, so `list_team_members`
    /// routes its page through here first.
    async fn hydrate_team_members(
        &self,
        dao: &dao::Dao,
        mut members: Vec<TeamMember>,
    ) -> Result<Vec<TeamMember>> {
        let user_ids: Vec<String> = members
            .iter()
            .filter_map(|m| match &m.member {
                Member::User(u) => Some(u.user_id.clone()),
                Member::External(_) => None,
            })
            .collect();
        let records = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;
        for member in &mut members {
            if let Member::User(u) = &mut member.member
                && let Some(record) = records.get(&u.user_id)
            {
                u.name = record.name.clone();
                u.avatar_url = record.profile_image_url.clone();
            }
        }
        Ok(members)
    }

    /// Fill in each `User` match player's `name`/`avatar_url` from `records`
    /// (keyed by user id, as returned by `batch_get_users`). Pure/sync.
    fn apply_player_profiles(
        m: &mut Match,
        records: &std::collections::HashMap<String, dao::records::UserRecord>,
    ) {
        for player in &mut m.players {
            if let Member::User(u) = &mut player.member
                && let Some(record) = records.get(&u.user_id)
            {
                u.name = record.name.clone();
                u.avatar_url = record.profile_image_url.clone();
            }
        }
    }

    /// Batch-fetch team meta (name + logo) for the given ids (deduped,
    /// missing ids simply absent from the result), keyed by team id — the
    /// side-name *and* side-logo fallback chains both read off this one
    /// batch.
    async fn batch_team_metas(
        &self,
        dao: &dao::Dao,
        team_ids: &[String],
    ) -> Result<std::collections::HashMap<String, dao::records::TeamRecord>> {
        if team_ids.is_empty() {
            return Ok(Default::default());
        }
        dao.batch_get_team_metas(team_ids)
            .await
            .map_err(dao_internal)
    }

    /// Fill in one match's per-side facts that aren't stored on the side
    /// itself: `player_count` and `roster_preview` from the live roster, and
    /// `team_name`/`team_logo` from `team_metas` (already resolved by the
    /// caller). Pure/sync — no DAO calls — so it's cheap to run per match
    /// after a shared batch team-meta lookup (see `hydrate_matches`).
    ///
    /// `name` is left as the creator's custom name (blank becomes `None`):
    /// clients work out the display name from it, `team_name` and
    /// `roster_preview` (see `MatchSide::name`).
    fn hydrate_sides(
        m: &mut Match,
        team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
    ) {
        for side in m.sides.iter_mut() {
            let on_side: Vec<&MatchPlayer> = m
                .players
                .iter()
                .filter(|p| p.side_id.as_deref() == Some(side.id.as_str()))
                .collect();
            side.player_count = on_side.len() as u32;
            // Same "small enough to show players directly" call the feed
            // makes from its denormalized cache (`ROSTER_PREVIEW_CAP`) — here
            // computed live, since the full roster is already in memory.
            side.roster_preview = (on_side.len()
                <= agon_services_core::dao::match_ops::ROSTER_PREVIEW_CAP
                && !on_side.is_empty())
            .then(|| {
                on_side
                    .iter()
                    .map(|p| match &p.member {
                        Member::User(u) => RosterPreviewPlayer {
                            user_id: Some(u.user_id.clone()),
                            name: u.name.clone(),
                            avatar_url: u.avatar_url.clone(),
                        },
                        Member::External(e) => RosterPreviewPlayer {
                            user_id: None,
                            name: e.display_name.clone(),
                            avatar_url: None,
                        },
                    })
                    .collect()
            });
            Self::hydrate_side_team(side, team_metas);
        }
    }

    /// [`Self::hydrate_sides`]'s team half, for a `FeedMatch` or
    /// `SearchMatch` — which never have the full player list, but already
    /// carry `player_count`/`roster_preview` from the denormalized cache.
    fn hydrate_sides_from_cache(
        sides: &mut [MatchSide],
        team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
    ) {
        for side in sides.iter_mut() {
            Self::hydrate_side_team(side, team_metas);
        }
    }

    /// `team_name`/`team_logo` for a side whose `team_id` points at a team
    /// that still exists (`None` for an ad-hoc side or a deleted team — the
    /// side's `team_id` snapshot outlives a `DELETE /teams/{team_id}`), and
    /// a blank custom `name` normalized to `None`.
    fn hydrate_side_team(
        side: &mut MatchSide,
        team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
    ) {
        let team = side.team_id.as_ref().and_then(|id| team_metas.get(id));
        side.team_name = team.map(|t| t.name.clone());
        side.team_logo = team.and_then(|t| t.logo_url.as_ref()).map(|url| Photo {
            image_url: url.clone(),
            asset_id: None,
        });
        // A side's own colour wins; otherwise use the team's (squad teams set
        // one, so a renamed or recoloured squad shows up on every match).
        if side.colour.is_none() {
            side.colour = team.and_then(|t| t.colour.clone());
        }
        side.name = side
            .name
            .take()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
    }

    /// Fetch a single user's public profile, or `None` if absent. Used to embed
    /// an author/actor inline. (N+1 in list contexts — batch later.)
    async fn try_user_profile(&self, dao: &dao::Dao, user_id: &str) -> Result<Option<UserProfile>> {
        match dao.get_user(user_id).await.map_err(dao_internal)? {
            Some(record) => Ok(Some(user_profile_from_record(&record, false))),
            None => Ok(None),
        }
    }

    /// Map comment records to API `Comment`s, hydrating each author profile
    /// (tombstoned comments have no author). N+1; batch later.
    async fn hydrate_comments(
        &self,
        dao: &dao::Dao,
        records: Vec<dao::records::CommentRecord>,
    ) -> Result<Vec<Comment>> {
        let mut out = Vec::with_capacity(records.len());
        for rec in records {
            let author = match &rec.author_user_id {
                Some(uid) => self.try_user_profile(dao, uid).await?,
                None => None,
            };
            out.push(comment_from_record(&rec, author));
        }
        Ok(out)
    }
}

/// Look up `score`'s own referenced player ids (`score_player_ids`) in a
/// cross-match batch result (keyed by `(match_id, player_id)`) and set
/// `score`'s resolved-players map from whichever of them belong to
/// `match_id`. Shared by [`Api::hydrate_confirmed_pending_score_players`]'s
/// `confirmed_score`/`pending_score` handling.
fn resolve_score_players_for_match(
    score: &mut Score,
    match_id: &str,
    match_players: &HashMap<(String, String), dao::records::MatchPlayerRecord>,
    users: &HashMap<String, dao::records::UserRecord>,
) {
    let ids = score_player_ids(score);
    if ids.is_empty() {
        return;
    }
    let resolved: HashMap<String, RosterPreviewPlayer> = ids
        .into_iter()
        .filter_map(|pid| {
            let p = match_players.get(&(match_id.to_string(), pid.clone()))?;
            Some((
                pid,
                roster_preview_player(p.user_id.as_deref(), p.display_name.as_deref(), users),
            ))
        })
        .collect();
    set_score_players(score, resolved);
}

/// For head-to-head matches a tie is a complete outcome. Never fall back
/// to an earlier live result or a conflicting winner sent by the client.
fn submitted_winner(score: &Score, ids: &[String], reported: Option<String>) -> Option<String> {
    let [a, b] = ids else {
        return reported.filter(|id| ids.contains(id));
    };
    match score {
        Score::Simple(s) => two_side_winner(ids, |id| i64::from(*s.entries.get(id).unwrap_or(&0))),
        Score::Sets(s) => {
            let left = s.entries.get(a)?;
            let right = s.entries.get(b)?;
            let margin = left
                .iter()
                .zip(right)
                .fold(0_i64, |sum, (x, y)| sum + x.cmp(y) as i64);
            match margin.cmp(&0) {
                std::cmp::Ordering::Greater => Some(a.clone()),
                std::cmp::Ordering::Less => Some(b.clone()),
                std::cmp::Ordering::Equal => None,
            }
        }
        _ => winner_from_score(score, ids),
    }
}

#[test]
fn tied_sets_clear_an_explicit_winner() {
    let sides = ["a".to_string(), "b".to_string()];
    let score = Score::Sets(SetsScore {
        entries: HashMap::from([("a".into(), vec![6, 4]), ("b".into(), vec![0, 6])]),
    });
    assert_eq!(submitted_winner(&score, &sides, Some("a".into())), None);
}

/// Compares two sides by a score function and returns the higher-scoring
/// side's id — `None` if tied, or if there aren't exactly two sides (every
/// match today is exactly two, but this stays honest rather than guessing
/// for a hypothetical multi-side match). Shared by each sport's own
/// `winner` (`crate::sports::{football,cricket,netball}`) — not sport-
/// specific itself, so it stays here rather than moving into any one of them.
pub(crate) fn two_side_winner(
    side_ids: &[String],
    score_for: impl Fn(&str) -> i64,
) -> Option<String> {
    let [a_id, b_id] = side_ids else { return None };
    let a = score_for(a_id);
    let b = score_for(b_id);
    if a == b {
        None
    } else if a > b {
        Some(a_id.clone())
    } else {
        Some(b_id.clone())
    }
}

/// Build a match player record plus the standalone invitation entity for one
/// invitee (an Agon user or an external). The player and invitation share the
/// invitation id/status; externals get a minted token.
/// Whether `uid` is a participant in the match — a player linked to this Agon
/// user who has either been added ad-hoc (no invitation) or accepted their
/// invitation. Pending/declined invitees are not participants. Drives who may
/// edit a match (its metadata, roster, and result).
fn caller_is_participant(players: &[dao::records::MatchPlayerRecord], uid: &str) -> bool {
    players.iter().any(|p| {
        p.user_id.as_deref() == Some(uid)
            && match &p.invitation {
                None => true,
                Some(inv) => inv.status == "accepted",
            }
    })
}

/// The caller's own membership on a team, if they're an accepted member —
/// `None` for a non-member or a pending (not yet accepted) invitee. Pending
/// invitees are deliberately excluded, mirroring `caller_is_participant`'s
/// match-side exclusion: their `role` is set (always `"member"` today) ahead
/// of acceptance, but that shouldn't grant any permission before they've
/// actually joined.
fn caller_team_membership<'a>(
    agg: &'a dao::team::TeamAggregate,
    uid: &str,
) -> Option<&'a dao::records::TeamMemberRecord> {
    agg.members.iter().find(|m| {
        m.user_id.as_deref() == Some(uid)
            && match &m.invitation {
                None => true,
                Some(inv) => inv.status == "accepted",
            }
    })
}

/// The caller's role on a team, if they're an accepted member — see
/// `caller_team_membership`.
fn caller_team_role<'a>(agg: &'a dao::team::TeamAggregate, uid: &str) -> Option<&'a str> {
    caller_team_membership(agg, uid).map(|m| m.role.as_str())
}

/// Whether the caller is the team's owner — the only role that can delete
/// the team or transfer ownership away from itself.
fn caller_is_team_owner(agg: &dao::team::TeamAggregate, uid: &str) -> bool {
    caller_team_role(agg, uid) == Some("owner")
}

/// Whether the caller can manage the team — edit its name/logo, add/remove/
/// invite members, and change another (non-owner) member's role: owner or
/// admin. Not delete-the-team, which is owner-only (see
/// `caller_is_team_owner`) — the one action admins can't also do.
fn caller_can_manage_team(agg: &dao::team::TeamAggregate, uid: &str) -> bool {
    matches!(caller_team_role(agg, uid), Some("owner") | Some("admin"))
}

/// The caller's own roster row on the match, if they're an accepted player —
/// `None` for a non-player or a pending (not yet accepted) invitee. Mirrors
/// `caller_team_membership`'s same exclusion on the team side. Takes the
/// roster slice directly (like `caller_is_participant`), not a whole
/// `MatchAggregate` — the one lookup this API needs is a `user_id` match, so
/// any already-fetched roster works, including a match being created (no
/// aggregate exists yet — see `create_match`'s call site).
fn caller_match_membership<'a>(
    players: &'a [dao::records::MatchPlayerRecord],
    uid: &str,
) -> Option<&'a dao::records::MatchPlayerRecord> {
    players.iter().find(|p| {
        p.user_id.as_deref() == Some(uid)
            && match &p.invitation {
                None => true,
                Some(inv) => inv.status == "accepted",
            }
    })
}

/// The caller's authority on the match: a single lookup in
/// `MatchRecord::authority` (see that field's doc comment), falling back to
/// treating the caller as `Owner` when they're `created_by_user_id` and the
/// map has no entry for them at all — exactly the case of a match written
/// before `authority` existed. The one place this lookup is implemented;
/// both server-side authorization checks (`caller_is_match_owner`,
/// `caller_is_match_admin`) and `Match.viewer_role` (the client-facing
/// equivalent, set at each handler that returns a `Match` — see `main.rs`'s
/// `match_from_records` call sites) go through this so the two can never
/// disagree.
fn caller_match_authority_role(
    match_: &dao::records::MatchRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    match_
        .authority
        .get(uid)
        .copied()
        .or_else(|| {
            (match_.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
        })
        .or_else(|| {
            caller_side_admin_side_id(match_, uid).map(|_| dao::records::MatchPlayerRole::SideAdmin)
        })
}

/// Which side, if any, `uid` holds `MatchPlayerRole::SideAdmin` over — see
/// `MatchRecord::side_authority`'s doc comment. Doesn't check match-wide
/// `Owner`/`Admin` authority, which supersedes this for every side anyway
/// (see `caller_can_manage_side`, the caller that matters for).
fn caller_side_admin_side_id<'a>(
    match_: &'a dao::records::MatchRecord,
    uid: &str,
) -> Option<&'a str> {
    match_
        .side_authority
        .iter()
        .find_map(|(side_id, user_ids)| {
            user_ids
                .iter()
                .any(|u| u == uid)
                .then_some(side_id.as_str())
        })
}

/// Whether an `UpdateMatchInput` touches only the fields a `SideAdmin` (who
/// holds no match-wide authority) may use `update_match` for: submitting a
/// score, and nothing else — not the roster, format, metadata, or any of
/// the match-admin-only settings below. `status` is allowed only as
/// `Completed`, the one transition finishing a score can legitimately drive
/// (e.g. `LiveScoringPage`'s "Finish match"), never a `SideAdmin` cancelling
/// or otherwise moving the match.
fn update_match_input_is_scoring_only(input: &UpdateMatchInput) -> bool {
    input.name.is_none()
        && input.description.is_none()
        && input.starts_at.is_none()
        && input.location.is_none()
        && matches!(input.status, None | Some(MatchStatus::Completed))
        && input.added_players.is_none()
        && input.side_assignments.is_none()
        && input.removed_player_ids.is_none()
        && input.side_names.is_none()
        && input.side_colours.is_none()
        && input.header_photo_asset_ids.is_none()
        && input.format.is_none()
        && input.allow_unassigned.is_none()
        && input.side_join_settings.is_none()
        && input.ranked.is_none()
}

/// Whether `uid` may manage one side's own settings specifically (its
/// ringer settings, inviting people to it): full match-admin authority
/// (`caller_is_match_admin`, which covers every side), or a `side_authority`
/// grant naming this exact `side_id`.
async fn caller_can_manage_side(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    side_id: &str,
    uid: &str,
) -> Result<bool> {
    if caller_is_match_admin(dao, agg, uid).await? {
        return Ok(true);
    }
    Ok(caller_side_admin_side_id(&agg.match_, uid) == Some(side_id))
}

/// The caller's authority on a tournament — same lookup-with-creator-fallback
/// shape as `caller_match_authority_role`, over `TournamentRecord::authority`.
fn caller_tournament_authority_role(
    tournament: &dao::records::TournamentRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    tournament.authority.get(uid).copied().or_else(|| {
        (tournament.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
    })
}

/// Whether the caller may manage the tournament (add/withdraw entries,
/// start, cancel): `Owner`/`Admin` authority, no team-admin extension — a
/// narrower rule than `caller_is_match_admin`'s, since a tournament has no
/// sides of its own to delegate through.
fn caller_is_tournament_admin(tournament: &dao::records::TournamentRecord, uid: &str) -> bool {
    matches!(
        caller_tournament_authority_role(tournament, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    )
}

/// The caller's authority on a series — same lookup-with-creator-fallback
/// shape as `caller_tournament_authority_role`, over `SeriesRecord::authority`.
fn caller_series_authority_role(
    series: &dao::records::SeriesRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    series.authority.get(uid).copied().or_else(|| {
        (series.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
    })
}

/// Whether the caller may manage the series (pause/resume/end it, grant or
/// revoke another admin): `Owner`/`Admin` authority, same narrower rule as
/// `caller_is_tournament_admin` — a series has no sides of its own to
/// delegate through either.
fn caller_is_series_admin(series: &dao::records::SeriesRecord, uid: &str) -> bool {
    matches!(
        caller_series_authority_role(series, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    )
}

/// Whether the caller owns the match — see `caller_match_authority_role`.
fn caller_is_match_owner(agg: &dao::match_ops::MatchAggregate, uid: &str) -> bool {
    caller_match_authority_role(&agg.match_, uid) == Some(dao::records::MatchPlayerRole::Owner)
}

/// Whether `uid` may perform match-admin actions: editing the match (details,
/// format, roster, scores, status), inviting people, recording live events,
/// minting/revoking join-links, changing `join_policy`, changing a side's
/// `max_players`. An ordinary player is read-only on the match itself — the
/// only action left to them is `POST /matches/:match_id/leave`. True for
/// `Owner`/`Admin` authority (see `caller_match_authority_role`, which
/// already covers the `created_by_user_id` fallback), or an owner/admin of a
/// team that has a side on this match (so a team's admin can manage a game
/// their team is playing in even before joining the roster themselves — see
/// `caller_can_manage_team` for that same owner-or-admin rule on the team
/// side).
async fn caller_is_match_admin(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    uid: &str,
) -> Result<bool> {
    if matches!(
        caller_match_authority_role(&agg.match_, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    ) {
        return Ok(true);
    }
    let team_ids: std::collections::HashSet<&str> = agg
        .sides
        .iter()
        .filter_map(|s| s.team_id.as_deref())
        .collect();
    for team_id in team_ids {
        let Some(team) = dao.get_team(team_id).await.map_err(dao_internal)? else {
            continue;
        };
        if caller_can_manage_team(&team, uid) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What this match did to the caller's own rating, or `None` when there is
/// nothing they may be shown — see [`Match::viewer_rating_delta`] for the
/// four reasons that collapse into that one answer.
///
/// Two point reads, and only on a ranked match: the caller's
/// `RATINGCONTRIB#` item on this match (one `GetItem` on the match's own
/// partition — the movement is stored there precisely so it can be found
/// without walking the player's history), then their current rating to see
/// whether it is published yet.
///
/// The published check is gated on the ladder the contribution *counted
/// under* rather than the match's ladder today. They are normally the same,
/// and when a match's sport has been edited they are not: the contribution
/// records which ladder it was applied to so that it can be backed out of
/// the right one, and the same is true of deciding whether it may be shown.
async fn viewer_rating_delta(
    dao: &dao::Dao,
    rec: &dao::records::MatchRecord,
    uid: &str,
) -> Result<Option<i32>> {
    if rating_ladder(rec).is_none() {
        return Ok(None);
    }
    let Some(contribution) = dao
        .get_rating_contribution(&rec.id, uid)
        .await
        .map_err(dao_internal)?
    else {
        return Ok(None);
    };
    let published = dao
        .get_rating(uid, &contribution.ladder)
        .await
        .map_err(dao_internal)?
        .is_some_and(|rating| agon_services_core::rating::published(rating.matches_rated));
    Ok(published.then_some(contribution.movement.display_delta))
}

/// Side ids the caller may join directly by virtue of an accepted (any
/// role) membership on that side's team — every side with
/// `team_join_enabled` whose `team_id` the caller belongs to. Empty if none
/// (including "no side on this match offers team self-join at all"). Does
/// *not* check whether the caller is already a participant — callers that
/// care (`join_match`) check that themselves first. Used by `join_match`'s
/// no-token path, and to compute `Match.viewer_team_join_side_ids`.
async fn caller_team_join_sides(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    uid: &str,
) -> Result<Vec<String>> {
    let mut eligible = Vec::new();
    for side in &agg.sides {
        if !side.team_join_enabled {
            continue;
        }
        let Some(team_id) = &side.team_id else {
            continue;
        };
        let Some(team) = dao.get_team(team_id).await.map_err(dao_internal)? else {
            continue;
        };
        if caller_team_membership(&team, uid).is_some() {
            eligible.push(side.side_id.clone());
        }
    }
    Ok(eligible)
}

/// Which side(s) (if any) a joiner may pick, and whether landing unassigned
/// is allowed — the shared question a join-link's `scope` and team
/// self-join (`caller_team_join_sides`) both resolve to before
/// `resolve_join_target` picks the final side and `Dao::join_match_tx`
/// enforces capacity. `allowed_side_ids: None` = any of the match's sides;
/// `Some([])` = none (the unassigned-only case); `Some([...])` with 2+
/// entries — e.g. team self-join on an intra-squad match where both sides
/// are the same team — lets the joiner pick between just those, or
/// unassigned too if `allow_unassigned`.
struct JoinScope {
    allowed_side_ids: Option<Vec<String>>,
    allow_unassigned: bool,
}

/// A join link's own scope, capped by the match's own `allow_unassigned` —
/// see `JoinLinkScopeRecord`'s doc comment: a link can only ever be *more*
/// restrictive than the match, never less.
fn join_scope_from_link(
    link: &dao::records::JoinLinkRecord,
    match_allow_unassigned: bool,
) -> JoinScope {
    JoinScope {
        allowed_side_ids: link.scope.side_ids.clone(),
        allow_unassigned: link.scope.allow_unassigned && match_allow_unassigned,
    }
}

/// Resolve the final target side (`Ok(Some(side_id))`) or unassigned
/// (`Ok(None)`) for a join, validating the caller's `requested` side (if
/// any) against `scope` and the match's actual sides. `Err` carries a
/// user-facing validation message.
fn resolve_join_target(
    scope: &JoinScope,
    requested: Option<&str>,
    sides: &[dao::records::MatchSideRecord],
) -> std::result::Result<Option<String>, String> {
    match requested {
        Some(side_id) => {
            if !sides.iter().any(|s| s.side_id == side_id) {
                return Err("side is not part of this match".into());
            }
            match &scope.allowed_side_ids {
                Some(allowed) if !allowed.iter().any(|s| s == side_id) => {
                    Err("that side isn't joinable this way".into())
                }
                _ => Ok(Some(side_id.to_string())),
            }
        }
        None => match &scope.allowed_side_ids {
            // Exactly one side allowed and no explicit pick — assign it
            // directly (a single-side join link's whole point).
            Some(allowed) if allowed.len() == 1 => Ok(Some(allowed[0].clone())),
            // 2+ allowed sides and no pick made: unassigned is a valid
            // fallback if this scope offers it (e.g. team self-join on an
            // intra-squad match, both sides the same team) — otherwise the
            // caller must choose between them.
            Some(allowed) if !allowed.is_empty() => {
                if scope.allow_unassigned {
                    Ok(None)
                } else {
                    Err(format!("choose a side to join: {}", allowed.join(", ")))
                }
            }
            _ if scope.allow_unassigned => Ok(None),
            _ => Err("choose a side to join".into()),
        },
    }
}

/// Whether `agg` has room for one more occupying player targeting
/// `target_side_id`, and if not, which cap it hit and the message to report.
/// Checks the match's own derived overall cap first, then the target side's —
/// the order `join_match`'s capacity check has always used, so a match
/// already at its derived cap reports `MatchFull` even for a side that
/// happens to have room of its own. `None` means there's room.
///
/// Shared by `join_match`'s pre-check, its atomic race-guard fallback, and
/// `respond_to_invitation`/`respond_to_invitation_by_token`'s pre-accept
/// check — one rule for what "full" means everywhere a roster spot is taken.
fn full_reason(
    agg: &dao::match_ops::MatchAggregate,
    target_side_id: Option<&str>,
) -> Option<(RosterConflictKind, &'static str)> {
    if let Some(max) = agg.effective_max_players()
        && agg.match_.total_player_count >= max as u64
    {
        return Some((RosterConflictKind::MatchFull, "this match is full"));
    }
    let target_side = target_side_id.and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid));
    if let Some(side) = target_side
        && let Some(max) = side.max_players
        && side.player_count >= max
    {
        return Some((RosterConflictKind::SideFull, "that side is full"));
    }
    None
}

/// The open-join analogue of `full_reason`: everything `full_reason` checks,
/// plus the open-specific caps (`max_open_spots`, only meaningful under
/// `OpenJoinScopeRecord::MatchWide` — `None` under `PerSide`, which has no
/// match-wide cap — and the target side's own `max_open_spots`) that only
/// apply to an arrival via the open-join path. Checked in the same order as
/// `take_open_slot_update` guards them, so the two never disagree about
/// what's full.
fn open_full_reason(
    agg: &dao::match_ops::MatchAggregate,
    target_side_id: Option<&str>,
    max_open_spots: Option<u32>,
) -> Option<(RosterConflictKind, &'static str)> {
    if let Some(reason) = full_reason(agg, target_side_id) {
        return Some(reason);
    }
    if let Some(max) = max_open_spots
        && agg.match_.open_joined_count >= max
    {
        return Some((RosterConflictKind::MatchFull, "this match is full"));
    }
    let target_side = target_side_id.and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid));
    if let Some(side) = target_side
        && let Some(max) = side.max_open_spots
        && side.open_joined_count >= max
    {
        return Some((RosterConflictKind::SideFull, "that side is full"));
    }
    None
}

/// `OpenJoinScopeRecord::MatchWide`'s cap, or `None` under `PerSide` (which
/// has no match-wide cap to enforce — see `open_full_reason`).
fn open_join_max_open_spots(scope: &dao::records::OpenJoinScopeRecord) -> Option<u32> {
    match scope {
        dao::records::OpenJoinScopeRecord::MatchWide(policy) => policy.max_open_spots,
        dao::records::OpenJoinScopeRecord::PerSide => None,
    }
}

/// The eligibility rules and approval requirement that apply to a given
/// open-join target (`target_side_id: None` means unassigned, only ever
/// reachable under `MatchWide`) — the match-wide policy under `MatchWide`,
/// or that specific side's own policy under `PerSide`. `None` if the match
/// has no open-join scope, or (under `PerSide`) the target side has none set.
struct OpenJoinEffectivePolicy<'a> {
    rules: &'a [dao::records::EligibilityRuleRecord],
    requires_approval: bool,
}

fn open_join_effective_policy<'a>(
    agg: &'a dao::match_ops::MatchAggregate,
    target_side_id: Option<&str>,
) -> Option<OpenJoinEffectivePolicy<'a>> {
    match agg.match_.open_join.as_ref()? {
        dao::records::OpenJoinScopeRecord::MatchWide(policy) => Some(OpenJoinEffectivePolicy {
            rules: &policy.rules,
            requires_approval: policy.requires_approval,
        }),
        dao::records::OpenJoinScopeRecord::PerSide => {
            let side =
                target_side_id.and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid))?;
            let policy = side.open_join.as_ref()?;
            Some(OpenJoinEffectivePolicy {
                rules: &policy.rules,
                requires_approval: policy.requires_approval,
            })
        }
    }
}

/// Which side(s) (if any) an individual may join directly through a match's
/// open-join scope, and whether landing unassigned is an option:
/// - `MatchWide`: a side with `open_join_enabled` set, or unassigned if the
///   match allows it — `None` if the policy's audience is `Teams`-only.
/// - `PerSide`: every side carrying its own policy whose audience isn't
///   `Teams`-only. Never offers unassigned — there's no single policy to
///   apply to a landing with no side (see `OpenJoinScopeRecord::PerSide`'s
///   doc comment).
///
/// `None` if the match has no open-join scope, or there are no candidate
/// sides and no unassigned option either way. Mirrors `JoinScope`/
/// `caller_team_join_sides`, but doesn't check eligibility rules — the
/// caller (`join_match`, `create_join_request`) does that separately via
/// `open_join_effective_policy`/`caller_meets_eligibility_rules`, once the
/// actual target side is known, since under `PerSide` each candidate side
/// may carry different rules.
fn open_join_individual_scope(agg: &dao::match_ops::MatchAggregate) -> Option<JoinScope> {
    match agg.match_.open_join.as_ref()? {
        dao::records::OpenJoinScopeRecord::MatchWide(policy) => {
            if matches!(policy.audience, dao::records::OpenJoinAudienceRecord::Teams) {
                return None;
            }
            let open_side_ids: Vec<String> = agg
                .sides
                .iter()
                .filter(|s| s.open_join_enabled)
                .map(|s| s.side_id.clone())
                .collect();
            if open_side_ids.is_empty() && !agg.match_.allow_unassigned {
                return None;
            }
            Some(JoinScope {
                allowed_side_ids: if open_side_ids.is_empty() {
                    Some(Vec::new())
                } else {
                    Some(open_side_ids)
                },
                allow_unassigned: agg.match_.allow_unassigned,
            })
        }
        dao::records::OpenJoinScopeRecord::PerSide => {
            let open_side_ids: Vec<String> = agg
                .sides
                .iter()
                .filter(|s| {
                    s.open_join.as_ref().is_some_and(|p| {
                        !matches!(p.audience, dao::records::OpenJoinAudienceRecord::Teams)
                    })
                })
                .map(|s| s.side_id.clone())
                .collect();
            if open_side_ids.is_empty() {
                return None;
            }
            Some(JoinScope {
                allowed_side_ids: Some(open_side_ids),
                allow_unassigned: false,
            })
        }
    }
}

/// Checks `rules` against `uid` for an open-join candidate, returning
/// `Some(message)` for the first rule they fail (a user-facing validation
/// message) or `None` if they meet every rule. Evaluated fresh on each
/// attempt — eligibility is never stored or baked into a query (see
/// `open_join.rs`'s module doc comment).
async fn caller_meets_eligibility_rules(
    dao: &dao::Dao,
    rules: &[dao::records::EligibilityRuleRecord],
    agg: &dao::match_ops::MatchAggregate,
    uid: &str,
) -> Result<Option<String>> {
    for rule in rules {
        match rule {
            dao::records::EligibilityRuleRecord::MinRating { min } => {
                let Some(ladder) = rating_ladder(&agg.match_) else {
                    continue;
                };
                let rating = dao
                    .get_rating(uid, &ladder)
                    .await
                    .map_err(dao_internal)?
                    .map(|r| agon_services_core::rating::display_rating(r.mu).round() as i64)
                    .unwrap_or(agon_services_core::rating::RATING_ORIGIN as i64);
                if rating < *min as i64 {
                    return Ok(Some(format!(
                        "this match needs a rating of at least {min} to join directly"
                    )));
                }
            }
            dao::records::EligibilityRuleRecord::MinMatchesPlayed { min } => {
                let Some(user) = dao.get_user(uid).await.map_err(dao_internal)? else {
                    return Ok(Some("you're not eligible to join this match".into()));
                };
                let played = matches_played_for_sport(&user.stats, &agg.match_.match_type);
                if played < *min as u64 {
                    return Ok(Some(format!(
                        "this match needs at least {min} matches played in this sport to join directly"
                    )));
                }
            }
        }
    }
    Ok(None)
}

/// A waitlist entry's 1-based place in the queue: how many entries waiting
/// for the same target (`side_id`, or the whole match if unassigned) have an
/// equal-or-earlier `waitlisted_at`. `all` must already be `Dao::list_waitlist`'s
/// own oldest-first order. Informational only — moving someone in is always
/// a manual admin pick, never automatic promotion by position.
fn waitlist_position(
    entry: &dao::records::MatchWaitlistEntryRecord,
    all: &[dao::records::MatchWaitlistEntryRecord],
) -> u32 {
    all.iter()
        .filter(|e| e.side_id == entry.side_id)
        .take_while(|e| e.waitlisted_at <= entry.waitlisted_at)
        .count() as u32
}

/// Build the API `WaitlistEntry` for one entry, hydrating name/avatar from
/// an already fetched `users` batch (see `roster_preview_player` for the same
/// pattern on the roster side — a waitlist entry has no external-member case
/// to branch on, so this is simpler).
fn waitlist_entry_response(
    entry: &dao::records::MatchWaitlistEntryRecord,
    position: u32,
    users: &std::collections::HashMap<String, dao::records::UserRecord>,
) -> WaitlistEntry {
    let record = users.get(&entry.user_id);
    WaitlistEntry {
        user_id: entry.user_id.clone(),
        name: record.map(|u| u.name.clone()).unwrap_or_default(),
        avatar_url: record.and_then(|u| u.profile_image_url.clone()),
        side_id: entry.side_id.clone(),
        waitlisted_at: mapping::parse_ts(&entry.waitlisted_at),
        position,
    }
}

/// If `rec` is a pending match invitation and that match/side has no room,
/// the reason — checked before accepting, so a full match leaves the
/// invitation pending (same as `join_match`'s pre-check) rather than
/// accepting into an over-cap roster. `Ok(None)` for a team invitation (no
/// capacity concept) or a match with room.
async fn match_invite_full_reason(
    dao: &dao::Dao,
    rec: &dao::records::InvitationRecord,
) -> Result<Option<(RosterConflictKind, &'static str)>> {
    Ok(invited_match(dao, rec)
        .await?
        .and_then(|agg| invite_full_reason(&agg, rec)))
}

/// The match `rec` invites someone to, as it is now: `None` for a team
/// invitation, or for a match that's gone (`accept_invitation_tx` then
/// surfaces `NotFound`). Split out of [`match_invite_full_reason`] so that an
/// accept can make one read serve both its capacity check and its rating
/// consent, which has to judge the match's current `ranked`, not anything
/// copied onto the invitation.
async fn invited_match(
    dao: &dao::Dao,
    rec: &dao::records::InvitationRecord,
) -> Result<Option<dao::match_ops::MatchAggregate>> {
    let dao::records::InvitationContextRecord::Match { match_id, .. } = &rec.context else {
        return Ok(None);
    };
    dao.get_match(match_id).await.map_err(dao_internal)
}

/// [`match_invite_full_reason`] against an already-loaded `agg`: whether the
/// side `rec`'s roster row is on (or the match, if it has none) has room.
fn invite_full_reason(
    agg: &dao::match_ops::MatchAggregate,
    rec: &dao::records::InvitationRecord,
) -> Option<(RosterConflictKind, &'static str)> {
    let target = agg
        .players
        .iter()
        .find(|p| p.invitation.as_ref().is_some_and(|i| i.id == rec.id));
    // A reserving invite already holds its spot (it's counted in
    // `occupies_slot` from the moment it was sent) — accepting just confirms
    // a slot the invitee already has, never a new one, so there's nothing to
    // guard against here.
    if target.is_some_and(|p| p.invitation.as_ref().is_some_and(|i| i.reserve_spot)) {
        return None;
    }
    let target_side_id = target.and_then(|p| p.side_id.clone());
    full_reason(agg, target_side_id.as_deref())
}

/// What a `DaoError::Conflict` from `Dao::accept_invitation_tx` actually
/// means, resolved by re-reading rather than guessed. `respond_to_invitation`
/// and `respond_to_invitation_by_token` both pre-check capacity via
/// `match_invite_full_reason` before calling it, so a Conflict there is one
/// of two rare races: the invitation was revoked concurrently (re-read finds
/// it gone), or capacity closed in the same narrow window the transaction's
/// own cap guard caught (re-read finds the match/side full) — the same
/// split `join_match`'s atomic race-guard fallback uses.
enum AcceptConflictOutcome {
    NotFound,
    Conflict(RosterConflictKind, &'static str),
}

async fn reclassify_accept_conflict(
    dao: &dao::Dao,
    invitation_id: &str,
) -> Result<AcceptConflictOutcome> {
    let Some(rec) = dao
        .get_invitation(invitation_id)
        .await
        .map_err(dao_internal)?
    else {
        return Ok(AcceptConflictOutcome::NotFound);
    };
    let (kind, message) = match_invite_full_reason(dao, &rec)
        .await?
        .unwrap_or((RosterConflictKind::MatchFull, "this match is full"));
    Ok(AcceptConflictOutcome::Conflict(kind, message))
}

fn build_invited_player(
    match_id: &str,
    match_name: &str,
    invited_by_user_id: &str,
    side_id: Option<String>,
    user_id: Option<String>,
    display_name: Option<String>,
    reserve_spot: bool,
    now: &str,
) -> (
    dao::records::MatchPlayerRecord,
    dao::records::InvitationRecord,
) {
    let invitation_id = new_id();
    let player_id = new_id();

    let (kind, invited_user_id, invite_token) = match &user_id {
        Some(uid) => (
            dao::records::InvitationKindRecord::User {
                invited_user_id: uid.clone(),
            },
            Some(uid.clone()),
            None,
        ),
        None => {
            let token = new_id();
            (
                dao::records::InvitationKindRecord::Token {
                    invite_token: token.clone(),
                },
                None,
                Some(token),
            )
        }
    };

    let embedded = dao::records::EmbeddedInvitationRecord {
        id: invitation_id.clone(),
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_at: now.to_string(),
        responded_at: None,
        kind: kind.clone(),
        reserve_spot,
    };

    let player = dao::records::MatchPlayerRecord {
        player_id,
        user_id: user_id.clone(),
        display_name: display_name.clone(),
        side_id,
        is_member_of_team: None,
        invitation: Some(embedded),
        joined_via: None,
    };

    let invitation = dao::records::InvitationRecord {
        id: invitation_id,
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_user_id,
        invite_token,
        kind,
        context: dao::records::InvitationContextRecord::Match {
            match_id: match_id.to_string(),
            match_name: match_name.to_string(),
        },
        invited_at: now.to_string(),
        responded_at: None,
        reserve_spot,
    };

    (player, invitation)
}

/// Build a pending team-member roster slot together with its standalone
/// invitation, exactly the team-side counterpart of `build_invited_player`:
/// the member carries the invitation embedded (so it shows up on the team's
/// member list immediately, pre-accepted-looking as pending) while the
/// standalone `InvitationRecord` drives the inbox/notification and is what
/// `Dao::accept_invitation_tx` looks up by id to link the two. Shared by
/// `add_team_invitations` and `create_team`'s bundled initial invites.
fn build_invited_team_member(
    team_id: &str,
    team_name: &str,
    invited_by_user_id: &str,
    user_id: Option<String>,
    display_name: Option<String>,
    role: &str,
    now: &str,
) -> (
    dao::records::TeamMemberRecord,
    dao::records::InvitationRecord,
) {
    let invitation_id = new_id();
    let membership_id = new_id();

    let (kind, invited_user_id, invite_token) = match &user_id {
        Some(uid) => (
            dao::records::InvitationKindRecord::User {
                invited_user_id: uid.clone(),
            },
            Some(uid.clone()),
            None,
        ),
        None => {
            let token = new_id();
            (
                dao::records::InvitationKindRecord::Token {
                    invite_token: token.clone(),
                },
                None,
                Some(token),
            )
        }
    };

    let embedded = dao::records::EmbeddedInvitationRecord {
        id: invitation_id.clone(),
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_at: now.to_string(),
        responded_at: None,
        kind: kind.clone(),
        // Teams have no capacity concept — never reserves a spot.
        reserve_spot: false,
    };

    let member = dao::records::TeamMemberRecord {
        team_id: team_id.to_string(),
        membership_id,
        user_id: user_id.clone(),
        display_name: display_name.clone(),
        role: role.to_string(),
        invitation: Some(embedded),
        created_at: now.to_string(),
    };

    let invitation = dao::records::InvitationRecord {
        id: invitation_id,
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_user_id,
        invite_token,
        kind,
        context: dao::records::InvitationContextRecord::Team {
            team_id: team_id.to_string(),
            team_name: team_name.to_string(),
        },
        invited_at: now.to_string(),
        responded_at: None,
        reserve_spot: false,
    };

    (member, invitation)
}

/// The stored string tag for an upload purpose.
fn upload_purpose_str(p: &UploadPurpose) -> &'static str {
    match p {
        UploadPurpose::ProfileImage => "profile_image",
        UploadPurpose::TeamLogo => "team_logo",
        UploadPurpose::MatchHeader => "match_header",
    }
}

/// Map the API `AssetStatus` string tag stored on a record.
fn asset_status_from_str(s: &str) -> AssetStatus {
    match s {
        "uploaded" => AssetStatus::Uploaded,
        "failed" => AssetStatus::Failed,
        _ => AssetStatus::Pending,
    }
}

/// One standalone invitation as its API `InvitationDetail`, with a match
/// context resolved against the match's current record — see
/// `mapping::invitation_context_from_record` for why that is read at response
/// time. One extra read for a match invitation, none for a team invitation
/// (an empty batch sends no request).
async fn invitation_detail(
    dao: &dao::Dao,
    rec: &dao::records::InvitationRecord,
) -> Result<InvitationDetail> {
    let match_ids: Vec<String> = invitation_context_match_id(&rec.context)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let matches = dao
        .batch_get_match_metas(&match_ids)
        .await
        .map_err(dao_internal)?;
    Ok(invitation_detail_from_record(rec, &matches))
}

/// Build the API `Asset` from a stored record. Pending assets get a freshly
/// generated S3 presigned PUT (short-lived, so regenerated on each read — that is
/// the upload-retry mechanism); uploaded assets carry their serving `url` and no
/// target.
///
/// The stored `url` on an uploaded asset is the canonical CloudFront URL. For
/// public purposes (profile/team) it is returned as-is; a match-header asset's
/// url is signed here so the `Asset` view is directly usable. (Match headers are
/// also signed when attached to a `Match`; signing both keeps `GET /assets/:id`
/// consistent.)
async fn asset_from_record(assets: &Assets, record: &dao::records::AssetRecord) -> Asset {
    let status = asset_status_from_str(&record.status);
    let upload = match status {
        AssetStatus::Pending => {
            match assets
                .presign_put(
                    &record.storage_key,
                    &record.content_type,
                    record.content_length,
                )
                .await
            {
                Ok(target) => Some(target),
                Err(e) => {
                    // Don't fail the whole response: return the pending asset with
                    // no upload target. The client can re-read to retry once the
                    // transient issue clears.
                    error!(error = %e, asset = %record.id, "failed to presign upload; returning asset without target");
                    None
                }
            }
        }
        _ => None,
    };
    let url = record.url.as_ref().map(|url| {
        if record.purpose == "match_header" {
            assets.sign_get(url)
        } else {
            url.clone()
        }
    });
    Asset {
        id: record.id.clone(),
        status,
        content_type: record.content_type.clone(),
        upload,
        url,
    }
}

/// Resolve a list of asset ids to their own id plus stored (canonical) URL, in
/// order, enforcing that each is `Uploaded`, owned by `uid`, and of the
/// expected `purpose`. Returns `Err` with a client-facing message on the first
/// asset that fails a check, so the caller can surface a 400. An empty input
/// yields an empty list.
async fn resolve_asset_urls(
    dao: &dao::Dao,
    uid: &str,
    purpose: &str,
    asset_ids: &[String],
) -> Result<std::result::Result<Vec<(String, String)>, String>> {
    let mut resolved = Vec::with_capacity(asset_ids.len());
    for asset_id in asset_ids {
        let asset = dao.get_asset(asset_id).await.map_err(dao_internal)?;
        match asset {
            Some(a) if a.status == "uploaded" && a.owner_user_id == uid && a.purpose == purpose => {
                match a.url {
                    Some(url) => resolved.push((asset_id.clone(), url)),
                    // Uploaded but no URL recorded — treat as not-yet-usable.
                    None => {
                        return Ok(Err(format!(
                            "asset {asset_id} has no url yet; try again shortly"
                        )));
                    }
                }
            }
            _ => {
                return Ok(Err(format!(
                    "asset {asset_id} not found, not uploaded, wrong type, or not owned by you"
                )));
            }
        }
    }
    Ok(Ok(resolved))
}

/// Sign a `Match`'s header-photo URLs for private serving. The mapping layer
/// stores each photo's canonical (unsigned) CloudFront URL; match headers are a
/// signed CloudFront behaviour, so we mint a short-lived signed URL at read time
/// (and, in future, only after a per-match visibility check). A no-op in dev,
/// where signing isn't configured. Call this on every `Match` returned to a
/// client.
fn sign_match_headers(assets: &Assets, m: &mut Match) {
    for photo in &mut m.header_photos {
        photo.image_url = assets.sign_get(&photo.image_url);
    }
}

fn sign_feed_match_headers(assets: &Assets, m: &mut FeedMatch) {
    for photo in &mut m.header_photos {
        photo.image_url = assets.sign_get(&photo.image_url);
    }
}

fn sign_search_match_headers(assets: &Assets, m: &mut SearchMatch) {
    for photo in &mut m.header_photos {
        photo.image_url = assets.sign_get(&photo.image_url);
    }
}

/// Builds a mock `Pending` asset with a presigned upload target.
fn mock_pending_asset(id: String, content_type: String) -> Asset {
    Asset {
        id,
        status: AssetStatus::Pending,
        upload: Some(UploadTarget {
            upload_url: String::from("https://storage.example.com/uploads/asset_123?signature=abc"),
            method: String::from("PUT"),
            headers: vec![UploadHeader {
                name: String::from("Content-Type"),
                value: content_type.clone(),
            }],
        }),
        content_type,
        url: None,
    }
}

/// Builds the mock current user (the caller's own view: profile + private email).
fn mock_user() -> User {
    User {
        email: String::from("jamesnelgar@gmail.com"),
        profile: mock_user_profile(String::from("123"), String::from("James Elgar")),
        rating_placements: Vec::new(),
        is_admin: false,
    }
}

/// Builds a mock match comment.
fn mock_comment() -> Comment {
    Comment {
        id: String::from("comment_1"),
        author: Some(mock_user_profile(
            String::from("user_2"),
            String::from("Raj Patel"),
        )),
        text: Some(String::from("Tough match — you fought hard!")),
        created_at: mock_timestamp(),
        edited_at: None,
        parent_id: None,
        reply_count: 2,
        deleted_at: None,
    }
}

/// Builds a mock user profile. Shared across the user/search/follow endpoints
/// until a real DAO is wired in.
fn mock_user_profile(id: String, name: String) -> UserProfile {
    UserProfile {
        id,
        name,
        profile_image: Some(Photo {
            image_url: String::from("https://cdn.example.com/users/avatar.jpg"),
            asset_id: None,
        }),
        stats: mapping::user_stats_from_record(&dao::records::UserStatsRecord {
            tennis: Some(dao::records::GenericSportStatsRecord {
                matches_played: 12,
                wins: 7,
                draws: 0,
                losses: 5,
            }),
            ..Default::default()
        }),
        follower_count: 42,
        following_count: 17,
        is_followed_by_me: false,
        ratings: Vec::new(),
    }
}

/// Builds a mock match for the given id. Shared by the feed and get-match
/// endpoints until a real DAO lookup is wired in.
fn mock_match(id: String) -> Match {
    Match {
        id,
        name: String::from("Sunday League 5-a-side"),
        description: String::from("Match at the local astro pitch"),
        match_type: MatchType::Football,
        status: MatchStatus::Completed,
        starts_at: mock_timestamp(),
        location: Some(Location {
            text: String::from("Hackney Marshes, London"),
            latitude: Some(51.5074),
            longitude: Some(-0.1278),
            place_id: None,
            address: None,
        }),
        header_photos: vec![Photo {
            image_url: String::from("https://cdn.example.com/matches/match_123/header.jpg"),
            asset_id: Some(String::from("asset_123")),
        }],
        sides: vec![
            MatchSide {
                id: String::from("side_red"),
                team_id: Some(String::from("team_red")),
                name: Some(String::from("Red Team")),
                colour: None,
                team_logo: None,
                team_name: None,
                roster_preview: None,
                player_count: 2,
                max_players: None,
                team_join_enabled: false,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                side_admin_user_ids: Vec::new(),
            },
            MatchSide {
                id: String::from("side_blue"),
                team_id: Some(String::from("team_blue")),
                name: Some(String::from("Blue Team")),
                colour: None,
                team_logo: None,
                team_name: None,
                roster_preview: None,
                player_count: 1,
                max_players: None,
                team_join_enabled: false,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                side_admin_user_ids: Vec::new(),
            },
        ],
        players: vec![
            MatchPlayer {
                member: Member::User(UserMember {
                    id: String::from("player_red_1"),
                    user_id: String::from("user_1"),
                    invitation: None,
                    name: String::from("Alex Kim"),
                    avatar_url: None,
                }),
                side_id: Some(String::from("side_red")),
                is_member_of_team: Some(true),
                role: MatchPlayerRole::Owner,
            },
            MatchPlayer {
                member: Member::User(UserMember {
                    id: String::from("player_red_2"),
                    user_id: String::from("user_2"),
                    invitation: None,
                    name: String::from("Jordan Lee"),
                    avatar_url: None,
                }),
                side_id: Some(String::from("side_red")),
                is_member_of_team: Some(true),
                role: MatchPlayerRole::Player,
            },
            MatchPlayer {
                member: Member::User(UserMember {
                    id: String::from("player_blue_1"),
                    user_id: String::from("user_3"),
                    invitation: None,
                    name: String::from("Sam Rivera"),
                    avatar_url: None,
                }),
                side_id: Some(String::from("side_blue")),
                is_member_of_team: Some(true),
                role: MatchPlayerRole::Player,
            },
        ],
        confirmed_score: Some(ConfirmedScore {
            score: Score::Simple(SimpleScore {
                entries: HashMap::from([
                    (String::from("side_red"), 3),
                    (String::from("side_blue"), 1),
                ]),
            }),
            winner_side_id: Some(String::from("side_red")),
        }),
        pending_score: None,
        social: MatchSocial {
            like_count: 3,
            comment_count: 2,
            i_liked: false,
        },
        format: None,
        allow_unassigned: true,
        viewer_role: Some(MatchPlayerRole::Owner),
        viewer_team_join_side_ids: None,
        open_join: None,
        series_id: None,
        tournament: None,
        ranked: true,
        rating_ladder: Some(String::from("football")),
        viewer_rating_delta: None,
    }
}

/// A fixed timestamp for mock data (Date::now is unavailable in this context
/// and mocks don't need a real clock).
fn mock_timestamp() -> chrono::DateTime<chrono::Utc> {
    "2026-06-01T10:00:00Z"
        .parse::<chrono::DateTime<chrono::Utc>>()
        .unwrap()
}

/// Current time as an RFC-3339 / ISO-8601 UTC string (sortable; used in keys).
fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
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
fn check_scope(jwt: &JwtClaims, allowed_scope: Option<&str>) -> Result<()> {
    match &jwt.device_scope {
        None => Ok(()),
        Some(s) if allowed_scope == Some(s.as_str()) => Ok(()),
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
struct DeviceTouchCache(moka::sync::Cache<String, ()>);

impl DeviceTouchCache {
    fn new() -> Self {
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
async fn touch_device_last_used(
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

/// Free-function core of `Api::require_uid`, pulled out so an `OpenApi`
/// type other than `Api` (e.g. `admin::AdminApi`) can resolve a caller's
/// internal user id without needing an `Api` instance to call a method on —
/// `Api` is a unit struct, so this never actually depended on `self`.
/// `Some(reason)` when any of `team_ids` is a tournament's squad team. Used
/// by match and series creation outside a tournament: a squad's team only
/// plays in the tournament that made it.
async fn tournament_team_side_refusal(
    dao: &dao::Dao,
    team_ids: impl Iterator<Item = String>,
) -> Result<Option<String>> {
    let ids: Vec<String> = team_ids.collect();
    if ids.is_empty() {
        return Ok(None);
    }
    let metas = dao.batch_get_team_metas(&ids).await.map_err(dao_internal)?;
    Ok(metas.values().find(|t| t.is_tournament_team()).map(|t| {
        format!(
            "team `{}` is a tournament squad and can only play in its tournament",
            t.name
        )
    }))
}

/// `Some(reason)` when `team_id` is a teamless tournament's squad team
/// (`TeamRecord::tournament_id`). Those exist only inside their tournament,
/// so the team endpoints (edit, delete, members, invitations, leave,
/// transfer, follow) refuse them; the organiser renames a squad on the
/// tournament instead. `None` for an ordinary team or a missing one (each
/// endpoint reports a missing team itself).
async fn tournament_team_refusal(dao: &dao::Dao, team_id: &str) -> Result<Option<String>> {
    Ok(dao
        .get_team_meta(team_id)
        .await
        .map_err(dao_internal)?
        .filter(|t| t.is_tournament_team())
        .map(|_| {
            "this is a tournament squad's team; manage it from its tournament instead".to_string()
        }))
}

fn player_metrics_summary(w: dao::metrics::MetricsSummary) -> PlayerMetricsSummary {
    PlayerMetricsSummary {
        user_id: w.user_id,
        max_heart_rate_bpm: w.heart_rate.map(|h| h.max_bpm),
        avg_heart_rate_bpm: w
            .heart_rate
            .filter(|h| h.sample_count > 0)
            .map(|h| (h.sum_bpm as f64 / h.sample_count as f64).round() as u32),
        distance_m: w.distance_m,
        gps_heat_map_available: w.gps.is_some_and(|g| g.supports_heat_map()),
    }
}

async fn require_uid(dao: &dao::Dao, jwt: &JwtClaims) -> Result<String> {
    check_scope(jwt, None)?;
    dao.get_user_id_by_sub(&jwt.sub)
        .await
        .map_err(dao_internal)?
        .ok_or_else(|| Error::from_string("user not found", StatusCode::UNAUTHORIZED))
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    fn claims(device_scope: Option<&str>) -> JwtClaims {
        JwtClaims {
            sub: "device:abc".into(),
            exp: 9_999_999_999,
            iss: None,
            aud: None,
            role: None,
            email: None,
            device_scope: device_scope.map(str::to_string),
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
    fn a_scoped_token_is_rejected_by_a_different_scope() {
        let jwt = claims(Some(SCOPE_LIVE_SCORING));
        assert!(check_scope(&jwt, Some("something-else")).is_err());
    }
}

/// Generate a new opaque id. Thin wrapper over `agon_services_core::id::new_id` —
/// shared with `agon_worker`'s series-occurrence generation, which needed the
/// same random-id generation once it stopped deriving occurrence match ids
/// from a hash (see `agon_services_core::dao::series_ops`'s doc comment).
fn new_id() -> String {
    agon_services_core::id::new_id()
}

// Recurring-series occurrence-date arithmetic (`occurrence_date`,
// `occurrence_starts_at`, `count_occurrences_through`) lives in
// `agon_services_core::series` — shared with `agon_worker`'s `materialize_series`
// workflow so the two can never compute "the next occurrence" differently.

// Device-pairing codes are generated by the device itself now (Monkey C,
// on the watch — see docs/garmin-live-scoring.md), not minted here; the
// server never sees one until it's confirmed. A 6-character, 32-symbol
// alphabet dropping visually ambiguous characters (`0`/`O`, `1`/`I`/`L`)
// is still the scheme to match on that side.

/// A mock confirmed score submission with one confirm response.
fn mock_score_submission() -> ScoreSubmission {
    ScoreSubmission {
        id: String::from("submission_1"),
        score: Score::Simple(SimpleScore {
            entries: HashMap::from([
                (String::from("side_red"), 3),
                (String::from("side_blue"), 1),
            ]),
        }),
        winner_side_id: Some(String::from("side_red")),
        status: ScoreSubmissionStatus::Confirmed,
        submitted_by_player_id: String::from("player_red_1"),
        submitted_at: mock_timestamp(),
        responses: vec![ScoreSubmissionResponse {
            side_id: String::from("side_blue"),
            responded_by_player_id: String::from("player_blue_1"),
            response: ScoreResponseKind::Confirm,
            responded_at: mock_timestamp(),
        }],
    }
}

/// Builds one pending invitation per invitee in an AddInvitationsInput: a
/// user-invitation per user id, a token-invitation per external name. All are
/// attributed to `invited_by_user_id` (the caller who sent them).
fn mock_invitations_for_input(
    input: &AddInvitationsInput,
    invited_by_user_id: &str,
) -> Vec<Invitation> {
    let reserve_spot = input.reserve_spot.unwrap_or(false);
    let mut invitations = Vec::new();
    for (i, user_id) in input.invited_user_ids.iter().enumerate() {
        invitations.push(Invitation {
            id: format!("inv_user_{i}"),
            status: InvitationStatus::Pending,
            invited_by_user_id: invited_by_user_id.to_string(),
            invited_at: mock_timestamp(),
            responded_at: None,
            kind: InvitationKind::User(UserInvitation {
                invited_user_id: user_id.clone(),
            }),
            reserve_spot,
        });
    }
    for (i, _name) in input.invited_external_names.iter().enumerate() {
        invitations.push(Invitation {
            id: format!("inv_external_{i}"),
            status: InvitationStatus::Pending,
            invited_by_user_id: invited_by_user_id.to_string(),
            invited_at: mock_timestamp(),
            responded_at: None,
            kind: InvitationKind::Token(TokenInvitation {
                invite_token: format!("token_{i}"),
            }),
            reserve_spot,
        });
    }
    invitations
}

/// A mock pending user-invitation with the given id.
fn mock_user_invitation(id: String) -> Invitation {
    Invitation {
        id,
        status: InvitationStatus::Pending,
        invited_by_user_id: String::from("user_1"),
        invited_at: mock_timestamp(),
        responded_at: None,
        kind: InvitationKind::User(UserInvitation {
            invited_user_id: String::from("user_2"),
        }),
        reserve_spot: false,
    }
}

/// A mock standalone invitation with its context, for the inbox / fetch-by-id.
fn mock_invitation_detail() -> InvitationDetail {
    InvitationDetail {
        invitation: mock_user_invitation(String::from("inv_user_0")),
        context: InvitationContext::Match(InvitationMatchContext {
            match_id: String::from("match_123"),
            match_name: String::from("Sunday League 5-a-side"),
            ranked: true,
            rating_ladder: Some(String::from("football")),
        }),
    }
}

/// Builds a mock notification of each kind.
fn mock_notifications() -> Vec<Notification> {
    let actor = |id: &str, name: &str| mock_user_profile(String::from(id), String::from(name));
    vec![
        Notification {
            id: String::from("notif_1"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::MatchInvitation(MatchInvitationNotification {
                inviter: actor("user_2", "Raj Patel"),
                invitation_id: String::from("inv_abc"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
                status: InvitationStatus::Pending,
            }),
        },
        Notification {
            id: String::from("notif_team_inv"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::TeamInvitation(TeamInvitationNotification {
                inviter: actor("user_5", "Tom Brennan"),
                invitation_id: String::from("inv_team_xyz"),
                team_id: String::from("team_kent"),
                team_name: String::from("Kent"),
                status: InvitationStatus::Pending,
            }),
        },
        Notification {
            id: String::from("notif_accepted"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::InvitationAccepted(InvitationAcceptedNotification {
                accepted_by: actor("user_3", "Alex Morgan"),
                invitation_id: String::from("inv_abc"),
                context: InvitationContext::Match(InvitationMatchContext {
                    match_id: String::from("match_123"),
                    match_name: String::from("Tennis vs Raj"),
                    ranked: false,
                    rating_ladder: None,
                }),
            }),
        },
        Notification {
            id: String::from("notif_2"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::Follow(FollowNotification {
                follower: actor("user_1", "Sofia Lindqvist"),
            }),
        },
        Notification {
            id: String::from("notif_3"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::Like(LikeNotification {
                liked_by: actor("user_3", "Alex Morgan"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
            }),
        },
        Notification {
            id: String::from("notif_4"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::Comment(CommentNotification {
                commenter: actor("user_4", "Priya Shah"),
                match_id: String::from("match_123"),
                comment_id: String::from("comment_9"),
                preview: String::from("Good game, rematch soon?"),
            }),
        },
        Notification {
            id: String::from("notif_reply"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::Reply(ReplyNotification {
                replier: actor("user_2", "Raj Patel"),
                match_id: String::from("match_123"),
                comment_id: String::from("comment_10"),
                parent_comment_id: String::from("comment_9"),
                preview: String::from("Definitely, next week?"),
            }),
        },
        Notification {
            id: String::from("notif_score_submitted"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::ScoreSubmitted(ScoreSubmittedNotification {
                submitted_by: actor("user_2", "Raj Patel"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
                submission_id: String::from("sub_abc"),
                needs_confirmation: true,
            }),
        },
        Notification {
            id: String::from("notif_score_confirmed"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::ScoreConfirmed(ScoreConfirmedNotification {
                confirmed_by: actor("user_3", "Alex Morgan"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
                submission_id: String::from("sub_abc"),
            }),
        },
        Notification {
            id: String::from("notif_team_match_joinable"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::TeamMatchJoinable(TeamMatchJoinableNotification {
                organizer: actor("user_2", "Raj Patel"),
                team_id: String::from("team_kent"),
                team_name: String::from("Kent"),
                match_id: String::from("match_456"),
                match_name: String::from("Kent vs Surrey"),
            }),
        },
        Notification {
            id: String::from("notif_match_reminder"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::MatchReminder(MatchReminderNotification {
                organizer: actor("user_2", "Raj Patel"),
                match_id: String::from("match_456"),
                match_name: String::from("Kent vs Surrey"),
                starts_at: mock_timestamp(),
            }),
        },
    ]
}

/// Builds a mock lightweight team list item.
fn mock_team_list_item(id: String, name: String) -> TeamListItem {
    TeamListItem {
        id,
        name,
        logo: None,
        follower_count: 128,
        is_followed_by_me: false,
    }
}

/// Builds a mock team. Shared by the team endpoints until a real DAO is wired in.
fn mock_team(id: String, name: String) -> Team {
    Team {
        id,
        name,
        logo: None,
        invite_token: Some(String::from("team_invite_abc123")),
        follower_count: 128,
        is_followed_by_me: false,
        colour: None,
        tournament_id: None,
    }
}

/// Builds a mock page of team members. Shared by the team endpoints until a
/// real DAO is wired in.
fn mock_team_member_page() -> TeamMemberPage {
    let invited_at = mock_timestamp();

    TeamMemberPage {
        items: vec![
            // An accepted Agon user (the team admin).
            TeamMember {
                member: Member::User(UserMember {
                    id: String::from("membership_1"),
                    user_id: String::from("user_1"),
                    invitation: Some(Invitation {
                        id: String::from("team_inv_1"),
                        status: InvitationStatus::Accepted,
                        invited_by_user_id: String::from("user_1"),
                        invited_at,
                        responded_at: Some(invited_at),
                        kind: InvitationKind::User(UserInvitation {
                            invited_user_id: String::from("user_1"),
                        }),
                        reserve_spot: false,
                    }),
                    name: String::from("Alex Kim"),
                    avatar_url: None,
                }),
                role: TeamRole::Admin,
            },
            // An external invitee who has not yet accepted / linked an account.
            TeamMember {
                member: Member::External(membership::ExternalMember {
                    id: String::from("membership_2"),
                    display_name: String::from("Dave (ringer)"),
                    invitation: Some(Invitation {
                        id: String::from("team_inv_2"),
                        status: InvitationStatus::Pending,
                        invited_by_user_id: String::from("user_1"),
                        invited_at,
                        responded_at: None,
                        kind: InvitationKind::Token(TokenInvitation {
                            invite_token: String::from("team_invite_abc123"),
                        }),
                        reserve_spot: false,
                    }),
                }),
                role: TeamRole::Member,
            },
        ],
        next_cursor: None,
    }
}

/// Whether an ISO-8601 `starts_at` falls within an optional `[from, to]` range
/// (inclusive). A missing bound is unbounded on that side; an unparseable
/// timestamp is treated as in-range (don't silently drop a real feed item over
/// a formatting quirk).
fn within_range(
    starts_at: &str,
    from: Option<chrono::DateTime<chrono::Utc>>,
    to: Option<chrono::DateTime<chrono::Utc>>,
) -> bool {
    if from.is_none() && to.is_none() {
        return true;
    }
    let Ok(ts) = starts_at.parse::<chrono::DateTime<chrono::Utc>>() else {
        return true;
    };
    if let Some(from) = from
        && ts < from
    {
        return false;
    }
    if let Some(to) = to
        && ts > to
    {
        return false;
    }
    true
}

/// Default page size when the client does not specify a limit.
const DEFAULT_PAGE_LIMIT: u32 = 20;
/// Hard cap so a client cannot request an unbounded page.
const MAX_PAGE_LIMIT: u32 = 50;
/// Hard cap on a feed page, tighter than `MAX_PAGE_LIMIT`: at
/// `agon_services_core::dao::audience::MAX_KNOWN_PLAYERS` (5) known participants per
/// match, 20 matches is exactly `BATCH_GET_MAX` (100) — the largest page that
/// still hydrates `known_participants` in a single `BatchGetItem`, regardless
/// of how full every match's list happens to be.
const FEED_MAX_PAGE_LIMIT: u32 = 20;

/// Maximum size of an uploaded asset, in bytes (10 MB). Enforced at asset
/// creation and baked into the presigned PUT so S3 rejects a mismatch too.
const MAX_UPLOAD_BYTES: i64 = 10 * 1024 * 1024;

/// Content types `POST /assets` accepts: what the worker can decode (and what
/// the UI's file pickers offer).
const UPLOAD_IMAGE_TYPES: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];

/// Batch-fetch the tournaments a page of matches were generated by, keyed by
/// tournament id — feeds `match_from_records`/`feed_match_from_records`/
/// `search_match_from_records`'s `tournaments` param. Matches with no
/// `tournament_id` contribute nothing, so an all-non-tournament page costs no
/// extra round trip.
async fn tournaments_for_matches(
    dao: &dao::Dao,
    records: impl IntoIterator<Item = &dao::records::MatchRecord>,
) -> Result<HashMap<String, dao::records::TournamentRecord>> {
    let ids: Vec<String> = records
        .into_iter()
        .filter_map(|r| r.tournament_id.clone())
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    dao.batch_get_tournaments(&ids).await.map_err(dao_internal)
}

/// Clamps a client-supplied limit to `[_, MAX_PAGE_LIMIT]`, defaulting when absent.
fn page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_PAGE_LIMIT).min(MAX_PAGE_LIMIT)
}

/// Clamps a client-supplied feed-page limit to `[_, FEED_MAX_PAGE_LIMIT]`.
fn feed_page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_PAGE_LIMIT).min(FEED_MAX_PAGE_LIMIT)
}

/// Decode a search-endpoint cursor into a zero-based offset. Search pagination
/// is offset-based, so unlike the DynamoDB `LastEvaluatedKey`
/// cursors elsewhere, the cursor is simply the stringified next offset. An
/// absent cursor means the first page; a malformed one is an error the caller
/// surfaces as a 400.
fn search_offset(cursor: Option<&str>) -> Result<u32, ()> {
    match cursor {
        Some(raw) => raw.parse::<u32>().map_err(|_| ()),
        None => Ok(0),
    }
}

/// Turn a search index's `next_offset` into the opaque cursor string returned to
/// clients (`None` => no more pages).
fn search_cursor(next_offset: Option<u32>) -> Option<String> {
    next_offset.map(|o| o.to_string())
}

/// Map an OpenSearch error to a 500 (an index outage is our problem, not the
/// client's).
fn opensearch_internal(err: agon_services_core::opensearch::OpenSearchError) -> poem::Error {
    error!("opensearch error: {err}");
    poem::Error::from_status(StatusCode::INTERNAL_SERVER_ERROR)
}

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

/// Request bodies longer than this are truncated before logging, so one
/// oversized payload can't blow up a log line (the field still names the
/// original length).
const MAX_LOGGED_BODY_CHARS: usize = 2048;

fn log_request(
    method: &str,
    uri: &Uri,
    status: StatusCode,
    latency: std::time::Duration,
    sub: Option<&str>,
    body: Option<&str>,
    error: Option<&str>,
) {
    info!(
        method,
        path = uri.path(),
        query = uri.query().unwrap_or(""),
        status = status.as_u16(),
        latency_ms = latency.as_millis() as u64,
        user.sub = sub.unwrap_or_default(),
        body = body.unwrap_or_default(),
        error = error.unwrap_or_default(),
        "Request complete"
    );
}

/// Request metrics recorded on the global OTel meter (exported via OTLP; see
/// agon_services_core::telemetry). Built once and reused so the instruments are stable.
///
/// Metric attributes are deliberately restricted to `http.request.method` and
/// `http.response.status_code` — low, bounded cardinality. The concrete request
/// path (which embeds IDs) is attached to the span instead, not the metrics, so
/// we don't blow up the Prometheus series count.
struct RequestMetrics {
    /// Total requests handled, by method + status.
    count: opentelemetry::metrics::Counter<u64>,
    /// Request duration in seconds, by method + status.
    duration: opentelemetry::metrics::Histogram<f64>,
}

impl RequestMetrics {
    fn global() -> &'static RequestMetrics {
        use std::sync::OnceLock;
        static METRICS: OnceLock<RequestMetrics> = OnceLock::new();
        METRICS.get_or_init(|| {
            let meter = opentelemetry::global::meter("agon-service");
            RequestMetrics {
                count: meter
                    .u64_counter("http.server.request.count")
                    .with_description("Total HTTP requests handled")
                    .build(),
                duration: meter
                    .f64_histogram("http.server.request.duration")
                    .with_description("HTTP request duration")
                    .with_unit("s")
                    .build(),
            }
        })
    }
}

/// Gatekeeps every `/admin/...` route in one place, so `AdminApi`'s handlers
/// don't each call `admin::require_admin` themselves. Verifies the bearer
/// token and checks `is_admin` here, before the request ever reaches
/// poem-openapi's routing; anything outside `/admin` passes straight
/// through. Must sit inside (run after) the `.data(dao)`/`.data(verifier)`
/// layers in the `Route` chain below, since it reads both from request data.
async fn admin_auth_middleware<E: Endpoint>(next: E, req: Request) -> Result<Response> {
    if !req.uri().path().starts_with("/admin") {
        return next.call(req).await.map(IntoResponse::into_response);
    }

    let token = req
        .headers()
        .get(poem::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| Error::from_string("missing bearer token", StatusCode::UNAUTHORIZED))?;

    let verifier = req
        .data::<auth::JwtVerifier>()
        .expect("JwtVerifier missing from request data");
    let claims = verifier.verify(token).await.map_err(|err| {
        Error::from_string(format!("Invalid JWT: {}", err.0), StatusCode::UNAUTHORIZED)
    })?;

    let dao = req
        .data::<dao::Dao>()
        .expect("Dao missing from request data");
    admin::require_admin(dao, &claims).await?;

    next.call(req).await.map(IntoResponse::into_response)
}

async fn log_middleware<E: Endpoint>(next: E, mut req: Request) -> Result<Response> {
    use opentelemetry::KeyValue;
    use std::time::Instant;

    let uri = req.uri().clone();
    let method = req.method().to_string();
    // Unverified — just for log correlation, read before `req` moves into
    // `next.call` below. See `auth::unverified_sub`.
    let sub = req
        .headers()
        .get(poem::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(auth::unverified_sub);

    // Buffer the body so it can be logged, then hand the same bytes back to
    // the real handler — nothing downstream notices. Only for text/JSON
    // bodies: uploads go straight to S3 via presigned URLs, never through
    // this API, so there's no large/binary request body to worry about here.
    let is_text_body = req
        .content_type()
        .is_some_and(|ct| ct.starts_with("application/json") || ct.starts_with("text/"));
    let body = if is_text_body {
        match req.take_body().into_bytes().await {
            Ok(bytes) => {
                req.set_body(bytes.clone());
                Some(String::from_utf8_lossy(&bytes).into_owned())
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let body = body.map(|b| {
        if b.chars().count() > MAX_LOGGED_BODY_CHARS {
            b.chars().take(MAX_LOGGED_BODY_CHARS).collect::<String>() + "...(truncated)"
        } else {
            b
        }
    });

    let start = Instant::now();

    let (status, error, result) = match next.call(req).await {
        Ok(resp) => {
            let resp = resp.into_response();
            (resp.status(), None, Ok(resp))
        }
        Err(err) => {
            let message = err.to_string();
            (err.status(), Some(message), Err(err))
        }
    };

    let elapsed = start.elapsed();
    log_request(
        &method,
        &uri,
        status,
        elapsed,
        sub.as_deref(),
        body.as_deref(),
        error.as_deref(),
    );

    // Record request count + latency on the global meter. Attributes are kept to
    // bounded-cardinality dimensions only (see RequestMetrics).
    let attrs = [
        KeyValue::new("http.request.method", method),
        KeyValue::new("http.response.status_code", status.as_u16() as i64),
    ];
    let metrics = RequestMetrics::global();
    metrics.count.add(1, &attrs);
    metrics.duration.record(elapsed.as_secs_f64(), &attrs);

    result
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
    let api_service = OpenApiService::new(
        (
            Api,
            admin::AdminApi,
            youtube::YoutubeApi,
            team_stats::TeamStatsApi,
            user_stats::UserStatsApi,
        ),
        "Agon API",
        "1.0",
    )
    .server(".");

    match args.command {
        Commands::RunServer { url: _ } => {
            info!("Starting up server");

            let ui = api_service.scalar();

            let table = std::env::var("AGON_TABLE_NAME").unwrap_or_else(|_| "agon".to_string());
            let dao = dao::Dao::from_env(table).await;

            // Object storage: presigned S3 uploads + CloudFront serving URLs.
            let assets = Assets::from_env().await;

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
                .nest("/", api_service)
                .nest("/docs", ui)
                .nest("/share", share::routes())
                .with(cors)
                .around(admin_auth_middleware)
                .data(dao)
                .data(DeviceTouchCache::new())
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

/// `agon_core::team_builder::scale` mirrors the rating engine's constants
/// because the engine itself can't be built for wasm. This is the one place
/// that can see both crates, so it's where drift between them is caught.
#[cfg(test)]
mod team_builder_scale_tests {
    use agon_core::team_builder::scale as tb;
    use agon_services_core::rating as engine;

    #[test]
    fn team_builder_scale_matches_the_rating_engine() {
        assert_eq!(tb::INITIAL_MU, engine::INITIAL_MU);
        assert_eq!(tb::INITIAL_SIGMA, engine::INITIAL_SIGMA);
        assert_eq!(tb::BETA, engine::BETA);
        assert_eq!(tb::PLACEMENT_MATCHES, engine::PLACEMENT_MATCHES);
        assert_eq!(tb::RATING_ORIGIN, engine::RATING_ORIGIN);
        assert_eq!(tb::SCALE, engine::SCALE);
        assert_eq!(tb::CONFIDENCE_SIGMAS, engine::CONFIDENCE_SIGMAS);
        for mu in [12.0, 25.0, 31.4] {
            assert_eq!(tb::display_rating(mu), engine::display_rating(mu));
        }
    }
}
