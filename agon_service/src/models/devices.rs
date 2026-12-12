use poem_openapi::Enum;

/// The client platform a registered push token belongs to.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum DevicePlatform {
    Web,
    Android,
    Ios,
}
