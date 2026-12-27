// Progenitor supplies all models. Emit only the HTTP calls needed to use
// browser Fetch. Native tests compile the same signatures against Progenitor.
use serde_json::Value;
use std::{env, fs, path::PathBuf};

fn ty(schema: &Value) -> String {
    if let Some(reference) = schema["$ref"].as_str() {
        return format!(
            "models::{}",
            reference.strip_prefix("#/components/schemas/").unwrap()
        );
    }
    match (schema["type"].as_str(), schema["format"].as_str()) {
        (Some("string"), Some("date-time")) => "chrono::DateTime<chrono::Utc>".into(),
        (Some("string"), None) => "String".into(),
        (Some("integer"), Some("uint32")) => "u32".into(),
        (Some("boolean"), None) => "bool".into(),
        (Some("array"), _) => format!("Vec<{}>", ty(&schema["items"])),
        _ => panic!("Unsupported parameter or payload: {schema}"),
    }
}

fn payload(value: &Value) -> String {
    let Some(content) = value["content"].as_object() else {
        return "()".into();
    };
    assert_eq!(content.len(), 1);
    let (mime, data) = content.iter().next().unwrap();
    match mime.split(';').next().unwrap() {
        "application/json" => ty(&data["schema"]),
        "text/plain" => "generated::ByteStream".into(),
        _ => panic!("Unsupported media type: {mime}"),
    }
}

fn operation(op: &Value, method: &str, path: &str) -> String {
    let name = op["operationId"].as_str().unwrap();
    // Progenitor takes path arguments in URL order, then query arguments
    // alphabetically, then a borrowed body. The native parity test checks these.
    let mut params: Vec<_> = op["parameters"].as_array().into_iter().flatten().collect();
    params.sort_by_key(|p| {
        let k = p["name"].as_str().unwrap();
        match p["in"].as_str() {
            Some("path") => (path.find(&format!("{{{k}}}")).unwrap(), k),
            Some("query") => (usize::MAX, k),
            _ => panic!("Unsupported parameter on {name}: {p}"),
        }
    });
    let mut args = String::new();
    let mut names = String::new();
    let mut segments = String::new();
    let mut query = String::new();
    for p in params {
        let k = p["name"].as_str().unwrap();
        let schema = &p["schema"];
        let mut t = ty(schema);
        if t == "String" {
            t = "&str".into();
        } else if schema["type"] == "array" || schema["format"] == "date-time" {
            t = format!("&{t}");
        }
        if p["required"] != true {
            t = format!("Option<{t}>");
        }
        args.push_str(&format!(", {k}: {t}"));
        names.push_str(&format!("{k},"));
        if p["in"] == "path" {
            segments.push_str(&format!("{k}=segment({k})?,"));
        } else {
            query.push_str(&format!("{k:?}: {k},"));
        }
    }
    let url = if segments.is_empty() {
        format!("String::from({path:?})")
    } else {
        format!("format!({path:?},{segments})")
    };
    let body = if op.get("requestBody").is_some() {
        assert_eq!(op["requestBody"]["required"], true);
        args.push_str(&format!(", body: &{}", payload(&op["requestBody"])));
        names.push_str("body");
        "Some(serde_json::to_string(body).map_err(|e| Error::Request(e.to_string()))?)"
    } else {
        "None"
    };
    let mut success = Vec::new();
    let mut output = None;
    let mut errors = String::new();
    for (code, response) in op["responses"].as_object().unwrap() {
        let status: u16 = code.parse().unwrap();
        let t = payload(response);
        if (200..300).contains(&status) {
            success.push(status);
            assert_eq!(output.get_or_insert(t.clone()), &t, "{name}");
        } else if t.starts_with("models::") {
            errors.push_str(&format!(
                "{status} => Err(http_error::<{t}>(status, &text)),"
            ));
        }
    }
    let output = output.unwrap();
    let decode = match output.as_str() {
        "()" => "Ok(())",
        "generated::ByteStream" => "Ok(bytes(text))",
        _ => "serde_json::from_str(&text).map_err(Error::Decode)",
    };
    format!(
        r#"
    pub async fn {name}(&self{args}) -> Result<{output},Error> {{
        #[cfg(not(target_arch="wasm32"))]
        {{ self.0.{name}({names}).result().await }}
        #[cfg(target_arch="wasm32")]
        {{
            let (status,text)=self.send(
                {method:?}, {url}, serde_json::json!({{{query}}}), {body},
            ).await?;
            match status {{
                {errors}
                code if {success:?}.contains(&code) => {decode},
                _ => Err(Error::unexpected(status,text)),
            }}
        }}
    }}
    "#
    )
}

fn main() {
    println!("cargo:rerun-if-changed=../schema.json");
    let schema =
        fs::read("../schema.json").expect("Run make generate-api-spec before building agon_client");
    let api: Value = serde_json::from_slice(&schema).unwrap();
    let mut routes = Vec::new();
    let mut calls = String::new();
    for (path, methods) in api["paths"].as_object().unwrap() {
        for (method, op) in methods.as_object().unwrap() {
            if op["operationId"].is_string() {
                let method = method.to_uppercase();
                routes.push(format!("{method} {path}"));
                calls.push_str(&operation(op, &method, path));
            }
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("routes.txt"), routes.join("\n")).unwrap();
    fs::write(
        out.join("fetch.rs"),
        format!("#[allow(clippy::too_many_arguments)] impl Transport {{ {calls} }}"),
    )
    .unwrap();
}
