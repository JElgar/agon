"""Tests for copy_staging_to_prod.py against moto's in-memory DynamoDB.

    pip install boto3 moto pytest
    pytest scripts/
"""
import os
import sys

import boto3
import pytest
from moto import mock_aws

sys.path.insert(0, os.path.dirname(__file__))
import copy_staging_to_prod as c  # noqa: E402


def S(v):
    return {"S": v}


def it(pk, sk, **attrs):
    return {"PK": S(pk), "SK": S(sk), **{k: S(v) for k, v in attrs.items()}}


def user(uid, email):
    return [it(f"USER#{uid}", "#PROFILE", email=email, id=uid),
            it(f"EMAIL#{email}", "#GUARD", user_id=uid),
            it(f"AUTH#sub-{uid}", "#GUARD", user_id=uid)]


def staging_data():
    items = []
    items += user("real1", "real@gmail.com")
    items += user("real2", "friend@gmail.com")
    items += user("bot1", "e2e-bot@mycorp.dev")      # via E2E_TEST_EMAIL
    items += user("bot2", "t-123@example.com")       # via domain
    items.append(it("USER#real1", "DEVICE#tok", token="x"))
    items.append(it("USER#real1", "NOTIF#n1", match_id="m_real"))
    items.append(it("USER#real1", "NOTIF#n2", match_id="m_bot"))
    items.append(it("USER#real1", "NOTIF#n3", actor="bot1"))
    items.append(it("MATCH#m_real", "#META", created_by_user_id="real1"))
    items.append(it("MATCH#m_real", "PLAYER#p1", user_id="real1"))
    items.append(it("MATCH#m_real", "PLAYER#p2", user_id="bot1"))   # test joined real
    items.append(it("MATCH#m_bot", "#META", created_by_user_id="bot1"))
    items.append(it("MATCH#m_bot", "PLAYER#p1", user_id="real1"))   # real joined test
    items.append(it("MATCH#m_ser", "#META", created_by_user_id="real1", series_id="s_real"))
    items.append(it("MATCH#m_tser", "#META", created_by_user_id="real1", series_id="s_bot"))
    items.append(it("SERIES#s_real", "#META", created_by_user_id="real1", status="paused"))
    items.append(it("SERIES#s_bot", "#META", created_by_user_id="bot2"))
    items.append(it("TEAM#t_real", "#META"))
    items.append(it("TEAM#t_real", "MEMBER#a", role="owner", user_id="real1"))
    items.append(it("TEAM#t_bot", "#META"))
    items.append(it("TEAM#t_bot", "MEMBER#a", role="owner", user_id="bot1"))
    items.append(it("TEAM#t_bot", "MEMBER#b", role="member", user_id="real1"))
    items.append(it("UFEED#real1", "FEED#2026#m_real", ref_id="m_real"))
    items.append(it("UFEED#real1", "FEED#2026#m_bot", ref_id="m_bot"))
    items.append(it("UFEED#bot1", "FEED#2026#m_real", ref_id="m_real"))
    items.append(it("DEVPAIR#abc", "#META", user_id="real1"))
    items.append(it("INVITATION#i1", "#META", invited_by_user_id="bot1"))
    items.append(it("ASSET#a1", "#META", owner_user_id="real1"))
    items.append({**it("ASSET#a2", "#META", owner_user_id="real1"), "ttl": {"N": "1"}})
    return items


CFG = c.Config(test_emails={"e2e-bot@mycorp.dev"})


def keys(sel):
    return {c.key_of(i) for i in sel.keep}


def test_selection():
    sel = c.select(staging_data(), CFG)
    k = keys(sel)
    assert set(sel.test_users) == {"bot1", "bot2"}
    assert set(sel.real_users) == {"real1", "real2"}
    # kept
    for key in [("USER#real1", "#PROFILE"), ("EMAIL#friend@gmail.com", "#GUARD"),
                ("AUTH#sub-real2", "#GUARD"), ("MATCH#m_real", "#META"),
                ("MATCH#m_real", "PLAYER#p2"), ("MATCH#m_ser", "#META"),
                ("SERIES#s_real", "#META"), ("TEAM#t_real", "#META"),
                ("UFEED#real1", "FEED#2026#m_real"), ("ASSET#a1", "#META"),
                ("USER#real1", "NOTIF#n1")]:
        assert key in k, key
    # dropped
    for key in [("USER#bot1", "#PROFILE"), ("EMAIL#t-123@example.com", "#GUARD"),
                ("AUTH#sub-bot1", "#GUARD"), ("USER#real1", "DEVICE#tok"),
                ("MATCH#m_bot", "#META"), ("MATCH#m_bot", "PLAYER#p1"),
                ("MATCH#m_tser", "#META"), ("SERIES#s_bot", "#META"),
                ("TEAM#t_bot", "#META"), ("TEAM#t_bot", "MEMBER#b"),
                ("UFEED#real1", "FEED#2026#m_bot"), ("UFEED#bot1", "FEED#2026#m_real"),
                ("DEVPAIR#abc", "#META"), ("INVITATION#i1", "#META"),
                ("ASSET#a2", "#META"), ("USER#real1", "NOTIF#n2"), ("USER#real1", "NOTIF#n3")]:
        assert key not in k, key
    assert sel.dangling["MATCH"] == 1  # the test player on a real match


def test_write_order_puts_identities_before_matches():
    ordered = sorted(c.select(staging_data(), CFG).keep, key=c.write_order)
    kinds = [c.pk_kind(c.key_of(i)[0]) for i in ordered]
    assert kinds.index("USER") < kinds.index("MATCH") < kinds.index("UFEED")


@pytest.fixture
def tables():
    with mock_aws():
        os.environ.update(AWS_ACCESS_KEY_ID="x", AWS_SECRET_ACCESS_KEY="x")
        client = boto3.client("dynamodb", region_name="eu-west-1")
        for name in ("agon-staging", "agon-prod"):
            client.create_table(
                TableName=name, BillingMode="PAY_PER_REQUEST",
                AttributeDefinitions=[{"AttributeName": "PK", "AttributeType": "S"},
                                      {"AttributeName": "SK", "AttributeType": "S"}],
                KeySchema=[{"AttributeName": "PK", "KeyType": "HASH"},
                           {"AttributeName": "SK", "KeyType": "RANGE"}])
        for i in staging_data():
            client.put_item(TableName="agon-staging", Item=i)
        yield client


def run(*extra):
    return c.main(["--region", "eu-west-1", *extra])


def prod(client):
    return {c.key_of(i): i for i in c.scan_all(client, "agon-prod")}


def test_dry_run_writes_nothing(tables, monkeypatch):
    monkeypatch.setenv("E2E_TEST_EMAIL", "e2e-bot@mycorp.dev")
    assert run() == 0
    assert prod(tables) == {}


def test_apply_is_idempotent_and_overwrites(tables, monkeypatch):
    monkeypatch.setenv("E2E_TEST_EMAIL", "e2e-bot@mycorp.dev")
    assert run("--apply", "--yes") == 0
    first = prod(tables)
    assert ("USER#bot1", "#PROFILE") not in first and ("MATCH#m_real", "#META") in first
    assert run("--apply", "--yes") == 0
    assert prod(tables) == first
    # A staging edit overwrites prod on the next run.
    tables.put_item(TableName="agon-staging",
                    Item=it("MATCH#m_real", "#META", created_by_user_id="real1", name="new"))
    assert run("--apply", "--yes") == 0
    assert prod(tables)[("MATCH#m_real", "#META")]["name"]["S"] == "new"


def test_series_state_is_not_overwritten_unless_asked(tables, monkeypatch):
    monkeypatch.setenv("E2E_TEST_EMAIL", "e2e-bot@mycorp.dev")
    tables.put_item(TableName="agon-prod",
                    Item=it("SERIES#s_real", "#META", created_by_user_id="real1", status="active"))
    assert run("--apply", "--yes") == 0
    assert prod(tables)[("SERIES#s_real", "#META")]["status"]["S"] == "active"
    assert run("--apply", "--yes", "--overwrite-series") == 0
    assert prod(tables)[("SERIES#s_real", "#META")]["status"]["S"] == "paused"


def test_prune_only_touches_copied_partitions(tables, monkeypatch):
    monkeypatch.setenv("E2E_TEST_EMAIL", "e2e-bot@mycorp.dev")
    assert run("--apply", "--yes") == 0
    tables.delete_item(TableName="agon-staging",
                       Key={"PK": S("MATCH#m_real"), "SK": S("PLAYER#p1")})
    for extra in (it("MATCH#m_prod_only", "#META"),          # prod-only partition
                  it("USER#real1", "DEVICE#prod-token"),     # prod's own FCM token
                  it("USER#newprod", "#PROFILE", email="n@x.com")):
        tables.put_item(TableName="agon-prod", Item=extra)
    assert run("--apply", "--yes") == 0
    assert ("MATCH#m_real", "PLAYER#p1") in prod(tables)     # no prune: stays
    assert run("--apply", "--yes", "--prune") == 0
    p = prod(tables)
    assert ("MATCH#m_real", "PLAYER#p1") not in p
    assert ("MATCH#m_prod_only", "#META") in p
    assert ("USER#real1", "DEVICE#prod-token") in p
    assert ("USER#newprod", "#PROFILE") in p


def test_refuses_same_table():
    assert c.main(["--source-table", "a", "--target-table", "a"]) == 2
