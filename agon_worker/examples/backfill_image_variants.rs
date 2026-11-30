//! One-off backfill: give every image uploaded before resizing shipped its
//! served variants, point the records at them, and take the original (with
//! its EXIF/GPS metadata) off the public CDN path. New uploads get all of
//! this from the asset consumer, so this only ever needs running once per
//! environment, after the worker with `image_variants` is deployed. See
//! `agon_worker/src/image_variants.rs`.
//!
//! **Lives on the `claude/image-variants-backfill` branch only, never on
//! `main`.** Run it from a checkout of that branch:
//!
//! ```text
//! # Count what would change, touch nothing
//! AGON_TABLE_NAME=agon-staging AGON_ASSETS_BUCKET=agon-assets-staging \
//!   AGON_ASSETS_CDN_URL=https://dxxxx.cloudfront.net \
//!   cargo run -p agon_worker --example backfill_image_variants -- --dry-run
//!
//! # Then for real (a real table needs --yes)
//! ... cargo run -p agon_worker --example backfill_image_variants -- --yes
//! ```
//!
//! Needs protoc to build (the worker's Temporal deps), like the worker itself.
//!
//! Flags:
//! - `--dry-run`: report what would be converted, write nothing.
//! - `--yes`: required when there's no `AWS_ENDPOINT_URL` (i.e. a real table).
//! - `--keep-legacy`: leave each original at its old public key instead of
//!   deleting it once moved. Its metadata stays reachable at the old URL.
//! - `--concurrency N`: records in flight at once. Default 4.
//! - `--page-size N`: items examined per scan page. Default 200.
//! - `--resume '<json>'`: continue from the cursor printed after each page.
//!
//! What it does, per user profile image, team logo and match header photo
//! whose stored URL is the bare `{cdn}/{purpose}/{id}` original:
//!
//! 1. Render the variants with the worker's own `render_variants` and write
//!    them to `{purpose}/{id}/{size}.webp` (skipped if the largest already
//!    exists, e.g. on a re-run).
//! 2. Copy the original to the private `originals/{purpose}/{id}`.
//! 3. Rewrite the record's URL to the `/2048.webp` variant, conditional on it
//!    still holding the old URL (an edit since the scan wins), and the
//!    asset's own `url` the same way.
//! 4. Delete the original at its old key (unless `--keep-legacy`).
//!
//! **Safe to re-run.** Every step is idempotent: converted URLs no longer
//! match the scan, an original already moved is read from `originals/`, and
//! existing variants aren't re-rendered. A record that references an image
//! another record already moved still converts, for the same reason.
//!
//! Side effects:
//! - The record writes go through the DynamoDB stream like any edit: users
//!   and teams are re-indexed in OpenSearch, and a match `#META` write runs
//!   the worker's usual match handlers (feed fan-out, rating check), which
//!   find nothing to change. Keep the concurrency modest.
//! - The variant and `originals/` writes reach the asset consumer as S3
//!   events. It ignores variants, and skips an original whose asset is
//!   already `uploaded`. An image with no asset record at all (none are
//!   expected) would make it retry that event until it lands in the
//!   asset-events DLQ, which is then safe to purge.
//! - CloudFront may keep serving a deleted original from its edge cache until
//!   that expires. To drop it at once, after the run:
//!   `aws cloudfront create-invalidation --distribution-id <id> --paths "/profile_image/*" "/team_logo/*" "/match_header/*"`.
//!   Browsers that already cached it keep their copy; nothing can reach those.

#[path = "../src/image_variants.rs"]
#[allow(dead_code)]
mod image_variants;

use std::collections::HashMap;
use std::time::Duration;

use agon_services_core::dao::keys::{Pk, Sk};
use aws_sdk_dynamodb::Client as Dynamo;
use aws_sdk_dynamodb::types::AttributeValue;
use aws_sdk_s3::Client as S3;

type Item = HashMap<String, AttributeValue>;

struct Args {
    dry_run: bool,
    yes: bool,
    keep_legacy: bool,
    concurrency: usize,
    page_size: i32,
    resume: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        dry_run: false,
        yes: false,
        keep_legacy: false,
        concurrency: 4,
        page_size: 200,
        resume: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |n: &str| it.next().ok_or_else(|| format!("{n} needs a value"));
        match arg.as_str() {
            "--dry-run" => a.dry_run = true,
            "--yes" => a.yes = true,
            "--keep-legacy" => a.keep_legacy = true,
            "--concurrency" => {
                a.concurrency = value("--concurrency")?
                    .parse()
                    .map_err(|_| "bad --concurrency")?
            }
            "--page-size" => {
                a.page_size = value("--page-size")?
                    .parse()
                    .map_err(|_| "bad --page-size")?
            }
            "--resume" => a.resume = Some(value("--resume")?),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if a.concurrency == 0 {
        return Err("--concurrency must be at least 1".into());
    }
    Ok(a)
}

/// Everything shared by the per-record tasks.
#[derive(Clone)]
struct Ctx {
    dynamo: Dynamo,
    s3: S3,
    table: String,
    bucket: String,
    /// `AGON_ASSETS_CDN_URL`, no trailing slash.
    cdn: String,
    keep_legacy: bool,
}

/// Which image field of which record.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Field {
    /// `USER#` / `#PROFILE` `profile_image_url`.
    ProfileImage,
    /// `TEAM#` / `#META` `logo_url`.
    TeamLogo,
    /// `MATCH#` / `#META` `header_photos[].url`.
    MatchHeaders,
}

/// One record holding at least one image URL.
struct Found {
    pk: String,
    sk: String,
    field: Field,
    item: Item,
}

/// A legacy image's storage location: `{purpose}/{id}`.
#[derive(Debug, Clone, PartialEq)]
struct Legacy {
    purpose: String,
    id: String,
}

impl Legacy {
    fn key(&self) -> String {
        format!("{}/{}", self.purpose, self.id)
    }
    fn original_key(&self) -> String {
        format!("originals/{}/{}", self.purpose, self.id)
    }
    fn new_url(&self, cdn: &str) -> String {
        format!(
            "{cdn}/{}",
            image_variants::variant_key(&self.key(), image_variants::FULL_SIZE)
        )
    }
}

/// The legacy image a stored URL points at, or `None` if it's already a
/// variant URL or not one of ours.
fn legacy_of(url: &str, cdn: &str) -> Option<Legacy> {
    let key = url.strip_prefix(cdn)?.strip_prefix('/')?;
    let (purpose, id) = key.split_once('/')?;
    let known = ["profile_image", "team_logo", "match_header"];
    (known.contains(&purpose) && !id.is_empty() && !id.contains('/') && !id.contains('?')).then(
        || Legacy {
            purpose: purpose.to_string(),
            id: id.to_string(),
        },
    )
}

fn s(v: impl Into<String>) -> AttributeValue {
    AttributeValue::S(v.into())
}

fn str_attr<'a>(item: &'a Item, name: &str) -> Option<&'a str> {
    match item.get(name) {
        Some(AttributeValue::S(v)) => Some(v),
        _ => None,
    }
}

/// The URLs of every header photo in a match item's `header_photos`.
fn header_urls(item: &Item) -> Vec<&str> {
    let Some(AttributeValue::L(photos)) = item.get("header_photos") else {
        return Vec::new();
    };
    photos
        .iter()
        .filter_map(|p| match p {
            AttributeValue::M(m) => str_attr(m, "url"),
            _ => None,
        })
        .collect()
}

/// Every legacy image a record references, in order.
fn legacy_images(found: &Found, cdn: &str) -> Vec<Legacy> {
    let urls: Vec<&str> = match found.field {
        Field::ProfileImage => str_attr(&found.item, "profile_image_url")
            .into_iter()
            .collect(),
        Field::TeamLogo => str_attr(&found.item, "logo_url").into_iter().collect(),
        Field::MatchHeaders => header_urls(&found.item),
    };
    urls.into_iter().filter_map(|u| legacy_of(u, cdn)).collect()
}

async fn scan_page(
    ctx: &Ctx,
    start: Option<Item>,
    page_size: i32,
) -> Result<(Vec<Found>, Option<Item>), String> {
    let out = ctx
        .dynamo
        .scan()
        .table_name(&ctx.table)
        .filter_expression(
            "(begins_with(#pk, :u) AND #sk = :profile AND attribute_exists(profile_image_url)) OR \
             (begins_with(#pk, :t) AND #sk = :meta AND attribute_exists(logo_url)) OR \
             (begins_with(#pk, :m) AND #sk = :meta AND attribute_exists(header_photos))",
        )
        .projection_expression("#pk, #sk, profile_image_url, logo_url, header_photos")
        .expression_attribute_names("#pk", "PK")
        .expression_attribute_names("#sk", "SK")
        .expression_attribute_values(":u", s(Pk::User(String::new()).to_string()))
        .expression_attribute_values(":t", s(Pk::Team(String::new()).to_string()))
        .expression_attribute_values(":m", s(Pk::Match(String::new()).to_string()))
        .expression_attribute_values(":meta", s(Sk::Meta.to_string()))
        .expression_attribute_values(":profile", s(Sk::Profile.to_string()))
        .limit(page_size)
        .set_exclusive_start_key(start)
        .send()
        .await
        .map_err(|e| format!("{e:?}"))?;

    let mut found = Vec::new();
    for item in out.items.unwrap_or_default() {
        let (Some(pk), Some(sk)) = (str_attr(&item, "PK"), str_attr(&item, "SK")) else {
            continue;
        };
        let (Ok(pk_parsed), Ok(sk_parsed)) = (pk.parse::<Pk>(), sk.parse::<Sk>()) else {
            continue;
        };
        let field = match (&pk_parsed, &sk_parsed) {
            (Pk::User(_), Sk::Profile) => Field::ProfileImage,
            (Pk::Team(_), Sk::Meta) => Field::TeamLogo,
            (Pk::Match(_), Sk::Meta) => Field::MatchHeaders,
            _ => continue,
        };
        found.push(Found {
            pk: pk.to_string(),
            sk: sk.to_string(),
            field,
            item,
        });
    }
    Ok((found, out.last_evaluated_key))
}

/// Steps 1–2 for one image: variants rendered and the original copied to
/// `originals/`. Idempotent.
async fn convert_image(ctx: &Ctx, img: &Legacy) -> Result<(), String> {
    let full_key = image_variants::variant_key(&img.key(), image_variants::FULL_SIZE);
    let original_key = img.original_key();

    let variants_exist = object_exists(ctx, &full_key).await?;
    let original_moved = object_exists(ctx, &original_key).await?;
    if variants_exist && original_moved {
        return Ok(());
    }

    // Read from wherever the original is now: the legacy key on a first run,
    // `originals/` if an earlier run (or another record) already moved it.
    let source_key = if original_moved {
        original_key.clone()
    } else {
        img.key()
    };
    let bytes = get_object(ctx, &source_key).await?;

    if !variants_exist {
        let rendered = tokio::task::spawn_blocking(move || image_variants::render_variants(&bytes))
            .await
            .map_err(|e| format!("render panicked: {e}"))?
            .map_err(|e| format!("render {source_key}: {e}"))?;
        // Largest last: its existence is what marks the image done above, so
        // an interrupted run never leaves it present with smaller ones missing.
        for v in rendered {
            let key = image_variants::variant_key(&img.key(), v.size);
            ctx.s3
                .put_object()
                .bucket(&ctx.bucket)
                .key(&key)
                .content_type(image_variants::VARIANT_CONTENT_TYPE)
                .body(v.bytes.into())
                .send()
                .await
                .map_err(|e| format!("put {key}: {e:?}"))?;
        }
    }

    if !original_moved {
        ctx.s3
            .copy_object()
            .bucket(&ctx.bucket)
            .copy_source(format!("{}/{}", ctx.bucket, img.key()))
            .key(&original_key)
            .send()
            .await
            .map_err(|e| format!("copy to {original_key}: {e:?}"))?;
    }
    Ok(())
}

async fn object_exists(ctx: &Ctx, key: &str) -> Result<bool, String> {
    match ctx
        .s3
        .head_object()
        .bucket(&ctx.bucket)
        .key(key)
        .send()
        .await
    {
        Ok(_) => Ok(true),
        Err(e) if e.as_service_error().is_some_and(|se| se.is_not_found()) => Ok(false),
        Err(e) => Err(format!("head {key}: {e:?}")),
    }
}

async fn get_object(ctx: &Ctx, key: &str) -> Result<Vec<u8>, String> {
    let out = ctx
        .s3
        .get_object()
        .bucket(&ctx.bucket)
        .key(key)
        .send()
        .await
        .map_err(|e| format!("get {key}: {e:?}"))?;
    let body = out
        .body
        .collect()
        .await
        .map_err(|e| format!("read {key}: {e}"))?;
    Ok(body.into_bytes().to_vec())
}

/// Step 3: swap the record's legacy URLs for variant URLs, conditional on the
/// field still being exactly what was scanned. `Ok(false)` if it changed
/// since (the user edited it, or a concurrent run got there first).
async fn rewrite_record(ctx: &Ctx, found: &Found) -> Result<bool, String> {
    let req = ctx
        .dynamo
        .update_item()
        .table_name(&ctx.table)
        .key("PK", s(&found.pk))
        .key("SK", s(&found.sk));
    let req = match found.field {
        Field::ProfileImage | Field::TeamLogo => {
            let attr = if found.field == Field::ProfileImage {
                "profile_image_url"
            } else {
                "logo_url"
            };
            let old = str_attr(&found.item, attr).unwrap_or_default();
            let Some(img) = legacy_of(old, &ctx.cdn) else {
                return Ok(false);
            };
            req.update_expression("SET #f = :new")
                .condition_expression("#f = :old")
                .expression_attribute_names("#f", attr)
                .expression_attribute_values(":old", s(old))
                .expression_attribute_values(":new", s(img.new_url(&ctx.cdn)))
        }
        Field::MatchHeaders => {
            let Some(old) = found.item.get("header_photos").cloned() else {
                return Ok(false);
            };
            let AttributeValue::L(photos) = &old else {
                return Ok(false);
            };
            // Same list, each legacy `url` swapped; every other attribute of
            // each photo (its `asset_id`) kept as stored.
            let new: Vec<AttributeValue> = photos
                .iter()
                .map(|p| match p {
                    AttributeValue::M(m) => {
                        let mut m = m.clone();
                        if let Some(img) = str_attr(&m, "url").and_then(|u| legacy_of(u, &ctx.cdn))
                        {
                            m.insert("url".into(), s(img.new_url(&ctx.cdn)));
                        }
                        AttributeValue::M(m)
                    }
                    other => other.clone(),
                })
                .collect();
            req.update_expression("SET #f = :new")
                .condition_expression("#f = :old")
                .expression_attribute_names("#f", "header_photos")
                .expression_attribute_values(":old", old)
                .expression_attribute_values(":new", AttributeValue::L(new))
        }
    };
    match req.send().await {
        Ok(_) => Ok(true),
        Err(e)
            if e.as_service_error()
                .is_some_and(|se| se.is_conditional_check_failed_exception()) =>
        {
            Ok(false)
        }
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Step 3, for the asset record itself, so `GET /assets/{id}` agrees. Only
/// while it still holds the legacy URL; a missing asset is fine.
async fn rewrite_asset(ctx: &Ctx, img: &Legacy) -> Result<(), String> {
    let old = format!("{}/{}", ctx.cdn, img.key());
    let res = ctx
        .dynamo
        .update_item()
        .table_name(&ctx.table)
        .key("PK", s(Pk::Asset(img.id.clone()).to_string()))
        .key("SK", s(Sk::Meta.to_string()))
        .update_expression("SET #url = :new")
        .condition_expression("#url = :old")
        .expression_attribute_names("#url", "url")
        .expression_attribute_values(":old", s(old))
        .expression_attribute_values(":new", s(img.new_url(&ctx.cdn)))
        .send()
        .await;
    match res {
        Ok(_) => Ok(()),
        Err(e)
            if e.as_service_error()
                .is_some_and(|se| se.is_conditional_check_failed_exception()) =>
        {
            Ok(())
        }
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Step 4. Only after the record no longer points at the old key.
async fn delete_legacy(ctx: &Ctx, img: &Legacy) -> Result<(), String> {
    ctx.s3
        .delete_object()
        .bucket(&ctx.bucket)
        .key(img.key())
        .send()
        .await
        .map_err(|e| format!("delete {}: {e:?}", img.key()))?;
    Ok(())
}

/// The outcome of one record.
enum Outcome {
    Converted(usize),
    /// Changed since the scan; left alone.
    Skipped,
}

async fn process(ctx: &Ctx, found: &Found) -> Result<Outcome, String> {
    let images = legacy_images(found, &ctx.cdn);
    for img in &images {
        retry(|| convert_image(ctx, img)).await?;
    }
    if !retry(|| rewrite_record(ctx, found)).await? {
        return Ok(Outcome::Skipped);
    }
    for img in &images {
        retry(|| rewrite_asset(ctx, img)).await?;
        if !ctx.keep_legacy {
            retry(|| delete_legacy(ctx, img)).await?;
        }
    }
    Ok(Outcome::Converted(images.len()))
}

/// Retry transient failures (throttling) with backoff: 0.5s, 1s, 2s, 4s.
async fn retry<T, F, Fut>(mut f: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let mut delay = Duration::from_millis(500);
    let mut last = String::new();
    for attempt in 0..5 {
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) => {
                last = e;
                if attempt < 4 {
                    tokio::time::sleep(delay).await;
                    delay *= 2;
                }
            }
        }
    }
    Err(last)
}

fn encode_cursor(key: &Item) -> String {
    let v: serde_json::Value = serde_dynamo::from_item(key.clone()).expect("cursor encodes");
    v.to_string()
}

fn decode_cursor(c: &str) -> Result<Item, String> {
    let v: serde_json::Value = serde_json::from_str(c).map_err(|e| format!("bad --resume: {e}"))?;
    serde_dynamo::to_item(v).map_err(|e| format!("bad --resume: {e}"))
}

fn required_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        eprintln!("{name} is not set");
        std::process::exit(2);
    })
}

#[tokio::main]
async fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let table = required_env("AGON_TABLE_NAME");
    let bucket = required_env("AGON_ASSETS_BUCKET");
    let cdn = required_env("AGON_ASSETS_CDN_URL")
        .trim_end_matches('/')
        .to_string();
    let endpoint = std::env::var("AWS_ENDPOINT_URL_DYNAMODB")
        .or_else(|_| std::env::var("AWS_ENDPOINT_URL"))
        .ok();
    println!(
        "table: {table}\nbucket: {bucket}\ncdn: {cdn}\nendpoint: {}\nmode: {}{}",
        endpoint.as_deref().unwrap_or("AWS (no endpoint override)"),
        if args.dry_run {
            "dry run (no writes)"
        } else {
            "write"
        },
        if args.keep_legacy {
            ", keeping legacy originals"
        } else {
            ""
        },
    );
    if endpoint.is_none() && !args.dry_run && !args.yes {
        eprintln!("This is a real AWS table. Re-run with --yes to write (or --dry-run first).");
        std::process::exit(2);
    }

    let config = aws_config::load_from_env().await;
    let s3 = S3::from_conf(
        aws_sdk_s3::config::Builder::from(&config)
            .force_path_style(std::env::var("AGON_ASSETS_S3_FORCE_PATH_STYLE").is_ok())
            .build(),
    );
    let ctx = Ctx {
        dynamo: Dynamo::new(&config),
        s3,
        table,
        bucket,
        cdn,
        keep_legacy: args.keep_legacy,
    };
    let mut start = match args.resume.as_deref().map(decode_cursor).transpose() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };

    let (mut records, mut images, mut skipped, mut failed, mut pages) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    loop {
        let (found, next) = match retry(|| scan_page(&ctx, start.clone(), args.page_size)).await {
            Ok(p) => p,
            Err(e) => {
                eprintln!("scan failed: {e}");
                if let Some(k) = &start {
                    eprintln!("resume with: --resume '{}'", encode_cursor(k));
                }
                std::process::exit(1);
            }
        };
        // Only records that still reference a legacy original.
        let todo: Vec<Found> = found
            .into_iter()
            .filter(|f| !legacy_images(f, &ctx.cdn).is_empty())
            .collect();

        if args.dry_run {
            for f in &todo {
                let n = legacy_images(f, &ctx.cdn).len();
                println!("would convert {} {} ({n} image(s))", f.pk, f.sk);
                records += 1;
                images += n as u64;
            }
        } else {
            for chunk in todo.chunks(args.concurrency) {
                let mut set = tokio::task::JoinSet::new();
                for f in chunk {
                    let ctx = ctx.clone();
                    let f = Found {
                        pk: f.pk.clone(),
                        sk: f.sk.clone(),
                        field: f.field,
                        item: f.item.clone(),
                    };
                    set.spawn(async move {
                        let res = process(&ctx, &f).await;
                        (f, res)
                    });
                }
                while let Some(joined) = set.join_next().await {
                    match joined {
                        Ok((_, Ok(Outcome::Converted(n)))) => {
                            records += 1;
                            images += n as u64;
                        }
                        Ok((f, Ok(Outcome::Skipped))) => {
                            skipped += 1;
                            println!("skipped {} {}: changed since the scan", f.pk, f.sk);
                        }
                        Ok((f, Err(e))) => {
                            failed += 1;
                            eprintln!("failed {} {}: {e}", f.pk, f.sk);
                        }
                        Err(e) => {
                            failed += 1;
                            eprintln!("task failed: {e}");
                        }
                    }
                }
            }
        }

        pages += 1;
        start = next;
        match &start {
            Some(k) => println!(
                "page {pages}: records {records}, images {images}, skipped {skipped}, failed {failed}; resume: --resume '{}'",
                encode_cursor(k)
            ),
            None => break,
        }
    }
    let verb = if args.dry_run {
        "would convert"
    } else {
        "converted"
    };
    println!(
        "done: {verb} {records} record(s), {images} image(s); skipped {skipped}, failed {failed}"
    );
    std::process::exit(if failed == 0 { 0 } else { 1 });
}

#[cfg(test)]
mod tests {
    use super::*;

    const CDN: &str = "https://d1.cloudfront.net";

    #[test]
    fn recognises_legacy_urls() {
        assert_eq!(
            legacy_of("https://d1.cloudfront.net/profile_image/abc", CDN),
            Some(Legacy {
                purpose: "profile_image".into(),
                id: "abc".into()
            })
        );
        assert_eq!(
            legacy_of("https://d1.cloudfront.net/match_header/x_-Y", CDN)
                .unwrap()
                .new_url(CDN),
            "https://d1.cloudfront.net/match_header/x_-Y/2048.webp"
        );
    }

    #[test]
    fn ignores_converted_and_foreign_urls() {
        assert_eq!(
            legacy_of("https://d1.cloudfront.net/profile_image/abc/2048.webp", CDN),
            None
        );
        assert_eq!(
            legacy_of("https://elsewhere.example/profile_image/abc", CDN),
            None
        );
        assert_eq!(legacy_of("https://d1.cloudfront.net/other/abc", CDN), None);
        assert_eq!(
            legacy_of("https://d1.cloudfront.net/profile_image/", CDN),
            None
        );
        assert_eq!(
            legacy_of("https://d1.cloudfront.net/match_header/abc?Expires=1", CDN),
            None
        );
    }

    #[test]
    fn finds_legacy_header_photos_only() {
        let photo = |url: &str| {
            AttributeValue::M(HashMap::from([
                ("asset_id".to_string(), s("a")),
                ("url".to_string(), s(url)),
            ]))
        };
        let found = Found {
            pk: "MATCH#m".into(),
            sk: "#META".into(),
            field: Field::MatchHeaders,
            item: HashMap::from([(
                "header_photos".to_string(),
                AttributeValue::L(vec![
                    photo("https://d1.cloudfront.net/match_header/old"),
                    photo("https://d1.cloudfront.net/match_header/new/2048.webp"),
                ]),
            )]),
        };
        let images = legacy_images(&found, CDN);
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].id, "old");
    }
}
