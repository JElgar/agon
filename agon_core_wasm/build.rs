use std::{env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=../schema.json");
    let schema = fs::read("../schema.json").expect(
        "Run `make generate-api-spec` at the repository root before building agon_core_wasm",
    );
    let api: serde_json::Value = serde_json::from_slice(&schema).unwrap();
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
