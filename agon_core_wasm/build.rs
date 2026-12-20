use std::{env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=../agon_client/api.json");
    let api: serde_json::Value =
        serde_json::from_str(include_str!("../agon_client/api.json")).unwrap();
    let routes: Vec<_> = api["paths"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(p, ops)| {
            ops.as_object()
                .unwrap()
                .keys()
                .map(move |m| format!("{} {}", m.to_uppercase(), p))
        })
        .collect();
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("routes.rs"),
        format!("&{routes:?}"),
    )
    .unwrap();
}
