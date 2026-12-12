//! A stopped container lets Docker copy a single file to a daemon-local
//! volume without running code from the image or binding any host directory.
use super::*;
use crate::client::{ApiVersion, DockerError, projection::VolumeCreateOptions};
use sha2::{Digest, Sha256};

fn failure() -> StackError {
    StackError::Validation("Could not verify a managed config file. Check Docker volume access and subpath support before retrying.".into())
}
// Record only newly verified volumes created by this attempt. A failed
// preflight may discard these until the workload mutation is submitted.
#[derive(Default)]
pub(crate) struct PreparedVolumes(Vec<(String, String)>);

impl PreparedVolumes {
    pub(super) fn submitted(&mut self) {
        self.0.clear();
    }

    pub(crate) async fn discard(self, client: &crate::client::DockerClient) {
        for (name, nonce) in self.0 {
            if discard_failed_write(client, &name, &nonce).await.is_ok()
                && let Ok(Some(writer)) = Writer::interrupted(&name, &nonce)
            {
                let _ = writer.finish();
            }
        }
    }
}

pub(super) async fn prepare(
    prepared: &mut PreparedVolumes,
    runtime: &LocalStackApply,
    source: &StackApplySource,
    root: &Path,
    cancel: &CancellationToken,
) -> Result<(), StackError> {
    if source.config_volumes.is_empty() {
        return Ok(());
    }
    if runtime.orchestration != StackOrchestrationMode::DockerCompose
        || runtime.pre_deploy.is_some()
        || !runtime.admission.storage.allows(true)
    {
        return Err(failure());
    }
    if runtime
        .client
        .negotiated_version()
        .await
        .map_err(|_| failure())?
        < ApiVersion::new(1, 45)
    {
        return Err(StackError::Validation(
            "Managed config files require Docker Engine API 1.45 or newer.".into(),
        ));
    }
    let image = runtime
        .client
        .list_images()
        .await
        .map_err(|_| failure())?
        .into_iter()
        .next()
        .ok_or_else(|| {
            StackError::Validation(
                "Pull an image on this Platform before staging config files.".into(),
            )
        })?;
    for (path, name) in &source.config_volumes {
        if cancel.is_cancelled() {
            return Err(StackError::Cancelled);
        }
        let (owner, revision) = name
            .strip_prefix("citadel-file-")
            .and_then(|v| v.split_once('-'))
            .ok_or_else(failure)?;
        if owner.len() != 32
            || revision.len() != 32
            || !owner
                .bytes()
                .chain(revision.bytes())
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(failure());
        }
        let path = resolve_staged_path(root, path)?;
        let content = environment::read_source(&path, 500 * 1024).await?;
        prepare_file(prepared, &runtime.client, &image.id, name, &content, cancel).await?;
    }
    Ok(())
}

// A Docker label alone cannot distinguish an interrupted copy from a verified
// volume. Keep a local proof until verification succeeds. Dropping the future
// (or exiting) releases the file lock without needing a detached cleanup task.
struct Writer {
    nonce: String,
    path: PathBuf,
    _lock: std::fs::File,
}

impl Writer {
    fn nonce(name: &str, proof: &[u8]) -> String {
        Sha256::new()
            .chain_update(name)
            .chain_update(proof)
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn new(name: &str) -> Result<Self, StackError> {
        use std::io::Write;
        let mut proof = [0; 32];
        getrandom::fill(&mut proof).map_err(|_| failure())?;
        let nonce = Self::nonce(name, &proof);
        let path = std::env::temp_dir().join(format!("citadel-stage-{nonce}"));
        let mut lock = tempfile::NamedTempFile::new().map_err(runtime_io)?;
        lock.as_file().try_lock().map_err(|_| failure())?;
        lock.write_all(&proof).map_err(runtime_io)?;
        let lock = lock.persist_noclobber(&path).map_err(|_| failure())?;
        Ok(Self {
            nonce,
            path,
            _lock: lock,
        })
    }

    fn interrupted(name: &str, nonce: &str) -> Result<Option<Self>, StackError> {
        use std::io::Read;
        if nonce.len() != 64 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let path = std::env::temp_dir().join(format!("citadel-stage-{nonce}"));
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Ok(meta) if meta.is_file() && meta.len() == 32 => (),
            _ => return Err(failure()),
        }
        let mut lock = std::fs::File::open(&path).map_err(runtime_io)?;
        lock.try_lock().map_err(|_| failure())?;
        let mut proof = [0; 32];
        lock.read_exact(&mut proof).map_err(runtime_io)?;
        if Self::nonce(name, &proof) != nonce {
            return Err(failure());
        }
        Ok(Some(Self {
            nonce: nonce.to_owned(),
            path,
            _lock: lock,
        }))
    }

    fn finish(self) -> Result<(), StackError> {
        std::fs::remove_file(self.path).map_err(runtime_io)
    }

    async fn remove_helper(
        &self,
        client: &crate::client::DockerClient,
        name: &str,
    ) -> Result<(), StackError> {
        let stage = format!("citadel-stage-{}", self.nonce);
        match client.inspect_container(&stage).await {
            Ok(c)
                if c.name == format!("/{stage}")
                    && c.state.status == "created"
                    && c.config.labels.get("com.citadel.writer") == Some(&self.nonce)
                    && c.config
                        .labels
                        .get("com.citadel.file-owner")
                        .is_some_and(|v| v == name) =>
            {
                client
                    .delete_container(&c.id, true, false)
                    .await
                    .map_err(|_| failure())?;
            }
            Err(DockerError::Api { status, .. }) if status.as_u16() == 404 => (),
            _ => return Err(failure()),
        }
        Ok(())
    }

    async fn recover(
        self,
        client: &crate::client::DockerClient,
        name: &str,
    ) -> Result<(), StackError> {
        self.remove_helper(client, name).await?;
        // Docker refuses deletion if any other container still holds it.
        discard_failed_write(client, name, &self.nonce).await?;
        self.finish()
    }
}

// A verified volume can have multiple concurrent read-only helpers. Only
// reclaim ones with our own unlocked verification proof. Never remove the volume.
async fn recover_verifiers(
    client: &crate::client::DockerClient,
    name: &str,
) -> Result<(), StackError> {
    let filters = serde_json::json!({"label":[format!("com.citadel.file-owner={name}")],"status":["created"]});
    for container in client
        .list_containers_filtered(true, Some(&filters.to_string()))
        .await
        .map_err(|_| failure())?
    {
        let Some(nonce) = container.labels.get("com.citadel.writer") else {
            continue;
        };
        if let Ok(Some(verifier)) = Writer::interrupted(&format!("verify:{name}"), nonce) {
            verifier.remove_helper(client, name).await?;
            verifier.finish()?;
        }
    }
    Ok(())
}

pub(crate) async fn prepare_file(
    prepared: &mut PreparedVolumes,
    client: &crate::client::DockerClient,
    image: &str,
    name: &str,
    content: &[u8],
    cancel: &CancellationToken,
) -> Result<(), StackError> {
    let directory = tempfile::tempdir().map_err(runtime_io)?;
    let root = directory.path();
    let digest = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        Sha256::digest(content),
    );
    let label = "com.citadel.managed-file";
    let mut existing = match client.inspect_volume(name).await {
        Ok(volume) => Some(volume),
        Err(DockerError::Api { status, .. }) if status.as_u16() == 404 => None,
        Err(_) => return Err(failure()),
    };
    let matches = |volume: &crate::client::projection::DockerVolume| {
        volume.name == name
            && volume.driver == "local"
            && volume.options.is_empty()
            && volume.labels.get(label) == Some(&digest)
            && volume
                .labels
                .get("com.citadel.file-owner")
                .is_some_and(|v| v == name)
    };
    if let Some(volume) = &existing {
        if !matches(volume) {
            return Err(failure());
        }
        if let Some(nonce) = volume.labels.get("com.citadel.writer")
            && let Some(writer) = Writer::interrupted(name, nonce)?
        {
            writer.recover(client, name).await?;
            existing = None;
        }
    }
    let created = existing.is_none();
    let writer = if created {
        let writer = Writer::new(name)?;
        let volume = client
            .create_volume(&VolumeCreateOptions {
                name: name.into(),
                driver: "local".into(),
                labels: [
                    (label.into(), digest.clone()),
                    ("com.citadel.file-owner".into(), name.to_owned()),
                    ("com.citadel.writer".into(), writer.nonce.clone()),
                ]
                .into(),
                ..Default::default()
            })
            .await
            .map_err(|_| failure())?;
        if !matches(&volume) || volume.labels.get("com.citadel.writer") != Some(&writer.nonce) {
            writer.finish()?;
            return Err(failure());
        }
        prepared.0.push((name.to_owned(), writer.nonce.clone()));
        writer
    } else {
        recover_verifiers(client, name).await?;
        Writer::new(&format!("verify:{name}"))?
    };
    let stage = &writer.nonce;
    let mount = format!("/citadel-{}", Uuid::now_v7().simple());
    let body = serde_json::json!({
        "Image": image,
        "Entrypoint": ["/not-started"],
        "Labels": {"com.citadel.writer":stage, "com.citadel.file-owner":name},
        "HostConfig": {
            "NetworkMode": "none",
            "Mounts": [{
                "Type": "volume",
                "Source": name,
                "Target": mount,
                "ReadOnly": !created,
                "VolumeOptions": {"NoCopy": true}
            }]
        }
    });
    let container = client
        .create_container(&format!("citadel-stage-{stage}"), &body)
        .await
        .map_err(|_| failure())?;
    let result = async {
        let destination = format!("{container}:{mount}/content");
        if created {
            let local = root.join("content");
            tokio::fs::write(&local, content)
                .await
                .map_err(runtime_io)?;
            copy(
                client,
                root,
                local.display().to_string(),
                destination.clone(),
                cancel,
            )
            .await?;
        }
        let check = root.join("check");
        copy(
            client,
            root,
            destination,
            check.display().to_string(),
            cancel,
        )
        .await?;
        if !tokio::fs::symlink_metadata(&check)
            .await
            .map_err(|_| failure())?
            .is_file()
            || environment::read_source(&check, content.len()).await? != content
        {
            return Err(failure());
        }
        Ok(())
    }
    .await;
    client
        .delete_container(&container, true, false)
        .await
        .map_err(|_| failure())?;
    if !created || result.is_ok() {
        writer.finish()?;
    }
    result
}

// A failed initial copy must not leave an empty revision blocking every
// retry. Never touch a prior version, another writer's volume or a live mount.
async fn discard_failed_write(
    client: &crate::client::DockerClient,
    name: &str,
    nonce: &str,
) -> Result<(), StackError> {
    if let Ok(volume) = client.inspect_volume(name).await
        && volume.name == name
        && volume
            .labels
            .get("com.citadel.writer")
            .is_some_and(|id| id == nonce)
        && volume
            .labels
            .get("com.citadel.file-owner")
            .is_some_and(|id| id == name)
    {
        client
            .delete_volume(name, false)
            .await
            .map_err(|_| failure())
    } else {
        Err(failure())
    }
}

async fn copy(
    client: &crate::client::DockerClient,
    root: &Path,
    from: String,
    to: String,
    cancel: &CancellationToken,
) -> Result<(), StackError> {
    let result = run_docker(
        client.endpoint(),
        &["cp".into(), from, to],
        root,
        &[],
        cancel,
        None,
    )
    .await?;
    if result.status != StackReleaseStatus::Healthy {
        return Err(failure());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_dropped_unverified_writer_can_be_recovered() {
        let name = String::from("first");
        let writer = Writer::new(&name).unwrap();
        let nonce = writer.nonce.clone();
        assert!(Writer::interrupted(&name, &nonce).is_err());
        drop(writer);
        assert!(Writer::interrupted("other", &nonce).is_err());
        let old = Writer::interrupted(&name, &nonce).unwrap().unwrap();
        old.finish().unwrap();
        assert!(Writer::interrupted(&name, &nonce).unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "requires a disposable CITADEL_FILES_TEST_SOCKET with caddy:2-alpine"]
    async fn interrupted_initial_copies_recover_before_reuse() {
        let socket = std::env::var("CITADEL_FILES_TEST_SOCKET").unwrap();
        assert!(socket.starts_with("/tmp/"));
        let client = crate::client::DockerClient::with_endpoint(
            DockerEndpoint::Unix(socket.into()),
            std::time::Duration::from_secs(30),
            "/host",
        )
        .unwrap();
        let image = "caddy:2-alpine";
        for with_container in [false, true] {
            let name = format!(
                "citadel-file-{}-{}",
                Uuid::now_v7().simple(),
                Uuid::now_v7().simple()
            );
            let writer = Writer::new(&name).unwrap();
            let stage = format!("citadel-stage-{}", writer.nonce);
            let digest = base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                Sha256::digest(b"test"),
            );
            client
                .create_volume(&VolumeCreateOptions {
                    name: name.clone(),
                    driver: "local".into(),
                    labels: [
                        ("com.citadel.managed-file".into(), digest),
                        ("com.citadel.file-owner".into(), name.clone()),
                        ("com.citadel.writer".into(), writer.nonce.clone()),
                    ]
                    .into(),
                    ..Default::default()
                })
                .await
                .unwrap();
            if with_container {
                let body = serde_json::json!({
                    "Image": image,
                    "Labels": {"com.citadel.writer": writer.nonce, "com.citadel.file-owner": name},
                    "HostConfig": {
                        "NetworkMode": "none",
                        "Mounts": [{"Type": "volume", "Source": name, "Target": "/staging"}]
                    }
                });
                client.create_container(&stage, &body).await.unwrap();
            }
            let config = std::collections::HashMap::from([(name.clone(), "test".to_owned())]);
            let cancel = CancellationToken::new();
            assert!(
                client
                    .prepare_configs(image, config.clone(), &cancel)
                    .await
                    .is_err()
            );
            drop(writer);
            client
                .prepare_configs(image, config.clone(), &cancel)
                .await
                .unwrap();
            let original = client.inspect_volume(&name).await.unwrap();
            let verifier = || Writer::new(&format!("verify:{name}")).unwrap();
            let abandoned = verifier();
            let active = verifier();
            for guard in [&abandoned, &active] {
                let body = serde_json::json!({
                    "Image":image,
                    "Labels":{"com.citadel.writer":guard.nonce,"com.citadel.file-owner":name},
                    "HostConfig":{"NetworkMode":"none","Mounts":[{"Type":"volume","Source":name,"Target":"/staging","ReadOnly":true}]}
                });
                client
                    .create_container(&format!("citadel-stage-{}", guard.nonce), &body)
                    .await
                    .unwrap();
            }
            let orphan = format!("citadel-stage-{}", abandoned.nonce);
            drop(abandoned);
            client
                .prepare_configs(image, config, &cancel)
                .await
                .unwrap();
            assert!(
                matches!(client.inspect_container(&stage).await,Err(DockerError::Api {status,..}) if status.as_u16()==404)
            );
            assert!(
                matches!(client.inspect_container(&orphan).await,Err(DockerError::Api{status,..}) if status.as_u16()==404)
            );
            assert_eq!(
                client.inspect_volume(&name).await.unwrap().labels,
                original.labels
            );
            client
                .inspect_container(&format!("citadel-stage-{}", active.nonce))
                .await
                .unwrap();
            active.remove_helper(&client, &name).await.unwrap();
            active.finish().unwrap();
            client.delete_volume(&name, false).await.unwrap();
        }
    }
}
