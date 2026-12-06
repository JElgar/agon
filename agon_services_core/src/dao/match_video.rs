//! A match's YouTube video: set, read, remove. The record lives in the match's
//! partition at `#VIDEO`, one per match; registering a new video replaces the
//! previous one.

use super::client::Dao;
use super::error::{DaoError, DaoResult};
use super::item::{ATTR_PK, from_item, s, to_item};
use super::keys::{Pk, Sk};
use super::records::MatchVideoRecord;

pub const TYPE_MATCH_VIDEO: &str = "match_video";

impl Dao {
    pub async fn put_match_video(&self, record: &MatchVideoRecord) -> DaoResult<()> {
        let item = to_item(
            &Pk::Match(record.match_id.clone()),
            &Sk::MatchVideo,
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

    pub async fn get_match_video(&self, match_id: &str) -> DaoResult<Option<MatchVideoRecord>> {
        let out = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key("SK", s(Sk::MatchVideo.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        match out.item {
            Some(item) => Ok(Some(from_item(item)?)),
            None => Ok(None),
        }
    }

    /// Removes the match's video record. A no-op if there isn't one. The video
    /// itself stays on the owner's channel.
    pub async fn delete_match_video(&self, match_id: &str) -> DaoResult<()> {
        self.client
            .delete_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key("SK", s(Sk::MatchVideo.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(())
    }
}
