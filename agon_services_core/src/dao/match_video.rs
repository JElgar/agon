//! A match's videos: add, list, remove. Each record lives in the match's
//! partition at `VIDEO#<id>`, so a match can have any number.

use super::client::Dao;
use super::error::{DaoError, DaoResult};
use super::item::{ATTR_PK, s, to_item};
use super::keys::{Pk, Sk};
use super::records::MatchVideoRecord;

pub const TYPE_MATCH_VIDEO: &str = "match_video";

impl Dao {
    /// Creates or updates a video record.
    pub async fn put_match_video(&self, record: &MatchVideoRecord) -> DaoResult<()> {
        let item = to_item(
            &Pk::Match(record.match_id.clone()),
            &Sk::MatchVideo(record.id.clone()),
            TYPE_MATCH_VIDEO,
            record,
        )?;
        self.client
            .put_item()
            .table_name(self.table())
            .set_item(Some(item))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(())
    }

    /// Every video on the match, oldest first.
    pub async fn list_match_videos(&self, match_id: &str) -> DaoResult<Vec<MatchVideoRecord>> {
        let mut videos: Vec<MatchVideoRecord> = self
            .query_match_collection(match_id, &Sk::match_video_prefix())
            .await?;
        videos.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        Ok(videos)
    }

    /// Removes one video record. A no-op if it doesn't exist. The video
    /// itself stays wherever it is hosted.
    pub async fn delete_match_video(&self, match_id: &str, video_id: &str) -> DaoResult<()> {
        self.client
            .delete_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key("SK", s(Sk::MatchVideo(video_id.into()).to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(())
    }
}
