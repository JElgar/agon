use crate::access::{AuthSchema, require_uid};
use crate::hydrate::tournaments_for_matches;
use crate::mapping::{
    dao_internal, location_to_record, match_series_from_record,
    match_series_occurrence_from_record, match_series_status_str, match_type_tag,
    series_end_record_from_input, unrankable_sport_reason,
};
use crate::match_rules::tournament_team_side_refusal;
use crate::media::resolve_asset_urls;
use crate::membership::MatchPlayerRole;
use crate::models::{
    CreateMatchSeriesEndInput, CreateMatchSeriesInput, CreateMatchSeriesResult, Location,
    MatchSeries, MatchSeriesOccurrencePage, MatchSeriesStatus,
};
use crate::pagination::{MAX_PAGE_LIMIT, page_limit};
use crate::permissions::caller_is_series_admin;
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::http::StatusCode;
use poem::web::Data;
use poem::{Error, Result};
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, Object, OpenApi};
use tracing::info;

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

/// `PATCH /match-series/:id`'s input. Every field is optional; an absent one
/// is left unchanged.
#[derive(Object)]
struct UpdateMatchSeriesInput {
    /// Moves the series between `Active`, `Paused`, and `Ended`. `Generating`
    /// can't be set here — it's an internal transient state
    /// `materialize_series` owns.
    status: Option<MatchSeriesStatus>,
    /// The fields below are the template later occurrences are generated
    /// from. Matches the series has already generated are not changed; update
    /// those through `PATCH /matches/:id`.
    name: Option<String>,
    description: Option<String>,
    location: Option<Location>,
    /// A new kickoff time: later occurrences take this instant's wall-clock
    /// time in the series' timezone, on their own dates.
    starts_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The complete set of header photos, replacing the current one.
    header_photo_asset_ids: Option<Vec<String>>,
}

#[derive(ApiResponse)]
enum UpdateMatchSeriesResponse {
    #[oai(status = 200)]
    Series(Json<MatchSeries>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only the series' owner or an admin may change it.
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

pub(super) struct SeriesApi;

#[OpenApi]
impl SeriesApi {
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
        let uid = require_uid(dao, &jwt_data).await?;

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
            header_photos: Vec::new(),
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
                    invited_team_id: None,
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
        require_uid(dao, &jwt_data).await?;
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
        require_uid(dao, &jwt_data).await?;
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

    /// Change a recurring series: the template its later occurrences are
    /// generated from, and/or its status (pause, resume, or end it early).
    /// Series-admin only (see `caller_is_series_admin`).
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
        let uid = require_uid(dao, &jwt_data).await?;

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
                "only the series' owner or an admin can change it".into(),
            )));
        }

        // Everything is validated before anything is written.
        let input = input.0;
        let current = series.status.as_str();
        let target = input.status.as_ref().map(match_series_status_str);
        if let Some(target) = target
            && !agon_services_core::series::series_status_transition_allowed(current, target)
        {
            return Ok(UpdateMatchSeriesResponse::ValidationError(PlainText(
                format!("a series cannot move from `{current}` to `{target}`"),
            )));
        }

        let first_occurrence_starts_at = match input.starts_at {
            Some(time_of) => {
                let first = series
                    .first_occurrence_starts_at
                    .parse::<chrono::DateTime<chrono::Utc>>()
                    .map_err(|e| Error::new(e, StatusCode::INTERNAL_SERVER_ERROR))?;
                let timezone = series
                    .timezone
                    .parse::<chrono_tz::Tz>()
                    .map_err(|e| Error::new(e, StatusCode::INTERNAL_SERVER_ERROR))?;
                Some(
                    agon_services_core::series::with_time_of_day(first, time_of, timezone)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                )
            }
            None => None,
        };
        let header_photos = match &input.header_photo_asset_ids {
            Some(ids) => match resolve_asset_urls(dao, &uid, "match_header", ids).await? {
                Ok(resolved) => Some(
                    resolved
                        .into_iter()
                        .map(|(asset_id, url)| dao::records::HeaderPhotoRecord { asset_id, url })
                        .collect(),
                ),
                Err(msg) => {
                    return Ok(UpdateMatchSeriesResponse::ValidationError(PlainText(msg)));
                }
            },
            None => None,
        };

        dao.update_series_template(
            &series_id,
            dao::series_ops::SeriesTemplateUpdate {
                name: input.name,
                description: input.description,
                location: input.location.as_ref().map(location_to_record),
                first_occurrence_starts_at,
                header_photos,
            },
        )
        .await
        .map_err(dao_internal)?;

        if let Some(target) = target {
            dao.update_series_status(&series_id, current, target)
                .await
                .map_err(dao_internal)?;
        }

        // Ending a series cancels its already-generated future occurrences —
        // matches that haven't started yet, and are still `scheduled`
        // (never touches one that's in progress, completed, or already
        // cancelled).
        if target == Some("ended") {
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
        let uid = require_uid(dao, &jwt_data).await?;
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
}
