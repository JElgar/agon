//! Common translation between HTTP inputs, stored assets and the match response.
use crate::assets::Assets;
use crate::hydrate::{hydrate_match, tournaments_for_matches};
use crate::mapping::{match_from_records, match_player_role_from_record};
use crate::media::{resolve_asset_urls, sign_match_headers};
use crate::models::Match;
use crate::permissions::caller_match_authority_role;
use agon_services_core::dao::{Dao, match_ops::MatchAggregate, records::HeaderPhotoRecord};

pub(super) async fn header_photos(
    dao: &Dao,
    uid: &str,
    ids: &[String],
) -> poem::Result<Result<Vec<HeaderPhotoRecord>, String>> {
    Ok(resolve_asset_urls(dao, uid, "match_header", ids)
        .await?
        .map(|urls| {
            urls.into_iter()
                .map(|(asset_id, url)| HeaderPhotoRecord { asset_id, url })
                .collect()
        }))
}

pub(super) async fn response(
    dao: &Dao,
    assets: &Assets,
    uid: &str,
    agg: &MatchAggregate,
    i_liked: bool,
) -> poem::Result<Match> {
    let tournaments = tournaments_for_matches(dao, [&agg.match_]).await?;
    let mut m = match_from_records(&agg.match_, &agg.sides, &agg.players, i_liked, &tournaments);
    m.viewer_role =
        caller_match_authority_role(&agg.match_, uid).map(match_player_role_from_record);
    sign_match_headers(assets, &mut m);
    hydrate_match(dao, m).await
}
