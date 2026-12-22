//! Project only the fields needed by the read-only connectors.
use super::openapi_codegen::{self, Result, Scratch, Source, verify_hash};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn operation(
    root: &Path,
    sources: &Value,
    name: &str,
    id: &str,
    method: &str,
    path: &str,
) -> Result<Value> {
    let bytes = fs::read(root.join(format!("{name}.json")))?;
    verify_hash(
        &bytes,
        sources[name]["sha256"]
            .as_str()
            .ok_or("Missing source digest")?,
        name,
    )?;
    let v: Value = serde_json::from_slice(&bytes)?;
    if v["operationId"] != id || v["path"] != path || v["method"] != method {
        return Err(format!("Review {name} operation, expected {method} {path} ({id})").into());
    }
    Ok(v)
}

fn project(schema: &Value, fields: &[(&str, &str, &str)], required: bool) -> Result<Value> {
    let mut out = json!({"type":"object","properties":{}});
    let mut names = vec![];
    for &(name, wire, rust) in fields {
        let mandatory = schema["required"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|k| k == name));
        if schema["type"] != "object"
            || schema["properties"][name]["type"] != wire
            || mandatory != required
        {
            return Err(format!(
                "Review provider field {name}: expected {wire}, required={required}"
            )
            .into());
        }
        out["properties"][name] = json!({"type":wire,"x-rust":rust});
        names.push(name);
    }
    if required {
        out["required"] = json!(names)
    }
    Ok(out)
}

fn doppler_list(schema: &Value) -> Result<Value> {
    let map = &schema["properties"]["secrets"];
    let examples = ["STRIPE", "ALGOLIA", "DATABASE", "USER"];
    if map["type"] != "object"
        || map.get("additionalProperties").is_some()
        || map["properties"].as_object().map(|m| m.len()) != Some(examples.len())
        || examples
            .iter()
            .any(|key| map["properties"][key]["properties"]["computed"]["type"] != "string")
    {
        return Err("Review Doppler secrets-list dictionary correction. Expected four examples with computed strings and no additionalProperties.".into());
    }
    Ok(json!({
        "DopplerEntry":{"type":"object","required":["computed"],"properties":{"computed":{"type":"string","x-rust":"SecretString"}}},
        "DopplerListResponse":{"type":"object","required":["secrets"],"properties":{"secrets":{"type":"object","additionalProperties":{"$ref":"#/components/schemas/DopplerEntry"},"x-rust":"UniqueMap<Object<DopplerEntry>>"}}}
    }))
}

fn models(root: &Path) -> Result<[(&'static str, Value); 3]> {
    let s: Value = serde_json::from_slice(&fs::read(root.join("sources.json"))?)?;
    let auth = operation(
        root,
        &s,
        "login",
        "loginWithUniversalAuth",
        "post",
        "/api/v1/auth/universal-auth/login",
    )?;
    let read = operation(
        root,
        &s,
        "read",
        "getSecretByNameV4",
        "get",
        "/api/v4/secrets/{secretName}",
    )?;
    let mut login = project(
        &auth["request"],
        &[
            ("clientId", "string", "&'a str"),
            ("clientSecret", "string", "&'a str"),
        ],
        true,
    )?;
    login["x-request"] = json!(true);
    let response = project(
        &auth["response"],
        &[
            ("accessToken", "string", "SecretString"),
            ("tokenType", "string", "String"),
            ("expiresIn", "number", "u64"),
            ("accessTokenMaxTTL", "number", "u64"),
        ],
        true,
    )?;
    let mut envelope = project(
        &read["response"],
        &[("secret", "object", "Object<InfisicalSecret>")],
        true,
    )?;
    envelope["properties"]["secret"] = json!({"allOf":[{"$ref":"#/components/schemas/InfisicalSecret"}],"x-rust":"Object<InfisicalSecret>"});
    let entry = project(
        &read["response"]["properties"]["secret"],
        &[
            ("workspace", "string", "String"),
            ("environment", "string", "String"),
            ("secretPath", "string", "String"),
            ("secretKey", "string", "String"),
            ("type", "string", "String"),
            ("secretValueHidden", "boolean", "bool"),
            ("secretValue", "string", "SecretString"),
        ],
        true,
    )?;
    let me = operation(root, &s, "auth-me", "auth-me", "get", "/v3/me")?;
    let list = operation(
        root,
        &s,
        "secrets-list",
        "secrets-list",
        "get",
        "/v3/configs/config/secrets",
    )?;
    let mut doppler = doppler_list(&list["response"])?;
    doppler["DopplerIdentity"] = project(
        &me["response"],
        &[("type", "string", "String"), ("slug", "string", "String")],
        false,
    )?;
    let kv = operation(
        root,
        &s,
        "vault-read",
        "kv-v2-read",
        "get",
        "/{secret_mount_path}/data/{path}",
    )?;
    let token = operation(
        root,
        &s,
        "vault-self",
        "token-look-up-self",
        "get",
        "/auth/token/lookup-self",
    )?;
    if !token["response"].is_null()
        || kv["response"]["properties"]["data"] != json!({"type":"object","format":"map"})
    {
        return Err("Review Vault KV envelope and token lookup corrections".into());
    }
    let vault = json!({
        "VaultLookup":{"type":"object","required":["data"],"properties":{"data":{"type":"object","x-rust":"Object<VaultIdentity>"}}},
        "VaultIdentity":{"type":"object","properties":{"id":{"type":"string","x-rust":"SecretString"},"policies":{"type":"array","items":{"type":"string"},"x-rust":"Vec<String>"}}},
        "VaultReadResponse":{"type":"object","required":["data"],"properties":{"data":{"type":"object","x-rust":"Object<VaultRecord>"}}},
        "VaultRecord":{"type":"object","required":["data"],"properties":{"data":{"type":"object","additionalProperties":true,"x-rust":"UniqueMap<VaultValue>"}}}
    });
    Ok([
        (
            "infisical",
            json!({"InfisicalLogin":login,"InfisicalToken":response,"InfisicalRead":envelope,"InfisicalSecret":entry}),
        ),
        ("doppler", doppler),
        ("vault", vault),
    ])
}

pub fn generate(check: bool) -> Result<()> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    let infra = workspace.join("src/infrastructure");
    let source: Source =
        serde_json::from_slice(&fs::read(infra.join("docker-api/codegen/source.json"))?)?;
    let root = infra.join("adapters/codegen/secret-providers");
    let dest = infra.join("adapters/src/connectors/secret_providers/generated");
    let jar = openapi_codegen::generator_jar(workspace, &source)?;
    let tmp = Scratch(workspace.join(format!("target/provider-codegen-{}", std::process::id())));
    fs::create_dir_all(&tmp.0)?;
    let mut expected = BTreeMap::new();
    for (name, schemas) in models(&root)? {
        let doc = json!({"openapi":"3.0.3","info":{"title":name,"version":"1"},"paths":{},"components":{"schemas":schemas}});
        let input = tmp.0.join(format!("{name}.json"));
        let output = tmp.0.join(name);
        fs::write(&input, serde_json::to_vec(&doc)?)?;
        openapi_codegen::run(
            &jar,
            &input,
            &root.join("generator.json"),
            &root.join("templates"),
            &output,
            "models,modelDocs=false,modelTests=false",
        )?;
        let mut files = fs::read_dir(output.join("src/models"))?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        files.sort();
        let mut content =
            String::from("// Generated by cargo xtask secret-provider-models.\nuse super::*;\n");
        for file in files {
            if file.file_name().unwrap() != "mod.rs" {
                content.push_str(&fs::read_to_string(file)?);
            }
        }
        if content.matches("pub(crate) struct ").count() != schemas.as_object().unwrap().len() {
            return Err(format!("Unexpected model set for {name}").into());
        }
        let path = PathBuf::from(format!("{name}.rs"));
        let staged = tmp.0.join(&path);
        fs::write(&staged, content)?;
        if !Command::new("rustfmt")
            .args(["--edition", "2024"])
            .arg(&staged)
            .status()?
            .success()
        {
            return Err("Provider model formatting failed".into());
        }
        expected.insert(path, fs::read(staged)?);
    }
    let mut actual = BTreeMap::new();
    if dest.exists() {
        for entry in fs::read_dir(&dest)? {
            let file = entry?.path();
            actual.insert(PathBuf::from(file.file_name().unwrap()), fs::read(file)?);
        }
    }
    if check {
        return openapi_codegen::check_files(
            "Secret provider models",
            "secret-provider-models",
            &expected,
            &actual,
        );
    }
    fs::create_dir_all(&dest)?;
    for (name, bytes) in expected {
        if actual.get(&name) != Some(&bytes) {
            fs::write(dest.join(name), bytes)?;
        }
    }
    Ok(())
}

#[test]
fn dictionary_correction_rejects_upstream_changes() {
    let mut schema: Value = serde_json::from_str(include_str!(
        "../../../infrastructure/adapters/codegen/secret-providers/secrets-list.json"
    ))
    .unwrap();
    let map = &mut schema["response"];
    assert!(doppler_list(map).is_ok());
    map["properties"]["secrets"]["additionalProperties"] = json!({"type":"object"});
    assert!(doppler_list(map).is_err());
}
