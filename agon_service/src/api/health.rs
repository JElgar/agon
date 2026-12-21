use poem::Result;
use poem_openapi::OpenApi;
use poem_openapi::payload::PlainText;

pub(super) struct HealthApi;

#[OpenApi]
impl HealthApi {
    #[oai(path = "/ping", method = "get", operation_id = "ping")]
    async fn ping(&self) -> Result<PlainText<String>> {
        Ok(PlainText("Pong".to_string()))
    }
}
