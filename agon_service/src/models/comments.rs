use crate::models::UserProfile;
use poem_openapi::Object;

/// A comment on a match. Threads are two levels: a top-level comment
/// (`parent_id` None) may have replies (`parent_id` set); replies cannot
/// themselves be replied to.
#[derive(Object)]
pub(crate) struct Comment {
    pub(crate) id: String,
    /// The top-level comment this is a reply to. None = a top-level comment.
    pub(crate) parent_id: Option<String>,
    /// The author's profile, for rendering name/avatar inline. None on a
    /// tombstone (a deleted comment kept because it has replies).
    pub(crate) author: Option<UserProfile>,
    /// The comment body. None on a tombstone — clients render "[deleted]".
    pub(crate) text: Option<String>,
    pub(crate) created_at: chrono::DateTime<chrono::Utc>,
    /// When the comment was last edited. None if never edited — clients can show
    /// an "edited" marker when this is present.
    pub(crate) edited_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Number of replies. Always 0 for a reply (replies can't be replied to).
    pub(crate) reply_count: u32,
    /// When the comment was deleted. When set, this is a tombstone: `author` and
    /// `text` are null and the client shows "[deleted]", but the row is kept so
    /// its replies remain visible. A deleted comment with no replies is removed
    /// entirely rather than tombstoned.
    pub(crate) deleted_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Object)]
pub(crate) struct CreateCommentInput {
    pub(crate) text: String,
    /// To reply, set this to a top-level comment's id. Omit for a top-level
    /// comment. Replying to a reply is rejected.
    pub(crate) parent_id: Option<String>,
}

#[derive(Object)]
pub(crate) struct UpdateCommentInput {
    pub(crate) text: String,
}

/// One page of comments. `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct CommentPage {
    pub(crate) items: Vec<Comment>,
    pub(crate) next_cursor: Option<String>,
}
