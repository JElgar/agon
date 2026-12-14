use poem_openapi::{Enum, Object};

#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct Photo {
    /// The image, re-encoded as WebP with all metadata stripped. For images
    /// uploaded since resizing shipped it ends in `/2048.webp` (fits within
    /// 2048×2048), and the same URL with that segment replaced by `128`,
    /// `256`, `512` or `1024` is the image fitted to that box: fetch the
    /// smallest that covers the rendered size. A URL without that suffix (an
    /// older upload) or with a query string (a signed match header) must be
    /// used as-is.
    pub image_url: String,
    /// The asset backing this photo, when known — pass it back in
    /// `header_photo_asset_ids` to keep, reorder, or mix it with newly
    /// uploaded photos on a future edit. `None` for a profile image (single,
    /// always replaced wholesale) or a header photo attached before asset
    /// ids were tracked alongside the URL.
    pub asset_id: Option<String>,
}

/// What an upload is for. Drives the storage bucket/path and the size/type
/// constraints the server applies when issuing the presigned URL.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum UploadPurpose {
    ProfileImage,
    TeamLogo,
    MatchHeader,
}

/// Lifecycle of an uploadable asset.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum AssetStatus {
    /// A presigned URL has been issued; the bytes have not arrived yet.
    Pending,
    /// Storage notified us the object exists (and any processing is done).
    Uploaded,
    /// The upload expired or was rejected.
    Failed,
}

/// A tracked uploadable asset. Created `Pending` when requested and flipped to
/// `Uploaded` by a storage event (not by the client), so the API is the source
/// of truth for whether bytes actually landed. Resources reference an asset by
/// `id`; the API only attaches it once it is `Uploaded`. Both `POST /assets` and
/// `GET /assets/:id` return this same representation.
#[derive(Object)]
pub(crate) struct Asset {
    pub(crate) id: String,
    pub(crate) status: AssetStatus,
    pub(crate) content_type: String,
    /// Where/how to upload the bytes. Present only while `status` is `Pending`;
    /// None once `Uploaded`/`Failed`. Regenerated fresh on each read (the
    /// presigned URL is short-lived), so re-reading a pending asset yields a
    /// usable URL — that is the upload-retry mechanism.
    pub(crate) upload: Option<UploadTarget>,
    /// The readable URL. Populated by the server once `status` is `Uploaded`;
    /// None while `Pending`/`Failed`. Points at the largest re-encoded variant
    /// (metadata stripped), never the uploaded original — see `Photo::image_url`
    /// for the smaller sizes.
    pub(crate) url: Option<String>,
}

/// Create an asset. Returns the asset in `Pending` status with its `upload`
/// target populated. The client uploads the bytes directly to storage using that
/// target, then references the asset by `id` on the relevant resource (e.g.
/// `PATCH /users/me` with `profile_image_asset_id`).
#[derive(Object)]
pub(crate) struct CreateAssetInput {
    pub(crate) purpose: UploadPurpose,
    /// MIME type of the file to upload, e.g. "image/jpeg". The server validates
    /// it against the purpose and bakes it into the presigned URL.
    pub(crate) content_type: String,
    /// Exact byte length of the file to upload. The server rejects anything over
    /// its per-purpose max and bakes this exact length into the presigned URL, so
    /// S3 refuses an upload of any other size.
    pub(crate) content_length: i64,
}

/// Where and how to upload an asset's bytes. Provider-agnostic: the client just
/// replays `method` + `headers` against `upload_url`. None of these fields name a
/// specific storage provider, so the backend can swap S3/R2/GCS/Supabase without
/// changing the contract.
#[derive(Object)]
pub(crate) struct UploadTarget {
    /// Short-lived presigned URL to send the file bytes to.
    pub(crate) upload_url: String,
    /// HTTP method to use for the upload request (e.g. "PUT").
    pub(crate) method: String,
    /// Headers the client must include on the upload request.
    pub(crate) headers: Vec<UploadHeader>,
}

#[derive(Object)]
pub(crate) struct UploadHeader {
    pub(crate) name: String,
    pub(crate) value: String,
}
