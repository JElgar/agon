use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct JwtData {
    pub(crate) sub: String,
    pub(crate) exp: usize,
    /// Audience. The service enforces this matches its expected audience
    /// (`authenticated`, mirroring Supabase), so tokens must carry it.
    pub(crate) aud: String,
    /// The identity provider's email claim. The service reads the user's email
    /// from here (not the request body), so tokens must carry it for signup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) email: Option<String>,
}

/// The deterministic email for a test subject. Signup reads the email from the
/// token, so the JWT and any expectations use this same derivation.
fn email_for(subject: &str) -> String {
    format!("{subject}@example.com")
}

/// Sign a token with the ES256 test private key. The service trusts the matching
/// public JWK (via `AGON_STATIC_JWKS`), so this is the asymmetric equivalent of
/// the old shared-secret signing — an isolated, test-only key. `AGON_TEST_JWT_KID`
/// must match the `kid` of that public JWK (defaults to `agon-test`).
pub(crate) fn sign_es256(claims: &JwtData) -> String {
    let private_key_pem =
        std::env::var("AGON_TEST_JWT_PRIVATE_KEY").expect("AGON_TEST_JWT_PRIVATE_KEY must be set");
    let kid = std::env::var("AGON_TEST_JWT_KID").unwrap_or_else(|_| "agon-test".to_string());

    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(kid);

    encode(
        &header,
        claims,
        &EncodingKey::from_ec_pem(private_key_pem.as_bytes())
            .expect("AGON_TEST_JWT_PRIVATE_KEY is not a valid EC PEM"),
    )
    .expect("failed to generate test jwt")
}

fn generate_jwt(user_id: &str) -> String {
    sign_es256(&JwtData {
        sub: user_id.to_string(),
        exp: 9999999999,
        aud: "authenticated".to_string(),
        email: Some(email_for(user_id)),
    })
}

/// A client configured to authenticate as the given subject (JWT `sub` + a
/// matching `email` claim).
pub(crate) fn config_for(subject: &str) -> Client {
    Client::new(
        &std::env::var("AGON_SERVICE_URL").unwrap(),
        &generate_jwt(subject),
    )
    .unwrap()
}

/// A client for a specific subject with an explicit `email` claim — used to test
/// two distinct identities presenting the same authenticated email.
pub(crate) fn config_with_email(subject: &str, email: &str) -> Client {
    let token = sign_es256(&JwtData {
        sub: subject.to_string(),
        exp: 9999999999,
        aud: "authenticated".to_string(),
        email: Some(email.to_string()),
    });
    Client::new(&std::env::var("AGON_SERVICE_URL").unwrap(), &token).unwrap()
}

/// Create a brand-new user and return (their client config, their profile). The
/// JWT subject is the created user id, and the user's email comes from the
/// token's `email` claim (not the request body).
pub(crate) async fn new_user() -> (Client, models::User) {
    let subject = Uuid::new_v4().to_string();
    let config = config_for(&subject);
    let user = config
        .api()
        .create_user(&models::CreateUserInput {
            name: "Test User".to_string(),
        })
        .result()
        .await
        .expect("create user");
    (config, user)
}
