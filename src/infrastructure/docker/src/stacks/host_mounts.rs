//! Mount classification for read-only Host review. Only a closed projection
//! of mount entries reaches Compose. No original documents, dependencies,
//! credentials, daemon or application data are available to the parser.
use citadel_execution::{ProcessLimits, ProcessRequest};
use citadel_stacks::StackError;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn invalid() -> StackError {
    StackError::Validation("Cannot verify Host service volumes. Use static Linux paths, distinct destinations and default, ro or rw access.".into())
}

#[derive(Default)]
pub struct Declarations {
    files: Vec<Value>,
    entries: Vec<(usize, String, Value)>,
}

pub struct Bind {
    pub service: String,
    pub source: String,
    pub target: String,
    pub read_only: bool,
    /// None means a long mount without a bind block. With a block,
    /// Compose defaults an omitted create_host_path to true.
    pub creation: Option<bool>,
    pub effective: bool,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Mount {
    #[serde(rename = "type")]
    kind: String,
    source: Option<String>,
    target: String,
    #[serde(default)]
    read_only: bool,
    bind: Option<BindOptions>,
    volume: Option<BTreeMap<String, Value>>,
}
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct BindOptions {
    create_host_path: Option<bool>,
}

fn static_text(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 2048
        && s.trim() == s
        && !s.contains(['\\', '~'])
        && !s.chars().any(char::is_control)
        && !s.replace("$$", "").contains('$')
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

fn precheck(raw: &Value) -> Result<(), StackError> {
    if let Some(short) = raw.as_str() {
        if !static_text(short)
            || short.starts_with('-')
            || short.contains("://")
            || short.ends_with(":z")
            || short.ends_with(":Z")
            || short.contains(',')
        {
            return Err(invalid());
        }
        return Ok(());
    }
    let obj = raw.as_object().ok_or_else(invalid)?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "type" | "source" | "target" | "read_only" | "bind"
        )
    }) || raw["type"] != "bind"
        || ["source", "target"]
            .iter()
            .any(|k| !raw[k].as_str().is_some_and(static_text))
        || obj.get("read_only").is_some_and(|v| !v.is_boolean())
        || obj.get("bind").is_some_and(|v| {
            v.as_object().is_none_or(|o| {
                o.iter()
                    .any(|(k, v)| k != "create_host_path" || !v.is_boolean())
            })
        })
    {
        return Err(invalid());
    }
    Ok(())
}

impl Mount {
    fn check(&self, raw: &Value) -> Result<Option<bool>, StackError> {
        if !self.target.starts_with('/')
            || self.target == "/"
            || self.target[1..]
                .split('/')
                .any(|p| matches!(p, "" | "." | ".."))
            || self.target.contains(':')
            || !static_text(&self.target)
        {
            return Err(invalid());
        }
        if let Some(short) = raw.as_str() {
            // Prove the full spelling after classification by Compose. A
            // different option or a lossy normalization cannot silently pass.
            let expected = match self.source.as_deref() {
                Some(src) => format!("{src}:{}", self.target),
                None => self.target.clone(),
            };
            let mode = if self.read_only { "ro" } else { "rw" };
            if !(!self.read_only && short == expected || short == format!("{expected}:{mode}")) {
                return Err(invalid());
            }
        } else if raw["source"].as_str() != self.source.as_deref()
            || raw["target"] != self.target
            || raw["read_only"].as_bool().unwrap_or(false) != self.read_only
        {
            return Err(invalid());
        }
        match self.kind.as_str() {
            "bind" if self.volume.is_none() && self.source.is_some() => {
                let declared = if raw.is_string() {
                    Some(true)
                } else {
                    raw["bind"]["create_host_path"].as_bool()
                };
                let emitted = self.bind.as_ref().and_then(|b| b.create_host_path);
                // compose-go OptOut omits true. Preserve absent block, empty
                // block and explicit false as distinct representations.
                if (raw.is_string() || raw.get("bind").is_some()) != self.bind.is_some()
                    || (emitted != declared && !(declared == Some(true) && emitted.is_none()))
                {
                    return Err(invalid());
                }
                Ok(declared)
            }
            "volume"
                if raw.is_string()
                    && self.bind.is_none()
                    && self.volume.as_ref().is_none_or(BTreeMap::is_empty)
                    && self.source.as_deref().is_none_or(identifier) =>
            {
                Ok(None)
            }
            _ => Err(invalid()),
        }
    }
}

impl Declarations {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn file(&mut self, volumes: Option<&serde_yaml_ng::Value>) -> Result<(), StackError> {
        let mut names = BTreeMap::new();
        if let Some(volumes) = volumes {
            for (name, options) in volumes.as_mapping().ok_or_else(invalid)? {
                let key = name
                    .as_str()
                    .filter(|s| identifier(s))
                    .ok_or_else(invalid)?;
                if !options.is_null() && !options.as_mapping().is_some_and(|m| m.is_empty()) {
                    return Err(invalid());
                }
                names.insert(key, json!({}));
            }
        }
        self.files.push(json!({"services":{},"volumes":names}));
        Ok(())
    }

    pub fn service(
        &mut self,
        name: &str,
        volumes: &serde_yaml_ng::Value,
    ) -> Result<(), StackError> {
        let file = self.files.len().checked_sub(1).ok_or_else(invalid)?;
        let items = volumes.as_sequence().ok_or_else(invalid)?;
        if !identifier(name) || items.is_empty() || self.entries.len() + items.len() > 128 {
            return Err(invalid());
        }
        let mut mounts = vec![];
        for item in items {
            let raw = serde_json::to_value(item).map_err(|_| invalid())?;
            precheck(&raw)?;
            let index = self.entries.len();
            // An independent synthetic service preserves every overridden
            // entry alongside Compose's final merged service.
            self.files[file]["services"][format!("entry{index}")] =
                json!({"image":"fixture","volumes":[raw]});
            mounts.push(raw.clone());
            self.entries.push((file, name.to_owned(), raw));
        }
        self.files[file]["services"][format!("service_{name}")] =
            json!({"image":"fixture","volumes":mounts});
        Ok(())
    }

    fn stage(&self) -> Result<(tempfile::TempDir, Vec<String>), StackError> {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .map_err(|_| invalid())?;
        let mut args = vec!["-p".to_string(), "citadel_mounts".into()];
        for (index, doc) in self.files.iter().enumerate() {
            let name = format!("mounts-{index}.json");
            let file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(dir.path().join(&name))
                .map_err(|_| invalid())?;
            serde_json::to_writer(file, doc).map_err(|_| invalid())?;
            args.extend(["-f".into(), name]);
        }
        Ok((dir, args))
    }

    pub async fn classify(self, cancel: &CancellationToken) -> Result<Vec<Bind>, StackError> {
        if self.entries.is_empty() {
            return Ok(vec![]);
        }
        let plugin = "/usr/libexec/docker/cli-plugins/docker-compose";
        let (dir, mut args) = self.stage()?;
        args.extend(["config", "--format", "json", "--no-path-resolution"].map(str::to_owned));
        let req = ProcessRequest::new(plugin)
            .args(args)
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("DOCKER_CONFIG", dir.path())
            .env(
                "DOCKER_HOST",
                format!("unix://{}/absent.sock", dir.path().display()),
            )
            .env("PATH", "/usr/bin:/bin")
            .env("COMPOSE_DISABLE_ENV_FILE", "1")
            .limits(ProcessLimits {
                timeout: Duration::from_secs(3),
                maximum_stdout_bytes: 1024 * 1024,
                ..Default::default()
            });
        let out = citadel_processes::run(req, cancel)
            .await
            .map_err(|_| invalid())?;
        if !out.succeeded() || !out.stderr.is_empty() {
            return Err(invalid());
        }
        let doc: Value = serde_json::from_slice(&out.stdout).map_err(|_| invalid())?;
        self.verify(&doc["services"])
    }

    fn verify(&self, services: &Value) -> Result<Vec<Bind>, StackError> {
        let mut seen = BTreeSet::new();
        let mut effective = BTreeMap::<&str, Vec<usize>>::new();
        let mut parsed = Vec::new();
        for (i, (file, service, raw)) in self.entries.iter().enumerate() {
            let list = &services[format!("entry{i}")]["volumes"];
            if !list.as_array().is_some_and(|v| v.len() == 1) {
                return Err(invalid());
            }
            let mount: Mount = serde_json::from_value(list[0].clone()).map_err(|_| invalid())?;
            let creation = mount.check(raw)?;
            if !seen.insert((file, service, mount.target.clone())) {
                return Err(invalid());
            }
            let ids = effective.entry(service).or_default();
            if let Some(id) = ids.iter_mut().find(|id| {
                let (prior, _, _): &(Mount, Option<bool>, bool) = &parsed[**id];
                prior.target == mount.target
            }) {
                *id = i;
            } else {
                ids.push(i)
            }
            parsed.push((mount, creation, false));
        }
        for (name, ids) in effective {
            let final_mounts: Vec<Mount> =
                serde_json::from_value(services[format!("service_{name}")]["volumes"].clone())
                    .map_err(|_| invalid())?;
            if final_mounts.len() != ids.len() {
                return Err(invalid());
            }
            for (pos, (mount, id)) in final_mounts.iter().zip(ids).enumerate() {
                if *mount != parsed[id].0
                    || final_mounts[..pos].iter().any(|other| {
                        Path::new(&other.target).starts_with(&mount.target)
                            || Path::new(&mount.target).starts_with(&other.target)
                    })
                {
                    return Err(invalid());
                }
                parsed[id].2 = true;
            }
        }
        Ok(parsed
            .into_iter()
            .zip(&self.entries)
            .filter_map(|((m, creation, effective), (_, service, _))| {
                (m.kind == "bind").then(|| Bind {
                    service: service.clone(),
                    source: m.source.unwrap_or_default().replace("$$", "$"),
                    target: m.target.replace("$$", "$"),
                    read_only: m.read_only,
                    // OptOut serialization omits true inside an empty block.
                    // Preserve a completely absent block as a separate case.
                    creation: creation.or(m.bind.map(|_| true)),
                    effective,
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mount_projection_is_private_and_discarded_after_use() {
        let mut inputs = Declarations::default();
        inputs.file(None).unwrap();
        let (dir, _) = inputs.stage().unwrap();
        let file = dir.path().join("mounts-0.json");
        assert_eq!(
            dir.path().metadata().unwrap().permissions().mode() & 0o077,
            0
        );
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
        drop(dir);
        assert!(!file.exists());
    }

    #[test]
    fn c8_creation_semantics_cannot_be_silently_changed() {
        let render = json!({"type":"bind","source":"./data","target":"/data","bind":{}});
        let mut changed = render.clone();
        changed["bind"]["create_host_path"] = json!(false);
        let short = json!("./data:/data");
        let check = |value: &Value, raw: &Value| {
            serde_json::from_value::<Mount>(value.clone())
                .unwrap()
                .check(raw)
        };
        assert_eq!(check(&render, &short).unwrap(), Some(true));
        assert_eq!(
            check(&render, &json!("./data:/data:rw")).unwrap(),
            Some(true)
        );
        assert!(check(&changed, &short).is_err());
        assert_eq!(check(&changed, &changed).unwrap(), Some(false));
        assert!(check(&render, &changed).is_err());
        assert_eq!(check(&render, &render).unwrap(), None);
        let mut omitted = render.clone();
        omitted.as_object_mut().unwrap().remove("bind");
        assert_eq!(check(&omitted, &omitted).unwrap(), None);
        assert!(check(&omitted, &short).is_err());
        assert!(check(&render, &omitted).is_err());
        let mut explicit = render.clone();
        explicit["bind"]["create_host_path"] = json!(true);
        assert_eq!(check(&render, &explicit).unwrap(), Some(true));
        let mut ro = render.clone();
        ro["read_only"] = json!(true);
        assert_eq!(check(&ro, &json!("./data:/data:ro")).unwrap(), Some(true));
        assert!(check(&ro, &short).is_err());
    }

    #[test]
    fn review_distinguishes_an_empty_bind_block_from_an_absent_block() {
        let mut raw = json!({"type":"bind", "source":"./data", "target":"/data"});
        for expected in [None, Some(true)] {
            if expected.is_some() {
                raw["bind"] = json!({});
            }
            let mut declarations = Declarations::default();
            declarations.file(None).unwrap();
            declarations
                .service("web", &serde_yaml_ng::to_value([&raw]).unwrap())
                .unwrap();
            let services = json!({"entry0":{"volumes":[raw]}, "service_web":{"volumes":[raw]}});
            let binds = declarations.verify(&services).unwrap();
            assert_eq!(binds[0].creation, expected);
        }
    }

    #[test]
    fn c8b_rejects_relabel_dynamic_and_changed_merged_mounts() {
        for spelling in [
            "./data:/data:z",
            "./data:/data:Z",
            "$DATA:/data",
            "./data:/data:ro,z",
            "~/data:/data",
        ] {
            assert!(precheck(&json!(spelling)).is_err());
        }
        let mut inputs = Declarations::default();
        inputs.file(None).unwrap();
        inputs
            .service("web", &serde_yaml_ng::from_str("['./data:/data']").unwrap())
            .unwrap();
        let mount = json!({"type":"bind","source":"./data","target":"/data","bind":{}});
        let original = json!({"entry0":{"volumes":[mount]},"service_web":{"volumes":[mount]}});
        assert_eq!(inputs.verify(&original).unwrap().len(), 1);
        for (field, change) in [
            ("bind", json!({"create_host_path":false})),
            ("source", json!("./other")),
            ("type", json!("volume")),
            ("target", json!("/other")),
            ("read_only", json!(true)),
            ("consistency", json!("cached")),
        ] {
            let mut changed = original.clone();
            changed["service_web"]["volumes"][0][field] = change;
            assert!(inputs.verify(&changed).is_err(), "{field}");
        }
    }
}
