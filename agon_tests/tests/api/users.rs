use crate::support::assertions::{assert_bad_request, assert_status_with_content};
use crate::support::auth::{JwtData, config_with_email, new_user, sign_es256};
use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;
use uuid::Uuid;

#[tokio::test]
async fn create_user_and_get_me() {
    let (config, user) = new_user().await;

    let me = config
        .api()
        .get_current_user()
        .result()
        .await
        .expect("get me");
    assert_eq!(me.profile.id, user.profile.id);
    assert_eq!(me.email, user.email);
}

#[tokio::test]
async fn signup_email_comes_from_the_token() {
    let subject = Uuid::new_v4().to_string();
    let claimed_email = format!("claimed-{subject}@example.com");
    let config = config_with_email(&subject, &claimed_email);

    let user = config
        .api()
        .create_user(&models::CreateUserInput {
            name: "Token Email".to_string(),
        })
        .result()
        .await
        .expect("create user");

    assert_eq!(
        user.email, claimed_email,
        "account email must be the token's email claim"
    );
}

/// A token with no `email` claim can't sign up (there's no trusted email to use).
#[tokio::test]
async fn signup_without_an_email_claim_is_rejected() {
    // Build a token deliberately missing the email claim.
    let subject = Uuid::new_v4().to_string();
    let token = sign_es256(&JwtData {
        sub: subject.clone(),
        exp: 9999999999,
        aud: "authenticated".to_string(),
        email: None,
    });
    let config = Client::new(&std::env::var("AGON_SERVICE_URL").unwrap(), &token).unwrap();

    let response = config
        .api()
        .create_user(&models::CreateUserInput {
            name: "No Email".to_string(),
        })
        .result()
        .await;
    assert_status_with_content(response, reqwest::StatusCode::BAD_REQUEST, "email");
}

#[tokio::test]
async fn get_user_profile_by_id() {
    let (_creator, subject) = new_user().await;
    // A second user views the first's public profile.
    let (viewer_config, _viewer) = new_user().await;

    let profile = viewer_config
        .api()
        .get_user(&subject.profile.id)
        .result()
        .await
        .expect("get profile");
    assert_eq!(profile.id, subject.profile.id);
    assert!(!profile.is_followed_by_me);
}

#[tokio::test]
async fn update_me_changes_name() {
    let (config, _user) = new_user().await;

    let updated = config
        .api()
        .update_current_user(&models::UpdateUserInput {
            name: Some("New Name".to_string()),
            profile_image_asset_id: None,
        })
        .result()
        .await
        .expect("patch me");

    assert_eq!(updated.profile.name, "New Name");
}

#[tokio::test]
async fn creating_a_user_with_a_duplicate_email_is_rejected() {
    let (_config, user) = new_user().await;

    // A second, DISTINCT subject whose token carries the SAME email claim. Email
    // now comes from the verified token (not the body), so a duplicate means two
    // identities presenting the same authenticated email.
    let other_subject = Uuid::new_v4().to_string();
    let other_config = config_with_email(&other_subject, &user.email);
    let response = other_config
        .api()
        .create_user(&models::CreateUserInput {
            name: "Dupe".to_string(),
        })
        .result()
        .await;
    // Email uniqueness is guarded. The API surfaces DAO conflicts as a 400
    // ValidationError (its consistent convention — there are no 409s), rather
    // than 409 Conflict.
    assert_bad_request(response);
}
