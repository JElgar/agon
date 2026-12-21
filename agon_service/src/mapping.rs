//! Boundary mapping between API models (poem-openapi) and DAO records.
//!
//! The DAO owns its own record types and shares nothing with the API. This
//! module is the single place that translates between the two, so handlers stay
//! thin and the coupling lives in one file.

use std::collections::HashMap;

use poem::error::InternalServerError;
use tracing::error;

use crate::live_score::{LiveEvent, LiveEventInput, NewLiveEventInput};
use crate::match_format::MatchFormat;
use crate::membership::{
    ExternalMember, Invitation, InvitationContext, InvitationKind, InvitationMatchContext,
    InvitationStatus, InvitationTeamContext, InvitationTournamentContext, JoinLink, JoinLinkScope,
    JoinRequest, JoinRequestStatus, MatchPlayerRole, Member, OpenJoinAudience, OpenJoinPolicy,
    OpenJoinScope, OpenJoinScopeKind, SideOpenJoinPolicy, TokenInvitation, UserInvitation,
    UserMember,
};
use crate::models::{
    BestFigure, Comment, ConfirmedScore, CreateMatchSeriesEndAfterNInput,
    CreateMatchSeriesEndInput, CreateMatchSeriesEndNeverInput, CreateMatchSeriesEndOnDateInput,
    DevicePlatform, FeedMatch, GenericPlayerStats, Location, Match, MatchOutcome, MatchPlayer,
    MatchSeries, MatchSeriesOccurrence, MatchSeriesSide, MatchSeriesStatus, MatchSide, MatchSocial,
    MatchStatus, MatchTournamentInfo, MatchType, PendingScore, Photo, RosterPreviewPlayer, Score,
    ScoreConfirmation, ScoreResponseKind, ScoreSubmission, ScoreSubmissionResponse,
    ScoreSubmissionStatus, SearchMatch, SetsScore, SimpleScore, SquadLabel, Tournament,
    TournamentEntry, TournamentEntryAudience, TournamentFormat, TournamentGenerationInput,
    TournamentGenerationManualInput, TournamentGenerationRoundRobinInput, TournamentJoinLink,
    TournamentMatchSummary, TournamentSeeding, UserProfile, UserStats,
};
use crate::models::{LadderPlacement, LadderRating, RatingHistoryPoint};
use crate::notification::{
    CommentNotification, FollowNotification, InvitationAcceptedNotification, LikeNotification,
    MatchInvitationNotification, MatchReminderNotification, Notification, NotificationKind,
    ReplyNotification, ScoreConfirmedNotification, ScoreSubmittedNotification,
    TeamEntryInvitationNotification, TeamInvitationNotification, TeamMatchJoinableNotification,
};
use crate::team::{AssignableTeamRole, Team, TeamListItem, TeamMember, TeamRole};
use agon_services_core::dao::error::DaoError;
use agon_services_core::sports::SportRecord;

use crate::sports::Sport;
use agon_services_core::dao::live_score_ops::NewLiveEvent;
use agon_services_core::dao::records::{
    BestFigureRecord, CommentRecord, ConfirmedScoreRecord, DevicePlatform as DevicePlatformRecord,
    EligibilityRuleRecord, EmbeddedInvitationRecord, GenericSportStatsRecord,
    InvitationContextRecord, InvitationKindRecord, InvitationRecord, JoinLinkRecord,
    JoinLinkScopeRecord, LiveEventPayloadRecord, LiveEventRecord, LocationRecord,
    MatchFormatRecord, MatchJoinRequestRecord, MatchLikeRecord, MatchPlayerRecord,
    MatchPlayerRole as MatchPlayerRoleRecord, MatchRecord, MatchScoreRecord, MatchSideRecord,
    NotificationKindRecord, NotificationRecord, OpenJoinAudienceRecord, OpenJoinPolicyRecord,
    OpenJoinScopeRecord, PendingScoreRecord, ScoreConfirmationRecord, ScoreRecord,
    ScoreResponseRecord, ScoreSubmissionRecord, SeriesEndRecord, SeriesOccurrenceRecord,
    SeriesRecord, SeriesSideRecord, SideOpenJoinPolicyRecord, TeamMemberRecord, TeamRecord,
    TournamentEntryAudienceRecord, TournamentEntryRecord, TournamentFormatRecord,
    TournamentGenerationRecord, TournamentRecord, TournamentRoundInfo, TournamentSeedingRecord,
    TournamentTeamFormationRecord, UserRecord, UserStatsRecord,
};
use agon_services_core::rating::ladder_for_tag;
use agon_services_core::rating::{PLACEMENT_MATCHES, display, published};

/// Parse an RFC-3339 timestamp string stored by the DAO into a UTC datetime,
/// defaulting to the epoch on a malformed value (reads never fail on bad data).
pub fn parse_ts(raw: &str) -> chrono::DateTime<chrono::Utc> {
    raw.parse::<chrono::DateTime<chrono::Utc>>()
        .unwrap_or(chrono::DateTime::<chrono::Utc>::UNIX_EPOCH)
}

/// Parse an optional stored timestamp.
pub fn parse_ts_opt(raw: &Option<String>) -> Option<chrono::DateTime<chrono::Utc>> {
    raw.as_deref().map(parse_ts)
}

/// Map an unexpected `DaoError` to a 500. Handlers deal with the *expected*
/// variants (Conflict/NotFound) explicitly by matching before calling this.
/// Logs the underlying error first — `InternalServerError` on its own gives
/// the client (and, until now, our own logs) nothing but a bare 500, which
/// makes anything unexpected here unreproducible after the fact.
pub fn dao_internal(err: DaoError) -> poem::Error {
    error!("DAO error: {err}");
    InternalServerError(err)
}

/// Every `MatchType`/`Score`/`MatchFormat`/`LiveEventInput` conversion and
/// per-sport dispatch the boundary layer needs, generated from the sport
/// registry (`agon_services_core::for_each_sport!`). Each modeled sport's arm calls
/// its `Sport` impl.
macro_rules! define_sport_dispatch {
    (
        modeled: [$( $variant:ident { tag: $tag:literal, key: $key:ident } ),+ $(,)?],
        generic: [$( $gvariant:ident { tag: $gtag:literal, key: $gkey:ident, label: $glabel:literal } ),* $(,)?] $(,)?
    ) => {
        /// Parse a stored sport tag into the API enum, defaulting unknown values
        /// rather than failing a read.
        pub fn match_type_from_tag(tag: &str) -> MatchType {
            match tag {
                $( $gtag => MatchType::$gvariant, )*
                $( $tag => MatchType::$variant, )+
                _ => MatchType::Other,
            }
        }

        /// The stored string tag for an API sport enum.
        pub fn match_type_tag(mt: &MatchType) -> &'static str {
            match mt {
                $( MatchType::$gvariant => $gtag, )*
                $( MatchType::$variant => $tag, )+
                MatchType::Other => "other",
            }
        }

        /// How a sport is named to people (e.g. share-card headings).
        pub fn match_type_label(mt: &MatchType) -> &'static str {
            match mt {
                $( MatchType::$gvariant => $glabel, )*
                $( MatchType::$variant => <agon_services_core::sports::$key::$variant as SportRecord>::LABEL, )+
                MatchType::Other => "Match",
            }
        }

        /// Whether a stored sport tag is one of the modeled sports — the ones
        /// with a live event log and a persisted live score record.
        pub fn is_live_scored_sport(tag: &str) -> bool {
            matches!(tag, $( $tag )|+)
        }

        pub fn score_from_record(rec: &ScoreRecord) -> Score {
            match rec {
                ScoreRecord::Simple { entries } => Score::Simple(SimpleScore {
                    entries: entries.clone(),
                }),
                ScoreRecord::Sets { entries } => Score::Sets(SetsScore {
                    entries: entries.clone(),
                }),
                $( ScoreRecord::$variant(r) => Score::$variant(<agon_services_core::sports::$key::$variant as Sport>::score_from_record(r)), )+
            }
        }

        pub fn score_to_record(score: &Score) -> ScoreRecord {
            match score {
                Score::Simple(s) => ScoreRecord::Simple {
                    entries: s.entries.clone(),
                },
                Score::Sets(s) => ScoreRecord::Sets {
                    entries: s.entries.clone(),
                },
                $( Score::$variant(s) => ScoreRecord::$variant(<agon_services_core::sports::$key::$variant as Sport>::score_to_record(s)), )+
            }
        }

        /// Wrap a `Score` into the `(sport, score)` record shape. The sport tag
        /// mirrors the union variant so a read can pick the right variant.
        pub fn match_score_to_record(score: &Score, last_seq: Option<u32>) -> MatchScoreRecord {
            let sport = match score {
                Score::Simple(_) => "simple",
                Score::Sets(_) => "sets",
                $( Score::$variant(_) => $tag, )+
            }
            .to_string();
            MatchScoreRecord {
                sport,
                score: score_to_record(score),
                last_seq,
            }
        }

        pub fn match_score_from_record(rec: &MatchScoreRecord) -> Score {
            score_from_record(&rec.score)
        }

        pub fn match_format_to_record(fmt: &MatchFormat) -> MatchFormatRecord {
            match fmt {
                $( MatchFormat::$variant(f) => MatchFormatRecord::$variant(<agon_services_core::sports::$key::$variant as Sport>::format_to_record(f)), )+
            }
        }

        /// Build the API `MatchFormat` from a stored record.
        pub fn match_format_from_record(rec: &MatchFormatRecord) -> MatchFormat {
            match rec {
                $( MatchFormatRecord::$variant(f) => MatchFormat::$variant(<agon_services_core::sports::$key::$variant as Sport>::format_from_record(f)), )+
            }
        }

        /// The sport tag a `MatchFormat` is for — used to reject a format that
        /// doesn't match the match's own sport.
        pub fn match_format_sport_tag(fmt: &MatchFormat) -> &'static str {
            match fmt {
                $( MatchFormat::$variant(_) => $tag, )+
            }
        }

        /// The stored sport tag for a live event, mirroring the union variant so a
        /// read can pick the right variant back out.
        pub fn live_event_sport_tag(event: &LiveEventInput) -> &'static str {
            match event {
                $( LiveEventInput::$variant(_) => $tag, )+
            }
        }

        pub fn live_event_input_to_record(event: &LiveEventInput) -> LiveEventPayloadRecord {
            match event {
                $( LiveEventInput::$variant(e) => LiveEventPayloadRecord::$variant(<agon_services_core::sports::$key::$variant as Sport>::live_event_to_record(e)), )+
            }
        }

        pub fn live_event_payload_from_record(rec: &LiveEventPayloadRecord) -> LiveEventInput {
            match rec {
                $( LiveEventPayloadRecord::$variant(e) => LiveEventInput::$variant(<agon_services_core::sports::$key::$variant as Sport>::live_event_from_record(e)), )+
            }
        }

        /// Folds a match's live event log into its full detail. `None` if
        /// `match_type` isn't a modeled sport.
        ///
        /// `records` is whatever the DAO currently has on record, in seq order — a
        /// deleted event is already absent from it and an amended one already shows
        /// its corrected content, so there's no filtering pass needed here.
        pub fn derive_live_score(
            match_type: &str,
            records: &[LiveEventRecord],
            format: Option<&MatchFormatRecord>,
        ) -> Option<Score> {
            match match_type {
                $(
                    $tag => {
                        type S = agon_services_core::sports::$key::$variant;
                        let events: Vec<_> = records
                            .iter()
                            .filter_map(|r| match &r.payload {
                                LiveEventPayloadRecord::$variant(e) => Some((
                                    parse_ts(&r.occurred_at),
                                    <S as Sport>::live_event_from_record(e),
                                )),
                                #[allow(unreachable_patterns)]
                                _ => None,
                            })
                            .collect();
                        #[allow(unreachable_patterns)]
                        let format = match format {
                            Some(MatchFormatRecord::$variant(f)) => Some(<S as Sport>::format_from_record(f)),
                            _ => None,
                        };
                        Some(Score::$variant(<S as Sport>::from_events(&events, format.as_ref())))
                    }
                )+
                _ => None,
            }
        }

        /// Map the stored, one-field-per-sport `UserStatsRecord` to the public
        /// `UserStats` — `None` for any sport with no stored entry, same as the
        /// DAO side.
        pub fn user_stats_from_record(stats: &UserStatsRecord) -> UserStats {
            UserStats {
                $( $key: stats.$key.as_ref().map(<agon_services_core::sports::$key::$variant as Sport>::stats_from_record), )+
                $( $gkey: stats.$gkey.as_ref().map(generic_stats_from_record), )*
                other: stats.other.as_ref().map(generic_stats_from_record),
            }
        }

        /// Map a stored `SideResultRecord` to the public `SportSideResult`.
        pub fn side_result_from_record(
            result: &agon_services_core::sports::SideResultRecord,
        ) -> crate::models::SportSideResult {
            crate::models::SportSideResult {
                $( $key: result.$key.as_ref().map(<agon_services_core::sports::$key::$variant as Sport>::side_result_from_record), )+
            }
        }

        /// Map a stored `MatchStatsRecord` to the public `SportMatchStats`.
        pub fn match_stats_from_record(
            stats: &agon_services_core::sports::MatchStatsRecord,
        ) -> crate::models::SportMatchStats {
            crate::models::SportMatchStats {
                $( $key: stats.$key.as_ref().map(<agon_services_core::sports::$key::$variant as Sport>::match_stats_from_record), )+
            }
        }

        /// Map a stored `UserBestsRecord` to the public `SportBests`.
        pub fn bests_from_record(
            bests: &agon_services_core::sports::UserBestsRecord,
        ) -> crate::models::SportBests {
            crate::models::SportBests {
                $( $key: bests.$key.as_ref().map(<agon_services_core::sports::$key::$variant as Sport>::bests_from_record), )+
            }
        }

        /// Every side id a score references — what a submitted score is
        /// validated against (each must be one of the match's own sides).
        pub fn score_side_ids(score: &Score) -> Vec<&str> {
            match score {
                Score::Simple(s) => s.entries.keys().map(|k| k.as_str()).collect(),
                Score::Sets(s) => s.entries.keys().map(|k| k.as_str()).collect(),
                $( Score::$variant(s) => <agon_services_core::sports::$key::$variant as Sport>::side_ids(s), )+
            }
        }

        /// Re-point a `Score`'s request-scoped client ids to the real side/player
        /// ids assigned at creation — side ids via `CreateMatchSideInput.client_id`,
        /// player ids via a real user's own id or a guest's
        /// `CreateMatchExternalInviteInput.client_id` (see `create_match`).
        /// Returns `None` if any referenced side or player is unknown.
        pub fn resolve_score_ids(
            score: &Score,
            side_ids: &HashMap<String, String>,
            player_ids: &HashMap<String, String>,
        ) -> Option<Score> {
            let map = |client_id: &str| side_ids.get(client_id).cloned();
            match score {
                Score::Simple(s) => {
                    let mut entries = HashMap::with_capacity(s.entries.len());
                    for (side_id, points) in &s.entries {
                        entries.insert(map(side_id)?, *points);
                    }
                    Some(Score::Simple(SimpleScore { entries }))
                }
                Score::Sets(s) => {
                    let mut entries = HashMap::with_capacity(s.entries.len());
                    for (side_id, sets) in &s.entries {
                        entries.insert(map(side_id)?, sets.clone());
                    }
                    Some(Score::Sets(SetsScore { entries }))
                }
                $(
                    Score::$variant(s) => Some(Score::$variant(
                        <agon_services_core::sports::$key::$variant as Sport>::resolve_ids(s, side_ids, player_ids)?,
                    )),
                )+
            }
        }

        /// Set a score's resolved-players map, whichever variant it is. No-op
        /// for `Score::Simple`/`Score::Sets`, which have no such field.
        pub fn set_score_players(score: &mut Score, resolved: HashMap<String, RosterPreviewPlayer>) {
            match score {
                $( Score::$variant(s) => <agon_services_core::sports::$key::$variant as Sport>::set_players(s, resolved), )+
                Score::Simple(_) | Score::Sets(_) => {}
            }
        }

        /// Every player id referenced anywhere in a score — the set
        /// `crate::hydrate::hydrate_score_players` resolves names for. Empty for
        /// `Score::Simple`/`Score::Sets`, which don't reference players.
        pub fn score_player_ids(score: &Score) -> Vec<String> {
            match score {
                $( Score::$variant(s) => <agon_services_core::sports::$key::$variant as Sport>::player_ids(s), )+
                Score::Simple(_) | Score::Sets(_) => Vec::new(),
            }
        }

        /// Derives the winner (when decidable) from a live-scored match's
        /// persisted score — used by `update_match` to finish a live-scored
        /// match without the client resubmitting a result the server can work
        /// out. `side_ids` is the match's own two side ids. `None` for
        /// `Score::Simple`/`Score::Sets`, where the client always supplies
        /// `winner_side_id` itself.
        pub fn winner_from_score(score: &Score, side_ids: &[String]) -> Option<String> {
            match score {
                $( Score::$variant(s) => <agon_services_core::sports::$key::$variant as Sport>::winner(s, side_ids), )+
                Score::Simple(_) | Score::Sets(_) => None,
            }
        }

        /// The incremental live-scoring fast path: folds `new_events` into
        /// `score` in place. `false` if they couldn't be applied — an event for
        /// a different sport than `score`'s (already rejected earlier in
        /// `append_live_events`), or a `Simple`/`Sets` score (live scoring
        /// never creates one).
        pub fn apply_new_live_events(
            score: &mut Score,
            new_events: &[NewLiveEventInput],
            format: Option<&MatchFormatRecord>,
        ) -> bool {
            match score {
                $(
                    Score::$variant(s) => {
                        type S = agon_services_core::sports::$key::$variant;
                        #[allow(unreachable_patterns)]
                        let format = match format {
                            Some(MatchFormatRecord::$variant(f)) => Some(<S as Sport>::format_from_record(f)),
                            _ => None,
                        };
                        for e in new_events {
                            #[allow(unreachable_patterns)]
                            let LiveEventInput::$variant(event) = &e.event else {
                                return false;
                            };
                            <S as Sport>::apply_event(s, e.occurred_at, event, format.as_ref());
                        }
                        true
                    }
                )+
                Score::Simple(_) | Score::Sets(_) => false,
            }
        }
    };
}
agon_services_core::for_each_sport!(define_sport_dispatch);

/// How many matches `stats` records played in `sport_tag` (`match_type_tag`'s
/// output) — the figure an `EligibilityRuleRecord::MinMatchesPlayed` rule
/// judges a candidate against. `0` for a sport with no stored entry at all
/// (nothing played, same as every sparse per-sport counter) and for `"other"`
/// (no dedicated stats record for it — see `UserStatsRecord::other`, which
/// *is* a `GenericSportStatsRecord`, but open-join eligibility on an
/// uncategorized sport has nothing meaningful to compare, so it's always
/// unmet rather than silently falling back to a wrong count).
pub fn matches_played_for_sport(stats: &UserStatsRecord, sport_tag: &str) -> u64 {
    match sport_tag {
        "cricket" => stats
            .cricket
            .as_ref()
            .map_or(0, |s| s.common.matches_played),
        "football" => stats
            .football
            .as_ref()
            .map_or(0, |s| s.common.matches_played),
        "tennis" => stats.tennis.as_ref().map_or(0, |s| s.common.matches_played),
        "badminton" => stats.badminton.as_ref().map_or(0, |s| s.matches_played),
        "squash" => stats.squash.as_ref().map_or(0, |s| s.matches_played),
        "table_tennis" => stats.table_tennis.as_ref().map_or(0, |s| s.matches_played),
        "netball" => stats
            .netball
            .as_ref()
            .map_or(0, |s| s.common.matches_played),
        _ => 0,
    }
}

pub fn open_join_audience_from_record(rec: OpenJoinAudienceRecord) -> OpenJoinAudience {
    match rec {
        OpenJoinAudienceRecord::Individuals => OpenJoinAudience::Individuals,
        OpenJoinAudienceRecord::Teams => OpenJoinAudience::Teams,
        OpenJoinAudienceRecord::Both => OpenJoinAudience::Both,
    }
}

pub fn open_join_audience_to_record(audience: OpenJoinAudience) -> OpenJoinAudienceRecord {
    match audience {
        OpenJoinAudience::Individuals => OpenJoinAudienceRecord::Individuals,
        OpenJoinAudience::Teams => OpenJoinAudienceRecord::Teams,
        OpenJoinAudience::Both => OpenJoinAudienceRecord::Both,
    }
}

/// Build the API `OpenJoinPolicy` from the stored record, flattening
/// `rules` back into `min_matches_played` — the inverse of
/// `open_join_policy_to_record`. A stored `MinRating` rule (not settable
/// through this API today, only ever written directly) is silently dropped
/// rather than surfaced, same as any other field this read side doesn't
/// have a slot for.
pub fn open_join_policy_from_record(rec: &OpenJoinPolicyRecord) -> OpenJoinPolicy {
    let min_matches_played = rec.rules.iter().find_map(|r| match r {
        EligibilityRuleRecord::MinMatchesPlayed { min } => Some(*min),
        _ => None,
    });
    OpenJoinPolicy {
        audience: open_join_audience_from_record(rec.audience),
        min_matches_played,
        requires_approval: rec.requires_approval,
        max_open_spots: rec.max_open_spots,
    }
}

/// Build the stored record from the API input — the inverse of
/// `open_join_policy_from_record`.
pub fn open_join_policy_to_record(
    input: &crate::membership::OpenJoinPolicyInput,
) -> OpenJoinPolicyRecord {
    OpenJoinPolicyRecord {
        audience: open_join_audience_to_record(input.audience),
        rules: open_join_rules_to_record(input),
        requires_approval: input.requires_approval,
        max_open_spots: input.max_open_spots,
    }
}

/// Flatten an `OpenJoinPolicyInput`'s named eligibility fields into
/// `EligibilityRuleRecord`s — shared by `open_join_policy_to_record` (match-
/// wide) and `side_open_join_policy_to_record` (per-side), which differ only
/// in what they do with `max_open_spots`.
fn open_join_rules_to_record(
    input: &crate::membership::OpenJoinPolicyInput,
) -> Vec<EligibilityRuleRecord> {
    let mut rules = Vec::new();
    if let Some(min) = input.min_matches_played {
        rules.push(EligibilityRuleRecord::MinMatchesPlayed { min });
    }
    rules
}

/// Build the API `OpenJoinScope` from the stored record — the inverse of
/// how `set_open_join_policy` builds an `OpenJoinScopeRecord` from
/// `OpenJoinScopeInput`.
pub fn open_join_scope_from_record(rec: &OpenJoinScopeRecord) -> OpenJoinScope {
    match rec {
        OpenJoinScopeRecord::MatchWide(policy) => OpenJoinScope {
            mode: OpenJoinScopeKind::MatchWide,
            policy: Some(open_join_policy_from_record(policy)),
        },
        OpenJoinScopeRecord::PerSide => OpenJoinScope {
            mode: OpenJoinScopeKind::PerSide,
            policy: None,
        },
    }
}

/// Build a side's own stored policy from the API input — the `per_side`-
/// scope analogue of `open_join_policy_to_record`. The match-wide
/// `max_open_spots` field has no side-level meaning here (a side caps
/// itself via `MatchSideRecord::max_open_spots` instead), so it's dropped
/// rather than surfaced on `OpenJoinPolicyInput`'s reused shape.
pub fn side_open_join_policy_to_record(
    input: &crate::membership::OpenJoinPolicyInput,
) -> SideOpenJoinPolicyRecord {
    SideOpenJoinPolicyRecord {
        audience: open_join_audience_to_record(input.audience),
        rules: open_join_rules_to_record(input),
        requires_approval: input.requires_approval,
    }
}

/// Build the API `SideOpenJoinPolicy` from a side's stored policy — the
/// inverse of `side_open_join_policy_to_record`.
pub fn side_open_join_policy_from_record(rec: &SideOpenJoinPolicyRecord) -> SideOpenJoinPolicy {
    let min_matches_played = rec.rules.iter().find_map(|r| match r {
        EligibilityRuleRecord::MinMatchesPlayed { min } => Some(*min),
        _ => None,
    });
    SideOpenJoinPolicy {
        audience: open_join_audience_from_record(rec.audience),
        min_matches_played,
        requires_approval: rec.requires_approval,
    }
}

/// Build the API `JoinRequest` for one request, hydrating name/avatar from
/// an already fetched `users` batch — same pattern as
/// `waitlist_entry_response`.
pub fn join_request_response(
    rec: &MatchJoinRequestRecord,
    users: &std::collections::HashMap<String, UserRecord>,
) -> JoinRequest {
    let record = users.get(&rec.user_id);
    let status = match rec.status.as_str() {
        "approved" => JoinRequestStatus::Approved,
        "declined" => JoinRequestStatus::Declined,
        _ => JoinRequestStatus::Pending,
    };
    JoinRequest {
        user_id: rec.user_id.clone(),
        name: record.map(|u| u.name.clone()).unwrap_or_default(),
        avatar_url: record.and_then(|u| u.profile_image_url.clone()),
        side_id: rec.side_id.clone(),
        requested_at: parse_ts(&rec.requested_at),
        status,
        decided_at: rec.decided_at.as_deref().map(parse_ts),
    }
}

/// The largest `max_players` at which a side with no team and no custom
/// name is identified by its players' names ("Sam" or "Sam & Alex"). Past
/// this a roster-derived name stops reading as an identity, so a bigger
/// side has to be named (see `create_match`/`update_match`).
pub const ROSTER_IDENTITY_MAX_PLAYERS: u32 = 2;

/// Whether a side capped at `max_players` is small enough to be identified
/// by its roster rather than needing a name. An uncapped side never is.
pub fn has_roster_identity(max_players: Option<u32>) -> bool {
    max_players.is_some_and(|n| n <= ROSTER_IDENTITY_MAX_PLAYERS)
}

/// A side's identity derived purely from who's on it: the lone player's
/// name for a 1-player side, or both players' names joined with "&" for a
/// 2-player side. Only meaningful for a side whose cap passes
/// [`has_roster_identity`] — a bigger side with one early joiner isn't "that
/// player's side", it just hasn't filled up yet, so callers gate this
/// behind that check rather than calling it whenever a side happens to have
/// 1-2 players right now. `None` for any other roster size.
pub fn roster_identity_name<'a>(names: impl Iterator<Item = &'a str>) -> Option<String> {
    let names: Vec<&str> = names.collect();
    match names.as_slice() {
        [a] => Some(a.to_string()),
        [a, b] => Some(format!("{a} & {b}")),
        _ => None,
    }
}

/// Map the API's device-platform enum to the DAO-owned one.
pub fn device_platform_to_record(p: &DevicePlatform) -> DevicePlatformRecord {
    match p {
        DevicePlatform::Web => DevicePlatformRecord::Web,
        DevicePlatform::Android => DevicePlatformRecord::Android,
        DevicePlatform::Ios => DevicePlatformRecord::Ios,
    }
}

/// Build the public `UserProfile` from a stored user record (its inline
/// per-sport `stats` map) and the viewer-relative follow flag.
pub fn user_profile_from_record(user: &UserRecord, is_followed_by_me: bool) -> UserProfile {
    UserProfile {
        id: user.id.clone(),
        name: user.name.clone(),
        profile_image: user.profile_image_url.as_ref().map(|url| Photo {
            image_url: url.clone(),
            asset_id: None,
        }),
        stats: user_stats_from_record(&user.stats),
        follower_count: user.follower_count as u32,
        following_count: user.following_count as u32,
        is_followed_by_me,
        ratings: published_ratings_from_record(user),
    }
}

/// A user's published ratings, ordered by ladder, for any profile view.
///
/// The filter is the whole point: a stored rating exists for every ladder the
/// user has played a ranked match on, and only the ones past placements may
/// be shown. The rest are dropped here, at the one boundary where a rating
/// becomes something anyone can read — rather than left to each caller to
/// remember, which is how an unplaced number eventually reaches a response.
///
/// Used for the caller's own profile as well as everybody else's. A rating
/// mid-placements is withheld from the player it belongs to too, so there is
/// no second, more generous version of this function to keep in step.
///
/// Ordered by ladder for the reason [`rating_opt_ins_from_record`] is: the
/// record is a map, and a list that reshuffles between two reads of an
/// unchanged profile makes a client diff it for nothing.
pub fn published_ratings_from_record(user: &UserRecord) -> Vec<LadderRating> {
    let mut ratings: Vec<LadderRating> = user
        .ratings
        .iter()
        .filter(|(_, rating)| published(rating.matches_rated))
        .map(|(ladder, rating)| {
            let display = display(rating.mu, rating.sigma);
            LadderRating {
                ladder: ladder.clone(),
                rating: display.rating,
                confidence: display.confidence,
                floor: display.floor,
                matches_rated: rating.matches_rated as u32,
            }
        })
        .collect();
    ratings.sort_by(|a, b| a.ladder.cmp(&b.ladder));
    ratings
}

/// A user's in-progress placements, ordered by ladder, for their own
/// `/users/me`.
///
/// Complements [`published_ratings_from_record`] exactly: every ladder with a
/// stored rating is in one list or the other, never both and never neither.
/// Together they are the answer to "where do I stand", which is why this one
/// is only ever sent to the player themselves — "two more games" is progress
/// they are owed, and a stranger's placement progress is a hint about a
/// number deliberately withheld.
///
/// A ladder with no rating stored is simply absent. There is no act that
/// starts placements early any more: the counter and the rating are written
/// by the same match, so nought played and no rating are the same state.
/// One stored rating movement as a chart point.
///
/// `rating`, `confidence`, `floor` and `rating_before` are all *displayed*
/// numbers, computed through `rating::scale` here like every other rating the
/// API returns, so retuning the scale moves every chart at once rather than
/// needing a backfill. `delta` is the deliberate exception: it is read
/// straight off the record because it is a log of what the player was told on
/// the day, and recomputing it would quietly rewrite that.
#[must_use]
pub fn rating_history_point_from_record(
    rec: &agon_services_core::dao::records::RatingHistoryRecord,
) -> RatingHistoryPoint {
    let after = display(rec.movement.mu_after, rec.movement.sigma_after);
    RatingHistoryPoint {
        match_id: rec.match_id.clone(),
        played_at: parse_ts(&rec.played_at),
        rating: after.rating,
        confidence: after.confidence,
        floor: after.floor,
        rating_before: display(rec.movement.mu_before, rec.movement.sigma_before).rating,
        delta: rec.movement.display_delta,
    }
}

pub fn rating_placements_from_record(user: &UserRecord) -> Vec<LadderPlacement> {
    let mut placements: Vec<LadderPlacement> = user
        .ratings
        .iter()
        .filter(|(_, rating)| !published(rating.matches_rated))
        .map(|(ladder, rating)| LadderPlacement {
            ladder: ladder.clone(),
            played: rating.matches_rated as u32,
            required: PLACEMENT_MATCHES as u32,
        })
        .collect();
    placements.sort_by(|a, b| a.ladder.cmp(&b.ladder));
    placements
}

/// Map the counters common to every sport, deriving win % from matches
/// played. Shared by every sport's own `stats_from_record`
/// (`crate::sports::<sport>`) and the generic sports' entries in
/// `user_stats_from_record`.
pub(crate) fn generic_stats_from_record(rec: &GenericSportStatsRecord) -> GenericPlayerStats {
    let win_percentage = if rec.matches_played == 0 {
        None
    } else {
        Some((rec.wins as f32 / rec.matches_played as f32) * 100.0)
    };
    GenericPlayerStats {
        matches_played: rec.matches_played as i32,
        wins: rec.wins as i32,
        draws: rec.draws as i32,
        losses: rec.losses as i32,
        win_percentage,
    }
}

/// Map a stored personal-best entry to the API model.
pub(crate) fn best_figure_from_record(b: &BestFigureRecord) -> BestFigure {
    BestFigure {
        value: b.value as i32,
        match_id: b.match_id.clone(),
    }
}

// ===========================================================================
// Match status
// ===========================================================================

pub fn match_status_from_str(s: &str) -> MatchStatus {
    match s {
        "scheduled" => MatchStatus::Scheduled,
        "in_progress" => MatchStatus::InProgress,
        "completed" => MatchStatus::Completed,
        "cancelled" => MatchStatus::Cancelled,
        _ => MatchStatus::Scheduled,
    }
}

pub fn match_status_str(s: &MatchStatus) -> &'static str {
    match s {
        MatchStatus::Scheduled => "scheduled",
        MatchStatus::InProgress => "in_progress",
        MatchStatus::Completed => "completed",
        MatchStatus::Cancelled => "cancelled",
    }
}

// ===========================================================================
// Match series: SeriesRecord <-> MatchSeries, and the shared
// CreateMatchSeriesEndInput <-> SeriesEndRecord / side templates used by both
// the create input and the `MatchSeries` read model (same reuse pattern as
// `Score`, which also serves both a create-time input and a read field).
// ===========================================================================

pub fn match_series_status_from_str(s: &str) -> MatchSeriesStatus {
    match s {
        "generating" => MatchSeriesStatus::Generating,
        "active" => MatchSeriesStatus::Active,
        "paused" => MatchSeriesStatus::Paused,
        "ended" => MatchSeriesStatus::Ended,
        _ => MatchSeriesStatus::Generating,
    }
}

pub fn match_series_status_str(s: &MatchSeriesStatus) -> &'static str {
    match s {
        MatchSeriesStatus::Generating => "generating",
        MatchSeriesStatus::Active => "active",
        MatchSeriesStatus::Paused => "paused",
        MatchSeriesStatus::Ended => "ended",
    }
}

/// `CreateMatchSeriesEndInput` -> `SeriesEndRecord`.
pub fn series_end_record_from_input(end: &CreateMatchSeriesEndInput) -> SeriesEndRecord {
    match end {
        CreateMatchSeriesEndInput::OnDate(d) => SeriesEndRecord::OnDate {
            date: d.date.clone(),
        },
        CreateMatchSeriesEndInput::AfterN(n) => SeriesEndRecord::AfterN { count: n.count },
        CreateMatchSeriesEndInput::Never(_) => SeriesEndRecord::Never,
    }
}

/// `SeriesEndRecord` -> `CreateMatchSeriesEndInput` (reused as the `ends`
/// field's output type too — see this section's doc comment).
pub fn series_end_input_from_record(rec: &SeriesEndRecord) -> CreateMatchSeriesEndInput {
    match rec {
        SeriesEndRecord::OnDate { date } => {
            CreateMatchSeriesEndInput::OnDate(CreateMatchSeriesEndOnDateInput {
                date: date.clone(),
            })
        }
        SeriesEndRecord::AfterN { count } => {
            CreateMatchSeriesEndInput::AfterN(CreateMatchSeriesEndAfterNInput { count: *count })
        }
        SeriesEndRecord::Never => {
            CreateMatchSeriesEndInput::Never(CreateMatchSeriesEndNeverInput {})
        }
    }
}

pub fn match_series_side_from_record(rec: &SeriesSideRecord) -> MatchSeriesSide {
    MatchSeriesSide {
        client_id: rec.client_id.clone(),
        team_id: rec.team_id.clone(),
        name: rec.name.clone(),
        colour: rec.colour.clone(),
        max_players: rec.max_players,
    }
}

pub fn match_series_from_record(rec: &SeriesRecord) -> MatchSeries {
    MatchSeries {
        id: rec.id.clone(),
        created_by_user_id: rec.created_by_user_id.clone(),
        match_type: match_type_from_tag(&rec.match_type),
        name: rec.name.clone(),
        description: rec.description.clone(),
        location: rec.location.as_ref().map(location_from_record),
        frequency: rec.frequency.clone(),
        weekday: rec.weekday,
        ends: series_end_input_from_record(&rec.ends),
        sides: rec
            .sides
            .iter()
            .map(match_series_side_from_record)
            .collect(),
        ranked: rec.ranked,
        rating_ladder: rating_ladder_for(&rec.match_type, rec.ranked),
        admin_user_ids: rec
            .authority
            .iter()
            .filter(|(_, role)| **role == MatchPlayerRoleRecord::Admin)
            .map(|(uid, _)| uid.clone())
            .collect(),
        status: match_series_status_from_str(&rec.status),
        occurrences_generated: rec.occurrences_generated,
        created_at: parse_ts(&rec.created_at),
    }
}

pub fn match_series_occurrence_from_record(
    rec: &SeriesOccurrenceRecord,
    tournament: Option<&TournamentRecord>,
) -> MatchSeriesOccurrence {
    MatchSeriesOccurrence {
        index: rec.index,
        starts_at: parse_ts(&rec.starts_at),
        match_id: rec.match_id.clone(),
        tournament_id: tournament.map(|t| t.id.clone()),
        tournament_name: tournament.map(|t| t.name.clone()),
    }
}

/// Collapses `TournamentRecord::team_formation` (`None` for every
/// tournament except a teamless one) into the two plain strings the API
/// exposes, same spirit as `format`/`seeding`'s own open-string fields.
pub fn tournament_from_record(rec: &TournamentRecord) -> Tournament {
    let (team_formation, team_formation_auto_by) = match &rec.team_formation {
        None => (None, None),
        Some(TournamentTeamFormationRecord::Manual) => (Some("manual".to_string()), None),
        Some(TournamentTeamFormationRecord::Auto { by }) => {
            (Some("auto".to_string()), Some(by.clone()))
        }
    };
    Tournament {
        id: rec.id.clone(),
        created_by_user_id: rec.created_by_user_id.clone(),
        name: rec.name.clone(),
        description: rec.description.clone(),
        match_type: match_type_from_tag(&rec.match_type),
        format: tournament_format_from_record(rec.format),
        match_format: rec.match_format.as_ref().map(match_format_from_record),
        status: rec.status.clone(),
        entry_audience: tournament_entry_audience_from_record(rec.entry_audience),
        team_formation,
        team_formation_auto_by,
        squad_size: rec.squad_size,
        min_teams: rec.min_teams,
        max_teams: rec.max_teams,
        location: rec.location.as_ref().map(location_from_record),
        frequency: rec.frequency.clone(),
        weekday: rec.weekday,
        first_round_starts_at: parse_ts(&rec.first_round_starts_at),
        timezone: rec.timezone.clone(),
        points_win: rec.points_win,
        points_draw: rec.points_draw,
        points_loss: rec.points_loss,
        seeding: tournament_seeding_from_record(rec.seeding),
        generation: match rec.format {
            TournamentFormatRecord::Knockout | TournamentFormatRecord::Rotating => None,
            TournamentFormatRecord::League => {
                Some(tournament_generation_from_record(rec.generation))
            }
        },
        entry_count: rec.entry_count,
        open_join: rec.open_join.as_ref().map(open_join_policy_from_record),
        viewer_role: None,
        viewer_entry_status: None,
        squad_labels: rec
            .squad_labels
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    SquadLabel {
                        name: v.name.clone(),
                        colour: v.colour.clone(),
                    },
                )
            })
            .collect(),
        created_at: parse_ts(&rec.created_at),
    }
}

pub fn tournament_generation_from_record(
    rec: TournamentGenerationRecord,
) -> TournamentGenerationInput {
    match rec {
        TournamentGenerationRecord::Manual => {
            TournamentGenerationInput::Manual(TournamentGenerationManualInput {})
        }
        TournamentGenerationRecord::RoundRobin { times } => {
            TournamentGenerationInput::RoundRobin(TournamentGenerationRoundRobinInput { times })
        }
    }
}

pub fn tournament_format_from_record(rec: TournamentFormatRecord) -> TournamentFormat {
    match rec {
        TournamentFormatRecord::Knockout => TournamentFormat::Knockout,
        TournamentFormatRecord::League => TournamentFormat::League,
        TournamentFormatRecord::Rotating => TournamentFormat::Rotating,
    }
}

pub fn tournament_entry_audience_from_record(
    rec: TournamentEntryAudienceRecord,
) -> TournamentEntryAudience {
    match rec {
        TournamentEntryAudienceRecord::Teams => TournamentEntryAudience::Teams,
        TournamentEntryAudienceRecord::Players => TournamentEntryAudience::Players,
    }
}

pub fn tournament_seeding_from_record(rec: TournamentSeedingRecord) -> TournamentSeeding {
    match rec {
        TournamentSeedingRecord::Random => TournamentSeeding::Random,
        TournamentSeedingRecord::Manual => TournamentSeeding::Manual,
    }
}

/// A match's `MatchTournamentInfo`, if it was generated by a tournament —
/// shared by `match_from_records`, `feed_match_from_records` and
/// `search_match_from_records` so a client can link back to the tournament
/// from any of the three without a second lookup. `tournaments` is a
/// pre-fetched batch (see `Dao::batch_get_tournaments`), keyed by tournament
/// id — `None` if the match's tournament isn't in it (shouldn't happen for a
/// live tournament_id, but a match outlives nothing getting deleted, so this
/// degrades to no tournament info rather than panicking).
fn match_tournament_info_from_record(
    rec: &MatchRecord,
    tournaments: &std::collections::HashMap<String, TournamentRecord>,
) -> Option<MatchTournamentInfo> {
    let tournament_id = rec.tournament_id.clone()?;
    let tournament = tournaments.get(&tournament_id)?;
    let round_info = rec
        .tournament_round
        .unwrap_or(TournamentRoundInfo { round: 0, slot: 0 });
    Some(MatchTournamentInfo {
        tournament_id,
        tournament_name: tournament.name.clone(),
        format: tournament_format_from_record(tournament.format),
        status: tournament.status.clone(),
        round: round_info.round,
        slot: round_info.slot,
    })
}

/// `GET /tournaments/{id}/matches` row — the fields a bracket/fixtures list
/// needs, deliberately lighter than `match_from_records` (no roster lookup).
pub fn tournament_match_summary_from_record(rec: &MatchRecord) -> TournamentMatchSummary {
    let round_info = rec
        .tournament_round
        .unwrap_or(TournamentRoundInfo { round: 0, slot: 0 });
    TournamentMatchSummary {
        id: rec.id.clone(),
        round: round_info.round,
        slot: round_info.slot,
        starts_at: parse_ts(&rec.starts_at),
        status: match_status_from_str(&rec.status),
        sides: rec.sides.values().map(match_side_from_record).collect(),
        confirmed_score: rec
            .confirmed_score
            .as_ref()
            .map(confirmed_score_from_record),
    }
}

pub fn tournament_entry_from_record(rec: &TournamentEntryRecord) -> TournamentEntry {
    TournamentEntry {
        tournament_id: rec.tournament_id.clone(),
        entrant_id: rec.entrant_id.clone(),
        status: rec.status.clone(),
        seed: rec.seed,
        squad: rec.squad,
        display_name: rec.display_name.clone(),
        added_by_user_id: rec.added_by_user_id.clone(),
        created_at: parse_ts(&rec.created_at),
    }
}

// ===========================================================================
// Score (union) <-> ScoreRecord
// ===========================================================================

pub fn confirmed_score_from_record(rec: &ConfirmedScoreRecord) -> ConfirmedScore {
    ConfirmedScore {
        score: score_from_record(&rec.score),
        winner_side_id: rec.winner_side_id.clone(),
    }
}

pub fn pending_score_from_record(rec: &PendingScoreRecord) -> PendingScore {
    PendingScore {
        submission_id: rec.submission_id.clone(),
        score: score_from_record(&rec.score),
        winner_side_id: rec.winner_side_id.clone(),
        confirmations: rec
            .confirmations
            .iter()
            .map(score_confirmation_from_record)
            .collect(),
    }
}

pub fn score_confirmation_from_record(rec: &ScoreConfirmationRecord) -> ScoreConfirmation {
    ScoreConfirmation {
        side_id: rec.side_id.clone(),
        confirmed_by_player_id: rec.confirmed_by_player_id.clone(),
        confirmed_at: parse_ts(&rec.confirmed_at),
    }
}

// ===========================================================================
// Score submissions
// ===========================================================================

pub fn score_submission_status_from_str(s: &str) -> ScoreSubmissionStatus {
    match s {
        "pending" => ScoreSubmissionStatus::Pending,
        "confirmed" => ScoreSubmissionStatus::Confirmed,
        "disputed" => ScoreSubmissionStatus::Disputed,
        "superseded" => ScoreSubmissionStatus::Superseded,
        _ => ScoreSubmissionStatus::Pending,
    }
}

pub fn score_submission_status_str(s: &ScoreSubmissionStatus) -> &'static str {
    match s {
        ScoreSubmissionStatus::Pending => "pending",
        ScoreSubmissionStatus::Confirmed => "confirmed",
        ScoreSubmissionStatus::Disputed => "disputed",
        ScoreSubmissionStatus::Superseded => "superseded",
    }
}

pub fn score_response_kind_from_str(s: &str) -> ScoreResponseKind {
    match s {
        "dispute" => ScoreResponseKind::Dispute,
        _ => ScoreResponseKind::Confirm,
    }
}

pub fn score_response_kind_str(k: &ScoreResponseKind) -> &'static str {
    match k {
        ScoreResponseKind::Confirm => "confirm",
        ScoreResponseKind::Dispute => "dispute",
    }
}

pub fn score_response_from_record(rec: &ScoreResponseRecord) -> ScoreSubmissionResponse {
    ScoreSubmissionResponse {
        side_id: rec.side_id.clone(),
        responded_by_player_id: rec.responded_by_player_id.clone(),
        response: score_response_kind_from_str(&rec.response),
        responded_at: parse_ts(&rec.responded_at),
    }
}

pub fn score_submission_from_record(rec: &ScoreSubmissionRecord) -> ScoreSubmission {
    ScoreSubmission {
        id: rec.submission_id.clone(),
        score: score_from_record(&rec.score),
        winner_side_id: rec.winner_side_id.clone(),
        status: score_submission_status_from_str(&rec.status),
        submitted_by_player_id: rec.submitted_by_player_id.clone(),
        submitted_at: parse_ts(&rec.submitted_at),
        responses: rec
            .responses
            .iter()
            .map(score_response_from_record)
            .collect(),
    }
}

// ===========================================================================
// Invitations
// ===========================================================================

pub fn invitation_status_from_str(s: &str) -> InvitationStatus {
    match s {
        "accepted" => InvitationStatus::Accepted,
        "declined" => InvitationStatus::Declined,
        _ => InvitationStatus::Pending,
    }
}

pub fn invitation_status_str(s: &InvitationStatus) -> &'static str {
    match s {
        InvitationStatus::Pending => "pending",
        InvitationStatus::Accepted => "accepted",
        InvitationStatus::Declined => "declined",
    }
}

pub fn invitation_kind_from_record(rec: &InvitationKindRecord) -> InvitationKind {
    match rec {
        InvitationKindRecord::User { invited_user_id } => InvitationKind::User(UserInvitation {
            invited_user_id: invited_user_id.clone(),
        }),
        InvitationKindRecord::Token { invite_token } => InvitationKind::Token(TokenInvitation {
            invite_token: invite_token.clone(),
        }),
    }
}

/// The match an invitation context points at, if it points at one — the id
/// [`invitation_context_from_record`] needs a current record for.
pub fn invitation_context_match_id(rec: &InvitationContextRecord) -> Option<&str> {
    match rec {
        InvitationContextRecord::Match { match_id, .. } => Some(match_id),
        InvitationContextRecord::Team { .. } | InvitationContextRecord::Tournament { .. } => None,
    }
}

/// Build the API `InvitationContext`. `matches` holds the current record of
/// each match the caller's contexts point at (see
/// [`invitation_context_match_id`]): a match context carries `ranked` and
/// `rating_ladder`, and those are read from the match when the response is
/// built, never from the invitation — see `InvitationMatchContext::ranked`
/// for why a copy would go stale.
///
/// A match missing from `matches` reads as a friendly. Nothing deletes
/// matches, so that is a record the table has lost rather than a state to
/// design for; failing a whole inbox page over one dangling invitation would
/// be worse than leaving it unmarked, and a match that doesn't exist rates
/// nobody.
pub fn invitation_context_from_record(
    rec: &InvitationContextRecord,
    matches: &std::collections::HashMap<String, MatchRecord>,
) -> InvitationContext {
    match rec {
        InvitationContextRecord::Match {
            match_id,
            match_name,
        } => {
            let current = matches.get(match_id);
            InvitationContext::Match(InvitationMatchContext {
                match_id: match_id.clone(),
                match_name: match_name.clone(),
                ranked: current.is_some_and(|m| m.ranked),
                rating_ladder: current.and_then(rating_ladder),
            })
        }
        InvitationContextRecord::Team { team_id, team_name } => {
            InvitationContext::Team(InvitationTeamContext {
                team_id: team_id.clone(),
                team_name: team_name.clone(),
            })
        }
        InvitationContextRecord::Tournament {
            tournament_id,
            tournament_name,
        } => InvitationContext::Tournament(InvitationTournamentContext {
            tournament_id: tournament_id.clone(),
            tournament_name: tournament_name.clone(),
        }),
    }
}

/// Build the API `Invitation` from a standalone invitation record.
pub fn invitation_from_record(rec: &InvitationRecord) -> Invitation {
    Invitation {
        id: rec.id.clone(),
        status: invitation_status_from_str(&rec.status),
        invited_by_user_id: rec.invited_by_user_id.clone(),
        invited_at: parse_ts(&rec.invited_at),
        responded_at: parse_ts_opt(&rec.responded_at),
        kind: invitation_kind_from_record(&rec.kind),
        reserve_spot: rec.reserve_spot,
    }
}

/// Build the standalone `InvitationDetail` (invitation + its context) from a
/// stored invitation record. `matches` must hold the invitation's match, if it
/// has one, for the context's `ranked` flag — see
/// [`invitation_context_from_record`].
pub fn invitation_detail_from_record(
    rec: &InvitationRecord,
    matches: &std::collections::HashMap<String, MatchRecord>,
) -> crate::membership::InvitationDetail {
    crate::membership::InvitationDetail {
        invitation: invitation_from_record(rec),
        context: invitation_context_from_record(&rec.context, matches),
    }
}

/// Build the API `Invitation` from an invitation snapshot embedded on a member.
pub fn invitation_from_embedded(rec: &EmbeddedInvitationRecord) -> Invitation {
    Invitation {
        id: rec.id.clone(),
        status: invitation_status_from_str(&rec.status),
        invited_by_user_id: rec.invited_by_user_id.clone(),
        invited_at: parse_ts(&rec.invited_at),
        responded_at: parse_ts_opt(&rec.responded_at),
        kind: invitation_kind_from_record(&rec.kind),
        reserve_spot: rec.reserve_spot,
    }
}

// ===========================================================================
// Members (team member / match player)
// ===========================================================================

/// Build the shared `Member` union from the fields common to a team member /
/// match player record: a linked user id or an external display name, plus an
/// optional embedded invitation. A linked user's `name`/`avatar_url` are left
/// blank here — callers that need them hydrated (e.g. a match roster) fill
/// them in afterwards with a batch profile lookup.
pub fn member_from_parts(
    membership_id: &str,
    user_id: Option<&str>,
    display_name: Option<&str>,
    invitation: Option<&EmbeddedInvitationRecord>,
) -> Member {
    let invitation = invitation.map(invitation_from_embedded);
    match user_id {
        Some(uid) => Member::User(UserMember {
            id: membership_id.to_string(),
            user_id: uid.to_string(),
            invitation,
            name: String::new(),
            avatar_url: None,
        }),
        None => Member::External(ExternalMember {
            id: membership_id.to_string(),
            display_name: display_name.unwrap_or_default().to_string(),
            invitation,
        }),
    }
}

pub fn team_role_from_str(s: &str) -> TeamRole {
    match s {
        "owner" => TeamRole::Owner,
        "admin" => TeamRole::Admin,
        _ => TeamRole::Member,
    }
}

pub fn team_role_str(r: &TeamRole) -> &'static str {
    match r {
        TeamRole::Owner => "owner",
        TeamRole::Admin => "admin",
        TeamRole::Member => "member",
    }
}

/// The stored string for a role assignable via `PATCH
/// /teams/{team_id}/members/{member_id}` — never `"owner"`, which
/// `AssignableTeamRole` excludes at the type level (see its doc comment).
pub fn assignable_team_role_str(r: &AssignableTeamRole) -> &'static str {
    match r {
        AssignableTeamRole::Admin => "admin",
        AssignableTeamRole::Member => "member",
    }
}

pub fn team_member_from_record(rec: &TeamMemberRecord) -> TeamMember {
    TeamMember {
        member: member_from_parts(
            &rec.membership_id,
            rec.user_id.as_deref(),
            rec.display_name.as_deref(),
            rec.invitation.as_ref(),
        ),
        role: team_role_from_str(&rec.role),
    }
}

pub fn team_from_records(team: &TeamRecord, is_followed_by_me: bool) -> Team {
    Team {
        id: team.id.clone(),
        name: team.name.clone(),
        logo: team.logo_url.as_ref().map(|url| Photo {
            image_url: url.clone(),
            asset_id: None,
        }),
        invite_token: team.invite_token.clone(),
        follower_count: team.follower_count as u32,
        is_followed_by_me,
        colour: team.colour.clone(),
        tournament_id: team.tournament_id.clone(),
    }
}

pub fn team_list_item_from_record(team: &TeamRecord, is_followed_by_me: bool) -> TeamListItem {
    TeamListItem {
        id: team.id.clone(),
        name: team.name.clone(),
        logo: team.logo_url.as_ref().map(|url| Photo {
            image_url: url.clone(),
            asset_id: None,
        }),
        follower_count: team.follower_count as u32,
        is_followed_by_me,
    }
}

/// Mirror `crate::permissions::caller_match_authority_role` for each player
/// using the match's authority map and creator ID.
pub fn match_player_from_record(
    rec: &MatchPlayerRecord,
    match_record: &MatchRecord,
) -> MatchPlayer {
    let authority_role = rec.user_id.as_deref().and_then(|uid| {
        match_record
            .authority
            .get(uid)
            .copied()
            .or_else(|| {
                (match_record.created_by_user_id == uid).then_some(MatchPlayerRoleRecord::Owner)
            })
            .or_else(|| {
                match_record
                    .side_authority
                    .values()
                    .any(|user_ids| user_ids.iter().any(|u| u == uid))
                    .then_some(MatchPlayerRoleRecord::SideAdmin)
            })
    });
    MatchPlayer {
        member: member_from_parts(
            &rec.player_id,
            rec.user_id.as_deref(),
            rec.display_name.as_deref(),
            rec.invitation.as_ref(),
        ),
        side_id: rec.side_id.clone(),
        is_member_of_team: rec.is_member_of_team,
        role: match_player_role_from_record(
            authority_role.unwrap_or(MatchPlayerRoleRecord::Player),
        ),
    }
}

/// See `agon_services_core::dao::records::MatchPlayerRole`'s doc comment for why this
/// is its own type rather than a reuse of the team role.
pub fn match_player_role_from_record(rec: MatchPlayerRoleRecord) -> MatchPlayerRole {
    match rec {
        MatchPlayerRoleRecord::Owner => MatchPlayerRole::Owner,
        MatchPlayerRoleRecord::Admin => MatchPlayerRole::Admin,
        MatchPlayerRoleRecord::SideAdmin => MatchPlayerRole::SideAdmin,
        MatchPlayerRoleRecord::Player => MatchPlayerRole::Player,
    }
}

pub fn join_link_scope_from_record(rec: &JoinLinkScopeRecord) -> JoinLinkScope {
    JoinLinkScope {
        side_ids: rec.side_ids.clone(),
        allow_unassigned: rec.allow_unassigned,
    }
}

pub fn join_link_scope_to_record(scope: &JoinLinkScope) -> JoinLinkScopeRecord {
    JoinLinkScopeRecord {
        side_ids: scope.side_ids.clone(),
        allow_unassigned: scope.allow_unassigned,
    }
}

/// Build the API `JoinLink` from a match join link's record. Only called
/// with match links (tournament links map through
/// [`tournament_join_link_from_record`]); `match_id` falls back to empty for
/// any other context rather than panicking on a read path.
pub fn join_link_from_record(rec: &JoinLinkRecord) -> JoinLink {
    let match_id = match &rec.context {
        InvitationContextRecord::Match { match_id, .. } => match_id.clone(),
        InvitationContextRecord::Team { .. } | InvitationContextRecord::Tournament { .. } => {
            String::new()
        }
    };
    JoinLink {
        id: rec.id.clone(),
        match_id,
        token: rec.token.clone(),
        scope: join_link_scope_from_record(&rec.scope),
        created_by_user_id: rec.created_by_user_id.clone(),
        created_at: parse_ts(&rec.created_at),
        revoked_at: parse_ts_opt(&rec.revoked_at),
    }
}

/// Build the API `TournamentJoinLink` from a tournament join link's record.
/// `tournament_id` falls back to empty for any other context, same as
/// [`join_link_from_record`].
pub fn tournament_join_link_from_record(rec: &JoinLinkRecord) -> TournamentJoinLink {
    let tournament_id = match &rec.context {
        InvitationContextRecord::Tournament { tournament_id, .. } => tournament_id.clone(),
        InvitationContextRecord::Match { .. } | InvitationContextRecord::Team { .. } => {
            String::new()
        }
    };
    TournamentJoinLink {
        id: rec.id.clone(),
        tournament_id,
        token: rec.token.clone(),
        created_by_user_id: rec.created_by_user_id.clone(),
        created_at: parse_ts(&rec.created_at),
        revoked_at: parse_ts_opt(&rec.revoked_at),
    }
}

pub fn match_side_from_record(rec: &MatchSideRecord) -> MatchSide {
    MatchSide {
        id: rec.side_id.clone(),
        team_id: rec.team_id.clone(),
        invited_team_id: rec.invited_team_id.clone(),
        name: rec.name.clone(),
        colour: rec.colour.clone(),
        max_players: rec.max_players,
        team_join_enabled: rec.team_join_enabled,
        open_join_enabled: rec.open_join_enabled,
        open_join: rec
            .open_join
            .as_ref()
            .map(side_open_join_policy_from_record),
        max_open_spots: rec.max_open_spots,
        open_joined_count: rec.open_joined_count,
        // Filled in afterward from `MatchRecord::side_authority` (this
        // function only has the side record, not its parent match) — see
        // `match_from_records`.
        side_admin_user_ids: Vec::new(),
        // Live-overwritten for `Match` (`crate::hydrate::hydrate_sides`); left as
        // the denormalized cache value for a feed's `FeedMatch`/a search
        // hit's `SearchMatch`, same as `roster_preview` below.
        player_count: rec.player_count,
        // Filled in afterward: live team-meta lookup for `Match`
        // (`crate::hydrate::hydrate_sides`), or the same batch for a feed's
        // `FeedMatch`/a search hit's `SearchMatch`
        // (`crate::hydrate::hydrate_sides_from_cache`).
        team_logo: None,
        // Filled in afterward, alongside `team_logo`: same live/cached
        // lookup as above.
        team_name: None,
        // Filled in afterward: live from `players` for `Match`
        // (`crate::hydrate::hydrate_sides`), or from the denormalized cache for a
        // feed's `FeedMatch` (`feed_roster_preview`, below).
        roster_preview: None,
    }
}

/// Build a feed side's `roster_preview` from the denormalized cache
/// (`MatchSideRecord::player_count`/`roster_preview`) — the feed's
/// counterpart to `crate::hydrate::hydrate_sides`'s live computation, since a feed
/// match never fetches the full player collection. `users` is the page-wide
/// `batch_get_users` map the caller already built (same one
/// `known_participants` hydrates from); a linked player's live name/avatar
/// comes from there, an external player's stored `display_name` directly.
///
/// `None` when the cache is empty — either nobody's assigned yet, or the side
/// exceeded `ROSTER_PREVIEW_CAP` players at its last refresh (by construction
/// the cache is never a partial peek, see `MatchSideRecord::roster_preview`'s
/// doc comment) — callers should fall back to `name`/`team_id`.
pub fn feed_roster_preview(
    side: &MatchSideRecord,
    users: &std::collections::HashMap<String, UserRecord>,
) -> Option<Vec<RosterPreviewPlayer>> {
    if side.roster_preview.is_empty() {
        return None;
    }
    Some(
        side.roster_preview
            .iter()
            .map(|p| roster_preview_player(p.user_id.as_deref(), p.display_name.as_deref(), users))
            .collect(),
    )
}

/// Build one `RosterPreviewPlayer` for a player identified either by a
/// linked account (`user_id`, live name/avatar looked up in `users`) or an
/// external display name. Shared by [`feed_roster_preview`] (a side's cached
/// roster preview) and live-scoring current-batter resolution
/// (`batch_get_match_players`) — same "prefer a live user record over
/// whatever's stored on the player" rule either way.
pub fn roster_preview_player(
    user_id: Option<&str>,
    display_name: Option<&str>,
    users: &std::collections::HashMap<String, UserRecord>,
) -> RosterPreviewPlayer {
    match user_id {
        Some(uid) => {
            let record = users.get(uid);
            RosterPreviewPlayer {
                user_id: Some(uid.to_string()),
                name: record.map(|u| u.name.clone()).unwrap_or_default(),
                avatar_url: record.and_then(|u| u.profile_image_url.clone()),
            }
        }
        None => RosterPreviewPlayer {
            user_id: None,
            name: display_name.unwrap_or_default().to_string(),
            avatar_url: None,
        },
    }
}

// ===========================================================================
// Location: Location (API) <-> LocationRecord (DAO). Both are the same flat
// shape today, but kept as explicit functions (rather than field-for-field
// literals repeated at each call site) so a future divergence is a
// one-place change.
// ===========================================================================

pub fn location_to_record(loc: &Location) -> LocationRecord {
    LocationRecord {
        text: loc.text.clone(),
        latitude: loc.latitude,
        longitude: loc.longitude,
        place_id: loc.place_id.clone(),
        address: loc.address.clone(),
    }
}

pub fn location_from_record(rec: &LocationRecord) -> Location {
    Location {
        text: rec.text.clone(),
        latitude: rec.latitude,
        longitude: rec.longitude,
        place_id: rec.place_id.clone(),
        address: rec.address.clone(),
    }
}

// ===========================================================================
// Match aggregate
// ===========================================================================

/// The ladder a match's result counts towards, for the API: `Some` only when
/// the match is ranked.
///
/// Derived on every read from `match_type` through `rating::ladder_for_tag`
/// rather than stored, so it can never disagree with the ladder the rating
/// pipeline picks for the same match. A friendly answers `None` even in a
/// sport that has a ladder — the field says where *this* result goes, not
/// what the sport could do.
///
/// A ranked match in a sport with no ladder answers `None` too. The API
/// refuses to create one (`unrankable_sport_reason`), so that arm means a
/// record the API didn't write, and `None` is the honest answer for it:
/// nothing would rate it.
pub fn rating_ladder(rec: &MatchRecord) -> Option<String> {
    rating_ladder_for(&rec.match_type, rec.ranked)
}

/// [`rating_ladder`] for a match state that isn't a stored record: a sport tag
/// and whether it would be ranked. `update_match` needs the ladder of the state
/// a PATCH would leave the match in, before anything is written.
pub fn rating_ladder_for(match_type: &str, ranked: bool) -> Option<String> {
    if !ranked {
        return None;
    }
    ladder_for_tag(match_type).map(|ladder| ladder.as_str().to_owned())
}

/// Why a match in sport `match_type` (a stored tag) can't be ranked, or
/// `None` if it can. A sport rates only if `rating::ladder_for_tag` gives it
/// a ladder, and `other` deliberately has none (see `rating::ladder_for`) —
/// asking the ladder rather than naming `other` keeps this check and the
/// rating engine from ever disagreeing. One message for both `create_match`
/// and `update_match`, so the two refusals read the same.
pub fn unrankable_sport_reason(match_type: &str) -> Option<String> {
    ladder_for_tag(match_type)
        .is_none()
        .then(|| format!("a `{match_type}` match can't be ranked: that sport has no rating ladder"))
}

/// Build the API `Match` from a match record plus its sides and players.
/// `i_liked` is a viewer-relative flag the caller resolves separately.
/// `tournaments` is a pre-fetched batch (see `Dao::batch_get_tournaments`),
/// keyed by tournament id — pass an empty map when the caller already knows
/// the match isn't a tournament match.
pub fn match_from_records(
    rec: &MatchRecord,
    sides: &[MatchSideRecord],
    players: &[MatchPlayerRecord],
    i_liked: bool,
    tournaments: &std::collections::HashMap<String, TournamentRecord>,
) -> Match {
    Match {
        id: rec.id.clone(),
        name: rec.name.clone(),
        description: rec.description.clone(),
        match_type: match_type_from_tag(&rec.match_type),
        status: match_status_from_str(&rec.status),
        starts_at: parse_ts(&rec.starts_at),
        allow_unassigned: rec.allow_unassigned,
        location: rec.location.as_ref().map(location_from_record),
        header_photos: rec
            .header_photos
            .iter()
            .map(|p| Photo {
                image_url: p.url.clone(),
                asset_id: Some(p.asset_id.clone()),
            })
            .collect(),
        sides: sides
            .iter()
            .map(|s| {
                let mut side = match_side_from_record(s);
                side.side_admin_user_ids = rec
                    .side_authority
                    .get(&side.id)
                    .cloned()
                    .unwrap_or_default();
                side
            })
            .collect(),
        players: players
            .iter()
            .map(|p| match_player_from_record(p, rec))
            .collect(),
        confirmed_score: rec
            .confirmed_score
            .as_ref()
            .map(confirmed_score_from_record),
        pending_score: rec.pending_score.as_ref().map(pending_score_from_record),
        social: MatchSocial {
            like_count: rec.like_count as u32,
            comment_count: rec.comment_count as u32,
            i_liked,
        },
        format: rec.format.as_ref().map(match_format_from_record),
        ranked: rec.ranked,
        rating_ladder: rating_ladder(rec),
        // Needs a read of its own (the caller's `RATINGCONTRIB#` item on
        // this match, and their current rating to check it is published at
        // all), so `get_match` fills it in; every other caller of this
        // mapper leaves it `None`. A match that was just created or just
        // edited has no rating movement to report yet anyway — the pipeline
        // runs off the stream.
        viewer_rating_delta: None,
        // Set by the caller right after this call, from the same aggregate
        // this function already consumed (see `caller_match_role`'s call
        // sites in `api/`) — a placeholder here, since this pure mapping
        // function has no viewer to resolve it against.
        viewer_role: None,
        viewer_team_join_side_ids: None,
        open_join: rec.open_join.as_ref().map(open_join_scope_from_record),
        series_id: rec.series_id.clone(),
        tournament: match_tournament_info_from_record(rec, tournaments),
    }
}

/// Whether a match's `ranked` flag is still free to change, and if not, why.
///
/// `None` means it may still change; `Some(reason)` is the message the caller
/// gets back. The rule is that the choice has to be made **before the result
/// is knowable** — otherwise you log a game, see how it went, and only then
/// decide whether it counts towards your rating.
///
/// Three closing conditions, in this order. A submitted score first, because
/// it is the one that matters, read off the record's own score fields. That
/// alone is not enough: **a dispute clears `pending_score`**, so a match that
/// has been scored and disputed has neither score set and would otherwise
/// reopen — on precisely the match whose result everyone has already seen.
/// `status != "scheduled"` closes that (and covers live scoring having
/// started, and a cancelled match), and is the same test the format lock in
/// `update_match` uses, so the two locks agree about what "scoring has
/// started" means. The clock comes last because a match can be scored before
/// its own start time.
///
/// **This judges one match state.** `update_match` must not call it on the
/// stored record alone: a PATCH carries its own state change, and the flag
/// has to be closed against both. See [`ranked_lock_reason_for_update`], the
/// only thing that endpoint should use.
#[must_use]
pub fn ranked_lock_reason(
    rec: &MatchRecord,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<&'static str> {
    if rec.confirmed_score.is_some() || rec.pending_score.is_some() {
        return Some("a score has already been submitted");
    }
    if rec.status != "scheduled" {
        return Some("the match is no longer scheduled");
    }
    if parse_ts(&rec.starts_at) <= now {
        return Some("the match has already started");
    }
    None
}

/// The same lock, judged for a PATCH: against the match as stored **and** the
/// state this one request would leave it in.
///
/// Neither half is redundant.
///
/// *Stored*, because otherwise a request that moved `starts_at` back into the
/// future and flipped `ranked` in the same call would unlock itself — the
/// resulting state of that request is an innocent scheduled match.
///
/// *Resulting*, because the stored state alone lets one PATCH walk through
/// the lock and close it behind itself. `{ score, ranked: false }` on a match
/// still stored `scheduled` with a future start passes — nothing has been
/// submitted *yet* — and that same request then records the score. That is
/// the "log the game, see that you lost, then de-rank it" case the lock
/// exists for, reachable without trickery because playing before the
/// scheduled slot is ordinary. The first version of this lock read the stored
/// record only and had exactly that hole.
///
/// The three resulting-state conditions mirror the stored ones one for one,
/// so a PATCH can't reach in one step a state it couldn't reach in two. Two
/// steps — the flag first, the score after — stay allowed on an unplayed
/// match, and have to: nothing distinguishes that order from choosing before
/// playing.
///
/// `resulting_status` and `resulting_starts_at` are what `update_match`
/// already computes for the rest of its validation, passed in rather than
/// re-derived so the lock can't disagree with the write about what the
/// request does. `submits_score` is whether the request carries a `score` at
/// all: on a match with no score yet (the only kind that gets this far), any
/// score is a new submission.
#[must_use]
pub fn ranked_lock_reason_for_update(
    stored: &MatchRecord,
    resulting_status: &str,
    resulting_starts_at: &str,
    submits_score: bool,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<&'static str> {
    if let Some(reason) = ranked_lock_reason(stored, now) {
        return Some(reason);
    }
    if submits_score {
        return Some("this request submits a score");
    }
    if resulting_status != "scheduled" {
        return Some("this request takes the match out of scheduled");
    }
    if parse_ts(resulting_starts_at) <= now {
        return Some("this request moves the start time into the past");
    }
    None
}

/// Why a **rated** ranked match refuses this edit, or `None` if the request
/// changes nothing its ratings were computed from.
///
/// A Weng-Lin update is not invertible: what a match did to you depends on
/// every opponent's sigma at that moment, so there is no delta to subtract
/// and a correction can only be made by replaying the ladder forward in
/// played order. `RepairRatings` is that replay and isn't built, so today an
/// edit that moves what a rating was built on leaves the stored number
/// quietly wrong with nothing in the system that notices.
///
/// Three inputs are therefore closed once a ranked match has a confirmed
/// score — the moment the pipeline will have rated it:
///
/// - **the roster**, because who played and which side they played for is
///   literally what `rate_match` was given,
/// - **the start time**, because ratings are applied in played order and
///   moving a match reorders somebody's ladder,
/// - **the status**, because cancelling a match it has already rated would
///   need its effect withdrawn, which is the same non-invertible problem.
///
/// The **score stays editable, deliberately.** A wrong result is the thing
/// most worth being able to fix, it is the one correction the pipeline
/// already detects (`RepairTrigger::Rerated`), and refusing it would leave
/// a typo permanent — strictly worse than a replayable mistake. Cosmetic
/// fields (name, description, location, photos, side names and colours) are
/// not considered here at all: no rating was ever computed from them.
///
/// Gated on `confirmed_score` rather than on a pending submission, because
/// that is exactly what the rating pipeline gates on. A score still awaiting
/// confirmation has rated nobody, so a roster edit underneath it is applied
/// *before* the rating exists and is correct by construction.
///
/// Before any score, nothing is refused: the match hasn't been rated, and
/// organising one is mostly roster edits.
#[must_use]
pub fn rated_ranked_edit_reason(
    stored: &MatchRecord,
    edits_roster: bool,
    moves_start_time: bool,
    changes_status: bool,
) -> Option<&'static str> {
    if !stored.ranked || stored.confirmed_score.is_none() {
        return None;
    }
    if edits_roster {
        return Some("a ranked match's roster is fixed once it has a score");
    }
    if moves_start_time {
        return Some("a ranked match can't be rescheduled once it has a score");
    }
    if changes_status {
        return Some("a ranked match's status is fixed once it has a score");
    }
    None
}

/// The players a match ranked on some ladder can't have in it, sorted by why.
/// Built by [`unratable_players`]; empty means all of them can play.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UnratablePlayers {
    /// Players with no Agon account, by display name. There is no profile to
    /// keep a rating on, and the rating pipeline refuses a match outright
    /// rather than rate around a guest on a side (Weng-Lin sums a side's
    /// beliefs, so their part of the result would be credited to their
    /// team-mates). Keeping them out of a ranked match is therefore not a
    /// consent rule but a "this could never be rated" one.
    ///
    /// Once the only reason a player could be unratable. Not being opted in
    /// used to be the other, and is not a reason for anything now: every
    /// account is rated from the first match it completes, and the number is
    /// published once its placement matches are behind it
    /// (`agon_services_core::rating::placement`) — which nobody can opt into or out
    /// of, so it is not a reason to keep anyone out of a match.
    pub without_account: Vec<String>,
}

/// Sort `players` into those who couldn't take a spot in a match ranked on
/// `ladder`. Each player is a `(user_id, display_name)` pair, the part of a
/// roster row, an `added_players` entry or a waitlist entry this needs.
/// `users` holds the profiles of the linked ones, from one `batch_get_users`.
///
/// This is for the paths that put *someone else* in a ranked match (an
/// organiser's `added_players`, switching a match to ranked). It refuses
/// rather than asks, which used to be because consent has to come from the
/// player and those paths can't ask them — and is now because the one thing
/// left to refuse, a player with no account, is not something anybody can
/// consent their way out of.
///
/// It no longer takes the ladder or the players' profiles, because with the
/// opt-in rule gone there is nothing on a profile left to check. Callers that
/// read those profiles only to pass them here can drop the read.
pub fn unratable_players<'a>(
    players: impl IntoIterator<Item = (Option<&'a str>, Option<&'a str>)>,
) -> UnratablePlayers {
    let mut unratable = UnratablePlayers::default();
    for (user_id, display_name) in players {
        if user_id.is_none() {
            unratable
                .without_account
                .push(display_name.unwrap_or("an unnamed player").to_owned());
        }
    }
    unratable
}

/// The refusal for an organiser's `added_players` on a ranked match, or `None`
/// if everyone listed may be added.
///
/// The only reason left is a player with no account, who could never be
/// rated whoever added them. Adding someone who simply hasn't opted in is
/// fine now: the match rates them latently, and nothing they or the organiser
/// does about it changes the result.
#[must_use]
/// The refusal for *creating* a match ranked with guests invited to it, or
/// `None` if everyone invited could be rated.
///
/// Separate from [`switch_to_ranked_reason`] because the way out is
/// different, and the message is most of what this function is. On a switch
/// the match already exists and the guests are already on it, so the advice
/// is to remove them. At creation nothing has happened yet: the organiser is
/// choosing between a ranked match made of accounts and a friendly, and
/// telling them to "remove" someone they are in the middle of inviting would
/// describe an edit they haven't made.
pub fn ranked_guest_invites_reason(unratable: &UnratablePlayers) -> Option<String> {
    if !unratable.without_account.is_empty() {
        return Some(format!(
            "a ranked match can't include guests without an Agon account: {}. \
             Invite them to Agon, or create this match as a friendly",
            unratable.without_account.join(", ")
        ));
    }
    None
}

pub fn ranked_added_players_reason(unratable: &UnratablePlayers) -> Option<String> {
    if !unratable.without_account.is_empty() {
        return Some(format!(
            "players without an Agon account can't be added to a ranked match: {}",
            unratable.without_account.join(", ")
        ));
    }
    None
}

/// The refusal for switching a match to ranked, or `None` if the match could
/// actually be rated afterwards.
///
/// Only the players in a spot are judged, and only for having an account. A
/// switch used to be refused unless everyone in a spot had opted in, and
/// separately unless everyone on the *waitlist* had too — the latter because
/// a player waiting on a friendly that turned ranked had no way left to
/// consent (joining the waitlist again is a 409, an invite-derived entry's
/// invitation is already accepted, and move-in refused them because an admin
/// couldn't consent for them). That whole knot was consent machinery, and it
/// is gone: nobody needs to have agreed for the match to rate, so a waitlist
/// is no longer a reason to refuse anything and needs no read here.
///
/// What survives is not a consent rule. A guest on a side makes the match
/// unrateable outright, so a switch that would produce one is refused rather
/// than allowed to quietly produce a ranked match that never rates.
#[must_use]
pub fn switch_to_ranked_reason(in_a_spot: &UnratablePlayers) -> Option<String> {
    if !in_a_spot.without_account.is_empty() {
        return Some(format!(
            "a match with players who have no Agon account can't be ranked; remove them first: {}",
            in_a_spot.without_account.join(", ")
        ));
    }
    None
}
/// Build the feed's `FeedMatch` from a match summary (meta + sides, no
/// players) and the viewer's already-resolved `known_participants` — the
/// feed's equivalent of [`match_from_records`], but never touches the
/// player roster.
pub fn feed_match_from_records(
    rec: &MatchRecord,
    sides: &[MatchSideRecord],
    users: &std::collections::HashMap<String, UserRecord>,
    known_participants: Vec<UserProfile>,
    known_participants_count: u32,
    viewer_side_id: Option<String>,
    viewer_is_going: bool,
    viewer_invitation_pending: bool,
    viewer_can_join_side_ids: Vec<String>,
    i_liked: bool,
    tournaments: &std::collections::HashMap<String, TournamentRecord>,
) -> FeedMatch {
    FeedMatch {
        id: rec.id.clone(),
        name: rec.name.clone(),
        description: rec.description.clone(),
        match_type: match_type_from_tag(&rec.match_type),
        status: match_status_from_str(&rec.status),
        starts_at: parse_ts(&rec.starts_at),
        location: rec.location.as_ref().map(location_from_record),
        header_photos: rec
            .header_photos
            .iter()
            .map(|p| Photo {
                image_url: p.url.clone(),
                asset_id: Some(p.asset_id.clone()),
            })
            .collect(),
        sides: sides
            .iter()
            .map(|s| {
                let mut side = match_side_from_record(s);
                side.roster_preview = feed_roster_preview(s, users);
                side
            })
            .collect(),
        known_participants,
        known_participants_count,
        viewer_side_id,
        viewer_is_going,
        viewer_invitation_pending,
        viewer_can_join_side_ids,
        confirmed_score: rec
            .confirmed_score
            .as_ref()
            .map(confirmed_score_from_record),
        pending_score: rec.pending_score.as_ref().map(pending_score_from_record),
        social: MatchSocial {
            like_count: rec.like_count as u32,
            comment_count: rec.comment_count as u32,
            i_liked,
        },
        format: rec.format.as_ref().map(match_format_from_record),
        total_player_count: rec.total_player_count as u32,
        tournament: match_tournament_info_from_record(rec, tournaments),
        ranked: rec.ranked,
        rating_ladder: rating_ladder(rec),
    }
}

/// Build a search hit's `SearchMatch` from a match summary (meta + sides, no
/// players) — the search counterpart to [`feed_match_from_records`]. `users`
/// hydrates side `roster_preview` entries' live name/avatar, same as the
/// feed. `outcome` is the search client's already-resolved result for the
/// queried participant, if any (see `opensearch::matches::search_matches`).
pub fn search_match_from_records(
    rec: &MatchRecord,
    sides: &[MatchSideRecord],
    users: &std::collections::HashMap<String, UserRecord>,
    outcome: Option<agon_services_core::opensearch::matches::ParticipantOutcome>,
    i_liked: bool,
    tournaments: &std::collections::HashMap<String, TournamentRecord>,
) -> SearchMatch {
    SearchMatch {
        id: rec.id.clone(),
        name: rec.name.clone(),
        description: rec.description.clone(),
        match_type: match_type_from_tag(&rec.match_type),
        status: match_status_from_str(&rec.status),
        starts_at: parse_ts(&rec.starts_at),
        location: rec.location.as_ref().map(location_from_record),
        header_photos: rec
            .header_photos
            .iter()
            .map(|p| Photo {
                image_url: p.url.clone(),
                asset_id: Some(p.asset_id.clone()),
            })
            .collect(),
        sides: sides
            .iter()
            .map(|s| {
                let mut side = match_side_from_record(s);
                side.roster_preview = feed_roster_preview(s, users);
                side
            })
            .collect(),
        outcome: outcome.map(match_outcome_from_search),
        viewer_lineup: None,
        confirmed_score: rec
            .confirmed_score
            .as_ref()
            .map(confirmed_score_from_record),
        pending_score: rec.pending_score.as_ref().map(pending_score_from_record),
        social: MatchSocial {
            like_count: rec.like_count as u32,
            comment_count: rec.comment_count as u32,
            i_liked,
        },
        format: rec.format.as_ref().map(match_format_from_record),
        tournament: match_tournament_info_from_record(rec, tournaments),
        ranked: rec.ranked,
        rating_ladder: rating_ladder(rec),
    }
}

/// Map the search outcome enum to the API's.
fn match_outcome_from_search(
    outcome: agon_services_core::opensearch::matches::ParticipantOutcome,
) -> MatchOutcome {
    use agon_services_core::opensearch::matches::ParticipantOutcome;
    match outcome {
        ParticipantOutcome::Won => MatchOutcome::Won,
        ParticipantOutcome::Lost => MatchOutcome::Lost,
        ParticipantOutcome::Drew => MatchOutcome::Draw,
    }
}

// ===========================================================================
// Comments
// ===========================================================================

/// Build the API `Comment` from a comment record. `author` is resolved by the
/// caller (None on a tombstone) and passed in.
pub fn comment_from_record(rec: &CommentRecord, author: Option<UserProfile>) -> Comment {
    Comment {
        id: rec.comment_id.clone(),
        parent_id: rec.parent_id.clone(),
        author,
        text: rec.text.clone(),
        created_at: parse_ts(&rec.created_at),
        edited_at: parse_ts_opt(&rec.edited_at),
        reply_count: rec.reply_count as u32,
        deleted_at: parse_ts_opt(&rec.deleted_at),
    }
}

/// Whether a comment record is a tombstone (deleted but kept for its replies).
pub fn comment_is_tombstone(rec: &CommentRecord) -> bool {
    rec.deleted_at.is_some()
}

// ===========================================================================
// Likes
// ===========================================================================

/// The liking user's id from a like record.
pub fn like_user_id(rec: &MatchLikeRecord) -> String {
    rec.user_id.clone()
}

// ===========================================================================
// Live-scoring score record: MatchScoreRecord (DAO) <-> Score (API). Reuses
// score_from_record/score_to_record directly — a match's live-scoring score
// is the exact same type as its confirmed/pending score, just a separate
// DynamoDB item for write-frequency/stream-isolation reasons (see
// `MatchScoreRecord`'s doc comment).
// ===========================================================================

// `match_score_to_record`/`match_score_from_record` are generated by
// `define_sport_dispatch!` above.

// ===========================================================================
// Match format: MatchFormat (API, poem-openapi) <-> MatchFormatRecord (DAO,
// plain serde) — `match_format_to_record`/`match_format_from_record`/
// `match_format_sport_tag` are generated by `define_sport_dispatch!` above.
// ===========================================================================

// ===========================================================================
// Live scoring: LiveEventInput (API, poem-openapi) <-> LiveEventPayloadRecord
// (DAO, plain serde) — `live_event_sport_tag`/`live_event_input_to_record`/
// `live_event_payload_from_record` are generated by `define_sport_dispatch!`
// above.
// ===========================================================================

// Cricket's, football's and netball's API<->DAO mapping (score/format/
// live-event) have moved to `crate::sports::{cricket,football,netball}` —
// see their module doc comments.

// ---- Batch append / read / derive ---------------------------------------

/// Build the DAO-layer append input from one API-level new-event input.
/// `recorded_at` is stamped once per batch by the caller so every event in a
/// batch shares the same server-receipt time (only `occurred_at`, the
/// device's own clock, varies per event).
pub fn new_live_event_to_dao(
    input: &NewLiveEventInput,
    recorded_by_user_id: &str,
    recorded_at: &str,
) -> NewLiveEvent {
    NewLiveEvent {
        payload: live_event_input_to_record(&input.event),
        recorded_by_user_id: recorded_by_user_id.to_string(),
        occurred_at: input
            .occurred_at
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        recorded_at: recorded_at.to_string(),
    }
}

/// Build the API `LiveEvent` from a stored record. Infallible — `payload` is
/// a typed DAO enum, not JSON, so there's no parse step that can fail.
pub fn live_event_from_record(rec: &LiveEventRecord) -> LiveEvent {
    LiveEvent {
        seq: rec.seq,
        recorded_by_user_id: rec.recorded_by_user_id.clone(),
        occurred_at: parse_ts(&rec.occurred_at),
        recorded_at: parse_ts(&rec.recorded_at),
        event: live_event_payload_from_record(&rec.payload),
    }
}

// `derive_live_score` is generated by `define_sport_dispatch!` above.

// ===========================================================================
// Notifications
// ===========================================================================

/// Collect every actor user id referenced by a notification kind, so the caller
/// can hydrate the actor `UserProfile`s in one pass.
pub fn notification_actor_id(kind: &NotificationKindRecord) -> &str {
    match kind {
        NotificationKindRecord::MatchInvitation { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::TeamInvitation { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::InvitationAccepted { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::Follow { actor_user_id } => actor_user_id,
        NotificationKindRecord::Like { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::Comment { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::Reply { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::ScoreSubmitted { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::ScoreConfirmed { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::TeamMatchJoinable { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::MatchReminder { actor_user_id, .. } => actor_user_id,
        NotificationKindRecord::TeamEntryInvitation { actor_user_id, .. } => actor_user_id,
    }
}

/// Placeholder profile for a notification whose actor id no longer resolves to
/// a live user record — the account was deleted after the notification was
/// created. (There's no account-deletion feature yet, so this can't happen
/// today, but a notification's actor reference outlives the account by
/// design — see `Notification`'s doc comment — so a read-time fallback here
/// is the whole fix; deleting an account never needs to touch or clean up any
/// notification.) The id is preserved rather than scrubbed, so a client that
/// links through to it (Follow's "View profile"/follow-back button) hits the
/// same "user not found" it already handles for any other stale profile
/// link, rather than a broken/empty route.
pub fn deleted_user_profile(actor_id: &str) -> UserProfile {
    UserProfile {
        id: actor_id.to_string(),
        name: "Deleted user".to_string(),
        profile_image: None,
        stats: user_stats_from_record(&UserStatsRecord::default()),
        follower_count: 0,
        following_count: 0,
        is_followed_by_me: false,
        // A deleted account's ratings go with it. They were never this
        // profile's to show anyway: the placeholder exists so a stale link
        // resolves, not so a vanished player keeps a standing.
        ratings: Vec::new(),
    }
}

/// Build the API `Notification` from a record, given the resolved actor profile
/// (already hydrated by the caller). `matches` holds the current record of the
/// match behind each accepted-invitation notification on the page, for its
/// context's `ranked` flag — see [`invitation_context_from_record`].
pub fn notification_from_record(
    rec: &NotificationRecord,
    actor: UserProfile,
    matches: &std::collections::HashMap<String, MatchRecord>,
) -> Notification {
    let kind = match &rec.kind {
        NotificationKindRecord::MatchInvitation {
            invitation_id,
            match_id,
            match_name,
            status,
            ..
        } => NotificationKind::MatchInvitation(MatchInvitationNotification {
            inviter: actor,
            invitation_id: invitation_id.clone(),
            match_id: match_id.clone(),
            match_name: match_name.clone(),
            status: invitation_status_from_str(status),
        }),
        NotificationKindRecord::TeamInvitation {
            invitation_id,
            team_id,
            team_name,
            status,
            ..
        } => NotificationKind::TeamInvitation(TeamInvitationNotification {
            inviter: actor,
            invitation_id: invitation_id.clone(),
            team_id: team_id.clone(),
            team_name: team_name.clone(),
            status: invitation_status_from_str(status),
        }),
        NotificationKindRecord::InvitationAccepted {
            invitation_id,
            context,
            ..
        } => NotificationKind::InvitationAccepted(InvitationAcceptedNotification {
            accepted_by: actor,
            invitation_id: invitation_id.clone(),
            context: invitation_context_from_record(context, matches),
        }),
        NotificationKindRecord::Follow { .. } => {
            NotificationKind::Follow(FollowNotification { follower: actor })
        }
        NotificationKindRecord::Like {
            match_id,
            match_name,
            ..
        } => NotificationKind::Like(LikeNotification {
            liked_by: actor,
            match_id: match_id.clone(),
            match_name: match_name.clone(),
        }),
        NotificationKindRecord::Comment {
            match_id,
            comment_id,
            preview,
            ..
        } => NotificationKind::Comment(CommentNotification {
            commenter: actor,
            match_id: match_id.clone(),
            comment_id: comment_id.clone(),
            preview: preview.clone(),
        }),
        NotificationKindRecord::Reply {
            match_id,
            comment_id,
            parent_comment_id,
            preview,
            ..
        } => NotificationKind::Reply(ReplyNotification {
            replier: actor,
            match_id: match_id.clone(),
            comment_id: comment_id.clone(),
            parent_comment_id: parent_comment_id.clone(),
            preview: preview.clone(),
        }),
        NotificationKindRecord::ScoreSubmitted {
            match_id,
            match_name,
            submission_id,
            needs_confirmation,
            ..
        } => NotificationKind::ScoreSubmitted(ScoreSubmittedNotification {
            submitted_by: actor,
            match_id: match_id.clone(),
            match_name: match_name.clone(),
            submission_id: submission_id.clone(),
            needs_confirmation: *needs_confirmation,
        }),
        NotificationKindRecord::ScoreConfirmed {
            match_id,
            match_name,
            submission_id,
            ..
        } => NotificationKind::ScoreConfirmed(ScoreConfirmedNotification {
            confirmed_by: actor,
            match_id: match_id.clone(),
            match_name: match_name.clone(),
            submission_id: submission_id.clone(),
        }),
        NotificationKindRecord::TeamMatchJoinable {
            team_id,
            team_name,
            match_id,
            match_name,
            ..
        } => NotificationKind::TeamMatchJoinable(TeamMatchJoinableNotification {
            organizer: actor,
            team_id: team_id.clone(),
            team_name: team_name.clone(),
            match_id: match_id.clone(),
            match_name: match_name.clone(),
        }),
        NotificationKindRecord::MatchReminder {
            match_id,
            match_name,
            starts_at,
            ..
        } => NotificationKind::MatchReminder(MatchReminderNotification {
            organizer: actor,
            match_id: match_id.clone(),
            match_name: match_name.clone(),
            starts_at: parse_ts(starts_at),
        }),
        NotificationKindRecord::TeamEntryInvitation {
            team_invite_id,
            team_id,
            team_name,
            target,
            ..
        } => NotificationKind::TeamEntryInvitation(TeamEntryInvitationNotification {
            inviter: actor,
            team_invite_id: team_invite_id.clone(),
            team_id: team_id.clone(),
            team_name: team_name.clone(),
            target: team_invite_target_from_record(target),
        }),
    };
    Notification {
        id: rec.id.clone(),
        is_read: rec.is_read,
        created_at: parse_ts(&rec.created_at),
        kind,
    }
}

#[cfg(test)]
mod tests;

// ===========================================================================
// Team invites
// ===========================================================================

pub fn team_invite_target_from_record(
    rec: &agon_services_core::dao::records::TeamInviteTargetRecord,
) -> crate::models::TeamInviteTarget {
    use crate::models::{TeamInviteMatchSide, TeamInviteTarget, TeamInviteTournament};
    use agon_services_core::dao::records::TeamInviteTargetRecord as R;
    match rec {
        R::MatchSide {
            match_id,
            match_name,
            side_id,
        } => TeamInviteTarget::MatchSide(TeamInviteMatchSide {
            match_id: match_id.clone(),
            match_name: match_name.clone(),
            side_id: side_id.clone(),
        }),
        R::Tournament {
            tournament_id,
            tournament_name,
            seed,
        } => TeamInviteTarget::Tournament(TeamInviteTournament {
            tournament_id: tournament_id.clone(),
            tournament_name: tournament_name.clone(),
            seed: *seed,
        }),
    }
}

pub fn team_invite_from_record(
    rec: &agon_services_core::dao::records::TeamInviteRecord,
) -> crate::models::TeamInvite {
    use crate::models::TeamInviteStatus;
    crate::models::TeamInvite {
        id: rec.id.clone(),
        team_id: rec.team_id.clone(),
        team_name: rec.team_name.clone(),
        target: team_invite_target_from_record(&rec.target),
        status: match rec.status.as_str() {
            "accepted" => TeamInviteStatus::Accepted,
            "declined" => TeamInviteStatus::Declined,
            "cancelled" => TeamInviteStatus::Cancelled,
            _ => TeamInviteStatus::Pending,
        },
        invited_by_user_id: rec.invited_by_user_id.clone(),
        invited_at: parse_ts(&rec.invited_at),
        responded_by_user_id: rec.responded_by_user_id.clone(),
        responded_at: parse_ts_opt(&rec.responded_at),
    }
}
