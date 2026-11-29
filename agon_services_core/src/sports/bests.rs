//! Shared building blocks for a sport's single-match personal bests as the
//! stats store (OpenSearch) finds them: one top-1 search over a player's
//! `match_stats` rows per best. Which bests a sport has, how each is ranked
//! and how the hits are read all live in that sport's own module
//! ([`SportRecord::best_queries`](super::SportRecord::best_queries)); this
//! module only holds the pieces they share.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A single-match count and the match it came in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BestCount {
    pub value: u64,
    pub match_id: String,
}

/// A filter matching rows where any of `fields` is above zero.
pub fn any_positive(fields: &[&str]) -> Value {
    json!({ "bool": {
        "should": fields.iter().map(|f| json!({ "range": { *f: { "gt": 0 } } })).collect::<Vec<_>>(),
        "minimum_should_match": 1
    } })
}

/// One top-1 `match_stats` query for `sport`, sorted by `sort`, restricted to
/// rows matching `positive`, within the UTC `from`/`to` range or all time.
pub fn top_hit_query(
    user_id: &str,
    sport: &str,
    from: Option<&str>,
    to: Option<&str>,
    positive: Value,
    sort: Value,
) -> Value {
    let mut filter = vec![
        json!({ "term": { "user_id": user_id } }),
        json!({ "term": { "sport": sport } }),
        positive,
    ];
    filter.push(crate::opensearch::team_stats::starts_at_range(from, to));
    json!({
        "size": 1,
        "_source": ["match_id", format!("stats.{sport}")],
        "query": { "bool": { "filter": filter } },
        "sort": sort
    })
}

/// The `_source` of a [`top_hit_query`] response's only hit.
pub fn top_hit(resp: &Value) -> Option<&Value> {
    resp["hits"]["hits"]
        .as_array()?
        .first()
        .map(|h| &h["_source"])
}

/// One counter of `sport` from a hit's `_source`.
pub fn stat_of(src: &Value, sport: &str, field: &str) -> u64 {
    src["stats"][sport][field].as_u64().unwrap_or(0)
}

/// The hit's match id.
pub fn match_id_of(src: &Value) -> String {
    src["match_id"].as_str().unwrap_or_default().to_string()
}

/// A [`BestCount`] from the top hit, valued by `value`. `None` with no hit or
/// a value of zero.
pub fn best_count(resp: &Value, value: impl Fn(&Value) -> u64) -> Option<BestCount> {
    let src = top_hit(resp)?;
    let value = value(src);
    (value > 0).then(|| BestCount {
        value,
        match_id: match_id_of(src),
    })
}
