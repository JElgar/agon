use agon_client::{ApiCall, Client, Error, models};
use serde_json::{Value, json};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, method, path},
};

fn record() -> Value {
    json!({
        "match_id":"m1","expected_last_seq":4,
        "event":{"occurred_at":"2026-01-01T12:00:00Z","event":{
            "sport":"Netball","kind":"Goal","side_id":"a","two_points":false
        }}
    })
}
fn snapshot() -> Value {
    json!({"score":{"type":"Netball","score":{"a":1},"players":{}},"last_seq":10})
}

#[tokio::test]
async fn rebases_once_preserving_original_event() {
    let server = MockServer::start().await;
    let request = record();
    for (seq, response) in [
        (
            4,
            ResponseTemplate::new(409).set_body_json(json!({"message":"stale"})),
        ),
        (9, ResponseTemplate::new(200).set_body_json(snapshot())),
    ] {
        Mock::given(method("POST"))
            .and(path("/matches/m1/live/events"))
            .and(body_partial_json(
                json!({"expected_last_seq":seq,"events":[request["event"]]}),
            ))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/matches/m1/live/seq"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"last_seq":9})))
        .expect(1)
        .mount(&server)
        .await;
    let client = Client::anonymous(&server.uri()).unwrap();
    let reply = client
        .execute("LIVE", "record", &request.to_string())
        .await
        .unwrap();
    assert_eq!(reply.status, 200);
    let data: Value = serde_json::from_str(&reply.body.unwrap()).unwrap();
    assert_eq!(data["last_seq"], 10);
    assert_eq!(data["score"]["type"], "Netball");
}

#[tokio::test]
async fn never_replays_an_ambiguous_failure() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(502).set_body_string("gateway"))
        .expect(1)
        .mount(&server)
        .await;
    let client = Client::anonymous(&server.uri()).unwrap();
    let reply = client
        .execute("LIVE", "record", &record().to_string())
        .await
        .unwrap();
    assert_eq!(reply.status, 502);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn undo_and_amend_use_selected_event_not_counter() {
    let server = MockServer::start().await;
    for verb in ["DELETE", "PATCH"] {
        Mock::given(method(verb))
            .and(path("/matches/m1/live/events/3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(snapshot()))
            .expect(1)
            .mount(&server)
            .await;
    }
    let client = Client::anonymous(&server.uri()).unwrap();
    let event = serde_json::from_value(record()["event"]["event"].clone()).unwrap();
    assert_eq!(client.amend("m1", 3, event).await.unwrap().last_seq, 10);
    assert_eq!(client.undo("m1", 3).await.unwrap().last_seq, 10);
}

#[tokio::test]
async fn pairing_distinguishes_pending_and_paired() {
    let server = MockServer::start().await;
    let client = Client::anonymous(&server.uri()).unwrap();
    for (code, status, payload) in [
        ("A", 202, json!({"status":"pending"})),
        ("B", 200, json!({"status":"paired","access_token":"paired"})),
    ] {
        let response = ResponseTemplate::new(status).set_body_json(&payload);
        Mock::given(method("POST"))
            .and(path("/devices/pair"))
            .and(body_partial_json(json!({"code":code})))
            .respond_with(response)
            .expect(2)
            .mount(&server)
            .await;
        let input = serde_json::from_value(json!({"code":code})).unwrap();
        let output = client.api().pair_device(&input).result().await.unwrap();
        assert_eq!(serde_json::to_value(output).unwrap(), payload);
        let reply = client
            .execute(
                "POST",
                "/devices/pair",
                &json!({"body":{"code":code}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(reply.status, status);
        assert_eq!(
            serde_json::from_str::<Value>(&reply.body.unwrap()).unwrap(),
            payload
        );
    }
}

#[tokio::test]
async fn preserves_typed_roster_errors_and_unexpected_text() {
    let server = MockServer::start().await;
    let client = Client::anonymous(&server.uri()).unwrap();
    Mock::given(method("POST"))
        .and(path("/matches/full/join"))
        .respond_with(
            ResponseTemplate::new(409).set_body_json(json!({"kind":"side_full","message":"full"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let input = serde_json::from_value(json!({})).unwrap();
    assert!(matches!(
        client.api().join_match("full", &input).result().await,
        Err(Error::Service {status: 409, error}) if matches!(error.kind, models::ApiErrorKind::SideFull)
    ));
    Mock::given(method("POST"))
        .and(path("/matches/bad/join"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"kind":"validation_error","message":"invalid link"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    assert!(matches!(
        client.api().join_match("bad", &input).result().await,
        Err(Error::Service {status: 400, error}) if matches!(error.kind, models::ApiErrorKind::ValidationError)
    ));
    Mock::given(method("POST"))
        .and(path("/matches/closed/join"))
        .respond_with(ResponseTemplate::new(403).set_body_string("closed"))
        .expect(1)
        .mount(&server)
        .await;
    let response = client
        .execute(
            "POST",
            "/matches/{match_id}/join",
            r#"{"path":{"match_id":"closed"},"body":{}}"#,
        )
        .await
        .unwrap();
    assert_eq!(response.status, 403);
    assert_eq!(response.body.as_deref(), Some("closed"));
    assert_eq!(response.content_type, "text/plain");
}

#[test]
fn score_uses_the_service_discriminator() {
    let body = json!({"type":"Simple","entries":{"home":1,"away":0}});
    let score = serde_json::from_value::<models::Score>(body.clone()).unwrap();
    assert!(matches!(score, models::Score::SimpleScore(_)));
    assert_eq!(serde_json::to_value(score).unwrap(), body);
    for invalid in [
        json!({"entries":{}}),
        json!({"type":"Unknown","entries":{}}),
    ] {
        assert!(serde_json::from_value::<models::Score>(invalid).is_err());
    }
}

#[test]
fn patch_preserves_explicit_empty_lists() {
    for body in [json!({}), json!({"added_players":[]})] {
        let model: models::UpdateMatchInput = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(model).unwrap().get("added_players"),
            body.get("added_players")
        );
    }
}

#[test]
fn watch_scoring_payloads_match_the_service_contract() {
    // Connect IQ cannot load Rust. Keep the two LiveApiClient.mc wire shapes
    // as independent examples, including the optional player selections.
    let goal = json!({"sport":"Football","kind":"Goal","side_id":"a",
        "own_goal":false,"penalty":false,"scorer_player_id":"p1","assist_player_id":"p2"});
    let periods = ["kick_off", "half_time", "second_half_kick_off", "full_time"];
    for event in std::iter::once(goal).chain(periods.map(|period| {
        json!({
            "sport":"Football","kind":"Period","period":period
        })
    })) {
        let wire = json!({"expected_last_seq":5,"events":[{"occurred_at":"2026-06-01T10:30:15Z","event":event}]});
        let batch: models::AppendLiveEventsInput = serde_json::from_value(wire).unwrap();
        let encoded = serde_json::to_value(batch).unwrap();
        for (name, value) in event.as_object().unwrap() {
            assert_eq!(&encoded["events"][0]["event"][name], value);
        }
    }
}

#[tokio::test]
async fn second_conflict_is_returned_to_the_scorer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({"message":"stale"})))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/matches/m1/live/seq"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"last_seq":9})))
        .expect(1)
        .mount(&server)
        .await;
    let client = Client::anonymous(&server.uri()).unwrap();
    let reply = client
        .execute("LIVE", "record", &record().to_string())
        .await
        .unwrap();
    assert_eq!(reply.status, 409);
    assert_eq!(reply.body.as_deref(), Some(r#"{"message":"stale"}"#));
}

#[tokio::test]
async fn missing_score_is_distinct_from_expired_session() {
    let server = MockServer::start().await;
    for (id, status) in [("missing", 404), ("expired", 401)] {
        Mock::given(method("GET"))
            .and(path(format!("/matches/{id}/score")))
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({"message":id})))
            .expect(1)
            .mount(&server)
            .await;
    }
    let client = Client::new(&server.uri(), "token").unwrap();
    assert!(client.score("missing").await.unwrap().is_none());
    assert_eq!(
        client.score("expired").await.unwrap_err().status(),
        Some(401)
    );
}

#[test]
fn limits_credential_scope() {
    let root = "https://agon.example/api";
    for token in ["", " ", "a\nb"] {
        assert!(matches!(Client::new(root, token), Err(Error::InvalidToken)));
    }
    let client = Client::new(root, "token").unwrap();
    for destination in [
        "https://uploads.example/path",
        "//uploads.example",
        "/../outside",
    ] {
        assert!(client.request(reqwest::Method::GET, destination).is_err());
    }
}

#[tokio::test]
async fn binding_checks_routes_and_encodes_path_and_query_parameters() {
    let server = MockServer::start().await;
    let client = Client::new(&format!("{}/api", server.uri()), "test").unwrap();
    for (method, path, input) in [
        ("GET", "https://outside.example", "{}"),
        ("GET", "/matches/{match_id}", "{}"),
        (
            "GET",
            "/matches/{match_id}",
            r#"{"path":{"match_id":".."}}"#,
        ),
        ("POST", "/matches/{match_id}/live/seq", "{}"),
    ] {
        assert!(matches!(
            client.execute(method, path, input).await,
            Err(Error::Request(_))
        ));
    }
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(204))
        .expect(2)
        .mount(&server)
        .await;
    let reply = client
        .execute(
            "GET",
            "/matches/{match_id}",
            r#"{"path":{"match_id":"a/b?c#d"}}"#,
        )
        .await
        .unwrap();
    assert_eq!(reply.status, 204);
    assert_eq!(reply.body, None);
    client
        .execute(
            "GET",
            "/matches",
            r#"{"query":{"team_id":["a","b & c"],"cursor":null}}"#,
        )
        .await
        .unwrap();
    let calls = server.received_requests().await.unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].url.path(), "/api/matches/a%2Fb%3Fc%23d");
    assert_eq!(calls[0].headers["Authorization"], "Bearer test");
    assert_eq!(calls[1].url.query(), Some("team_id=a&team_id=b+%26+c"));
}
