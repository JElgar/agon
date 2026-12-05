#!/usr/bin/env python3
"""Copy real (non-test) data from the staging DynamoDB table into prod.

Idempotent: every run re-selects from staging and upserts into prod, so it can
be repeated until the switch-over. Dry-run by default; pass --apply to write.
See docs/staging-to-prod-copy.md for the full procedure (series, OpenSearch).

    pip install -r scripts/requirements.txt
    python scripts/copy_staging_to_prod.py            # dry run: report only
    python scripts/copy_staging_to_prod.py --apply    # write to prod

What counts as test data
------------------------
A user is a test user when their email is one of the e2e accounts
(E2E_TEST_EMAIL / E2E_SECONDARY_EMAIL, or --test-email), ends with a test
domain (default @example.com, which is what agon_tests signs up as), or their
id is passed with --exclude-user. Everything *created* by a test user is
dropped: their profile and partition, matches, series, tournaments, teams they
own, invitations, join links, assets, and feed/notification rows that point at
any dropped entity. A real user's match that a test user merely joined is
kept (references to the test user are counted and reported).

Never copied: DEVICE# rows (FCM tokens belong to staging's Firebase project;
clients re-register against prod) and DEVPAIR# one-time pairing codes.

Assets: the S3 objects behind every kept image (profile photos, team logos,
match headers) are copied from the source bucket to the target bucket: the
served `{purpose}/{id}/{size}.webp` variants and the private
`originals/{purpose}/{id}`. Stored CDN URLs are rewritten from staging's
CloudFront domain to prod's (--source-cdn-url / --target-cdn-url). Objects
are copied after the table writes, variants before originals, and skipped when
the target already has the same size, so re-runs only move what changed.

Series state (SERIES#...) is written only if prod doesn't have it yet. Once
prod has the series, prod's own Temporal workflow drives it, and overwriting
`occurrences_generated`/`status` from staging would fight that workflow. Pass
--overwrite-series to force it.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
import time
from collections import Counter
from dataclasses import dataclass, field
from typing import Any, Iterable

Item = dict[str, Any]  # low-level DynamoDB attribute map: {"PK": {"S": "..."}, ...}

DEFAULT_SOURCE_TABLE = "agon-staging"
DEFAULT_TARGET_TABLE = "agon-prod"
DEFAULT_SOURCE_BUCKET = "agon-assets-staging"
DEFAULT_TARGET_BUCKET = "agon-assets-prod"
DEFAULT_REGION = "eu-west-1"
DEFAULT_TEST_DOMAINS = ("@example.com",)

# Write order: identities first, then the things that reference them. The prod
# stream/worker reacts to each write, so parents landing before children keeps
# the reconcilers' first pass closer to the final answer (they converge anyway).
PK_ORDER = ["EMAIL", "AUTH", "USER", "TEAM", "SERIES", "TOURNAMENT", "MATCH",
            "INVITATION", "JOINLINK", "ASSET", "UFEED"]


# --------------------------------------------------------------------------
# Item helpers
# --------------------------------------------------------------------------

def attr(item: Item, name: str) -> str | None:
    v = item.get(name)
    return v.get("S") if v else None


def pk_kind(pk: str) -> str:
    return pk.split("#", 1)[0]


def pk_value(pk: str) -> str:
    return pk.split("#", 1)[1] if "#" in pk else ""


def key_of(item: Item) -> tuple[str, str]:
    return item["PK"]["S"], item["SK"]["S"]


def strings(value: Any) -> Iterable[str]:
    """Every string leaf in a low-level attribute value (recursively)."""
    if isinstance(value, dict):
        if "S" in value:
            yield value["S"]
        for k in ("M", "L"):
            if k in value:
                inner = value[k]
                for v in (inner.values() if isinstance(inner, dict) else inner):
                    yield from strings(v)
        if "SS" in value:
            yield from value["SS"]


def item_strings(item: Item) -> Iterable[str]:
    for k, v in item.items():
        if k in ("PK", "SK") or k.startswith("GSI"):
            continue
        yield from strings(v)


# --------------------------------------------------------------------------
# Selection
# --------------------------------------------------------------------------

@dataclass
class Config:
    test_emails: set[str] = field(default_factory=set)
    test_domains: tuple[str, ...] = DEFAULT_TEST_DOMAINS
    exclude_users: set[str] = field(default_factory=set)
    # Pre-existing item that must never be copied because it is expired TTL.
    now_epoch: int = field(default_factory=lambda: int(time.time()))


@dataclass
class Selection:
    keep: list[Item]
    test_users: dict[str, str]          # id -> email
    real_users: dict[str, str]
    skipped: Counter                    # reason -> count
    excluded_ids: set[str]              # every dropped match/team/series/... id
    dangling: Counter                   # kept item kind -> refs to test users


def is_test_email(email: str, cfg: Config) -> bool:
    e = email.strip().lower()
    return e in cfg.test_emails or any(e.endswith(d) for d in cfg.test_domains)


def select(items: list[Item], cfg: Config) -> Selection:
    skipped: Counter = Counter()

    # ---- pass 1: who are the test users? -------------------------------
    test_users: dict[str, str] = {}
    real_users: dict[str, str] = {}
    for it in items:
        pk, sk = key_of(it)
        if pk_kind(pk) == "USER" and sk == "#PROFILE":
            uid, email = pk_value(pk), attr(it, "email") or ""
            if uid in cfg.exclude_users or is_test_email(email, cfg):
                test_users[uid] = email
            else:
                real_users[uid] = email
    test_ids = set(test_users)

    # ---- pass 2: entities created by test users ------------------------
    excluded: set[str] = set()  # ids of matches/series/tournaments/teams/...

    def created_by_test(it: Item, field_: str) -> bool:
        return attr(it, field_) in test_ids

    for it in items:  # series + tournaments first: matches/teams hang off them
        pk, sk = key_of(it)
        if sk == "#META" and pk_kind(pk) in ("SERIES", "TOURNAMENT") \
                and created_by_test(it, "created_by_user_id"):
            excluded.add(pk_value(pk))
    team_owner_test: set[str] = set()
    for it in items:
        pk, sk = key_of(it)
        if pk_kind(pk) == "TEAM" and sk.startswith("MEMBER#") \
                and attr(it, "role") == "owner" and attr(it, "user_id") in test_ids:
            team_owner_test.add(pk_value(pk))
    for it in items:
        pk, sk = key_of(it)
        kind, ident = pk_kind(pk), pk_value(pk)
        if sk != "#META":
            continue
        if kind == "MATCH" and (created_by_test(it, "created_by_user_id")
                                or attr(it, "series_id") in excluded
                                or attr(it, "tournament_id") in excluded):
            excluded.add(ident)
        elif kind == "TEAM" and (ident in team_owner_test
                                 or attr(it, "tournament_id") in excluded):
            excluded.add(ident)
        elif kind == "INVITATION" and created_by_test(it, "invited_by_user_id"):
            excluded.add(ident)
        elif kind == "JOINLINK" and created_by_test(it, "created_by_user_id"):
            excluded.add(ident)
        elif kind == "ASSET" and created_by_test(it, "owner_user_id"):
            excluded.add(ident)
    dropped_refs = excluded | test_ids

    # ---- pass 3: filter -------------------------------------------------
    keep: list[Item] = []
    dangling: Counter = Counter()
    for it in items:
        pk, sk = key_of(it)
        kind, ident = pk_kind(pk), pk_value(pk)

        ttl = it.get("ttl", {}).get("N")
        if ttl is not None and int(ttl) < cfg.now_epoch:
            skipped["expired (ttl)"] += 1
            continue
        if kind == "USER" and ident in test_ids:
            skipped["test user's partition"] += 1
            continue
        if kind == "UFEED" and ident in test_ids:
            skipped["test user's feed"] += 1
            continue
        if kind in ("EMAIL", "AUTH") and attr(it, "user_id") in test_ids:
            skipped["test user's email/auth guard"] += 1
            continue
        if kind in ("MATCH", "TEAM", "SERIES", "TOURNAMENT", "INVITATION",
                    "JOINLINK", "ASSET") and ident in excluded:
            skipped[f"test {kind.lower()} partition"] += 1
            continue
        if kind == "DEVPAIR":
            skipped["device pairing code"] += 1
            continue
        if kind == "USER" and sk.startswith("DEVICE#"):
            skipped["FCM device token"] += 1
            continue
        if (kind == "UFEED" or (kind == "USER" and sk.startswith("NOTIF#"))) \
                and any(s in dropped_refs for s in item_strings(it)):
            skipped["feed/notification pointing at test data"] += 1
            continue

        if any(s in test_ids for s in item_strings(it)):
            dangling[kind] += 1
        keep.append(it)

    return Selection(keep, test_users, real_users, skipped, excluded, dangling)


def write_order(item: Item) -> tuple[int, str, str]:
    pk, sk = key_of(item)
    kind = pk_kind(pk)
    rank = PK_ORDER.index(kind) if kind in PK_ORDER else len(PK_ORDER)
    # Within a partition, the #META / #PROFILE item first.
    return rank, pk, ("" if sk.startswith("#") else sk)


# --------------------------------------------------------------------------
# DynamoDB I/O
# --------------------------------------------------------------------------

def scan_all(client: Any, table: str) -> list[Item]:
    items: list[Item] = []
    kwargs: dict[str, Any] = {"TableName": table, "ConsistentRead": True}
    while True:
        page = client.scan(**kwargs)
        items.extend(page.get("Items", []))
        if "LastEvaluatedKey" not in page:
            return items
        kwargs["ExclusiveStartKey"] = page["LastEvaluatedKey"]


def batch_write(client: Any, table: str, requests: list[dict]) -> None:
    for i in range(0, len(requests), 25):
        pending = {table: requests[i:i + 25]}
        delay = 0.2
        for _ in range(8):
            resp = client.batch_write_item(RequestItems=pending)
            pending = resp.get("UnprocessedItems") or {}
            if not pending:
                break
            time.sleep(delay)
            delay = min(delay * 2, 5)
        else:
            raise RuntimeError(f"batch write kept returning unprocessed items: {pending}")


def put_if_absent(client: Any, table: str, item: Item) -> bool:
    try:
        client.put_item(TableName=table, Item=item,
                        ConditionExpression="attribute_not_exists(PK)")
        return True
    except client.exceptions.ConditionalCheckFailedException:
        return False


def is_series_item(item: Item) -> bool:
    return pk_kind(item["PK"]["S"]) == "SERIES"


def prune_candidates(sel: Selection, target_items: list[Item]) -> list[Item]:
    """Prod items in a partition we copy that staging no longer has.

    Per partition only: whole partitions that exist in prod but not staging
    (new prod signups, prod-generated series matches) are never touched, nor
    are prod's own FCM tokens or series state.
    """
    keep_keys = {key_of(i) for i in sel.keep}
    partitions = {k[0] for k in keep_keys}
    out = []
    for it in target_items:
        pk, sk = key_of(it)
        if pk in partitions and (pk, sk) not in keep_keys \
                and pk_kind(pk) != "SERIES" and not sk.startswith("DEVICE#"):
            out.append(it)
    return out



# --------------------------------------------------------------------------
# Assets: CDN URL rewrite + S3 copy
# --------------------------------------------------------------------------

ORIGINALS_PREFIX = "originals"
VARIANT_KEY = re.compile(r"^([^/]+)/([^/]+)/[^/]+$")


def rewrite_urls(value: Any, old_base: str, new_base: str) -> tuple[Any, int]:
    """Replace the leading `old_base` of every string under `value`. Returns
    the new value and how many strings changed. Only a base followed by `/`
    matches, so `https://cdn` never rewrites `https://cdn.other.com/x`."""
    if isinstance(value, dict):
        if "S" in value and isinstance(value["S"], str):
            s = value["S"]
            if s.startswith(old_base + "/"):
                return {"S": new_base + s[len(old_base):]}, 1
            return value, 0
        out, n = {}, 0
        for k, v in value.items():
            out[k], c = rewrite_urls(v, old_base, new_base)
            n += c
        return out, n
    if isinstance(value, list):
        pairs = [rewrite_urls(v, old_base, new_base) for v in value]
        return [p[0] for p in pairs], sum(p[1] for p in pairs)
    return value, 0


def rewrite_items(items: list[Item], old_base: str, new_base: str) -> tuple[list[Item], int]:
    out, total = [], 0
    for it in items:
        new, n = rewrite_urls(it, old_base, new_base)
        # PK/SK are never URLs, but keep the key attributes untouched anyway.
        new["PK"], new["SK"] = it["PK"], it["SK"]
        out.append(new)
        total += n
    return out, total


def asset_roots(items: list[Item], source_cdn: str) -> set[str]:
    """Object-key roots to copy: a prefix ending in `/` copies everything
    under it (an asset's variants), otherwise one exact key."""
    roots: set[str] = set()

    def add_key(key: str) -> None:
        key = key.split("?", 1)[0]
        parts = key.split("/")
        if parts[0] == ORIGINALS_PREFIX and len(parts) == 3:
            roots.add(key)
            roots.add(f"{parts[1]}/{parts[2]}/")
        elif VARIANT_KEY.match(key):
            purpose, ident, _ = parts
            roots.add(f"{purpose}/{ident}/")
            roots.add(f"{ORIGINALS_PREFIX}/{purpose}/{ident}")
        else:
            roots.add(key)  # older layout: the object is served as stored

    for it in items:
        pk, sk = key_of(it)
        if pk_kind(pk) == "ASSET" and sk == "#META" and attr(it, "status") == "uploaded":
            storage_key = attr(it, "storage_key")
            if storage_key:
                add_key(storage_key)
        for s in item_strings(it):
            if s.startswith(source_cdn + "/"):
                add_key(s[len(source_cdn) + 1:])
    return roots


def list_keys(s3: Any, bucket: str, prefix: str) -> dict[str, int]:
    out: dict[str, int] = {}
    for page in s3.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=prefix):
        for o in page.get("Contents", []):
            out[o["Key"]] = o["Size"]
    return out


def expand_roots(s3: Any, bucket: str, roots: set[str]) -> dict[str, int]:
    """Resolve roots to {key: size} of objects that exist in the source."""
    found: dict[str, int] = {}
    for root in sorted(roots):
        if root.endswith("/"):
            found.update(list_keys(s3, bucket, root))
        else:
            found.update({k: v for k, v in list_keys(s3, bucket, root).items() if k == root})
    return found


def copy_order(key: str) -> tuple[int, str]:
    # Variants before the private original: once an original is in the
    # target, nothing else is left to do for that asset.
    return (1 if key.startswith(ORIGINALS_PREFIX + "/") else 0), key


def copy_objects(src: Any, dst: Any, source_bucket: str, target_bucket: str,
                 objects: dict[str, int], same_account: bool) -> tuple[int, int]:
    copied = skipped = 0
    for key in sorted(objects, key=copy_order):
        try:
            head = dst.head_object(Bucket=target_bucket, Key=key)
            if head["ContentLength"] == objects[key]:
                skipped += 1
                continue
        except Exception as e:  # noqa: BLE001 - botocore ClientError, 404 only
            if getattr(e, "response", {}).get("Error", {}).get("Code") not in ("404", "NoSuchKey", "NotFound"):
                raise
        if same_account:
            dst.copy_object(Bucket=target_bucket, Key=key,
                            CopySource={"Bucket": source_bucket, "Key": key},
                            MetadataDirective="COPY")
        else:
            obj = src.get_object(Bucket=source_bucket, Key=key)
            extra = {k: obj[k] for k in ("ContentType", "CacheControl", "ContentDisposition",
                                         "ContentEncoding") if k in obj}
            dst.put_object(Bucket=target_bucket, Key=key, Body=obj["Body"].read(),
                           Metadata=obj.get("Metadata", {}), **extra)
        copied += 1
    return copied, skipped


# --------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------

def make_client(profile: str | None, region: str, endpoint: str | None, service: str = "dynamodb") -> Any:
    import boto3
    session = boto3.Session(profile_name=profile, region_name=region)
    return session.client(service, endpoint_url=endpoint)


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--source-table", default=DEFAULT_SOURCE_TABLE)
    p.add_argument("--target-table", default=DEFAULT_TARGET_TABLE)
    p.add_argument("--source-profile", help="AWS profile for the staging table")
    p.add_argument("--target-profile", help="AWS profile for the prod table")
    p.add_argument("--region", default=os.environ.get("AWS_REGION", DEFAULT_REGION))
    p.add_argument("--endpoint-url", help="DynamoDB endpoint (DynamoDB Local), both sides")
    p.add_argument("--source-bucket", default=DEFAULT_SOURCE_BUCKET)
    p.add_argument("--target-bucket", default=DEFAULT_TARGET_BUCKET)
    p.add_argument("--source-cdn-url", help="staging CloudFront base, e.g. https://dxxxx.cloudfront.net "
                   "(`pulumi stack output assetsCdnBaseUrl --stack staging`)")
    p.add_argument("--target-cdn-url", help="prod CloudFront base "
                   "(`pulumi stack output assetsCdnBaseUrl --stack prod`)")
    p.add_argument("--s3-endpoint-url", help="S3 endpoint (MinIO / tests), both sides")
    p.add_argument("--skip-assets", action="store_true",
                   help="copy table data only: no S3 copy and no URL rewrite")
    p.add_argument("--test-email", action="append", default=[], metavar="EMAIL",
                   help="extra test account email (repeatable); E2E_TEST_EMAIL and "
                        "E2E_SECONDARY_EMAIL are read from the environment too")
    p.add_argument("--test-domain", action="append", default=None, metavar="@DOMAIN",
                   help=f"email domain that marks a test user (repeatable; default "
                        f"{', '.join(DEFAULT_TEST_DOMAINS)})")
    p.add_argument("--exclude-user", action="append", default=[], metavar="USER_ID",
                   help="internal user id to treat as a test user (repeatable)")
    p.add_argument("--overwrite-series", action="store_true",
                   help="overwrite SERIES# items already in prod (default: leave prod's)")
    p.add_argument("--prune", action="store_true",
                   help="delete prod items that staging no longer has, inside partitions "
                        "being copied (see prune_candidates)")
    p.add_argument("--apply", action="store_true", help="write to prod (default is a dry run)")
    p.add_argument("--yes", action="store_true", help="skip the confirmation prompt")
    return p.parse_args(argv)


def build_config(args: argparse.Namespace) -> Config:
    emails = {e.lower() for e in args.test_email}
    for var in ("E2E_TEST_EMAIL", "E2E_SECONDARY_EMAIL"):
        if os.environ.get(var):
            emails.add(os.environ[var].lower())
    domains = tuple(d.lower() for d in (args.test_domain or DEFAULT_TEST_DOMAINS))
    return Config(test_emails=emails, test_domains=domains,
                  exclude_users=set(args.exclude_user))


def report(sel: Selection, prune: list[Item], total: int) -> None:
    print(f"\nStaging scan: {total} items -> {len(sel.keep)} to copy, "
          f"{total - len(sel.keep)} skipped")
    print(f"Users: {len(sel.real_users)} real, {len(sel.test_users)} test (excluded)")
    for uid, email in sorted(sel.test_users.items(), key=lambda kv: kv[1]):
        print(f"  excluded user {uid}  {email}")
    for uid, email in sorted(sel.real_users.items(), key=lambda kv: kv[1]):
        print(f"  keeping  user {uid}  {email}")
    print("Skipped by reason:")
    for reason, n in sel.skipped.most_common():
        print(f"  {n:>6}  {reason}")
    kinds = Counter(pk_kind(key_of(i)[0]) for i in sel.keep)
    print("To copy by partition type: " + ", ".join(f"{k}={n}" for k, n in sorted(kinds.items())))
    if sel.dangling:
        print("Warning: kept items that still reference a test user "
              "(e.g. a test account joined a real match): "
              + ", ".join(f"{k}={n}" for k, n in sorted(sel.dangling.items())))
    if prune:
        print(f"Prune: {len(prune)} prod items no longer in staging")


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.source_table == args.target_table and args.source_profile == args.target_profile:
        print("source and target are the same table; refusing", file=sys.stderr)
        return 2

    src = make_client(args.source_profile, args.region, args.endpoint_url)
    dst = make_client(args.target_profile, args.region, args.endpoint_url)
    cfg = build_config(args)
    if not args.skip_assets and not (args.source_cdn_url and args.target_cdn_url):
        print("--source-cdn-url and --target-cdn-url are required to copy assets "
              "(or pass --skip-assets)", file=sys.stderr)
        return 2
    if not cfg.test_emails and not args.test_domain:
        print("note: E2E_TEST_EMAIL / E2E_SECONDARY_EMAIL are not set; only "
              f"{', '.join(cfg.test_domains)} accounts are treated as test users",
              file=sys.stderr)

    print(f"Reading {args.source_table} ...")
    items = scan_all(src, args.source_table)
    sel = select(items, cfg)

    prune: list[Item] = []
    if args.prune:
        print(f"Reading {args.target_table} for --prune ...")
        prune = prune_candidates(sel, scan_all(dst, args.target_table))
    report(sel, prune, len(items))

    objects: dict[str, int] = {}
    s3_src = s3_dst = None
    same_account = args.source_profile == args.target_profile
    if not args.skip_assets:
        source_cdn = args.source_cdn_url.rstrip("/")
        target_cdn = args.target_cdn_url.rstrip("/")
        if source_cdn == target_cdn:
            print("source and target CDN URLs are the same; refusing", file=sys.stderr)
            return 2
        s3_src = make_client(args.source_profile, args.region, args.s3_endpoint_url, "s3")
        s3_dst = make_client(args.target_profile, args.region, args.s3_endpoint_url, "s3")
        objects = expand_roots(s3_src, args.source_bucket, asset_roots(sel.keep, source_cdn))
        sel.keep, rewritten = rewrite_items(sel.keep, source_cdn, target_cdn)
        print(f"Assets: {len(objects)} S3 objects ({sum(objects.values()) / 1e6:.1f} MB) in "
              f"{args.source_bucket}; {rewritten} stored URLs rewritten to {target_cdn}")

    if not args.apply:
        print("\nDry run: nothing written. Re-run with --apply to copy.")
        return 0
    if not args.yes:
        answer = input(f"\nWrite {len(sel.keep)} items into {args.target_table}"
                       f"{f', copy {len(objects)} objects to {args.target_bucket}' if objects else ''}"
                       f"{f' and delete {len(prune)}' if prune else ''}? [y/N] ")
        if answer.strip().lower() != "y":
            print("aborted")
            return 1

    ordered = sorted(sel.keep, key=write_order)
    series_kept = 0
    plain = []
    for it in ordered:
        if is_series_item(it) and not args.overwrite_series:
            if not put_if_absent(dst, args.target_table, it):
                series_kept += 1
        else:
            plain.append(it)
    batch_write(dst, args.target_table, [{"PutRequest": {"Item": it}} for it in plain])
    if prune:
        batch_write(dst, args.target_table,
                    [{"DeleteRequest": {"Key": {"PK": i["PK"], "SK": i["SK"]}}} for i in prune])
    print(f"Wrote {len(plain)} items"
          f"{f', left {series_kept} existing series items alone' if series_kept else ''}"
          f"{f', deleted {len(prune)}' if prune else ''}.")
    if objects:
        copied, skipped = copy_objects(s3_src, s3_dst, args.source_bucket, args.target_bucket,
                                       objects, same_account)
        print(f"Copied {copied} S3 objects ({skipped} already up to date).")
    print("Next: run the OpenSearch backfill on prod (docs/staging-to-prod-copy.md).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
