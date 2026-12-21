use super::files::*;
use super::keys::{AGENT_KEY, ENCRYPTION_KEY, JWT_KEY, identity_key_digest};
use super::postgres::*;
use crate::{
    persistence::postgres::{job_lease::CoreJobLease, updates::verify_restored_credentials},
    security::identity::crypto::AesGcmSecretProtector,
};
use citadel_backups::BackupError;
use citadel_execution::{OutputLimitPolicy, ProcessLimits, ProcessRequest};
use citadel_processes::run;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;
#[derive(Clone)]
pub struct CitadelSystemRestoreOptions {
    pub bundle: PathBuf,
    pub database_url: String,
    pub pg_restore: OsString,
    pub maximum_output: usize,
    // Recovery material is supplied out of band, never included in logs or the
    // pg_restore environment. Check the backup key ID before target writes.
    pub secret_encryption_key: Option<Zeroizing<Vec<u8>>>,
}

pub async fn restore_citadel_system(
    options: &CitadelSystemRestoreOptions,
    cancellation: &CancellationToken,
) -> Result<(), BackupError> {
    restore_database(options, cancellation, false).await
}

/// Checkpoints hold their own lease and verify the imported rows inside the
/// transaction that releases maintenance. Ordinary restores must verify here.
pub(crate) async fn restore_checkpoint_database(
    options: &CitadelSystemRestoreOptions,
    cancellation: &CancellationToken,
) -> Result<(), BackupError> {
    restore_database(options, cancellation, true).await
}

async fn restore_database(
    options: &CitadelSystemRestoreOptions,
    cancellation: &CancellationToken,
    checkpoint: bool,
) -> Result<(), BackupError> {
    let Some(key) = options
        .secret_encryption_key
        .as_ref()
        .filter(|key| key.len() == 32)
    else {
        return Err(BackupError::Validation(
            "Restore requires the original CITADEL_SECRETS_ENCRYPTION_KEY (32 decoded bytes) before modifying PostgreSQL.".into(),
        ));
    };
    let bundle = inspect_recovery_bundle(&options.bundle).await?;
    if checkpoint && bundle.field_key_id.is_some() {
        return Err(BackupError::Validation(
            "Expected an update checkpoint.".into(),
        ));
    }
    if !checkpoint {
        let protector = AesGcmSecretProtector::new(key)
            .map_err(|_| BackupError::Validation("Invalid recovery key.".into()))?;
        if bundle.field_key_id.as_deref() != Some(protector.key_id()) {
            return Err(BackupError::Validation("The supplied field-encryption key does not match the recovery bundle. Check the key ID for this backup.".into()));
        }
    }
    if let Some(expected) = bundle.encryption_key_digest
        && Sha256::digest(key.as_slice()).as_slice() != expected
    {
        return Err(BackupError::Validation(
            "The supplied field-encryption key does not match the recovery bundle.".into(),
        ));
    }
    super::versions::tool_version(&options.pg_restore, "pg_restore", cancellation).await?;
    super::versions::verify_archive(
        &options.pg_restore,
        &bundle.dump,
        bundle.server_version_num,
        bundle.dump_tool_version_num,
        cancellation,
    )
    .await?;
    let (arguments, environment) = pg_restore_request(&options.database_url, &bundle.dump)?;
    citadel_database::admit_database(&options.database_url)
        .await
        .map_err(|e| BackupError::Validation(e.to_string()))?;
    let mut request = ProcessRequest::new(options.pg_restore.clone())
        .args(arguments)
        .limits(ProcessLimits {
            timeout: Duration::from_secs(14_400),
            maximum_stdout_bytes: options.maximum_output,
            maximum_stderr_bytes: options.maximum_output,
            output_limit_policy: OutputLimitPolicy::Truncate,
        });
    for (key, value) in environment {
        request = request.env(key, value);
    }
    let lease = if checkpoint {
        None
    } else {
        let lease = CoreJobLease::acquire(&options.database_url)
            .await
            .map_err(|_| {
                BackupError::Validation(
                "Cannot acquire the recovery database lease. Stop Core and check the connection."
                    .into(),
            )
            })?;
        Some(lease)
    };
    let output = run(request, cancellation)
        .await
        .map_err(|error| BackupError::External(error.to_string()))?;
    if !output.succeeded() {
        return Err(BackupError::External(format!(
            "pg_restore failed: {}",
            bounded_error(&output.stderr)
        )));
    }
    if let Some(mut lease) = lease {
        verify_restored_credentials(&mut lease, key, cancellation).await.map_err(|_| BackupError::External(
            "PostgreSQL import committed, but encrypted data verification failed or was interrupted. Keep Core stopped and restore into a fresh database.".into(),
        ))?;
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecoveryManifest<'a> {
    pub(super) format_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) field_key_id: Option<String>,
    pub(super) product: &'a str,
    pub(super) core_version: &'a str,
    pub(super) instance_id: Uuid,
    pub(super) created_at: chrono::DateTime<chrono::Utc>,
    pub(super) database: DatabaseManifest<'a>,
    pub(super) required_external_configuration: Vec<&'a str>,
    #[serde(default)]
    pub(super) recovery_files: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DatabaseManifest<'a> {
    pub(super) server_version_num: u32,
    pub(super) dump_tool_version_num: u32,
    pub(super) engine: &'a str,
    pub(super) path: &'a str,
    pub(super) sha256: String,
}

pub(crate) struct CheckedRecoveryBundle {
    field_key_id: Option<String>,
    encryption_key_digest: Option<[u8; 32]>,
    pub server_version_num: u32,
    pub dump_tool_version_num: u32,
    pub dump: PathBuf,
    pub instance_id: Uuid,
    pub core_version: String,
    pub required_external_configuration: Vec<String>,
    pub files: Vec<String>,
    pub checksums_sha256: String,
}

#[cfg(test)]
pub(crate) async fn validate_recovery_bundle(root: &Path) -> Result<PathBuf, BackupError> {
    inspect_recovery_bundle(root)
        .await
        .map(|bundle| bundle.dump)
}

pub(crate) async fn inspect_recovery_bundle(
    root: &Path,
) -> Result<CheckedRecoveryBundle, BackupError> {
    let metadata = tokio::fs::symlink_metadata(root).await.map_err(storage)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(BackupError::Validation(
            "Recovery bundle must be a real directory, not a symbolic link.".into(),
        ));
    }
    let root = root.canonicalize().map_err(storage)?;
    let manifest_path = checked_bundle_file(&root, "manifest.json").await?;
    let checksums_path = checked_bundle_file(&root, "checksums.json").await?;
    let manifest_bytes = read_recovery_file(&manifest_path, MAX_RECOVERY_METADATA_BYTES).await?;
    let manifest: RecoveryManifest<'_> =
        serde_json::from_slice(&manifest_bytes).map_err(|_| {
            BackupError::Validation("Invalid recovery manifest. Citadel requires a format-2 bundle with PostgreSQL server and dump-tool versions.".into())
        })?;
    if manifest.format_version != 2 || manifest.product != "citadel" {
        return Err(BackupError::Validation(
            "Citadel system recovery requires a format-2 Citadel bundle.".into(),
        ));
    }
    for version in [
        manifest.database.server_version_num,
        manifest.database.dump_tool_version_num,
    ] {
        citadel_primitives::postgres::require_supported(version)
            .map_err(BackupError::Validation)?;
    }
    if manifest.database.path != "database/citadel.dump" || manifest.database.engine != "PostgreSQL"
    {
        return Err(BackupError::Validation(
            "Recovery bundle database engine is unsupported.".into(),
        ));
    }
    let checksums: BTreeMap<String, String> = serde_json::from_slice(
        &read_recovery_file(&checksums_path, MAX_RECOVERY_METADATA_BYTES).await?,
    )
    .map_err(|error| BackupError::Validation(format!("Recovery checksums are invalid: {error}")))?;
    validate_key_sources(
        &root,
        &manifest.recovery_files,
        &manifest.required_external_configuration,
    )
    .await?;
    if checksums.len() != 2 + manifest.recovery_files.len()
        || manifest
            .recovery_files
            .iter()
            .any(|name| !checksums.contains_key(name))
        || !checksums.contains_key("manifest.json")
        || !checksums.contains_key(manifest.database.path)
    {
        return Err(BackupError::Validation(
            "Recovery checksum inventory is incomplete or contains unexpected files.".into(),
        ));
    }
    let mut encryption_key_digest = None;
    for (relative, expected) in &checksums {
        if expected.len() != 64 || !expected.bytes().all(|value| value.is_ascii_hexdigit()) {
            return Err(BackupError::Validation(format!(
                "Recovery checksum for '{relative}' is invalid."
            )));
        }
        let path = checked_bundle_file(&root, relative).await?;
        let actual = if let Some(name) = relative.strip_prefix("recovery/") {
            // Validate and checksum the same bounded, zeroized read.
            let bytes = read_recovery_file(&path, MAX_RECOVERY_KEY_BYTES).await?;
            if name != AGENT_KEY.0 {
                let digest = identity_key_digest(name, &bytes)?;
                if name == ENCRYPTION_KEY.0 {
                    encryption_key_digest = Some(digest);
                }
            }
            sha256_bytes(&bytes)
        } else {
            sha256_file(&path).await?
        };
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(BackupError::Validation(format!(
                "Recovery checksum for '{relative}' does not match."
            )));
        }
    }
    if !manifest
        .database
        .sha256
        .eq_ignore_ascii_case(&checksums[manifest.database.path])
    {
        return Err(BackupError::Validation(
            "Recovery manifest database checksum does not match its inventory.".into(),
        ));
    }
    let dump = checked_bundle_file(&root, manifest.database.path).await?;
    validate_dump(&dump).await?;
    Ok(CheckedRecoveryBundle {
        field_key_id: manifest.field_key_id,
        encryption_key_digest,
        server_version_num: manifest.database.server_version_num,
        dump_tool_version_num: manifest.database.dump_tool_version_num,
        dump,
        instance_id: manifest.instance_id,
        core_version: manifest.core_version.into(),
        required_external_configuration: manifest
            .required_external_configuration
            .iter()
            .map(|s| (*s).into())
            .collect(),
        files: checksums
            .into_keys()
            .chain(["checksums.json".into()])
            .collect(),
        checksums_sha256: sha256_file(&checksums_path).await?,
    })
}

pub(super) async fn validate_key_sources(
    root: &Path,
    files: &[String],
    external: &[&str],
) -> Result<(), BackupError> {
    let keys = [JWT_KEY, ENCRYPTION_KEY, AGENT_KEY];
    let invalid = || {
        BackupError::Validation(
            "Recovery manifest must specify exactly one source for each key.".into(),
        )
    };
    // Together with the count, exclusive membership rejects unknown and duplicate entries.
    if files.len() + external.len() != keys.len() {
        return Err(invalid());
    }
    for (name, setting) in keys {
        let path = format!("recovery/{name}");
        let bundled = files.contains(&path);
        if bundled == external.contains(&setting) {
            return Err(invalid());
        }
        match tokio::fs::symlink_metadata(root.join(path)).await {
            Err(error) if !bundled && error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(storage(error)),
            // A reused export directory may still hold a key from a different snapshot.
            Ok(_) if !bundled => {
                return Err(BackupError::Validation(format!(
                    "Recovery bundle contains a file for external setting {setting}."
                )));
            }
            Ok(file) if name == AGENT_KEY.0 && file.len() != 32 => {
                return Err(BackupError::Validation(
                    "The Agent signing root must contain exactly 32 bytes.".into(),
                ));
            }
            Ok(_) => {}
        }
    }
    Ok(())
}
