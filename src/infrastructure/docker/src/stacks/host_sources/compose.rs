//! Original inputs are mirrored once. Only the generated override is separate
//! from that tree. Never turn rendered JSON back into Compose input.
use super::plugin::Installed;
use citadel_execution::{ProcessLimits, ProcessRequest};
use citadel_stacks::{
    StackError,
    host::{Capture, HostModel, HostService, HostSpec, valid_selector},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

fn refused() -> StackError {
    StackError::Conflict("Cannot verify the complete Compose model. Check the selected files, environment and profiles with Compose 5.6.1.".into())
}
fn write(path: &Path, bytes: &[u8]) -> Result<(), StackError> {
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| refused())?;
    file.write_all(bytes).map_err(|_| refused())
}
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}
fn text(path: &Path) -> Result<String, StackError> {
    path.to_str().map(str::to_owned).ok_or_else(refused)
}

fn arguments(
    selection: &HostSpec,
    project: &Path,
    env: &[String],
) -> Result<Vec<String>, StackError> {
    let mut args = vec!["-p".into(), selection.project_name().into()];
    if selection.working_directory.is_some() {
        args.extend([
            "--project-directory".into(),
            text(&project.join(selection.base()))?,
        ]);
    }
    for profile in &selection.profiles {
        args.extend(["--profile".into(), profile.clone()]);
    }
    for path in env {
        args.extend(["--env-file".into(), text(&project.join(path))?]);
    }
    for path in &selection.compose_paths {
        args.extend(["-f".into(), text(&project.join(path))?]);
    }
    Ok(args)
}

fn clean_diagnostics(stderr: &[u8], args: &[String]) -> bool {
    let Ok(stderr) = std::str::from_utf8(stderr) else {
        return false;
    };
    stderr.lines().all(|line| {
        let Some((timestamp, message)) = line.strip_prefix("time=\"")
            .and_then(|line| line.split_once("\" level=warning msg=\"")) else { return false; };
        let Some(path) = message.strip_suffix(": the attribute `version` is obsolete, it will be ignored, please remove it to avoid potential confusion\"") else { return false; };
        chrono::DateTime::parse_from_rfc3339(timestamp).is_ok()
            && args.windows(2).any(|pair| pair[0] == "-f" && pair[1] == path)
    })
}

#[test]
fn legacy_diagnostic_is_tied_to_the_exact_selected_file() {
    let args = ["-f".to_string(), "/project/compose.yaml".to_string()];
    let version = r#"time="2026-12-27T12:09:05+01:00" level=warning msg="/project/compose.yaml: the attribute `version` is obsolete, it will be ignored, please remove it to avoid potential confusion""#;
    assert!(clean_diagnostics(version.as_bytes(), &args));
    assert!(!clean_diagnostics(version.as_bytes(), &[]));
    assert!(!clean_diagnostics(
        format!("{version}\nunknown warning").as_bytes(),
        &args
    ));
    assert!(!clean_diagnostics(
        format!("{version}\nThe TOKEN variable is not set. Defaulting to a blank string.")
            .as_bytes(),
        &args
    ));
}

async fn offline(
    plugin: &Installed,
    private: &super::staging::Stage,
    base: &Path,
    args: Vec<String>,
    cancel: &CancellationToken,
) -> Result<Zeroizing<Vec<u8>>, StackError> {
    plugin.recheck()?;
    let root = private.path();
    let req = ProcessRequest::new(plugin.path)
        .current_dir(base)
        .args(args.iter().cloned())
        .env("HOME", root)
        .env("DOCKER_CONFIG", root)
        .env(
            "DOCKER_HOST",
            format!("unix://{}/absent.sock", root.display()),
        )
        .env("PATH", "/usr/bin:/bin")
        .env("COMPOSE_DISABLE_ENV_FILE", "1")
        .limits(ProcessLimits {
            timeout: Duration::from_secs(4),
            maximum_stdout_bytes: 8 * 1024 * 1024,
            maximum_stderr_bytes: 64 * 1024,
            ..Default::default()
        });
    let out = citadel_processes::run_isolated(req, cancel, private.checked_lease()?)
        .await
        .map_err(|_| refused())?;
    let success = out.succeeded()
        && !out.stdout_truncated
        && !out.stderr_truncated
        && clean_diagnostics(&out.stderr, &args);
    let bytes = Zeroizing::new(out.stdout);
    drop(Zeroizing::new(out.stderr));
    plugin.recheck()?;
    if !success {
        return Err(refused());
    }
    Ok(bytes)
}

async fn supported(
    plugin: &Installed,
    private: &super::staging::Stage,
    base: &Path,
    cancel: &CancellationToken,
) -> Result<bool, StackError> {
    let version = offline(
        plugin,
        private,
        base,
        vec!["version".into(), "--short".into()],
        cancel,
    )
    .await?;
    Ok(std::str::from_utf8(&version).map_err(|_| refused())?.trim() == "5.6.1")
}

/// Discovery has no approved inputs. Use only a fresh empty directory.
/// Preview and execution each repeat this check against their own binary.
pub(super) async fn probe(cancel: &CancellationToken) -> Result<bool, StackError> {
    let plugin = Installed::resolve()?;
    let private = super::staging::Stage::new()?;
    supported(&plugin, &private, private.path(), cancel).await
}

pub(super) struct Invocation {
    plugin: Installed,
    private: super::staging::Stage,
    project: PathBuf,
    base: PathBuf,
    args: Vec<String>,
    cli: String,
    preview: bool,
}

impl Invocation {
    fn mirror(plugin: Installed, source: &Capture, host: &Path) -> Result<Self, StackError> {
        let mut private = super::staging::Stage::new()?;
        let project = private.path().join("project");
        let s = &source.selection;
        s.validate()?;
        let base = project.join(s.base());
        private.working_directory(&base)?;
        let mut files = BTreeMap::new();
        let mut total = 0usize;
        for input in &source.inputs {
            if !valid_selector(&input.path) {
                return Err(refused());
            }
            if let Some(previous) = files.insert(&input.path, &input.contents) {
                if previous != &input.contents {
                    return Err(refused());
                }
                continue;
            }
            if let Some(bytes) = input.contents.as_ref() {
                total = total.checked_add(bytes.len()).ok_or_else(refused)?;
                if total > 12 * 1024 * 1024 || files.len() > 512 {
                    return Err(refused());
                }
                let path = project.join(&input.path);
                std::fs::create_dir_all(path.parent().ok_or_else(refused)?)
                    .map_err(|_| refused())?;
                private.write(&path, bytes.as_bytes())?;
            } else if !input.optional {
                return Err(refused());
            }
        }
        let env: Vec<String> = s
            .project_env()
            .into_iter()
            .filter(|p| {
                source
                    .inputs
                    .iter()
                    .any(|i| i.role == "project" && i.path == *p && i.contents.is_some())
            })
            .collect();
        let args = arguments(s, &project, &env)?;
        let hostargs = arguments(s, host, &env)?;
        let cli = format!(
            "cd {} && COMPOSE_DISABLE_ENV_FILE=1 docker compose {} config --quiet",
            quote(&text(host)?),
            hostargs
                .iter()
                .map(|arg| quote(arg))
                .collect::<Vec<_>>()
                .join(" ")
        );
        Ok(Self {
            plugin,
            private,
            project,
            base,
            args,
            cli,
            preview: false,
        })
    }

    async fn run(
        &self,
        args: Vec<String>,
        cancel: &CancellationToken,
    ) -> Result<Zeroizing<Vec<u8>>, StackError> {
        offline(&self.plugin, &self.private, &self.base, args, cancel).await
    }

    pub(super) async fn up(
        &self,
        socket: &Path,
        registry: Option<&super::RegistryLogin>,
        rendered: &Value,
        cancel: &CancellationToken,
    ) -> Result<bool, StackError> {
        self.plugin.recheck()?;
        let root = self.private.path();
        if self.preview {
            return Err(refused());
        }
        // Never install credentials in the reusable render tree, a CLI
        // argument, or a location visible to a project-relative reference.
        let credentials = self.private.credentials()?;
        if let Some(login) = registry {
            use citadel_platforms::image_reference::{
                canonical_reference, qualify_reference, reference_host, registry_host,
            };
            let host = registry_host(&login.host);
            let mut used = false;
            for service in rendered["services"]
                .as_object()
                .ok_or_else(refused)?
                .values()
            {
                let image = service["image"].as_str().ok_or_else(refused)?;
                if reference_host(image) != host {
                    continue;
                }
                let canonical = canonical_reference(image);
                if qualify_reference(&host, login.namespace.as_deref(), &canonical).as_ref()
                    != Ok(&canonical)
                {
                    return Err(refused());
                }
                used |= service["pull_policy"] != "never";
            }
            if !used || login.auth.is_empty() || login.auth.len() > 65536 {
                return Err(refused());
            }
            let server = if host == "docker.io" {
                "https://index.docker.io/v1/"
            } else {
                host.as_str()
            };
            let config = BTreeMap::from([(
                "auths",
                BTreeMap::from([(server, BTreeMap::from([("auth", login.auth.as_str())]))]),
            )]);
            let bytes = Zeroizing::new(serde_json::to_vec(&config).map_err(|_| refused())?);
            write(&credentials.join("config.json"), &bytes)?;
        }
        let request = ProcessRequest::new(self.plugin.path)
            .current_dir(&self.base)
            .args(
                self.args
                    .iter()
                    .map(String::as_str)
                    .chain(["up", "-d", "--no-build"]),
            )
            .env("HOME", root)
            .env("DOCKER_CONFIG", credentials)
            .env("DOCKER_HOST", format!("unix://{}", text(socket)?))
            .env("PATH", "/usr/bin:/bin")
            .env("COMPOSE_DISABLE_ENV_FILE", "1")
            .limits(ProcessLimits {
                timeout: Duration::from_secs(120),
                maximum_stdout_bytes: 1024 * 1024,
                maximum_stderr_bytes: 1024 * 1024,
                ..Default::default()
            });
        let out = citadel_processes::run_isolated(request, cancel, self.private.checked_lease()?)
            .await
            .map_err(|_| refused())?;
        let success = out.succeeded();
        let complete = !out.stdout_truncated && !out.stderr_truncated && !cancel.is_cancelled();
        drop(Zeroizing::new(out.stdout));
        drop(Zeroizing::new(out.stderr));
        self.plugin.recheck()?;
        if !complete {
            return Err(refused());
        }
        Ok(success)
    }

    async fn hashes(
        &self,
        cancel: &CancellationToken,
    ) -> Result<BTreeMap<String, String>, StackError> {
        let bytes = self.config(&["--hash", "*"], cancel).await?;
        let mut hashes = BTreeMap::new();
        for line in std::str::from_utf8(&bytes).map_err(|_| refused())?.lines() {
            let (service, hash) = line.split_once(' ').ok_or_else(refused)?;
            if hash.len() != 64
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                || hashes
                    .insert(service.to_string(), hash.to_string())
                    .is_some()
            {
                return Err(refused());
            }
        }
        Ok(hashes)
    }
    async fn config(
        &self,
        flags: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Zeroizing<Vec<u8>>, StackError> {
        let mut args = self.args.clone();
        args.push("config".into());
        args.extend(flags.iter().map(|s| s.to_string()));
        self.run(args, cancel).await
    }

    /// One Compose render resolves presence and emptiness using the real
    /// ordered project env files. No project values enter the probe output.
    async fn unresolved(
        &mut self,
        required: &BTreeMap<String, bool>,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, StackError> {
        if required.is_empty() {
            return Err(refused());
        }
        let env = required
            .iter()
            .map(|(key, nonempty)| {
                let op = if *nonempty { ":+yes" } else { "+yes" };
                (key.clone(), format!("${{{key}{op}}}"))
            })
            .collect::<BTreeMap<_, _>>();
        let probe = json!({"services":{"probe":{"image":"probe","environment":env}}});
        let path = self.private.path().join("probe.yaml");
        self.private
            .write(&path, &serde_json::to_vec(&probe).map_err(|_| refused())?)?;
        let (options, remainder) = self.args.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(refused());
        }
        let mut args = options
            .iter()
            .filter(|pair| pair[0] != "-f" && pair[0] != "--profile")
            .flatten()
            .cloned()
            .collect::<Vec<_>>();
        args.extend([
            "-f".into(),
            text(&path)?,
            "config".into(),
            "--format".into(),
            "json".into(),
        ]);
        let model: Value =
            serde_json::from_slice(&self.run(args, cancel).await?).map_err(|_| refused())?;
        self.private.remove(&path)?;
        let mut missing = vec![];
        for key in required.keys() {
            match model["services"]["probe"]["environment"][key].as_str() {
                Some("") => missing.push(key.clone()),
                Some("yes") => (),
                _ => return Err(refused()),
            }
        }
        if missing.is_empty() {
            return Err(refused());
        }
        Ok(missing)
    }

    async fn render(&self, cancel: &CancellationToken) -> Result<Value, StackError> {
        serde_json::from_slice(&self.config(&["--format", "json"], cancel).await?)
            .map_err(|_| refused())
    }

    fn translate(
        &mut self,
        model: &mut Value,
        source: &Capture,
        host: &Path,
    ) -> Result<bool, StackError> {
        let mut overrides = json!({"services":{}});
        let mut changed = false;
        for binding in &source.selection.prebuilt {
            let service = model["services"]
                .get_mut(&binding.service)
                .ok_or_else(refused)?;
            if !service["image"].is_string() || service.get("build").is_some() {
                return Err(refused());
            }
            service["image"] = json!(binding.reference);
            overrides["services"][&binding.service]["image"] = json!(binding.reference);
            changed = true;
        }
        let mut translated_objects = BTreeSet::new();
        for proof in source.binds.iter().filter(|b| b.effective) {
            let Some((section, key)) = &proof.object else {
                continue;
            };
            if !matches!(section.as_str(), "configs" | "secrets")
                || !proof.read_only
                || proof.directory
                || proof.creation != Some(false)
            {
                return Err(refused());
            }
            let current = text(&self.project.join(&proof.source))?.replace('$', "$$");
            let path = text(&host.join(&proof.source))?.replace('$', "$$");
            if translated_objects.insert((section, key)) {
                if model[section][key]["file"] != current {
                    return Err(refused());
                }
                model[section][key]["file"] = json!(path);
                overrides[section][key] = json!({"file":path});
                changed = true;
            } else if model[section][key]["file"] != path {
                return Err(refused());
            }
        }
        let objects = json!({"configs":model["configs"],"secrets":model["secrets"]});
        for (name, service) in model["services"].as_object_mut().ok_or_else(refused)? {
            let mut required = source
                .binds
                .iter()
                .filter(|b| b.effective && b.service == *name)
                .map(|b| (&b.target, b))
                .collect::<BTreeMap<_, _>>();
            let mut mounts = vec![];
            let mut destinations: Vec<PathBuf> = vec![];
            for mount in super::objects::attachments(service, &objects)? {
                let target = mount["target"].as_str().ok_or_else(refused)?.to_owned();
                let proof = required.remove(&target).ok_or_else(refused)?;
                if !proof.object.as_ref().is_some_and(|(section, key)| {
                    mount["section"] == *section && mount["key"] == *key
                }) || destinations
                    .iter()
                    .any(|d| d.starts_with(&target) || Path::new(&target).starts_with(d))
                {
                    return Err(refused());
                }
                destinations.push(PathBuf::from(target));
            }
            for mount in service
                .get_mut("volumes")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let target = mount["target"].as_str().ok_or_else(refused)?.to_owned();
                if destinations
                    .iter()
                    .any(|d| d.starts_with(&target) || Path::new(&target).starts_with(d))
                {
                    return Err(refused());
                }
                destinations.push(PathBuf::from(&target));
                if mount["type"] == "volume" {
                    continue;
                }
                let proof = required.remove(&target).ok_or_else(refused)?;
                let expected = text(&self.project.join(&proof.source))?.replace('$', "$$");
                let creation = mount.get("bind").map(|v| {
                    v.get("create_host_path")
                        .and_then(Value::as_bool)
                        .unwrap_or(true)
                });
                if proof.object.is_some()
                    || mount["type"] != "bind"
                    || mount["source"] != expected
                    || mount["read_only"].as_bool().unwrap_or(false) != proof.read_only
                    || creation != proof.creation
                {
                    return Err(refused());
                }
                let path = text(&host.join(&proof.source))?.replace('$', "$$");
                mount["source"] = Value::String(path.clone());
                let mut translated = json!({"type":"bind","source":path,"target":target,"read_only":proof.read_only});
                if let Some(create) = proof.creation {
                    translated["bind"] = json!({"create_host_path":create});
                }
                mounts.push(translated);
            }
            if !required.is_empty() {
                return Err(refused());
            }
            if !mounts.is_empty() {
                overrides["services"][name]["volumes"] = json!(mounts);
                changed = true;
            }
        }
        if changed {
            let path = self.private.path().join("mounts.json");
            let bytes = serde_json::to_vec(&overrides).map_err(|_| refused())?;
            if source
                .inputs
                .iter()
                .filter_map(|i| i.contents.as_ref())
                .map(String::len)
                .sum::<usize>()
                + bytes.len()
                > 12 * 1024 * 1024
                || source.inputs.len() >= 512
            {
                return Err(refused());
            }
            self.private.write(&path, &bytes)?;
            self.args.extend(["-f".into(), text(&path)?]);
        }
        Ok(changed)
    }
}

pub(super) async fn evaluate(
    source: &Capture,
    host: &Path,
    cancel: &CancellationToken,
) -> Result<Option<HostModel>, StackError> {
    Ok(prepare(source, host, cancel)
        .await?
        .map(|(_, model, _)| model))
}

pub(super) async fn prepare(
    source: &Capture,
    host: &Path,
    cancel: &CancellationToken,
) -> Result<Option<(Invocation, HostModel, Value)>, StackError> {
    // Files-only links remain readable where full-project conformance has
    // not been established. They cannot supply model-based authority.
    let Ok(plugin) = Installed::resolve() else {
        return Ok(None);
    };
    let mut invocation = Invocation::mirror(plugin, source, host)?;
    if !supported(
        &invocation.plugin,
        &invocation.private,
        &invocation.base,
        cancel,
    )
    .await?
    {
        return Ok(None);
    }
    let super::bindings::Candidates {
        slots: mut consumers,
        blocked: mut excluded,
        required,
    } = super::bindings::candidates(source)?;
    let (mut expected, required_bindings) = match invocation.render(cancel).await {
        Ok(rendered) => (rendered, vec![]),
        Err(_) if !required.is_empty() => {
            let missing = invocation.unresolved(&required, cancel).await?;
            let mut values = markers(&consumers, "first");
            values.0.retain(|name, _| missing.contains(name));
            invocation.private_environment(&values, "required")?;
            (invocation.render(cancel).await?, missing)
        }
        Err(e) => return Err(e),
    };
    let requires_bindings = !required_bindings.is_empty();
    if !source.selection.profiles.is_empty() {
        let profiles = invocation.config(&["--profiles"], cancel).await?;
        let declared = std::str::from_utf8(&profiles)
            .map_err(|_| refused())?
            .lines()
            .collect::<BTreeSet<_>>();
        if source
            .selection
            .profiles
            .iter()
            .any(|name| !declared.contains(name.as_str()))
        {
            return Err(refused());
        }
    }
    // Only a generated override changes the invocation. In that case check
    // Compose's merged output against the exact permitted substitutions.
    if invocation.translate(&mut expected, source, host)? {
        let merged = invocation.render(cancel).await?;
        if merged != expected {
            return Err(refused());
        }
        expected = merged;
    }
    let model = expected;
    if model["name"] != source.selection.project_name() {
        return Err(refused());
    }
    consumers.retain(|var, slots| {
        let active = slots
            .iter()
            .all(|(name, key)| model["services"][name]["environment"].get(key).is_some());
        if !active {
            excluded.insert(var.to_ascii_lowercase());
        }
        active
    });
    if required_bindings
        .iter()
        .any(|key| !consumers.contains_key(key))
    {
        return Err(refused());
    }
    if !consumers.is_empty() {
        let mut expected = model.clone();
        for name in ["check-one", "check-two"] {
            let values = markers(&consumers, name);
            let len = invocation.args.len();
            invocation.private_environment(&values, name)?;
            let changed = invocation.render(cancel).await?;
            invocation.args.truncate(len);
            compare_destinations(&mut expected, &changed, &consumers, &values)?;
        }
    }
    invocation.preview = requires_bindings;
    let mut hashes = invocation.hashes(cancel).await?;
    let mut services = BTreeMap::new();
    for (name, service) in model["services"].as_object().ok_or_else(refused)? {
        let image = service["image"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.contains('$'))
            .ok_or_else(refused)?
            .to_owned();
        let replicas = service
            .get("scale")
            .or_else(|| service.pointer("/deploy/replicas"))
            .map_or(Some(1), Value::as_u64)
            .filter(|n| *n <= 1024)
            .ok_or_else(refused)? as u32;
        let config_hash = hashes.remove(name.as_str()).ok_or_else(refused)?.to_owned();
        services.insert(
            name.clone(),
            HostService {
                privileges: Some(
                    Sha256::digest(Zeroizing::new(
                        serde_json::to_vec(&[
                            &service["privileged"],
                            &service["user"],
                            &service["group_add"],
                            &service["read_only"],
                            &service["cap_add"],
                            &service["cap_drop"],
                            &service["security_opt"],
                            &service["sysctls"],
                            &service["devices"],
                            &service["userns_mode"],
                            &service["pid"],
                            &service["ipc"],
                        ])
                        .map_err(|_| refused())?,
                    ))
                    .into(),
                ),
                environment: service["environment"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|v| {
                            (
                                key.clone(),
                                citadel_stacks::host::HostDecision::literal(
                                    name,
                                    key,
                                    &v.replace("$$", "$"),
                                ),
                            )
                        })
                    })
                    .collect(),
                platform: service["platform"].as_str().map(str::to_owned),
                pull_policy: service["pull_policy"]
                    .as_str()
                    .unwrap_or("missing")
                    .to_owned(),
                anonymous_storage: service["volumes"].as_array().is_some_and(|mounts| {
                    mounts
                        .iter()
                        .any(|m| m["type"] == "volume" && !m["source"].is_string())
                }),
                image,
                replicas,
                config_hash,
            },
        );
    }
    if services.is_empty()
        || services.len() > 512
        || services.values().map(|s| s.replicas).sum::<u32>() > 512
        || !hashes.is_empty()
    {
        return Err(refused());
    }
    let digest = Sha256::digest(Zeroizing::new(
        serde_json::to_vec(&model).map_err(|_| refused())?,
    ))
    .into();
    let mut scope = model.clone();
    // The presence of an interpolation expression does not mean Citadel
    // will provide its value. Scope covers all fields except the values of
    // existing service environment keys. When a binding is attached the
    // deployment authorization additionally pins the full private model.
    {
        for service in scope["services"]
            .as_object_mut()
            .ok_or_else(refused)?
            .values_mut()
        {
            if let Some(environment) = service
                .get_mut("environment")
                .and_then(Value::as_object_mut)
            {
                for value in environment.values_mut() {
                    *value = Value::Null;
                }
            }
        }
    }
    let scope = Sha256::digest(Zeroizing::new(
        serde_json::to_vec(&scope).map_err(|_| refused())?,
    ))
    .into();
    let mut networks = BTreeMap::new();
    let mut volumes = BTreeMap::new();
    for field in ["networks", "volumes"] {
        for (key, resource) in model[field].as_object().into_iter().flatten() {
            let name = resource["name"].as_str().ok_or_else(refused)?;
            if name != format!("{}_{key}", source.selection.project_name())
                || resource["external"] == true
            {
                return Err(refused());
            }
            if field == "volumes" {
                volumes.insert(name.to_owned(), key.clone());
            } else {
                networks.insert(
                    name.to_owned(),
                    citadel_stacks::host::NetworkDefinition {
                        key: key.clone(),
                        internal: resource["internal"] == true,
                        attachable: resource["attachable"] == true,
                        ipv6: resource["enable_ipv6"] == true,
                    },
                );
            }
        }
    }
    let result = HostModel {
        networks,
        volumes,
        excluded_bindings: excluded.into_iter().collect(),
        scope,
        consumers,
        requires_bindings,
        required_bindings,
        version: "5.6.1".into(),
        executable: invocation.plugin.identity(),
        digest,
        services,
        cli: invocation.cli.clone(),
    };
    Ok(Some((invocation, result, model)))
}

use super::bindings::Consumers;
use citadel_stacks::host::HostValues;
fn markers(slots: &Consumers, name: &str) -> HostValues {
    HostValues(
        slots
            .keys()
            .enumerate()
            .map(|(i, k)| (k.clone(), format!("citadel-check-{name}-{i}")))
            .collect(),
    )
}
// Mutate only the expected slots. Admission and verification need the exact
// validated rendering, including the values Compose substituted.
fn compare_destinations(
    expected: &mut Value,
    rendered: &Value,
    consumers: &Consumers,
    values: &HostValues,
) -> Result<(), StackError> {
    for (name, value) in &values.0 {
        let escaped = value.replace('$', "$$");
        for (service, key) in consumers.get(name).ok_or_else(refused)? {
            let actual = &rendered["services"][service]["environment"][key];
            if actual.as_str() != Some(escaped.as_str()) {
                return Err(refused());
            }
            *expected["services"][service]["environment"]
                .get_mut(key)
                .ok_or_else(refused)? = actual.clone();
        }
    }
    if *rendered != *expected {
        return Err(refused());
    }
    Ok(())
}
#[test]
fn rendered_bindings_only_change_approved_environment_destinations() {
    let mut expected = json!({"services":{"web":{"environment":{"COLOR":"test"},"image":"app"}}});
    let slots = Consumers::from([("SHADE".into(), vec![("web".into(), "COLOR".into())])]);
    let values = HostValues(BTreeMap::from([("SHADE".into(), "navy$blue".into())]));
    let mut rendered = expected.clone();
    assert!(compare_destinations(&mut expected, &rendered, &slots, &values).is_err());
    rendered["services"]["web"]["environment"]["COLOR"] = json!("navy$$blue");
    compare_destinations(&mut expected, &rendered, &slots, &values).unwrap();
    assert_eq!(
        rendered["services"]["web"]["environment"]["COLOR"],
        "navy$$blue"
    );
    rendered["services"]["web"]["image"] = json!("changed");
    assert!(compare_destinations(&mut expected, &rendered, &slots, &values).is_err());
}
impl Invocation {
    fn private_environment(&mut self, values: &HostValues, name: &str) -> Result<(), StackError> {
        let path = self.private.path().join(name);
        let mut bytes = Zeroizing::new(String::new());
        for (key, value) in &values.0 {
            if value.contains('\0') || value.len() > 128 * 1024 {
                return Err(refused());
            }
            bytes.push_str(key);
            bytes.push('=');
            let encoded = Zeroizing::new(
                serde_json::to_string(&value.replace('$', "$$")).map_err(|_| refused())?,
            );
            bytes.push_str(&encoded);
            bytes.push('\n');
            if bytes.len() > 1024 * 1024 {
                return Err(refused());
            }
        }
        self.private.write(&path, bytes.as_bytes())?;
        self.args.extend(["--env-file".into(), text(&path)?]);
        Ok(())
    }
    pub(super) async fn authorize_values(
        &mut self,
        inputs: &mut Capture,
        mut expected: Value,
        values: HostValues,
        cancel: &CancellationToken,
    ) -> Result<Value, StackError> {
        let model = inputs.model.as_mut().ok_or_else(refused)?;
        if values.0.is_empty() {
            return if self.preview {
                Err(refused())
            } else {
                Ok(expected)
            };
        }
        if values
            .0
            .keys()
            .any(|key| !model.consumers.contains_key(key))
        {
            return Err(refused());
        }
        if self.preview {
            if model.required_bindings.is_empty()
                || model
                    .required_bindings
                    .iter()
                    .any(|name| !values.0.contains_key(name))
            {
                return Err(refused());
            }
            let marker = text(&self.private.path().join("required"))?;
            let index = self
                .args
                .iter()
                .position(|a| a == &marker)
                .ok_or_else(refused)?;
            if index == 0 || self.args[index - 1] != "--env-file" {
                return Err(refused());
            }
            self.args.drain(index - 1..=index);
            self.private.remove(Path::new(&marker))?;
        }
        self.private_environment(&values, "environment")?;
        let rendered = self.render(cancel).await?;
        compare_destinations(&mut expected, &rendered, &model.consumers, &values)?;
        let mut hashes = self.hashes(cancel).await?;
        for (name, service) in &mut model.services {
            service.config_hash = hashes.remove(name).ok_or_else(refused)?;
        }
        if !hashes.is_empty() {
            return Err(refused());
        }
        self.preview = false;
        Ok(rendered)
    }
}
