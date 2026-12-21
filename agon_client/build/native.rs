//! Generate the typed native client and the method/path switch used by UniFFI.
use progenitor::{GenerationSettings, Generator};
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

pub fn generate(mut api: Value, out: &Path) {
    // Poem attaches field docs to references via allOf. Typify would generate
    // separate (sometimes duplicate) types for these otherwise identical refs.
    for schema in api["components"]["schemas"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        let Some(fields) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
            continue;
        };
        for field in fields.values_mut() {
            if let Some([reference, note]) = field["allOf"].as_array().map(Vec::as_slice)
                && only_key(reference, "$ref")
                && only_key(note, "description")
                && field
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|k| k == "allOf" || k == "description")
            {
                *field = reference.clone();
            }
        }
    }

    let mut routes = String::from("match (method, path) {\n");
    for (path, methods) in api["paths"].as_object_mut().unwrap() {
        for (method, op) in methods.as_object_mut().unwrap() {
            let id = op["operationId"]
                .as_str()
                .expect("set operation_id on the Poem handler")
                .to_owned();
            // Progenitor 0.11 accepts one payload per success/error group.
            // Preserve the public schema. The adapter decodes the two extra
            // shapes from UnexpectedResponse with the original status/body.
            let responses = op["responses"].as_object_mut().unwrap();
            if responses.get("409").is_some_and(|r| {
                r["content"].as_object().is_some_and(|c| {
                    c.len() == 1
                        && c.values()
                            .any(|v| v["schema"]["$ref"] == "#/components/schemas/RosterConflict")
                })
            }) {
                responses.remove("409");
            }
            if id == "pair_device" {
                let pending = responses.remove("202").unwrap();
                assert!(pending.get("content").is_none());
            }
            let call = dispatch(&id, op);
            writeln!(
                routes,
                "({:?}, {path:?}) => Box::pin(async {{ {call} }}).await,",
                method.to_uppercase()
            )
            .unwrap();
        }
    }
    routes.push_str("_ => Err(Error::Request(\"unknown Agon operation\".into())), }");
    fs::write(out.join("dispatch.rs"), routes).unwrap();

    // Reuse the sport enums consumed by agon_core's scorer for nested sport/kind.
    let mut settings = GenerationSettings::default();
    settings.with_replacement("LiveEventInput", "crate::Event", std::iter::empty());
    let spec = serde_json::from_value(api).unwrap();
    let code = Generator::new(&settings).generate_tokens(&spec).unwrap();
    fs::write(out.join("api.rs"), code.to_string()).unwrap();
}

fn only_key(value: &Value, key: &str) -> bool {
    value
        .as_object()
        .is_some_and(|obj| obj.len() == 1 && obj.contains_key(key))
}

// Progenitor takes path arguments in URL order, then sorted query parameters,
// then a borrowed body. Rust infers the input types from the generated method.
fn dispatch(id: &str, op: &Value) -> String {
    let mut params = op["parameters"].as_array().cloned().unwrap_or_default();
    params.sort_by_key(|p| match p["in"].as_str().unwrap() {
        "path" => None,
        "query" => Some(p["name"].as_str().unwrap().to_owned()),
        other => panic!("unsupported parameter location {other} for {id}"),
    });
    let mut args = Vec::new();
    for p in params {
        let val = format!("&input[{}][{}]", p["in"], p["name"]);
        let schema = &p["schema"];
        args.push(
            if schema["format"] == "date-time" || schema["type"] == "array" {
                format!("arg::<Option<_>>({val})?.as_ref()")
            } else {
                format!("arg({val})?")
            },
        );
    }
    if op.get("requestBody").is_some() {
        args.push("&arg(&input[\"body\"])?".into());
    }
    if id == "pair_device" {
        return format!("client.pair_device({}).await?.into_reply()", args.join(","));
    }
    let call = format!("client.api().{id}({}).result().await?", args.join(","));
    let (status, response) = op["responses"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.starts_with('2'))
        .unwrap();
    match response["content"].as_object() {
        None => format!("{call}; Ok(Reply::empty({status}))"),
        Some(content) if content.keys().any(|t| t.starts_with("text/plain")) => {
            format!("Ok(Reply::text({status}, backend::text({call}).await?))")
        }
        _ => format!("Reply::json({status}, &{call})"),
    }
}
