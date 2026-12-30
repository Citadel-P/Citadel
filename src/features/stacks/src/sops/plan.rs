use super::{SopsConfig, SopsFile, SopsInput, SopsReview, document, encrypted};
use crate::{
    StackApplySource, StackError, StackSpec,
    files::{compose_base, compose_document, env_files, resolve_file},
    validation,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

type Names = BTreeSet<String>;

pub(crate) struct Plan {
    pub review: SopsReview,
    pub selected: Vec<SelectedFile>,
    project_keys: Names,
}

pub(crate) struct SelectedFile {
    pub source: usize,
    pub row: usize,
    pub keys: Names,
}

// The captured files and persisted selectors always keep their original names.
// Rename in the disposable operation copy before ordinary missing-file checks.
pub(crate) fn map_files(
    source: &mut StackApplySource,
    mappings: &[SopsFile],
) -> Result<(), StackError> {
    SopsFile::validate(mappings)?;
    for item in mappings {
        let logical = item.logical();
        if logical == item.path {
            continue;
        }
        if source
            .files
            .iter()
            .any(|f| crate::files::overlaps(logical, &f.relative_path))
        {
            return Err(validation(
                "The SOPS destination already exists. Remove the competing file or change the mapping.",
            ));
        }
        let input = source
            .files
            .iter_mut()
            .find(|f| f.relative_path == item.path)
            .ok_or_else(|| validation("The selected SOPS file is missing."))?;
        input.relative_path = logical.to_owned();
        for path in &mut source.env_file_paths {
            if *path == item.path {
                *path = logical.to_owned();
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Usage {
    services: Names,
    project: bool,
    required: bool,
}

fn referenced(text: &str, keys: &Names) -> Names {
    // Includes short $VAR, nested defaults and mandatory expressions.
    text.split('$')
        .skip(1)
        .filter_map(|s| {
            let name = s
                .trim_start_matches('{')
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()?;
            keys.get(name).cloned()
        })
        .collect()
}

// Compose consumes each $$ as a literal dollar. Keep dotenv checks separate
// since those files have their own quoting and interpolation rules.
fn compose_references(text: &str, keys: &Names) -> Names {
    text.split("$$")
        .flat_map(|part| referenced(part, keys))
        .collect()
}

fn review_revision(
    source: &StackApplySource,
    spec: &StackSpec,
    uses: &BTreeMap<String, Usage>,
) -> Result<String, StackError> {
    if let StackSpec::Host {
        snapshot: Some(disk),
        ..
    } = spec
    {
        return Ok(disk.review_revision());
    }
    // A Git commit does not cover private attachments or the order in which
    // Compose reads the selected files. Ignore unrelated monorepo contents.
    let inputs = source
        .files
        .iter()
        .filter(|f| {
            uses.contains_key(&f.relative_path) || source.compose_paths.contains(&f.relative_path)
        })
        .map(|f| {
            (
                &f.relative_path,
                <[u8; 32]>::from(Sha256::digest(&f.content)),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let selection = serde_json::to_string(&(
        &source.resolved_commit_sha,
        &source.working_directory,
        &source.compose_paths,
        &source.env_file_paths,
        &spec.common().env_file_path,
        spec.common().sops.as_ref().map(|c| &c.files),
        inputs,
    ))
    .map_err(|_| unsafe_input())?;
    Ok(crate::compose_digest(&[selection]))
}

fn unsafe_input() -> StackError {
    validation(
        "Use SOPS values only in service environment variables. Check file references and secret consumers.",
    )
}

fn declared(
    source: &StackApplySource,
    config: Option<&SopsConfig>,
    strict: bool,
) -> Result<(BTreeMap<String, Usage>, Vec<Value>), StackError> {
    let strict = strict && config.is_some();
    let mut uses = BTreeMap::<String, Usage>::new();
    for path in &source.env_file_paths {
        let item = uses.entry(path.clone()).or_default();
        item.project = true;
        item.required = true;
    }
    let base = compose_base(source);
    let mut docs = vec![];
    for path in &source.compose_paths {
        let (_, doc) = compose_document(source, path)?;
        if strict && doc.get("include").is_some() {
            return Err(unsafe_input());
        }
        for (name, service) in doc["services"].as_mapping().into_iter().flatten() {
            let name = name.as_str().ok_or_else(unsafe_input)?;
            if strict
                && ["extends", "build", "label_file"]
                    .iter()
                    .any(|k| service.get(*k).is_some())
            {
                return Err(unsafe_input());
            }
            if let Some(raw) = service.get("env_file") {
                if strict && matches!(raw, serde_yaml_ng::Value::Tagged(_)) {
                    return Err(unsafe_input());
                }
                for entry in env_files(raw, base) {
                    let Some(input) = entry else {
                        if strict {
                            return Err(unsafe_input());
                        }
                        continue;
                    };
                    let item = uses.entry(input.resolved).or_default();
                    item.required |= input.required;
                    item.services.insert(name.to_owned());
                }
            }
        }
        if config.is_some() {
            docs.push(serde_json::to_value(doc).map_err(|_| unsafe_input())?);
        }
    }
    Ok((uses, docs))
}

fn consumers(
    docs: Vec<Value>,
    keys: &Names,
    protected: &[SopsFile],
    base: &str,
) -> Result<BTreeSet<(String, String, String)>, StackError> {
    let mut usages = BTreeSet::new();
    for mut doc in docs {
        for kind in ["configs", "secrets"] {
            for object in doc[kind].as_object().into_iter().flatten().map(|(_, v)| v) {
                if object.get("environment").is_some() {
                    return Err(unsafe_input());
                }
                if let Some(file) = object["file"].as_str() {
                    check_mount(file, protected, base)?;
                }
            }
        }
        if let Some(services) = doc.get_mut("services").and_then(Value::as_object_mut) {
            for (name, service) in services {
                for volume in service["volumes"].as_array().into_iter().flatten() {
                    let path = volume
                        .as_str()
                        .and_then(|s| s.split_once(':').map(|(p, _)| p))
                        .or_else(|| volume["source"].as_str());
                    if let Some(path) = path {
                        check_mount(path, protected, base)?
                    }
                }
                let Some(env) = service
                    .as_object_mut()
                    .and_then(|s| s.remove("environment"))
                else {
                    continue;
                };
                let mut record = |key: &str, value: Option<&str>| -> Result<(), StackError> {
                    if key.contains('$') {
                        return Err(unsafe_input());
                    }
                    let used = value.map_or_else(
                        || keys.get(key).cloned().into_iter().collect(),
                        |s| compose_references(s, keys),
                    );
                    for var in used {
                        usages.insert((name.clone(), key.to_owned(), var));
                    }
                    Ok(())
                };
                match env {
                    Value::Object(vars) => {
                        for (k, v) in vars {
                            match v {
                                Value::Null => record(&k, None)?,
                                Value::String(value) => record(&k, Some(&value))?,
                                Value::Bool(_) | Value::Number(_) => (),
                                _ => return Err(unsafe_input()),
                            }
                        }
                    }
                    Value::Array(vars) => {
                        for var in vars {
                            let s = var.as_str().ok_or_else(unsafe_input)?;
                            let (key, value) =
                                s.split_once('=').map_or((s, None), |(k, v)| (k, Some(v)));
                            record(key, value)?;
                        }
                    }
                    Value::Null => (),
                    _ => return Err(unsafe_input()),
                }
            }
        }
        if !compose_references(&doc.to_string(), keys).is_empty() {
            return Err(unsafe_input());
        }
    }
    Ok(usages)
}

fn check_mount(path: &str, protected: &[SopsFile], base: &str) -> Result<(), StackError> {
    if path.contains('$')
        || resolve_file(base, path).is_some_and(|p| {
            p.is_empty()
                || protected.iter().any(|f| {
                    crate::files::overlaps(&p, &f.path) || crate::files::overlaps(&p, f.logical())
                })
        })
    {
        return Err(unsafe_input());
    }
    Ok(())
}

impl Plan {
    /// Additional Git blobs needed after reading Compose and project inputs.
    pub(crate) fn service_paths(source: &StackApplySource) -> Result<Vec<String>, StackError> {
        let (uses, _) = declared(source, None, false)?;
        Ok(uses
            .into_iter()
            .filter(|(path, usage)| !usage.project && !source.compose_paths.contains(path))
            .map(|(path, _)| path)
            .collect())
    }

    // Discovery may attribute existing Compose references, but only to the
    // selection already approved on this Stack. It never issues an approval.
    pub(crate) fn into_discovery(mut self, saved_approval: Option<String>) -> SopsReview {
        let approval = self.review.approval.take();
        if saved_approval.is_none() || saved_approval != approval {
            for file in &mut self.review.files {
                file.referenced_names = None;
            }
        }
        self.review
    }

    pub fn check_plain(&self, bytes: &[u8], keys: &Names) -> Result<(), StackError> {
        document::check_plain(bytes, keys)?;
        // A service file must not indirectly consume a protected project
        // variable outside the explicitly reviewed Compose destinations.
        if !referenced(
            std::str::from_utf8(bytes).map_err(|_| unsafe_input())?,
            &self.project_keys,
        )
        .is_empty()
        {
            return Err(unsafe_input());
        }
        Ok(())
    }

    pub fn read(
        source: &StackApplySource,
        spec: &StackSpec,
        strict: bool,
    ) -> Result<Self, StackError> {
        let config = spec.common().sops.as_ref();
        let protected = config.map_or(&[][..], |c| c.files.as_slice());
        let (uses, docs) = declared(source, config, strict)?;
        let generated = crate::files::generated_env_path(source, spec)?;
        let revision = review_revision(source, spec, &uses)?;
        let mut selected = vec![];
        let mut rows = vec![];
        let mut signing = vec![];
        let mut project_keys = Names::new();
        let mut regular = vec![];
        for (logical, usage) in uses {
            // This service input is staged later, never read from the project.
            // Host inputs must already exist in the captured revision.
            if source.host.is_none() && !usage.project && generated.as_deref() == Some(&logical) {
                continue;
            }
            let item = protected.iter().find(|p| p.logical() == logical);
            let path = item.map_or(&logical, |p| &p.path);
            let file = source.files.iter().position(|f| f.relative_path == logical);
            let bytes = file.map(|i| source.files[i].content.as_slice());
            let enc = bytes
                .and_then(|b| std::str::from_utf8(b).ok())
                .is_some_and(encrypted);
            if strict
                && (enc != item.is_some() || (config.is_some() && usage.required && file.is_none()))
            {
                return Err(validation(
                    "A protected environment file is missing, unconfigured or no longer encrypted. Review SOPS files before continuing.",
                ));
            }
            let role = match (usage.project, usage.services.is_empty()) {
                (true, false) => "both",
                (true, true) => "project",
                _ => "env_file",
            };
            if let (Some(i), true, Some(_)) = (file, enc, item) {
                let info = document::inspect(&source.files[i].content)?;
                if usage.project {
                    if info
                        .keys
                        .iter()
                        .any(|k| crate::environment::reserved_cli_key(k))
                    {
                        return Err(unsafe_input());
                    }
                    project_keys.extend(info.keys.iter().cloned());
                }
                signing.push((
                    logical.clone(),
                    role,
                    usage.services.clone(),
                    info.recipients,
                ));
                selected.push(SelectedFile {
                    source: i,
                    row: rows.len(),
                    keys: info.keys,
                });
            } else if let Some(i) = file {
                regular.push((i, usage.project));
            }
            rows.push(SopsInput {
                path: path.clone(),
                role: role.into(),
                services: usage.services.into_iter().collect(),
                names: vec![],
                referenced_names: None,
                required: usage.required,
                missing: file.is_none(),
                encrypted: enc,
            });
        }
        // Unlike unrelated repository files, every encrypted attachment was
        // explicitly supplied for this Stack, even if it is not referenced.
        if strict
            && spec.common().files.iter().flatten().any(|file| {
                file.content.as_deref().is_some_and(encrypted)
                    && !resolve_file(&source.working_directory, &file.path)
                        .is_some_and(|path| protected.iter().any(|item| item.path == path))
            })
        {
            return Err(validation(
                "Connect each encrypted attachment to SOPS and use it for project interpolation or a service env_file.",
            ));
        }
        if strict && selected.len() != protected.len() {
            return Err(validation(
                "A selected SOPS file is unused. Review its project or service mapping.",
            ));
        }
        let approval = if let Some(SopsConfig { credential_id, .. }) = config {
            for (index, project) in regular {
                let text = std::str::from_utf8(&source.files[index].content)
                    .map_err(|_| unsafe_input())?;
                if (project && crate::environment::has_cli_settings(text))
                    || !referenced(text, &project_keys).is_empty()
                {
                    return Err(unsafe_input());
                }
            }
            let consumers = consumers(docs, &project_keys, protected, compose_base(source))?;
            for file in &selected {
                let row = &mut rows[file.row];
                if row.role == "env_file" {
                    continue;
                }
                let mut references = Names::new();
                for (service, _, key) in &consumers {
                    if file.keys.contains(key) {
                        row.services.push(service.clone());
                        if !strict {
                            references.insert(key.clone());
                        }
                    }
                }
                if !strict {
                    row.referenced_names = Some(references.into_iter().collect());
                }
                row.services.sort();
                row.services.dedup();
            }
            let proof = serde_json::to_string(&(
                credential_id,
                protected,
                signing,
                consumers,
                &source.env_file_paths,
            ))
            .map_err(|_| unsafe_input())?;
            credential_id.map(|_| crate::compose_digest(&[proof]))
        } else {
            None
        };
        let needs_review = config.is_some_and(|c| c.approval != approval);
        Ok(Self {
            review: SopsReview {
                revision,
                files: rows,
                approval,
                needs_review,
            },
            selected,
            project_keys,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StackSourceFile;
    use serde_json::json;
    use uuid::Uuid;

    fn fixture() -> (StackApplySource, StackSpec) {
        let compose = r#"services:
  api:
    image: test
    env_file: [./api.env, ./api.env, {path: missing.env, required: false}]
    environment:
      DATABASE_PASSWORD: "${DB_PASSWORD:?required}"
      MODE: production
"#;
        let doc = "sops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,...]\n";
        let spec:StackSpec=serde_json::from_value(json!({
            "$type":"Git", "gitRepoId":Uuid::now_v7(),"branch":"main","composePaths":["compose.yaml"],
            "sops":{"credentialId":Uuid::now_v7(),"files":[{"path":"secrets.enc.env"},{"path":"api.enc.env","useAs":"api.env"}]}
        })).unwrap();
        let source = StackApplySource {
            host: None,
            private_environment: false,
            protected_dotenv: false,
            generated_env_path: None,
            compose_paths: vec!["compose.yaml".into()],
            env_file_paths: vec!["defaults.env".into(), "secrets.enc.env".into()],
            working_directory: ".".into(),
            resolved_commit_sha: Some("a".repeat(40)),
            config_volumes: Default::default(),
            labels_override_path: None,
            files: [
                ("compose.yaml", compose.into()),
                ("defaults.env", "MODE=dev".to_owned()),
                (
                    "secrets.enc.env",
                    format!("DB_PASSWORD=ENC[AES256_GCM,...]\n{doc}"),
                ),
                (
                    "api.enc.env",
                    format!("API_TOKEN=ENC[AES256_GCM,...]\n{doc}"),
                ),
            ]
            .into_iter()
            .map(|(path, text)| StackSourceFile {
                relative_path: path.into(),
                content: text.into_bytes(),
            })
            .collect(),
        };
        (source, spec)
    }

    #[test]
    fn host_aliases_are_derived_only_from_the_saved_file_selection() {
        let mut spec: StackSpec = serde_json::from_value(json!({
            "$type": "Host", "projectName": "api",
            "host": {"directory":"/srv/api","composePaths":["compose.yaml"],"target":"verified",
                     "sopsFiles":[{"path":"stale.env","useAs":"other.env"}]},
            "sops":{"files":[{"path":"real.enc.env","useAs":"service.env"},{"path":".env"}]}
        }))
        .unwrap();
        spec.derive_host_mappings();
        spec.validate().unwrap();
        let stored = spec.to_storage_value().unwrap();
        assert!(stored["Host"].get("SopsFiles").is_none());
        let mut restored = StackSpec::from_storage_value(stored).unwrap();
        assert_eq!(spec, restored);
        let StackSpec::Host { host, .. } = &restored else {
            unreachable!()
        };
        assert_eq!(host.physical_input("service.env"), "real.enc.env");
        assert_eq!(host.physical_input("other.env"), "other.env");
        restored.common_mut().sops = None;
        restored.derive_host_mappings();
        let StackSpec::Host { host, .. } = restored else {
            unreachable!()
        };
        assert!(host.sops_files.is_empty());
    }

    #[test]
    fn ordinary_and_encrypted_inputs_use_the_same_nested_merges_and_relative_paths() {
        let (mut source, spec) = fixture();
        source.compose_paths[0] = "app/compose.yml".into();
        source.files[0].relative_path = source.compose_paths[0].clone();
        source.files[0].content = br#"x-env: &env
  env_file: [{path: ../api.env}, {path: missing.env, required: false}]
x-base: &base
  <<: *env
  image: demo
services:
  api:
    <<: *base
"#
        .to_vec();
        crate::files::stage_inputs(&mut source, &spec).unwrap();
        let plan = Plan::read(&source, &spec, true).unwrap();
        let files = plan.review.files;
        assert!(
            files
                .iter()
                .any(|f| f.path == "api.enc.env" && f.required && f.services == ["api"])
        );
        assert!(
            files
                .iter()
                .any(|f| f.path == "app/missing.env" && f.missing && !f.required)
        );
    }

    #[test]
    fn generated_bindings_satisfy_only_the_declared_service_file() {
        let (mut source, mut spec) = fixture();
        map_files(&mut source, &spec.common().sops.as_ref().unwrap().files).unwrap();
        source.working_directory = "./app/".into();
        let text = String::from_utf8(source.files[0].content.clone()).unwrap();
        source.files[0].content = text
            .replace("./api.env, ./api.env", "./api.env, ./app/bindings.env")
            .into_bytes();
        assert!(Plan::read(&source, &spec, true).is_err());
        spec.common_mut().env_file_path = Some("./bindings.env".into());
        for strict in [false, true] {
            let plan = Plan::read(&source, &spec, strict).unwrap();
            assert_eq!(plan.selected.len(), 2);
            assert!(
                plan.review
                    .files
                    .iter()
                    .all(|f| f.path != "app/bindings.env")
            );
        }
        source.env_file_paths.push("app/bindings.env".into());
        assert!(Plan::read(&source, &spec, true).is_err());
        source.env_file_paths.pop();
        source.host = Some(Default::default());
        assert!(Plan::read(&source, &spec, true).is_err());
    }

    #[test]
    fn generated_bindings_cannot_replace_mapped_or_existing_files() {
        let (mut source, mut spec) = fixture();
        map_files(&mut source, &spec.common().sops.as_ref().unwrap().files).unwrap();
        for path in ["api.env", "./api.enc.env", "defaults.env", "api.env/nested"] {
            spec.common_mut().env_file_path = Some(path.into());
            assert!(Plan::read(&source, &spec, true).is_err());
        }
    }

    #[test]
    fn unbound_files_require_a_valid_plan_but_never_issue_approval() {
        let (mut source, mut spec) = fixture();
        spec.common_mut().sops.as_mut().unwrap().credential_id = None;
        let pending: StackSpec =
            serde_json::from_value(serde_json::to_value(&spec).unwrap()).unwrap();
        assert!(pending.needs_sops_credential());
        pending.validate_sops().unwrap();
        map_files(&mut source, &pending.common().sops.as_ref().unwrap().files).unwrap();
        let review = Plan::read(&source, &pending, true).unwrap().review;
        assert!(review.approval.is_none());
        assert_eq!(review.files.iter().filter(|f| f.encrypted).count(), 2);
        let config = spec.common_mut().sops.as_mut().unwrap();
        assert!(config.credential().is_err());
        config.approval = Some("old".into());
        assert!(spec.validate_sops().is_err());
        let config = spec.common_mut().sops.as_mut().unwrap();
        config.approval = None;
        config.files.pop();
        assert!(Plan::read(&source, &spec, true).is_err());
    }

    #[test]
    fn actions_cannot_connect_sops_on_create_or_import() {
        let (_, mut spec) = fixture();
        let actor = citadel_primitives::ActorId::new(Uuid::now_v7());
        let action = crate::StackCaller::Action {
            actor,
            run: Uuid::now_v7(),
        };
        assert!(matches!(
            action.authorize_new_source(&spec),
            Err(StackError::Forbidden)
        ));
        assert!(
            crate::StackCaller::Principal(actor)
                .authorize_new_source(&spec)
                .is_ok()
        );
        spec.common_mut().sops = None;
        assert!(action.authorize_new_source(&spec).is_ok());
    }

    #[test]
    fn discovery_only_attributes_already_approved_compose_references() {
        let (mut source, mut spec) = fixture();
        map_files(&mut source, &spec.common().sops.as_ref().unwrap().files).unwrap();
        source.files[2]
            .content
            .extend_from_slice(b"UNUSED=ENC[AES256_GCM,...]\n");
        let approval = Plan::read(&source, &spec, true).unwrap().review.approval;
        spec.common_mut().sops.as_mut().unwrap().approval = approval.clone();
        let discover = |source: &StackApplySource, saved| {
            Plan::read(source, &spec, false)
                .unwrap()
                .into_discovery(saved)
        };
        let review = discover(&source, approval.clone());
        assert!(review.approval.is_none());
        assert!(review.files.iter().all(|f| f.names.is_empty()));
        for file in &review.files {
            if file.path == "secrets.enc.env" {
                assert_eq!(file.referenced_names.as_ref().unwrap(), &["DB_PASSWORD"]);
            } else {
                assert!(file.referenced_names.is_none());
            }
        }
        // A request can't supply its own approval, or reuse one after changing consumers.
        assert!(
            discover(&source, None)
                .files
                .iter()
                .all(|f| f.referenced_names.is_none())
        );
        let text = String::from_utf8(source.files[0].content.clone()).unwrap();
        source.files[0].content = text.replace("api:", "worker:").into_bytes();
        let changed = discover(&source, approval);
        assert!(changed.needs_review);
        assert!(changed.files.iter().all(|f| f.referenced_names.is_none()));
    }

    #[test]
    fn sops_maps_before_validation_and_approves_only_the_reviewed_consumers() {
        let (original, mut spec) = fixture();
        let mut source = original.clone();
        let config = spec.common().sops.as_ref().unwrap();
        map_files(&mut source, &config.files).unwrap();
        let plan = Plan::read(&source, &spec, true).unwrap();
        assert_eq!(plan.selected.len(), 2);
        assert!(plan.review.files.iter().all(|row| row.names.is_empty()));
        assert!(
            plan.review
                .files
                .iter()
                .filter(|row| row.encrypted)
                .all(|row| row.services == ["api"])
        );
        assert_eq!(source.env_file_paths, ["defaults.env", "secrets.enc.env"]);
        assert_eq!(original.files[3].relative_path, "api.enc.env");
        assert_eq!(source.files[3].relative_path, "api.env");
        spec.common_mut().sops.as_mut().unwrap().approval = plan.review.approval;
        let saved = StackSpec::from_storage_value(spec.to_storage_value().unwrap()).unwrap();
        assert!(
            !Plan::read(&source, &saved, true)
                .unwrap()
                .review
                .needs_review
        );
        let text = String::from_utf8(source.files[0].content.clone()).unwrap();
        source.files[0].content = text.replace("api:", "worker:").into_bytes();
        assert!(
            Plan::read(&source, &saved, true)
                .unwrap()
                .review
                .needs_review
        );
        for replacement in [
            "image: ${DB_PASSWORD}",
            "volumes: ['./api.env:/data']",
            "build: .",
            "label_file: api.env",
        ] {
            source.files[0].content = text.replace("image: test", replacement).into_bytes();
            assert!(Plan::read(&source, &saved, true).is_err());
        }
    }

    #[test]
    fn review_pins_selected_inputs_even_at_the_same_commit() {
        let (mut source, spec) = fixture();
        map_files(&mut source, &spec.common().sops.as_ref().unwrap().files).unwrap();
        let revision = |s: &StackApplySource| Plan::read(s, &spec, true).unwrap().review.revision;
        let first = revision(&source);
        source.files.push(StackSourceFile {
            relative_path: "other/unused.env".into(),
            content: b"UNUSED=fixture".to_vec(),
        });
        source.files.reverse();
        assert_eq!(first, revision(&source));
        source.env_file_paths.reverse();
        assert_ne!(first, revision(&source));
        source.env_file_paths.reverse();
        source
            .files
            .iter_mut()
            .find(|f| f.relative_path == "api.env")
            .unwrap()
            .content
            .extend_from_slice(b"# new attachment\n");
        assert_ne!(first, revision(&source));
    }

    #[test]
    fn unused_encrypted_uploads_require_a_mapping_but_other_repo_files_do_not() {
        let (mut source, mut spec) = fixture();
        map_files(&mut source, &spec.common().sops.as_ref().unwrap().files).unwrap();
        let bytes = source.files[3].content.clone();
        source.files.push(StackSourceFile {
            relative_path: "other/unused.env".into(),
            content: bytes.clone(),
        });
        assert!(Plan::read(&source, &spec, true).is_ok());
        spec.common_mut().files = Some(vec![crate::files::StackFile {
            path: "extra.env".into(),
            kind: crate::files::FileKind::Environment,
            project: false,
            content: Some(String::from_utf8(bytes).unwrap()),
            revision: None,
            bindings: None,
        }]);
        crate::files::attach(&mut source, &spec).unwrap();
        assert!(Plan::read(&source, &spec, false).is_ok());
        assert!(Plan::read(&source, &spec, true).is_err());
    }

    #[test]
    fn compose_literals_do_not_consume_project_keys() {
        let keys = Names::from(["TOKEN".to_owned()]);
        let docs = vec![json!({"services": {"app": {
            "command": "echo $$TOKEN",
            "environment": {"TOKEN": false, "OTHER": "$${TOKEN}", "USED": "${A:-${TOKEN}}"}
        }}})];
        assert_eq!(
            consumers(docs, &keys, &[], "").unwrap(),
            BTreeSet::from([("app".to_owned(), "USED".to_owned(), "TOKEN".to_owned())])
        );
        for expression in ["$TOKEN", "$$$TOKEN", "${A:-${TOKEN}}"] {
            let docs = vec![json!({"services": {"app": {"command": expression}}})];
            assert!(consumers(docs, &keys, &[], "").is_err());
        }
    }

    #[test]
    fn protected_inputs_block_indirect_consumers_and_reserved_controls() {
        let (mut source, spec) = fixture();
        map_files(&mut source, &spec.common().sops.as_ref().unwrap().files).unwrap();
        let plan = Plan::read(&source, &spec, true).unwrap();
        let keys = Names::from(["MODE".to_owned()]);
        assert!(plan.check_plain(b"MODE=normal", &keys).is_ok());
        assert!(plan.check_plain(b"MODE=${DB_PASSWORD}", &keys).is_err());
        let defaults = source
            .files
            .iter_mut()
            .find(|f| f.relative_path == "defaults.env")
            .unwrap();
        defaults.content = b"export DOCKER_HOST=other".to_vec();
        assert!(Plan::read(&source, &spec, true).is_err());
        source.files[1].content = b"export\tCOMPOSE_FILE=other.yml".to_vec();
        assert!(Plan::read(&source, &spec, true).is_err());
    }

    #[test]
    fn sops_never_uses_an_unconfigured_or_competing_file() {
        let (mut source, mut spec) = fixture();
        let config = spec.common_mut().sops.take().unwrap();
        assert!(Plan::read(&source, &spec, true).is_err());
        source.files.push(StackSourceFile {
            relative_path: "api.env".into(),
            content: vec![],
        });
        assert!(map_files(&mut source, &config.files).is_err());
    }
}
