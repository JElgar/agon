// Only method and path templates cross the untyped browser and UniFFI boundary.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=../schema.json");
    let schema =
        fs::read("../schema.json").expect("Run make generate-api-spec before building agon_client");
    let api: serde_json::Value = serde_json::from_slice(&schema).unwrap();
    let mut routes = Vec::new();
    for (path, methods) in api["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            if operation["operationId"].is_string() {
                routes.push(format!("{} {path}", method.to_uppercase()));
            }
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("routes.txt"), routes.join("\n")).unwrap();
}
