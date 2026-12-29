use crate::support::assertions::eventually;
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models::FeedItem;

/// The id of the match or tournament a feed item stands for.
pub(crate) fn feed_item_id(item: &FeedItem) -> &str {
    match item {
        FeedItem::Match(m) => &m.id,
        FeedItem::Tournament(t) => &t.id,
    }
}

/// Whether `match_id` is currently anywhere in the viewer's paged feed.
pub(crate) async fn feed_contains(config: &Configuration, match_id: &str) -> bool {
    let mut cursor: Option<String> = None;
    loop {
        let page = feed_get(config, cursor.as_deref(), Some(50), None, None, None, None)
            .await
            .expect("list feed");
        if page.items.iter().any(|item| feed_item_id(item) == match_id) {
            return true;
        }
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => return false,
        }
    }
}

/// Assert `match_id` eventually fans out into the viewer's feed (polls through
/// the async stream -> SQS -> worker -> feed pipeline).
pub(crate) async fn assert_match_reaches_feed(config: &Configuration, match_id: &str, whose: &str) {
    eventually(&format!("match to reach {whose}"), || async {
        feed_contains(config, match_id).await.then_some(())
    })
    .await;
}

/// Assert `match_id` is NOT in the viewer's feed. Meant to be called only AFTER
/// the fan-out has demonstrably completed for someone who *should* receive it
/// (assert that first) — so a still-absent match reflects a real audience
/// exclusion rather than the async pipeline simply not having run yet. A short
/// extra settle avoids a same-moment race where the negative is checked before
/// a (hypothetical) erroneous write lands.
pub(crate) async fn assert_match_absent_from_feed(
    config: &Configuration,
    match_id: &str,
    whose: &str,
) {
    tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    assert!(
        !feed_contains(config, match_id).await,
        "match {match_id} should NOT be in {whose}"
    );
}
