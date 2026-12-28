//! Detailed project reads use the same verified stream as the daemon proof.
//! Raw inspect JSON (notably Env) must stay inside the executor.
use super::super::{ApiVersion, DockerError};
use super::inventory::{Sender, get, rejected};
use citadel_docker_api::models;
use citadel_stacks::host::{HostInstance, HostProject};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, DockerError>;
pub(super) fn full_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
pub(super) fn field<'a>(row: &'a Value, name: &str) -> Result<&'a str> {
    row.get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .ok_or_else(rejected)
}
fn foreign_label(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with("com.citadel.")
        || k.starts_with("x-citadel")
        || k.starts_with("com.docker.swarm.")
}
fn owned(labels: &Value, project: &str) -> Result<()> {
    if field(labels, "com.docker.compose.project")? != project
        || labels
            .as_object()
            .ok_or_else(rejected)?
            .keys()
            .any(|k| foreign_label(k))
    {
        return Err(rejected());
    }
    Ok(())
}
pub(super) fn fingerprint(value: impl serde::Serialize) -> Result<[u8; 32]> {
    Ok(Sha256::digest(zeroize::Zeroizing::new(serde_json::to_vec(&value)?)).into())
}

fn instance(
    raw: &Value,
    id: &str,
    project: &str,
    volumes: &BTreeSet<String>,
    networks: &BTreeSet<String>,
) -> Result<HostInstance> {
    let config = &raw["Config"];
    let labels = &config["Labels"];
    owned(labels, project)?;
    let service = field(labels, "com.docker.compose.service")?;
    let one_off = field(labels, "com.docker.compose.oneoff")?
        .to_ascii_lowercase()
        .parse::<bool>()
        .map_err(|_| rejected())?;
    let replica = if one_off {
        0
    } else {
        field(labels, "com.docker.compose.container-number")?
            .parse::<i32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(rejected)?
    };
    let state = field(&raw["State"], "Status")?;
    let image_id = field(raw, "Image")?;
    let host = &raw["HostConfig"];
    let config_hash = field(labels, "com.docker.compose.config-hash")?;
    if field(raw, "Id")? != id
        || !full_id(config_hash)
        || !image_id.strip_prefix("sha256:").is_some_and(full_id)
        || !service
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        || !matches!(state, "running" | "created" | "exited" | "paused")
        || host["Privileged"] != false
        || host["PidMode"] == "host"
        || host["IpcMode"] == "host"
        || host["NetworkMode"] == "host"
        || host["UsernsMode"] == "host"
        || host["UTSMode"] == "host"
        || host["AutoRemove"] == true
        || host["PidMode"].as_str().is_some_and(|s| !s.is_empty())
        || host["IpcMode"]
            .as_str()
            .is_some_and(|s| s.starts_with("container:"))
        || host["Sysctls"].as_object().is_some_and(|o| !o.is_empty())
        || host["Tmpfs"].as_object().is_some_and(|o| !o.is_empty())
        || [
            "CapAdd",
            "Devices",
            "DeviceRequests",
            "SecurityOpt",
            "VolumesFrom",
        ]
        .iter()
        .any(|k| !host[*k].is_null() && !host[*k].as_array().is_some_and(Vec::is_empty))
    {
        return Err(rejected());
    }
    let mut mounts = BTreeMap::new();
    let mut bind_create = BTreeMap::new();
    let mut attached = BTreeMap::new();
    for mount in raw["Mounts"].as_array().ok_or_else(rejected)? {
        let target = field(mount, "Destination")?;
        let source = field(mount, "Source")?;
        let writable = mount["RW"].as_bool().ok_or_else(rejected)?;
        if !target.starts_with('/')
            || !source.starts_with('/')
            || mounts
                .insert(target.into(), (source.into(), writable))
                .is_some()
        {
            return Err(rejected());
        }
        match field(mount, "Type")? {
            "bind" if mount["Propagation"] == "rprivate" => {
                bind_create.insert(
                    target.into(),
                    super::effects::bind(host, source, target, writable)?,
                );
            }
            "volume" if mount["Driver"] == "local" && volumes.contains(field(mount, "Name")?) => {
                attached.insert(target.into(), field(mount, "Name")?.into());
            }
            _ => return Err(rejected()),
        }
    }
    let peers = raw["NetworkSettings"]["Networks"]
        .as_object()
        .ok_or_else(rejected)?;
    for (name, net) in peers {
        if name == "none" && host["NetworkMode"] == "none" {
            continue;
        }
        if !networks.contains(name) || (state == "running" && !full_id(field(net, "NetworkID")?)) {
            return Err(rejected());
        }
    }
    // Preserve all container-specific facts for exact-set reviews. Volatile
    // addresses are fenced by the independent resource observation.
    let security = fingerprint((config, host, &raw["Mounts"], peers))?;
    let mut defaults = config.clone();
    if defaults["Hostname"] == id[..12] {
        defaults["Hostname"] = Value::Null;
    }
    // Compose materializes environment maps in varying order. Canonicalize
    // only after rejecting duplicates, retaining every exact key and value.
    // The full unmodified list remains in the exact-set evidence above.
    if let Some(env) = defaults["Env"].as_array_mut() {
        let mut keys = BTreeSet::new();
        for entry in env.iter() {
            let (key, _) = entry
                .as_str()
                .and_then(|v| v.split_once('='))
                .ok_or_else(rejected)?;
            if key.is_empty() || !keys.insert(key) {
                return Err(rejected());
            }
        }
        env.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    }
    // These are invocation hints and differ across private mirrors. They
    // remain in exact review evidence and never authorize a file read.
    if let Some(labels) = defaults["Labels"].as_object_mut() {
        for volatile in [
            "com.docker.compose.project.config_files",
            "com.docker.compose.project.working_dir",
            "com.docker.compose.project.environment_file",
            "com.docker.compose.replace",
        ] {
            labels.remove(volatile);
        }
    }
    let mut attachments = peers.clone();
    for settings in attachments.values_mut() {
        let map = settings.as_object_mut().ok_or_else(rejected)?;
        for variable in ["EndpointID", "IPAddress", "GlobalIPv6Address", "MacAddress"] {
            map.remove(variable);
        }
        if let Some(names) = map.get_mut("DNSNames").and_then(Value::as_array_mut) {
            names.retain(|n| n != &id[..12]);
        }
    }
    let mut options = host.clone();
    if let Some(binds) = options["Binds"].as_array_mut() {
        binds.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    }
    // Compose emits the long-syntax mounts from an unordered map too.
    // Normalize only the ordering of distinct destinations. Keep every
    // option, the raw HostConfig in exact reviews, and the live mount proof.
    if let Some(specs) = options["Mounts"].as_array_mut() {
        let mut targets = BTreeSet::new();
        for spec in specs.iter() {
            let target = field(spec, "Target")?;
            if !mounts.contains_key(target) || !targets.insert(target) {
                return Err(rejected());
            }
        }
        specs.sort_by(|a, b| a["Target"].as_str().cmp(&b["Target"].as_str()));
    }
    let contract = fingerprint((&defaults, &options, &raw["Mounts"], &attachments))?;
    // Only the pinned Compose naming convention can cross replica numbers.
    // Env and the per-service hash are checked against the freshly approved
    // model separately. Never normalize a custom Docker name or alias.
    let generated = format!("{project}-{service}-{replica}");
    let automatic_contract = if raw["Name"] == format!("/{generated}") && !one_off {
        defaults["Env"] = Value::Null;
        if let Some(labels) = defaults["Labels"].as_object_mut() {
            labels.remove("com.docker.compose.container-number");
            labels.remove("com.docker.compose.config-hash");
        }
        for settings in attachments.values_mut() {
            if let Some(map) = settings.as_object_mut() {
                map.remove("NetworkID");
                for key in ["DNSNames", "Aliases"] {
                    if let Some(values) = map.get_mut(key).and_then(Value::as_array_mut) {
                        for name in values.iter_mut() {
                            if *name == generated {
                                *name = Value::Null;
                            }
                        }
                    }
                }
            }
        }
        Some(fingerprint((
            &defaults,
            &options,
            &raw["Mounts"],
            attachments,
        ))?)
    } else {
        None
    };
    Ok(HostInstance {
        automatic_contract,
        contract,
        bind_create,
        volumes: attached,
        service: service.into(),
        replica,
        one_off,
        image: field(config, "Image")?.into(),
        image_id: image_id.into(),
        started_at: field(&raw["State"], "StartedAt")?.into(),
        state: state.into(),
        config_hash: config_hash.into(),
        security,
        mounts,
    })
}

/// A vacancy check and a full inspection use the same project-filtered lists.
/// Each daemon verification still takes a fresh inventory on its own stream.
pub(super) async fn inventory(
    sender: &mut Sender,
    version: ApiVersion,
    project: Option<&str>,
    inspect: bool,
    effects: super::Effects<'_>,
) -> Result<(Option<HostProject>, bool)> {
    let Some(project) = project else {
        return Ok((None, true));
    };
    let filters =
        serde_json::json!({"label":[format!("com.docker.compose.project={project}")]}).to_string();
    let filter = urlencoding::encode(&filters);
    let list: Vec<models::ContainerSummary> = get(
        sender,
        &format!("/v{version}/containers/json?all=true&filters={filter}"),
    )
    .await?;
    let nets: Vec<models::Network> =
        get(sender, &format!("/v{version}/networks?filters={filter}")).await?;
    let response: models::VolumeListResponse =
        get(sender, &format!("/v{version}/volumes?filters={filter}")).await?;
    let vols = response.volumes.ok_or_else(rejected)?;
    if response.warnings.is_some_and(|v| !v.is_empty()) {
        return Err(rejected());
    }
    let empty = list.is_empty() && nets.is_empty() && vols.is_empty();
    if !inspect {
        return Ok((None, empty));
    }
    if list.len() > 512 || nets.len() > 128 || vols.len() > 512 {
        return Err(rejected());
    }
    let mut ids = BTreeSet::new();
    for item in &list {
        let id = item.id.as_deref().ok_or_else(rejected)?;
        let labels = item.labels.as_ref().ok_or_else(rejected)?;
        if !full_id(id)
            || !ids.insert(id)
            || labels.get("com.docker.compose.project").map(String::as_str) != Some(project)
            || labels.keys().any(|k| foreign_label(k))
        {
            return Err(rejected());
        }
    }
    let mut resources = BTreeMap::new();
    let mut volumes = BTreeSet::new();
    for v in vols {
        let name = v.name.as_str();
        if name.is_empty()
            || name.len() > 1024
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || name.starts_with('.')
            || !volumes.insert(name.to_owned())
        {
            return Err(rejected());
        }
        let vol: Value = get(sender, &format!("/v{version}/volumes/{name}")).await?;
        owned(&vol["Labels"], project)?;
        if vol["Name"] != name
            || vol["Driver"] != "local"
            || vol["Scope"] != "local"
            || !vol["Options"].is_null()
                && !vol["Options"].as_object().is_some_and(|o| o.is_empty())
        {
            return Err(rejected());
        }
        if let Some((model, _)) = effects {
            let key = model.volumes.get(name).ok_or_else(rejected)?;
            if vol["Labels"]["com.docker.compose.volume"] != *key
                || !field(&vol, "Mountpoint")?.starts_with('/')
            {
                return Err(rejected());
            }
        }
        field(&vol, "CreatedAt")?;
        resources.insert(format!("v/{name}"), fingerprint(&vol)?);
    }
    let volume_identity = if resources.is_empty() {
        None
    } else {
        Some(fingerprint(&resources)?)
    };
    let mut stable = resources.clone();
    let mut networks = BTreeSet::new();
    for n in nets {
        let id = n.id.as_deref().ok_or_else(rejected)?;
        if !full_id(id) {
            return Err(rejected());
        }
        let net: Value = get(sender, &format!("/v{version}/networks/{id}")).await?;
        owned(&net["Labels"], project)?;
        if net["Id"] != id
            || net["Driver"] != "bridge"
            || net["Scope"] != "local"
            || !networks.insert(field(&net, "Name")?.into())
            || net["Containers"]
                .as_object()
                .ok_or_else(rejected)?
                .keys()
                .any(|k| !ids.contains(k.as_str()))
        {
            return Err(rejected());
        }
        if let Some((model, _)) = effects {
            let definition = model
                .networks
                .get(field(&net, "Name")?)
                .ok_or_else(rejected)?;
            if net["Labels"]["com.docker.compose.network"] != definition.key
                || net["Internal"] != definition.internal
                || net["Attachable"] != definition.attachable
                || net["EnableIPv6"] != definition.ipv6
                || (!net["Options"].is_null()
                    && !net["Options"].as_object().is_some_and(|o| o.is_empty()))
                || net["Ingress"] == true
            {
                return Err(rejected());
            }
        }
        resources.insert(format!("n/{id}"), fingerprint(&net)?);
        let mut identity = net;
        identity
            .as_object_mut()
            .ok_or_else(rejected)?
            .remove("Containers");
        stable.insert(format!("n/{id}"), fingerprint(&identity)?);
    }
    let mut images = BTreeMap::new();
    let mut inspected = BTreeMap::new();
    if let Some((model, rendered)) = effects {
        if model.services.len() > 512
            || model
                .services
                .values()
                .map(|s| u64::from(s.replicas))
                .sum::<u64>()
                > 512
        {
            return Err(rejected());
        }
        // The label filter is not a namespace reservation. A different
        // project can already own the exact name Compose would reconcile.
        let all: Vec<Value> = get(sender, &format!("/v{version}/containers/json?all=true")).await?;
        let names = model
            .services
            .iter()
            .flat_map(|(name, spec)| {
                (1..=spec.replicas).map(move |i| format!("/{project}-{name}-{i}"))
            })
            .collect::<BTreeSet<_>>();
        let mut present = BTreeSet::new();
        for row in &all {
            let id = field(row, "Id")?;
            if !full_id(id) || !present.insert(id) {
                return Err(rejected());
            }
            if ids.contains(id) {
                continue;
            }
            if row["Labels"]["com.docker.compose.project"] == project
                || row["Names"]
                    .as_array()
                    .ok_or_else(rejected)?
                    .iter()
                    .any(|s| s.as_str().is_none_or(|name| names.contains(name)))
                || row["Mounts"]
                    .as_array()
                    .ok_or_else(rejected)?
                    .iter()
                    .any(|m| {
                        m["Name"]
                            .as_str()
                            .is_some_and(|name| model.volumes.contains_key(name))
                    })
                || row["NetworkSettings"]["Networks"]
                    .as_object()
                    .is_some_and(|nets| nets.keys().any(|name| model.networks.contains_key(name)))
            {
                return Err(rejected());
            }
        }
        if !ids.is_subset(&present) {
            return Err(rejected());
        }
        if !model.networks.is_empty() {
            let all: Vec<Value> = get(sender, &format!("/v{version}/networks")).await?;
            let mut matching = BTreeSet::new();
            for net in all {
                let name = field(&net, "Name")?;
                if model.networks.contains_key(name)
                    && (!networks.contains(name)
                        || !matching.insert(name.to_owned())
                        || !stable.contains_key(&format!("n/{}", field(&net, "Id")?)))
                {
                    return Err(rejected());
                }
            }
            if matching != networks {
                return Err(rejected());
            }
        }
        if !model.volumes.is_empty() {
            let all: Value = get(sender, &format!("/v{version}/volumes")).await?;
            if !all["Warnings"].is_null() && !all["Warnings"].as_array().is_some_and(Vec::is_empty)
            {
                return Err(rejected());
            }
            let mut matching = BTreeSet::new();
            for vol in all["Volumes"].as_array().ok_or_else(rejected)? {
                let name = field(vol, "Name")?;
                if model.volumes.contains_key(name)
                    && (!volumes.contains(name) || !matching.insert(name.to_owned()))
                {
                    return Err(rejected());
                }
            }
            if matching != volumes {
                return Err(rejected());
            }
        }
        // Services sharing an image must see the same evidence in this
        // inventory. A different platform still requires its own check.
        for (service, spec) in &model.services {
            use std::collections::btree_map::Entry;
            let (id, proof, _) = match inspected.entry((&spec.image, &spec.platform)) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let (id, proof, config) = super::effects::image(sender, version, spec).await?;
                    entry.insert((id, proof, rendered.map(|_| config)))
                }
            };
            images.insert(service.clone(), (id.clone(), *proof));
        }
    }
    let mut instances = BTreeMap::new();
    for id in ids {
        let mut raw: Value = get(sender, &format!("/v{version}/containers/{id}/json")).await?;
        // Docker builds Mounts from a map and may reorder it on every inspect.
        raw["Mounts"]
            .as_array_mut()
            .ok_or_else(rejected)?
            .sort_by_cached_key(|m| m["Destination"].as_str().unwrap_or_default().to_owned());
        let item = instance(&raw, id, project, &volumes, &networks)?;
        if let Some((model, Some(rendered))) = effects {
            let service = &item.service;
            if images
                .get(service)
                .is_none_or(|(image, _)| image != &item.image_id)
            {
                return Err(rejected());
            }
            let spec = model.services.get(service).ok_or_else(rejected)?;
            let defaults = inspected
                .get(&(&spec.image, &spec.platform))
                .and_then(|(_, _, config)| config.as_ref())
                .ok_or_else(rejected)?;
            super::networking::verify(
                &raw,
                service,
                item.replica,
                &rendered["services"][service],
                rendered,
                defaults,
            )?;
            super::effects::verify(&raw, &rendered["services"][service], defaults, rendered)?;
        }
        instances.insert(id.into(), item);
    }
    let boot =
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id").map_err(|_| rejected())?;
    let boot = uuid::Uuid::parse_str(boot.trim()).map_err(|_| rejected())?;
    if boot.is_nil() {
        return Err(rejected());
    }
    let observed = HostProject {
        boot,
        storage_breaks: Default::default(),
        images,
        volume_identity,
        continuity: fingerprint(stable)?,
        name: project.into(),
        resources: fingerprint(resources)?,
        instances,
    };
    Ok((Some(observed), empty))
}

#[test]
fn automatic_replacement_keeps_mount_options_and_ignores_only_distinct_target_order() {
    use serde_json::json;
    let id = "a".repeat(64);
    let mut raw = json!({
        "Name":"/photos-web-1", "Id":id, "Image":format!("sha256:{id}"),
        "State":{"Status":"running","StartedAt":"now"},
        "NetworkSettings":{"Networks":{}},
        "Config":{"Image":"fixture:1","Labels":{
            "com.docker.compose.project":"photos","com.docker.compose.service":"web",
            "com.docker.compose.oneoff":"False","com.docker.compose.container-number":"1",
            "com.docker.compose.config-hash":id
        }},
        "HostConfig":{"Privileged":false,"Mounts":[
            {"Type":"bind","Source":"/test/app","Target":"/app","ReadOnly":true},
            {"Type":"bind","Source":"/test/key","Target":"/run/secrets/key","ReadOnly":true}
        ]},
        "Mounts":[
            {"Type":"bind","Source":"/test/app","Destination":"/app","RW":false,"Propagation":"rprivate"},
            {"Type":"bind","Source":"/test/key","Destination":"/run/secrets/key","RW":false,"Propagation":"rprivate"}
        ]
    });
    let capture = |item: &Value| instance(item, &id, "photos", &BTreeSet::new(), &BTreeSet::new());
    let first = capture(&raw).unwrap();
    raw["HostConfig"]["Mounts"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let reordered = capture(&raw).unwrap();
    assert_ne!(first.security, reordered.security);
    assert_eq!(first.contract, reordered.contract);
    assert!(first.automatic_contract.is_some());
    assert_eq!(first.automatic_contract, reordered.automatic_contract);
    raw["HostConfig"]["Mounts"][0]["BindOptions"] = json!({"CreateMountpoint":true});
    assert_ne!(
        first.automatic_contract,
        capture(&raw).unwrap().automatic_contract
    );
    raw["HostConfig"]["Mounts"][0]["Target"] = json!("/app");
    assert!(capture(&raw).is_err());
}
