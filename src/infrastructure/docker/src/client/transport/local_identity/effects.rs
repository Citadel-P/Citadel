//! Inspect image defaults and the actual container privately. No environment
//! values or image-inspection bodies leave the executor.
use super::super::{ApiVersion, DockerError};
use super::inventory::{Sender, get, rejected};
use super::project::{field, fingerprint, full_id};
use serde_json::Value;
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, DockerError>;

pub(super) fn bind(host: &Value, source: &str, target: &str, writable: bool) -> Result<bool> {
    let mut found = None;
    for spec in host["Binds"].as_array().into_iter().flatten() {
        let parts = spec
            .as_str()
            .ok_or_else(rejected)?
            .split(':')
            .collect::<Vec<_>>();
        if parts.get(1) != Some(&target) {
            continue;
        }
        let rw = match parts.as_slice() {
            [_, _] | [_, _, "rw"] => true,
            [_, _, "ro"] => false,
            _ => return Err(rejected()),
        };
        if parts[0] != source || rw != writable || found.replace(true).is_some() {
            return Err(rejected());
        }
    }
    for spec in host["Mounts"].as_array().into_iter().flatten() {
        if spec["Target"] != target {
            continue;
        }
        let options = &spec["BindOptions"];
        if spec["Type"] != "bind"
            || spec["Source"] != source
            || spec["ReadOnly"].as_bool().unwrap_or(false) == writable
            || options.as_object().is_some_and(|o| {
                o.iter().any(|(key, value)| match key.as_str() {
                    "Propagation" => !matches!(value.as_str(), Some("" | "rprivate")),
                    "CreateMountpoint" => !value.is_boolean(),
                    _ => value != false,
                })
            })
            || found
                .replace(options["CreateMountpoint"].as_bool().unwrap_or(false))
                .is_some()
        {
            return Err(rejected());
        }
    }
    found.ok_or_else(rejected)
}

pub(super) async fn image(
    sender: &mut Sender,
    version: ApiVersion,
    spec: &citadel_stacks::host::HostService,
) -> Result<(String, [u8; 32], Value)> {
    let name = spec.image.as_str();
    if name.len() > 512
        || name.starts_with('/')
        || name.split('/').any(|s| matches!(s, "." | ".." | ""))
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/@._-:".contains(&b))
    {
        return Err(rejected());
    }
    let mut raw: Value = get(sender, &format!("/v{version}/images/{name}/json")).await?;
    let id = field(&raw, "Id")?.to_owned();
    let arch = field(&raw, "Architecture")?;
    let platform = format!("linux/{arch}");
    let variant = raw["Variant"]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(|v| format!("{platform}/{v}"));
    if raw["Os"] != "linux"
        || spec
            .platform
            .as_deref()
            .is_some_and(|wanted| wanted != platform && Some(wanted) != variant.as_deref())
        || (!raw["Config"]["Volumes"].is_null()
            && !raw["Config"]["Volumes"]
                .as_object()
                .is_some_and(|v| v.is_empty()))
        || !id.strip_prefix("sha256:").is_some_and(full_id)
        || !raw["Config"].is_object()
        || raw["Config"]["Labels"].as_object().is_some_and(|labels| {
            labels.keys().any(|key| {
                let lower = key.to_ascii_lowercase();
                lower.starts_with("com.docker.compose.")
                    || lower.starts_with("com.docker.swarm.")
                    || lower.starts_with("com.citadel.")
                    || lower.starts_with("x-citadel")
            })
        })
        || (name.contains('@')
            && !raw["RepoDigests"]
                .as_array()
                .is_some_and(|refs| refs.iter().any(|r| r == name)))
    {
        return Err(rejected());
    }
    let proof = fingerprint((&id, arch, &raw["Variant"], &raw["Config"]))?;
    Ok((id, proof, raw["Config"].take()))
}

fn environment(list: &Value) -> Result<BTreeMap<String, String>> {
    let mut env = BTreeMap::new();
    if list.is_null() {
        return Ok(env);
    }
    for item in list.as_array().ok_or_else(rejected)? {
        let (key, value) = item
            .as_str()
            .and_then(|s| s.split_once('='))
            .ok_or_else(rejected)?;
        if key.is_empty() || env.insert(key.to_owned(), value.to_owned()).is_some() {
            return Err(rejected());
        }
    }
    Ok(env)
}
fn literal(value: &Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(values.iter().map(literal).collect()),
        Value::String(s) => Value::String(s.replace("$$", "$")),
        other => other.clone(),
    }
}

fn verify_settings(config: &Value, host: &Value, service: &Value, image: &Value) -> Result<()> {
    // Compose adds its own invocation metadata, including private paths
    // and a changing replacement hint. Compare every user and image label
    // separately. None of those hints can grant Stack ownership.
    let mut expected = image["Labels"].as_object().cloned().unwrap_or_default();
    for (name, value) in service["labels"].as_object().into_iter().flatten() {
        expected.insert(name.clone(), literal(value));
    }
    let mut observed = config["Labels"].as_object().cloned().unwrap_or_default();
    observed.retain(|name, _| !name.starts_with("com.docker.compose."));
    if expected != observed
        || service
            .get("hostname")
            .is_some_and(|v| literal(v) != config["Hostname"])
        || service["init"].as_bool().unwrap_or(false) != host["Init"].as_bool().unwrap_or(false)
    {
        return Err(rejected());
    }
    let restart = service["restart"].as_str().unwrap_or("no");
    let (policy, count) = restart.split_once(':').unwrap_or((restart, "0"));
    if policy != host["RestartPolicy"]["Name"].as_str().unwrap_or("no")
        || count.parse::<u64>().map_err(|_| rejected())?
            != host["RestartPolicy"]["MaximumRetryCount"]
                .as_u64()
                .unwrap_or(0)
    {
        return Err(rejected());
    }
    let health = &service["healthcheck"];
    let command = if health["disable"] == true {
        serde_json::json!(["NONE"])
    } else if let Some(test) = health.get("test") {
        literal(test)
    } else {
        image["Healthcheck"]["Test"].clone()
    };
    if command != config["Healthcheck"]["Test"] {
        return Err(rejected());
    }
    Ok(())
}

pub(super) fn verify(raw: &Value, service: &Value, image: &Value, rendered: &Value) -> Result<()> {
    let config = &raw["Config"];
    let host = &raw["HostConfig"];
    if !service.is_object()
        || config["Image"] != service["image"]
        || host["ReadonlyRootfs"].as_bool().unwrap_or_default()
            != service["read_only"].as_bool().unwrap_or_default()
    {
        return Err(rejected());
    }
    verify_settings(config, host, service, image)?;
    let mut expected = environment(&image["Env"])?;
    if let Some(entries) = service.get("environment") {
        for (key, value) in entries.as_object().ok_or_else(rejected)? {
            if value.is_null() {
                expected.remove(key);
            } else {
                expected.insert(
                    key.clone(),
                    value.as_str().ok_or_else(rejected)?.replace("$$", "$"),
                );
            }
        }
    }
    let actual = environment(&config["Env"])?;
    if !expected.contains_key("PATH")
        && actual
            .get("PATH")
            .is_some_and(|v| v == "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
    {
        expected.insert("PATH".into(), actual["PATH"].clone());
    }
    if expected != actual {
        return Err(rejected());
    }
    // Compose sends nil for omitted/null and a non-nil empty list for [].
    // Engine inherits image Cmd only when *both* supplied lists are empty.
    let entry = literal(&service["entrypoint"]);
    let command = literal(&service["command"]);
    let empty = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty) || v == "";
    let entrypoint = if entry.is_null() {
        &image["Entrypoint"]
    } else {
        &entry
    };
    let cmd = if empty(&entry) && empty(&command) {
        &image["Cmd"]
    } else {
        &command
    };
    for (field, expected) in [("Cmd", cmd), ("Entrypoint", entrypoint)] {
        if config[field] != *expected && !(empty(&config[field]) && empty(expected)) {
            return Err(rejected());
        }
    }
    for (field, key) in [("User", "user"), ("WorkingDir", "working_dir")] {
        let expected = service
            .get(key)
            .filter(|v| !v.is_null())
            .map(literal)
            .unwrap_or_else(|| image[field].clone());
        if config[field] != expected && !(empty(&config[field]) && empty(&expected)) {
            return Err(rejected());
        }
    }
    let mounts = raw["Mounts"].as_array().ok_or_else(rejected)?;
    let wanted = service["volumes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let objects = crate::stacks::host_sources::objects::attachments(service, rendered)
        .map_err(|_| rejected())?;
    if wanted.len() + objects.len() != mounts.len() {
        return Err(rejected());
    }
    for spec in wanted.iter().chain(&objects) {
        let target = literal(&spec["target"]);
        let mount = mounts
            .iter()
            .find(|m| m["Destination"] == target)
            .ok_or_else(rejected)?;
        if mount["Type"] != spec["type"]
            || mount["RW"].as_bool().ok_or_else(rejected)?
                == spec["read_only"].as_bool().unwrap_or(false)
        {
            return Err(rejected());
        }
        match spec["type"].as_str() {
            Some("bind") if mount["Source"] == literal(&spec["source"]) => {}
            Some("volume")
                if mount["Name"] == rendered["volumes"][field(spec, "source")?]["name"] => {}
            _ => return Err(rejected()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn attachment_requires_a_unique_engine_declaration_with_matching_access() {
        let check = |host| bind(&host, "/srv/data", "/data", false);
        let short = json!({"Binds":["/srv/data:/data:ro"]});
        let mut long = json!({"Mounts":[{"Type":"bind","Source":"/srv/data","Target":"/data","ReadOnly":true}]});
        assert!(check(short.clone()).unwrap());
        assert!(!check(long.clone()).unwrap());
        long["Mounts"][0]["BindOptions"] = json!({"CreateMountpoint":true});
        assert!(check(long.clone()).unwrap());
        long["Binds"] = short["Binds"].clone();
        assert!(check(long).is_err());
        for v in [
            "other:/data:ro",
            "/srv/data:/data:rw",
            "/srv/data:/data:ro,z",
            "/srv/data:/else:ro",
        ] {
            assert!(check(json!({"Binds":[v]})).is_err());
        }
    }
    #[test]
    fn image_settings_and_user_labels_must_match_without_trusting_compose_hints() {
        let config = json!({"Labels":{"story":"$VALUE","base":"image","com.docker.compose.project.working_dir":"/gone"},"Healthcheck":{"Test":["CMD","true"]}});
        let host = json!({"RestartPolicy":{"Name":"on-failure","MaximumRetryCount":3}});
        let image = json!({"Labels":{"base":"image"}});
        let service = json!({"restart":"on-failure:3","labels":{"story":"$$VALUE"},"healthcheck":{"test":["CMD","true"]}});
        verify_settings(&config, &host, &service, &image).unwrap();
        for path in ["/Healthcheck/Test/1", "/Labels/story", "/Labels/base"] {
            let mut other = config.clone();
            *other.pointer_mut(path).unwrap() = json!("changed");
            assert!(verify_settings(&other, &host, &service, &image).is_err());
        }
        assert!(verify_settings(&config, &Value::Null, &service, &image).is_err());
    }
    #[test]
    fn entrypoint_and_command_merge_together() {
        let image = json!({"Cmd":["base"],"Entrypoint":["init"]});
        for (mut service, entry, cmd) in [
            (json!({}), json!(["init"]), json!(["base"])),
            (
                json!({"entrypoint":null,"command":null}),
                json!(["init"]),
                json!(["base"]),
            ),
            (json!({"entrypoint":[]}), json!([]), json!(["base"])),
            (json!({"command":[]}), json!(["init"]), json!(["base"])),
            (json!({"entrypoint":["run"]}), json!(["run"]), Value::Null),
            (
                json!({"entrypoint":["run"],"command":[]}),
                json!(["run"]),
                json!([]),
            ),
            (
                json!({"entrypoint":["run"],"command":["x"]}),
                json!(["run"]),
                json!(["x"]),
            ),
        ] {
            service["image"] = json!("test");
            let mut raw =
                json!({"Config":{"Image":"test","Entrypoint":entry,"Cmd":cmd},"Mounts":[]});
            verify(&raw, &service, &image, &Value::Null).unwrap();
            raw["Config"]["Cmd"] = json!(["different"]);
            assert!(verify(&raw, &service, &image, &Value::Null).is_err());
        }
    }
    #[test]
    fn a_label_cannot_confirm_wrong_arguments_or_unreviewed_environment() {
        let mut container =
            json!({"Config":{"Image":"test","Env":["A=$B","BASE=1"],"Cmd":["$B"]},"Mounts":[]});
        let service = json!({"image":"test","command":["$$B"],"environment":{"A":"$$B"}});
        let check = |v: &Value| verify(v, &service, &json!({"Env":["BASE=1"]}), &Value::Null);
        check(&container).unwrap();
        container["Config"]["Env"] = json!(["A=$B", "BASE=1", "ADDED=1"]);
        assert!(check(&container).is_err());
        container["Config"]["Env"] = json!(["A=$B", "BASE=1"]);
        container["Config"]["Cmd"] = json!(["unexpected"]);
        assert!(check(&container).is_err());
    }
}
