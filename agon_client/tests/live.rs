use agon_client::{Client, Error, Event};
use agon_core::{
    netball::{Netball, NetballFoulKind, NetballLiveEvent},
    sport::Sport,
};
use serde_json::{Value, json};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param, query_param_is_missing},
};

#[test]
fn every_sport_and_kind_round_trips() {
    let cases = [
        json!({"sport":"Football","kind":"Card","side_id":"a","player_id":"p1","color":"yellow","minute":58}),
        json!({"sport":"Football","kind":"Goal","side_id":"a","own_goal":false,"penalty":true}),
        json!({"sport":"Football","kind":"PenaltyShootoutKick","side_id":"a","scored":true}),
        json!({"sport":"Football","kind":"Period","period":"kick_off"}),
        json!({"sport":"Football","kind":"Substitution","side_id":"a","player_in_id":"p1","player_out_id":"p2"}),
        json!({"sport":"Cricket","kind":"Delivery","over":1,"ball":2,"bowler_player_id":"p1",
            "striker_player_id":"p2","non_striker_player_id":"p3","runs_off_bat":0,
            "extra":{"kind":"wide","runs":1}}),
        json!({"sport":"Cricket","kind":"Retire","batter_player_id":"p2","retired_out":false}),
        json!({"sport":"Cricket","kind":"InningsStart","batting_side_id":"a","bowling_side_id":"b"}),
        json!({"sport":"Cricket","kind":"InningsEnd","reason":"all_out"}),
        json!({"sport":"Netball","kind":"Foul","side_id":"a","foul_kind":"contact"}),
        json!({"sport":"Netball","kind":"Goal","side_id":"a","two_points":false}),
        json!({"sport":"Netball","kind":"Period","period":"start","score":{"a":0,"b":0}}),
        json!({"sport":"Tennis","kind":"Fault","side_id":"b"}),
        json!({"sport":"Tennis","kind":"Point","side_id":"b","point_kind":"ace"}),
    ];

    // A new service variant needs a sample too, even if no caller uses it yet.
    let spec: Value = serde_json::from_str(include_str!("../../schema.json")).unwrap();
    let schemas = &spec["components"]["schemas"];
    let mut remaining = std::collections::BTreeSet::new();
    for sport in schemas["LiveEventInput"]["discriminator"]["mapping"]
        .as_object()
        .unwrap()
        .keys()
    {
        let kinds = &schemas[format!("{sport}LiveEvent")]["discriminator"]["mapping"];
        for kind in kinds.as_object().unwrap().keys() {
            remaining.insert((sport.as_str(), kind.as_str()));
        }
    }
    for raw in &cases {
        assert!(remaining.remove(&(
            raw["sport"].as_str().unwrap(),
            raw["kind"].as_str().unwrap()
        )));
        let event: Event = serde_json::from_value(raw.clone()).unwrap();
        let encoded = serde_json::to_value(&event).unwrap();
        for (key, value) in raw.as_object().unwrap() {
            assert_eq!(&encoded[key], value, "{raw}");
        }
        assert_eq!(serde_json::from_value::<Event>(encoded).unwrap(), event);
    }
    assert!(remaining.is_empty(), "missing event samples: {remaining:?}");
}

#[test]
fn rejects_missing_or_incompatible_tags() {
    for value in [
        json!({"kind":"Fault","side_id":"a"}),
        json!({"sport":"Tennis","side_id":"a"}),
        json!({"sport":"Football","kind":"Fault","side_id":"a"}),
        json!({"sport":"Unknown","kind":"Goal","side_id":"a","two_points":false}),
    ] {
        assert!(serde_json::from_value::<Event>(value).is_err());
    }
}

fn item(seq: u32, event: Value) -> Value {
    json!({
        "seq": seq, "recorded_by_user_id": "p1",
        "occurred_at": "2026-01-01T12:00:00Z",
        "recorded_at": "2026-01-01T12:00:05Z",
        "event": event,
    })
}

#[tokio::test]
async fn fetches_pages_and_feeds_the_shared_scorer() {
    let server = MockServer::start().await;
    let request = || {
        Mock::given(method("GET"))
            .and(path("/api/matches/m1/live/events"))
            .and(header("authorization", "Bearer test-token"))
            .and(query_param("limit", "50"))
    };
    let goal = json!({"sport":"Netball","kind":"Goal","side_id":"a","two_points":true});
    let foul = json!({"sport":"Netball","kind":"Foul","side_id":"b","foul_kind":"contact"});
    request()
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [item(1, goal)], "next_cursor": "a+/="
        })))
        .expect(1)
        .mount(&server)
        .await;
    request()
        .and(query_param("cursor", "a+/="))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [item(3, foul)]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = Client::new(&format!("{}/api/", server.uri()), "test-token").unwrap();
    let log = client.live_events("m1").await.unwrap();
    assert_eq!(log.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 3]);
    let mut score = Netball::new_score();
    for entry in log {
        let Event::Netball(event) = entry.event else {
            panic!("wrong sport")
        };
        Netball::apply_event(&mut score, entry.occurred_at, &event, None);
        if let NetballLiveEvent::Foul(foul) = event {
            assert_eq!(foul.foul_kind, NetballFoulKind::Contact);
        }
    }
    assert_eq!(score.score["a"], 2);
    assert_eq!(score.fouls.unwrap().len(), 1);
}

#[tokio::test]
async fn reports_server_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(404).set_body_json(json!({"message":"match not found"})),
        )
        .mount(&server)
        .await;
    let client = Client::new(&server.uri(), "token").unwrap();
    assert!(matches!(client.live_events("missing").await,
        Err(Error::Api {status: 404, message,..}) if message == "match not found"));
}

#[tokio::test]
async fn stops_on_repeated_cursor() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [], "next_cursor":"same"
        })))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    let client = Client::new(&server.uri(), "token").unwrap();
    assert!(matches!(
        client.live_events("m1").await,
        Err(Error::RepeatedCursor)
    ));
}

#[tokio::test]
async fn undo_keeps_the_last_surviving_event_across_an_empty_page() {
    let server = MockServer::start().await;
    let goal = json!({"sport":"Netball","kind":"Goal","side_id":"a","two_points":false});
    Mock::given(method("GET"))
        .and(path("/matches/m1/live/events"))
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items":[item(3, goal)], "next_cursor":"end"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/matches/m1/live/events"))
        .and(query_param("cursor", "end"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[]})))
        .expect(1)
        .mount(&server)
        .await;

    let client = Client::anonymous(&server.uri()).unwrap();
    let reply = client
        .execute("LIVE", "undoTarget", r#"{"match_id":"m1"}"#)
        .await
        .unwrap();
    assert_eq!(reply.body.as_deref(), Some("3"));
}
