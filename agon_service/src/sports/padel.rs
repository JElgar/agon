//! Padel: its API types and `Sport` impl. Scored as tennis is, so all but the
//! types is shared (see [`super::tennis`]).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use poem_openapi::Object;

use agon_core::padel::{PadelFormat, PadelLiveEvent};
use agon_core::sport::Sport as CoreSport;
use agon_core::tennis as scoring;
use agon_services_core::sports::padel::Padel;
use agon_services_core::sports::tennis::{
    TennisBestsRecord, TennisFaultEventRecord, TennisFormatRecord, TennisLiveEventRecord,
    TennisMatchStatsRecord, TennisScoreRecord, TennisSideResultRecord,
};

use super::tennis::{
    TennisBests, TennisFaultEvent, TennisMatchStats, TennisSideResult, player_stats_from_record,
    player_stats_to_record, point_from_record, point_to_record, tennis_sport,
};

/// A padel score: tennis's, plus live name/avatar for every player id
/// referenced in it.
#[derive(Object)]
pub(crate) struct PadelScore {
    #[oai(flatten)]
    pub(crate) inner: scoring::TennisScore,
    players: HashMap<String, crate::models::RosterPreviewPlayer>,
}

impl std::ops::Deref for PadelScore {
    type Target = scoring::TennisScore;
    fn deref(&self) -> &scoring::TennisScore {
        &self.inner
    }
}

tennis_sport!(
    Padel,
    core: agon_core::padel::Padel,
    score: PadelScore,
    format: PadelFormat,
    event: PadelLiveEvent
);
