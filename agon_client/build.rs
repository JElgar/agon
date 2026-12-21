use std::{env, fs, path::PathBuf};

#[path = "build/browser.rs"]
mod browser;
#[cfg(feature = "native-codegen")]
#[path = "build/native.rs"]
mod native;

fn main() {
    println!("cargo:rerun-if-changed=../schema.json");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let schema = fs::read("../schema.json")
        .expect("Run `make generate-api-spec` at the repository root before building agon_client");
    let api = serde_json::from_slice(&schema).unwrap();
    if env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "wasm32" {
        return browser::generate(api, &out);
    }
    #[cfg(feature = "native-codegen")]
    native::generate(api, &out);
    #[cfg(not(feature = "native-codegen"))]
    panic!("Native client builds require the default native-codegen feature");
}
