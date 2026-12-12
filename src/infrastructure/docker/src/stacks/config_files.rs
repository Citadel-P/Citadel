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
            discard_failed_write(client, &name, &nonce).await;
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
    let mut created = false;
    let mut nonce = String::new();
    let volume = match client.inspect_volume(name).await {
        Ok(volume) => volume,
        Err(DockerError::Api { status, .. }) if status.as_u16() == 404 => {
            nonce = Uuid::now_v7().to_string();
            created = true;
            client
                .create_volume(&VolumeCreateOptions {
                    name: name.into(),
                    driver: "local".into(),
                    labels: [
                        (label.into(), digest.clone()),
                        ("com.citadel.file-owner".into(), name.to_owned()),
                        ("com.citadel.writer".into(), nonce.clone()),
                    ]
                    .into(),
                    ..Default::default()
                })
                .await
                .map_err(|_| failure())?
        }
        Err(_) => return Err(failure()),
    };
    if volume.name != name
        || volume.driver != "local"
        || !volume.options.is_empty()
        || volume.labels.get(label) != Some(&digest)
        || !volume
            .labels
            .get("com.citadel.file-owner")
            .is_some_and(|v| v == name)
        || (created && volume.labels.get("com.citadel.writer") != Some(&nonce))
    {
        return Err(failure());
    }
    if created {
        prepared.0.push((name.to_owned(), nonce));
    }
    let mount = format!("/citadel-{}", Uuid::now_v7().simple());
    let body = serde_json::json!({
        "Image": image,
        "Entrypoint": ["/not-started"],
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
        .create_container(&format!("citadel-stage-{}", Uuid::now_v7().simple()), &body)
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
        .delete_container(&container, true, true)
        .await
        .map_err(|_| failure())?;
    result
}

// A failed initial copy must not leave an empty revision blocking every
// retry. Never touch a prior version, another writer's volume or a live mount.
async fn discard_failed_write(client: &crate::client::DockerClient, name: &str, nonce: &str) {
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
        let _ = client.delete_volume(name, false).await;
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
