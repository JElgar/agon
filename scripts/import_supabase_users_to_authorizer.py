#!/usr/bin/env python3
"""Import Supabase Auth users into Authorizer's DynamoDB users table.

Each user keeps their Supabase id as the Authorizer user id, so the `sub` in
their tokens does not change and Agon's `AUTH#<sub>` mapping keeps pointing at
their account. Password hashes are copied as they are: Supabase and Authorizer
both use bcrypt, so people sign in with the password they already have.

1. Export the users from the Supabase SQL editor, as JSON (see QUERY below).
2. Run it against the environment's Authorizer tables (default is a dry run):

    pip install boto3
    ./import_supabase_users_to_authorizer.py users.json --region eu-west-2
    ./import_supabase_users_to_authorizer.py users.json --region eu-west-2 --apply

Authorizer creates its tables when it first starts, so deploy it first. Use
credentials that can write `authorizer_users`. The script is safe to re-run: a
user whose id or email is already in the table is skipped.

Google-only users have no password. They are imported with the `google`
signup method and sign in once Authorizer has a Google client configured.
"""

import argparse
import json
import sys
import time
from datetime import datetime

QUERY = """
select json_agg(row_to_json(u)) from (
  select
    au.id,
    au.email,
    au.encrypted_password,
    au.email_confirmed_at,
    au.created_at,
    au.raw_user_meta_data,
    coalesce(
      (select array_agg(distinct i.provider) from auth.identities i where i.user_id = au.id),
      '{}'
    ) as providers
  from auth.users au
  where au.deleted_at is null and au.email is not null
) u;
"""

TABLE = "authorizer_users"


def unix(ts):
    if not ts:
        return None
    return int(datetime.fromisoformat(ts.replace("Z", "+00:00")).timestamp())


def to_item(user):
    email = user["email"].strip().lower()
    password = user.get("encrypted_password") or ""
    providers = set(user.get("providers") or [])
    methods = []
    if password:
        methods.append("basic_auth")
    if "google" in providers:
        methods.append("google")
    if not methods:
        return None

    now = int(time.time())
    meta = user.get("raw_user_meta_data") or {}
    item = {
        "id": user["id"],
        "email": email,
        "signup_methods": ",".join(methods),
        "roles": "user",
        "is_active": True,
        "created_at": unix(user.get("created_at")) or now,
        "updated_at": now,
    }
    verified = unix(user.get("email_confirmed_at"))
    if verified:
        item["email_verified_at"] = verified
    if password:
        item["password"] = password
    full_name = (meta.get("full_name") or meta.get("name") or "").strip()
    if full_name:
        given, _, family = full_name.partition(" ")
        item["given_name"] = given
        if family:
            item["family_name"] = family
    return item


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("users_json", help="JSON export of Supabase auth.users (see QUERY)")
    parser.add_argument("--region", required=True)
    parser.add_argument("--table", default=TABLE)
    parser.add_argument("--endpoint-url", help="DynamoDB endpoint, e.g. DynamoDB Local")
    parser.add_argument("--apply", action="store_true", help="write the users (default: dry run)")
    args = parser.parse_args()

    import boto3
    from botocore.exceptions import ClientError

    with open(args.users_json) as f:
        raw = json.load(f)
    # The SQL editor wraps the result in a one-column row.
    if isinstance(raw, list) and len(raw) == 1 and isinstance(raw[0], dict) and "json_agg" in raw[0]:
        raw = raw[0]["json_agg"]
    users = raw or []

    table = boto3.resource("dynamodb", region_name=args.region, endpoint_url=args.endpoint_url).Table(args.table)

    counts = {"created": 0, "exists": 0, "email_taken": 0, "no_login_method": 0}
    for user in users:
        item = to_item(user)
        if item is None:
            counts["no_login_method"] += 1
            print(f"skip (no password or Google identity): {user['id']}")
            continue

        by_email = table.query(
            IndexName="email",
            KeyConditionExpression="email = :e",
            ExpressionAttributeValues={":e": item["email"]},
        )["Items"]
        if any(row["id"] != item["id"] for row in by_email):
            counts["email_taken"] += 1
            print(f"skip (email already used by another Authorizer user): {item['email']}")
            continue
        if by_email:
            counts["exists"] += 1
            continue

        if not args.apply:
            counts["created"] += 1
            continue
        try:
            table.put_item(Item=item, ConditionExpression="attribute_not_exists(id)")
            counts["created"] += 1
        except ClientError as e:
            if e.response["Error"]["Code"] != "ConditionalCheckFailedException":
                raise
            counts["exists"] += 1

    verb = "imported" if args.apply else "would import"
    print(
        f"{verb} {counts['created']}, already there {counts['exists']}, "
        f"email taken {counts['email_taken']}, no login method {counts['no_login_method']} "
        f"(of {len(users)})"
    )
    if not args.apply:
        print("dry run: pass --apply to write")
    return 1 if counts["email_taken"] else 0


if __name__ == "__main__":
    sys.exit(main())
