use crate::support::assertions::eventually;
use crate::support::auth::config_for;
use agon_client::ApiCall;
use agon_client::models;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Async pipeline (eventual consistency) — exercises the real stream -> SQS ->
// worker path. These assert effects that land *after* the synchronous write.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_created_user_becomes_searchable() {
    // Give the user a unique, searchable name so the query can't match anyone
    // else in a shared staging environment.
    let subject = Uuid::new_v4().to_string();
    let config = config_for(&subject);
    let unique = format!("Zephyrine{}", subject.replace('-', ""));
    let user = config
        .api()
        .create_user(&models::CreateUserInput {
            name: unique.clone(),
        })
        .result()
        .await
        .expect("create user");

    // The worker indexes the user into OpenSearch off the DynamoDB stream —
    // eventually. Poll until the search finds them by their unique name.
    let found = eventually("created user to be searchable", || {
        let config = &config;
        let unique = &unique;
        let target = &user.profile.id;
        async move {
            let results = config.api().search_users(unique).result().await.ok()?;
            results.into_iter().find(|u| &u.id == target)
        }
    })
    .await;
    assert_eq!(found.id, user.profile.id);
}
