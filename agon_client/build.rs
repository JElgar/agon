//! Compile the local Poem schema without a running service or JVM.
use heck::ToUpperCamelCase;
use progenitor::{GenerationSettings, Generator};
use serde_json::Value;
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=../schema.json");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let schema = fs::read("../schema.json")
        .expect("Run `make generate-api-spec` at the repository root before building agon_client");
    let mut api: Value = serde_json::from_slice(&schema).unwrap();
    prepare_schema(&mut api);
    let mut settings = GenerationSettings::default();
    let mut enums = String::new();
    // Poem represents tagged payloads as allOf[tag, payload]. Use named
    // variants instead of Typify's positional Variant0, Variant1, etc.
    let schemas = api["components"]["schemas"].as_object().unwrap();
    for (name, schema) in schemas {
        let Some(mapping) = schema["discriminator"]["mapping"].as_object() else {
            continue;
        };
        if name == "LiveEventInput" {
            settings.with_replacement(name, "crate::Event", std::iter::empty());
            continue;
        }
        let tag = &schema["discriminator"]["propertyName"];
        settings.with_replacement(name, format!("crate::models::{name}"), std::iter::empty());
        writeln!(enums, "#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)] #[serde(tag={tag})] pub enum {name} {{").unwrap();
        for (label, reference) in mapping {
            let parts = api
                .pointer(reference.as_str().unwrap().strip_prefix('#').unwrap())
                .unwrap()["allOf"]
                .as_array()
                .unwrap();
            assert_eq!(parts.len(), 2);
            assert_eq!(
                parts[0]["properties"][tag.as_str().unwrap()]["enum"][0],
                label.as_str()
            );
            let payload = parts[1]["$ref"]
                .as_str()
                .unwrap()
                .strip_prefix("#/components/schemas/")
                .unwrap();
            writeln!(
                enums,
                "#[serde(rename={label:?})] {}(Box<{payload}>),",
                label.to_upper_camel_case()
            )
            .unwrap();
        }
        enums.push_str("}\n");
    }
    // Progenitor permits one payload type per success/error group. Leave the
    // extra status unconsumed for our decoder, which retains the raw response.
    for path in [
        "/invitations/respond-by-token",
        "/invitations/{invitation_id}/respond",
        "/matches/{match_id}/join",
        "/matches/{match_id}/join-requests/{user_id}/approve",
        "/matches/{match_id}/join-requests/{user_id}/decline",
        "/matches/{match_id}/waitlist/{user_id}/move-in",
    ] {
        let conflict = api["paths"][path]["post"]["responses"]
            .as_object_mut()
            .unwrap()
            .remove("409")
            .unwrap();
        assert_eq!(
            conflict["content"]
                .as_object()
                .unwrap()
                .values()
                .next()
                .unwrap()["schema"]["$ref"],
            "#/components/schemas/RosterConflict"
        );
    }
    let pending = api["paths"]["/devices/pair"]["post"]["responses"]
        .as_object_mut()
        .unwrap()
        .remove("202")
        .unwrap();
    assert!(pending.get("content").is_none());
    fs::write(out.join("dispatch.rs"), dispatch(&api)).unwrap();
    let spec = serde_json::from_value(api.clone()).unwrap();
    let code = Generator::new(&settings).generate_tokens(&spec).unwrap();
    let mut file: syn::File = syn::parse2(code).unwrap();
    let mut functions = String::new();
    let ops: std::collections::HashMap<_, _> = api["paths"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|p| p.as_object().unwrap().values())
        .map(|op| (op["operationId"].as_str().unwrap(), op))
        .collect();
    let mut count = 0;
    for item in &mut file.items {
        if let syn::Item::Mod(m) = item
            && m.ident == "types"
        {
            for ty in &mut m.content.as_mut().unwrap().1 {
                if let syn::Item::Struct(def) = ty {
                    preserve_empty_values(def, &api["components"]["schemas"]);
                }
            }
        }
        if let syn::Item::Impl(block) = item
            && block.trait_.is_none()
        {
            for method in &block.items {
                if let syn::ImplItem::Fn(f) = method
                    && f.sig.asyncness.is_some()
                {
                    let name = f.sig.ident.to_string();
                    functions.push_str(&endpoint(&f.sig, ops[name.as_str()]));
                    count += 1;
                }
            }
        }
    }
    assert_eq!(ops.len(), count);
    fs::write(out.join("endpoints.rs"), functions).unwrap();
    fs::write(out.join("api.rs"), prettyplease::unparse(&file)).unwrap();
    fs::write(out.join("unions.rs"), enums).unwrap();
}

// Keep the service export intact for TypeScript and the WASM route table.
fn prepare_schema(api: &mut Value) {
    let mut ids = std::collections::HashSet::new();
    for (path, methods) in api["paths"].as_object_mut().unwrap() {
        let name = path
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        for (method, op) in methods.as_object_mut().unwrap() {
            let id = op
                .as_object_mut()
                .unwrap()
                .entry("operationId")
                .or_insert_with(|| Value::String(format!("{name}_{method}")));
            assert!(
                ids.insert(id.as_str().unwrap()),
                "Duplicate operation ID {id}"
            );
        }
    }

    // Poem wraps annotated references in allOf. Typify would generate a
    // duplicate type for each wrapper. Retain any real extra constraints.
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
}

fn only_key(value: &Value, key: &str) -> bool {
    value
        .as_object()
        .is_some_and(|obj| obj.len() == 1 && obj.contains_key(key))
}

// Typify defaults optional collections to empty and drops them on write.
// Agon distinguishes "not supplied" from "clear this list" on PATCH, and
// an explicitly empty live log from a manually entered score.
fn preserve_empty_values(def: &mut syn::ItemStruct, schemas: &Value) {
    let schema = &schemas[def.ident.to_string()];
    for field in &mut def.fields {
        let Some(id) = &field.ident else { continue };
        let name = id.to_string();
        let prop = &schema["properties"][&name];
        if (prop["type"] == "array" || prop.get("additionalProperties").is_some())
            && !schema["required"]
                .as_array()
                .is_some_and(|a| a.contains(&Value::String(name.clone())))
        {
            let ty = &field.ty;
            field.ty = syn::parse_quote!(Option<#ty>);
            field.attrs =
                vec![syn::parse_quote!(#[serde(default, skip_serializing_if="Option::is_none")])];
        }
    }
}

// Preserve Poem's parameter order at the public boundary while Progenitor
// sorts query parameters alphabetically. Own request bodies and query lists.
fn endpoint(sig: &syn::Signature, op: &Value) -> String {
    use quote::{ToTokens, quote};
    let name = &sig.ident;
    let mut args = vec![];
    let mut call = vec![];
    for arg in &sig.inputs {
        let syn::FnArg::Typed(arg) = arg else {
            continue;
        };
        let id = &arg.pat;
        let pos = op["parameters"]
            .as_array()
            .and_then(|params| {
                params
                    .iter()
                    .position(|p| p["name"] == id.to_token_stream().to_string())
            })
            .unwrap_or(usize::MAX);
        let ty = &arg.ty;
        if id.to_token_stream().to_string() == "body" {
            let syn::Type::Reference(t) = ty.as_ref() else {
                panic!("expected body reference")
            };
            let inner = &t.elem;
            args.push((pos, quote!(#id: #inner)));
            call.push(quote!(&#id));
        } else if let Some(inner) = generic(ty, "Option")
            && let syn::Type::Reference(r) = inner
            && !matches!(&*r.elem,syn::Type::Path(p) if p.path.is_ident("str"))
        {
            let inner = &r.elem;
            args.push((pos, quote!(#id: Option<#inner>)));
            call.push(quote!(#id.as_ref()));
        } else {
            args.push((pos, quote!(#arg)));
            call.push(quote!(#id));
        }
    }
    args.sort_by_key(|x| x.0);
    let args = args.into_iter().map(|x| x.1);
    let syn::ReturnType::Type(_, ret) = &sig.output else {
        unreachable!()
    };
    let value = generic(generic(ret, "Result").unwrap(), "ResponseValue").unwrap();
    let result = quote!(client.0.#name(#(#call),*).await);
    let (ty, body) = if name == "devices_pair_post" {
        (
            quote!(crate::Pairing),
            quote!(match #result {
                Err(crate::generated::Error::UnexpectedResponse(r)) if r.status()==202 => Ok(crate::Pairing::Pending),
                response => finish(response).await.map(crate::Pairing::Paired)
            }),
        )
    } else if value.to_token_stream().to_string() == "ByteStream" {
        (
            quote!(String),
            quote!(crate::client::text(finish(#result).await?).await),
        )
    } else {
        (quote!(#value), quote!(finish(#result).await))
    };
    quote! {
        #[allow(clippy::too_many_arguments,clippy::needless_lifetimes)]
        pub async fn #name<'a>(client:&'a Client, #(#args),*)->Result<#ty,Error> { #body }
    }
    .to_string()
        + "\n"
}
fn generic<'a>(ty: &'a syn::Type, name: &str) -> Option<&'a syn::Type> {
    let syn::Type::Path(p) = ty else { return None };
    let seg = p.path.segments.last()?;
    if seg.ident != name {
        return None;
    }
    let syn::PathArguments::AngleBracketed(a) = &seg.arguments else {
        return None;
    };
    let syn::GenericArgument::Type(inner) = a.args.first()? else {
        return None;
    };
    Some(inner)
}

// Foreign callers use the OpenAPI path template and named inputs. Generate
// the match so no caller can supply a URL or lose type checks on body fields.
fn dispatch(api: &Value) -> String {
    let mut routes = String::from("match (method, path) {\n");
    for (path, methods) in api["paths"].as_object().unwrap() {
        for (method, op) in methods.as_object().unwrap() {
            let id = op["operationId"].as_str().unwrap();
            let mut args = vec![];
            for param in op["parameters"].as_array().into_iter().flatten() {
                let val = format!("input[{}][{}]", param["in"], param["name"]);
                args.push(
                    if param["schema"]["type"] == "string"
                        && param["schema"].get("format").is_none()
                    {
                        if param["required"] == true {
                            format!("string(&{val})?")
                        } else {
                            format!("arg::<Option<String>>(&{val})?.as_deref()")
                        }
                    } else {
                        format!("arg(&{val})?")
                    },
                );
            }
            if op.get("requestBody").is_some() {
                args.push("arg(&input[\"body\"])?".to_owned());
            }
            let (code, resp) = op["responses"]
                .as_object()
                .unwrap()
                .iter()
                .find(|(k, _)| k.starts_with('2'))
                .unwrap();
            let binding = if resp.get("content").is_none() {
                "()"
            } else {
                "data"
            };
            let result = if id == "devices_pair_post" {
                "match data { Pairing::Pending=>Ok(Reply::empty(202)), Pairing::Paired(p)=>Reply::json(200,&p) }".into()
            } else if resp.get("content").is_none() {
                format!("Ok(Reply::empty({code}))")
            } else if resp["content"]
                .as_object()
                .unwrap()
                .keys()
                .any(|k| k.starts_with("text/plain"))
            {
                format!("Ok(Reply::text({code},data))")
            } else {
                format!("Reply::json({code},&data)")
            };
            writeln!(routes, "({:?},{path:?})=>Box::pin(async {{ let {binding}=api::{id}(client,{}).await?; {result} }}).await,",method.to_uppercase(),args.join(",")).unwrap();
        }
    }
    routes.push_str("_=>Err(Error::Request(\"unknown Agon operation\".into())),}");
    routes
}
