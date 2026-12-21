use std::{fs, path::Path};

pub fn generate(api: serde_json::Value, out: &Path) {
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
    fs::write(out.join("routes.rs"), format!("&{routes:?}")).unwrap();
}
