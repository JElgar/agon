//! Sports: the registry of every sport Agon knows, and the DAO-side contract
//! a fully modeled sport implements.
//!
//! # Adding a sport
//!
//! 1. Add `agon_services_core::sports::<sport>`: the sport's record types (score,
//!    format, live event, match stats), a unit marker type named after the
//!    sport, and `impl SportRecord` for it.
//! 2. Add `agon_service::sports::<sport>`: the API types and `impl Sport`
//!    (`agon_service::sports::Sport`) for the same marker type.
//! 3. Add one line to `modeled` in [`for_each_sport!`] below.
//! 4. Bump the `version` of `MATCHES` and `MATCH_STATS` in
//!    `crate::opensearch::schema`. Their strict mappings are built from this
//!    registry, so an index created before the sport existed rejects its
//!    documents. The deploy then needs a backfill (see `docs/opensearch.md`).
//!
//! A racket sport says how it is usually scored in `agon_core` and calls
//! `racket_sport_record!` ([`racket`]) and `agon_service`'s `racket_sport!`
//! for steps 1 and 2.
//!
//! Every sport-shaped enum, struct field and dispatcher in both crates
//! (`ScoreRecord`, `MatchFormatRecord`, `LiveEventPayloadRecord`,
//! `UserStatsRecord`, the rating `Sport`, the API's `MatchType`, `Score`,
//! `MatchFormat`, `LiveEventInput`, `UserStats` and the mapping between them)
//! is generated from that list.

use std::fmt::Debug;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::dao::records::{MatchFormatRecord, ScoreRecord};

pub mod badminton;
pub mod bests;
pub mod cricket;
pub mod football;
pub mod netball;
pub mod padel;
pub mod racket;
pub mod squash;
pub mod table_tennis;
pub mod tennis;

/// The sport registry. Calls `$callback!` with every sport, in two groups:
///
/// - `modeled`: sports with their own score, format, live-event and stats
///   types. `Variant` names the marker type at
///   `agon_services_core::sports::<key>::<Variant>`, which implements [`SportRecord`]
///   here and `agon_service::sports::Sport` in the API crate.
/// - `generic`: sports scored with the shared set-by-set shape and common
///   stats only. They have no live scoring.
///
/// `tag` is the stored sport string (`MatchRecord::match_type`) and the serde
/// tag of the sport's variant in every generated enum. `key` is the same
/// string as an identifier: the module name, and the sport's field name in
/// `UserStatsRecord`/`UserStats` (the stats write path addresses
/// `stats.<tag>`, so the two must match).
#[macro_export]
macro_rules! for_each_sport {
    ($callback:ident) => {
        $callback! {
            modeled: [
                Football { tag: "football", key: football },
                Cricket { tag: "cricket", key: cricket },
                Netball { tag: "netball", key: netball },
                Tennis { tag: "tennis", key: tennis },
                Padel { tag: "padel", key: padel },
                Badminton { tag: "badminton", key: badminton },
                Squash { tag: "squash", key: squash },
                TableTennis { tag: "table_tennis", key: table_tennis },
            ],
            generic: [],
        }
    };
}

/// Bounds every stored sport type shares.
pub trait RecordType: Debug + Clone + PartialEq + Serialize + DeserializeOwned {}
impl<T: Debug + Clone + PartialEq + Serialize + DeserializeOwned> RecordType for T {}

/// What the DAO and `agon_worker` need to know about a modeled sport, in
/// terms of its stored record shapes only (this crate has no `poem-openapi`).
pub trait SportRecord {
    /// How the sport is named to people, e.g. on share cards.
    const LABEL: &'static str;

    /// The stored score: the `ScoreRecord` variant for this sport.
    type ScoreRecord: RecordType;
    /// The stored match format: the `MatchFormatRecord` variant.
    type FormatRecord: RecordType;
    /// One stored live-scoring event: the `LiveEventPayloadRecord` variant.
    type LiveEventRecord: RecordType;
    /// One match's counters in this sport, for one player or summed for a
    /// side: what the stats store (OpenSearch) keeps so team and player
    /// totals can be summed. Counters only: played/won/drawn/lost come from
    /// the outcome.
    type MatchStatsRecord: RecordType + Default + Eq;

    /// Every field of [`SportRecord::MatchStatsRecord`], as serialized. The
    /// stats store maps and sums exactly these.
    const MATCH_STATS_FIELDS: &'static [&'static str];

    /// One player's counters from a match's confirmed score. `side` is their
    /// side's result, and `player_ids` every roster entry that user holds in
    /// the match (almost always one).
    fn match_stats(
        score: &Self::ScoreRecord,
        player_ids: &[&str],
        format: Option<&Self::FormatRecord>,
        side: &Self::SideResultRecord,
    ) -> Self::MatchStatsRecord;

    /// This sport's single-match personal bests for one player, as found in
    /// the stats store: the typed result of [`SportRecord::parse_bests`].
    type BestsRecord: RecordType + Default + Eq;

    /// The top-1 `match_stats` searches that find a player's bests (see
    /// [`bests`]), within the UTC `from`/`to` range or all time. Empty for a sport without
    /// personal bests.
    fn best_queries(
        _user_id: &str,
        _from: Option<&str>,
        _to: Option<&str>,
    ) -> Vec<serde_json::Value> {
        Vec::new()
    }

    /// The bests from the responses to [`SportRecord::best_queries`], in the
    /// same order.
    fn parse_bests(_responses: &[serde_json::Value]) -> Self::BestsRecord {
        Self::BestsRecord::default()
    }

    /// Adds `other` into `totals`.
    fn add_match_stats(totals: &mut Self::MatchStatsRecord, other: &Self::MatchStatsRecord);

    /// A side's counters, from the sum of its players'. Override for a
    /// counter that belongs to the side as a whole rather than to the sum
    /// of its players.
    fn side_match_stats(
        players: Self::MatchStatsRecord,
        _side: &Self::SideResultRecord,
    ) -> Self::MatchStatsRecord {
        players
    }

    /// One side's scoreline in a match, read from the confirmed score
    /// (e.g. goals for and against): what a team's record sums.
    type SideResultRecord: RecordType + Default + Eq;

    /// Every field of [`SportRecord::SideResultRecord`], as serialized.
    const SIDE_RESULT_FIELDS: &'static [&'static str];

    /// `side_id`'s scoreline in `score`.
    fn side_result(score: &Self::ScoreRecord, side_id: &str) -> Self::SideResultRecord;

    /// Adds `other` into `totals`.
    fn add_side_result(totals: &mut Self::SideResultRecord, other: &Self::SideResultRecord);
}

/// A stored per-sport record keyed by sport tag (`{"football": {...}}`),
/// summed field by field.
fn from_sums<T: DeserializeOwned>(fields: &[&str], sum: impl Fn(&str) -> u64) -> Option<T> {
    let fields: serde_json::Map<String, serde_json::Value> = fields
        .iter()
        .map(|f| (f.to_string(), sum(f).into()))
        .collect();
    serde_json::from_value(fields.into()).ok()
}

macro_rules! define_contribution {
    (
        modeled: [$( $variant:ident { tag: $tag:literal, key: $key:ident } ),+ $(,)?],
        generic: [$( $gvariant:ident { tag: $gtag:literal, key: $gkey:ident, label: $glabel:literal } ),* $(,)?] $(,)?
    ) => {
        /// A player's single-match personal bests in their sport, as the stats
        /// store finds them: one field per modeled sport, only the asked-for
        /// sport set. Empty for a generic sport.
        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        pub struct UserBestsRecord {
            $( pub $key: Option<<$key::$variant as SportRecord>::BestsRecord>, )+
        }

        impl UserBestsRecord {
            /// The searches that find `sport`'s bests. Empty for a generic
            /// sport.
            pub fn queries(
                sport: &str,
                user_id: &str,
                from: Option<&str>,
                to: Option<&str>,
            ) -> Vec<serde_json::Value> {
                match sport {
                    $( $tag => <$key::$variant as SportRecord>::best_queries(user_id, from, to), )+
                    _ => Vec::new(),
                }
            }

            /// `sport`'s bests from the responses to [`UserBestsRecord::queries`].
            pub fn parse(sport: &str, responses: &[serde_json::Value]) -> Self {
                let mut out = Self::default();
                match sport {
                    $( $tag => out.$key = Some(<$key::$variant as SportRecord>::parse_bests(responses)), )+
                    _ => {}
                }
                out
            }
        }

        /// One match's counters in its sport, as the stats store keeps them:
        /// one field per modeled sport, only the match's own sport set
        /// (the same layout as `UserStatsRecord`'s fields). Empty for a generic sport.
        #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub struct MatchStatsRecord {
            $(
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $key: Option<<$key::$variant as SportRecord>::MatchStatsRecord>,
            )+
        }

        impl MatchStatsRecord {
            /// The counters the user holding `player_ids` on `side_id` earned
            /// from a confirmed `score` in `sport`.
            pub fn for_player(
                sport: &str,
                score: &ScoreRecord,
                side_id: &str,
                player_ids: &[&str],
                format: Option<&MatchFormatRecord>,
            ) -> Self {
                let mut out = Self::default();
                match (sport, score) {
                    $(
                        ($tag, ScoreRecord::$variant(score)) => {
                            #[allow(unreachable_patterns)]
                            let format = match format {
                                Some(MatchFormatRecord::$variant(f)) => Some(f),
                                _ => None,
                            };
                            let side = <$key::$variant as SportRecord>::side_result(score, side_id);
                            out.$key = Some(<$key::$variant as SportRecord>::match_stats(
                                score, player_ids, format, &side,
                            ));
                        }
                    )+
                    _ => {}
                }
                out
            }

            /// Adds `other` into this, sport by sport.
            pub fn add(&mut self, other: &Self) {
                $(
                    if let Some(o) = &other.$key {
                        <$key::$variant as SportRecord>::add_match_stats(
                            self.$key.get_or_insert_with(Default::default),
                            o,
                        );
                    }
                )+
            }

            /// `side_id`'s counters from a confirmed `score` in `sport`,
            /// given its players' summed. Empty for a generic sport.
            pub fn for_side(sport: &str, score: &ScoreRecord, side_id: &str, players: Self) -> Self {
                let mut out = Self::default();
                match (sport, score) {
                    $(
                        ($tag, ScoreRecord::$variant(score)) => {
                            let side = <$key::$variant as SportRecord>::side_result(score, side_id);
                            let totals = players.$key.unwrap_or_default();
                            out.$key = Some(<$key::$variant as SportRecord>::side_match_stats(totals, &side));
                        }
                    )+
                    _ => {}
                }
                out
            }

            /// The counter fields `sport` keeps, under `stats.<sport>`.
            /// Empty for a generic sport.
            pub fn fields(sport: &str) -> &'static [&'static str] {
                match sport {
                    $( $tag => <$key::$variant as SportRecord>::MATCH_STATS_FIELDS, )+
                    _ => &[],
                }
            }

            /// Every modeled sport's tag and its counter fields.
            pub fn all_fields() -> Vec<(&'static str, &'static [&'static str])> {
                vec![$( ($tag, <$key::$variant as SportRecord>::MATCH_STATS_FIELDS), )+]
            }

            /// `sport`'s counters, from the summed value of each of its
            /// [`MatchStatsRecord::fields`]. Empty for a generic sport.
            pub fn from_sums(sport: &str, sum: impl Fn(&str) -> u64) -> Self {
                let mut out = Self::default();
                match sport {
                    $( $tag => out.$key = from_sums(<$key::$variant as SportRecord>::MATCH_STATS_FIELDS, sum), )+
                    _ => {}
                }
                out
            }
        }

        /// One side's scoreline in its sport, as the stats store keeps it:
        /// one field per modeled sport, only the match's own sport set.
        /// Empty for a generic sport.
        #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub struct SideResultRecord {
            $(
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $key: Option<<$key::$variant as SportRecord>::SideResultRecord>,
            )+
        }

        impl SideResultRecord {
            /// `side_id`'s scoreline in a confirmed `score` in `sport`.
            pub fn for_side(sport: &str, score: &ScoreRecord, side_id: &str) -> Self {
                let mut out = Self::default();
                match (sport, score) {
                    $(
                        ($tag, ScoreRecord::$variant(score)) => {
                            out.$key = Some(<$key::$variant as SportRecord>::side_result(score, side_id));
                        }
                    )+
                    _ => {}
                }
                out
            }

            /// Adds `other` into this, sport by sport.
            pub fn add(&mut self, other: &Self) {
                $(
                    if let Some(o) = &other.$key {
                        <$key::$variant as SportRecord>::add_side_result(
                            self.$key.get_or_insert_with(Default::default),
                            o,
                        );
                    }
                )+
            }

            /// The fields `sport` keeps, under `result.<sport>`. Empty for a
            /// generic sport.
            pub fn fields(sport: &str) -> &'static [&'static str] {
                match sport {
                    $( $tag => <$key::$variant as SportRecord>::SIDE_RESULT_FIELDS, )+
                    _ => &[],
                }
            }

            /// Every modeled sport's tag and its fields.
            pub fn all_fields() -> Vec<(&'static str, &'static [&'static str])> {
                vec![$( ($tag, <$key::$variant as SportRecord>::SIDE_RESULT_FIELDS), )+]
            }

            /// `sport`'s scoreline, from the summed value of each of its
            /// [`SideResultRecord::fields`]. Empty for a generic sport.
            pub fn from_sums(sport: &str, sum: impl Fn(&str) -> u64) -> Self {
                let mut out = Self::default();
                match sport {
                    $( $tag => out.$key = from_sums(<$key::$variant as SportRecord>::SIDE_RESULT_FIELDS, sum), )+
                    _ => {}
                }
                out
            }
        }
    };
}
for_each_sport!(define_contribution);

#[cfg(test)]
mod tests {
    use super::*;

    /// The `*_FIELDS` lists are what the stats store maps and sums, so each
    /// must name every field its type serializes, no more and no fewer.
    #[test]
    fn declared_fields_name_every_serialized_field() {
        let stats = MatchStatsRecord::all_fields()
            .into_iter()
            .map(|(sport, fields)| {
                let one = serde_json::to_value(MatchStatsRecord::from_sums(sport, |_| 1));
                (sport, fields, one.unwrap())
            });
        let results = SideResultRecord::all_fields()
            .into_iter()
            .map(|(sport, fields)| {
                let one = serde_json::to_value(SideResultRecord::from_sums(sport, |_| 1));
                (sport, fields, one.unwrap())
            });
        for (sport, fields, value) in stats.chain(results) {
            let mut serialized: Vec<&str> = value[sport]
                .as_object()
                .unwrap_or_else(|| panic!("{sport} parses from its own fields"))
                .keys()
                .map(String::as_str)
                .collect();
            serialized.sort();
            let mut declared = fields.to_vec();
            declared.sort();
            assert_eq!(serialized, declared, "{sport}");
            assert!(
                value[sport].as_object().unwrap().values().all(|v| v == 1),
                "{sport}: every declared field reads back"
            );
        }
    }

    #[test]
    fn a_generic_sport_has_no_match_stats() {
        assert!(MatchStatsRecord::fields("other").is_empty());
        assert!(SideResultRecord::fields("other").is_empty());
        let sets = ScoreRecord::Sets {
            entries: [("a".to_string(), vec![6, 6])].into_iter().collect(),
        };
        assert_eq!(
            MatchStatsRecord::for_side("other", &sets, "a", MatchStatsRecord::default()),
            MatchStatsRecord::default()
        );
        assert_eq!(
            SideResultRecord::for_side("other", &sets, "a"),
            SideResultRecord::default()
        );
    }
}
