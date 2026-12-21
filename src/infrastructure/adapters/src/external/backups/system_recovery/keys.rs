//! System backup key sources and verification of the bytes being archived.
use super::files::*;
use crate::connectors::agent::client::AgentRequestSigner;
use base64::{Engine, engine::general_purpose::STANDARD};
use citadel_backups::BackupError;
use citadel_platforms::management::AgentSigningPort;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct RecoveryAssets {
    pub(super) field_key_id: Option<String>,
    core_data_path: PathBuf,
    jwt: KeySource,
    encryption: KeySource,
    agent: KeySource,
}

#[derive(Clone)]
enum KeySource {
    External,
    Loaded([u8; 32]),
    Signer(Arc<dyn AgentSigningPort>),
    Checkpoint,
}

impl RecoveryAssets {
    /// Only the public field key ID goes in the manifest. File digests stay in memory.
    pub fn for_core(
        field_key_id: &str,
        core_data_path: PathBuf,
        jwt: Option<&[u8]>,
        encryption: Option<&[u8]>,
        agent: Option<Arc<dyn AgentSigningPort>>,
    ) -> Self {
        let loaded = |bytes: &[u8]| KeySource::Loaded(Sha256::digest(bytes).into());
        Self {
            core_data_path,
            field_key_id: Some(field_key_id.into()),
            jwt: jwt.map_or(KeySource::External, loaded),
            encryption: encryption.map_or(KeySource::External, loaded),
            agent: agent.map_or(KeySource::External, KeySource::Signer),
        }
    }

    /// The update helper runs with Core stopped and verifies key identity separately.
    pub(crate) fn for_checkpoint(
        core_data_path: PathBuf,
        jwt_external: bool,
        encryption_external: bool,
    ) -> Self {
        let source = |external| {
            if external {
                KeySource::External
            } else {
                KeySource::Checkpoint
            }
        };
        Self {
            core_data_path,
            field_key_id: None,
            jwt: source(jwt_external),
            encryption: source(encryption_external),
            agent: KeySource::Checkpoint,
        }
    }

    pub(super) fn is_checkpoint(&self) -> bool {
        matches!(self.agent, KeySource::Checkpoint)
    }
}

impl KeySource {
    fn verify(&self, name: &str, bytes: &[u8]) -> Result<(), BackupError> {
        if name == AGENT_KEY.0 {
            let root = bytes.try_into().map_err(|_| {
                BackupError::Validation(
                    "The Agent signing root must contain exactly 32 bytes.".into(),
                )
            })?;
            if let Self::Signer(signer) = self {
                let candidate = AgentRequestSigner::from_bytes(root)
                    .map_err(|_| BackupError::Validation("Invalid Agent signing root.".into()))?;
                if candidate.public_key_base64() != signer.public_key_base64() {
                    return Err(BackupError::Validation(
                        "The backup Agent signing root does not match Core. Check the backup data path and retry after any key rotation.".into(),
                    ));
                }
            }
            return Ok(());
        }
        let actual = identity_key_digest(name, bytes)?;
        if let Self::Loaded(expected) = self
            && actual != *expected
        {
            return Err(BackupError::Validation(format!(
                "The backup {name} does not match Core. Check the backup data path."
            )));
        }
        Ok(())
    }
}

// Core uses the exact JWT file contents and decodes the trimmed field-encryption key.
pub(super) fn identity_key_digest(name: &str, bytes: &[u8]) -> Result<[u8; 32], BackupError> {
    if name == JWT_KEY.0 {
        if bytes.len() < 32 || std::str::from_utf8(bytes).is_err() {
            return Err(BackupError::Validation("Invalid JWT recovery key.".into()));
        }
        return Ok(Sha256::digest(bytes).into());
    }
    let invalid = || BackupError::Validation("Invalid field-encryption recovery key.".into());
    let encoded = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let key = Zeroizing::new(STANDARD.decode(encoded.trim()).map_err(|_| invalid())?);
    if key.len() != 32 {
        return Err(invalid());
    }
    Ok(Sha256::digest(key.as_slice()).into())
}

pub(super) const JWT_KEY: (&str, &str) = ("jwtsecret", "CITADEL_JWT_KEY");
pub(super) const ENCRYPTION_KEY: (&str, &str) =
    ("secret-encryption-key", "CITADEL_SECRETS_ENCRYPTION_KEY");
pub(super) const AGENT_KEY: (&str, &str) =
    ("agent/signing-key", "CITADEL_CORE_AGENT_PRIVATE_KEY_PATH");

pub(super) async fn copy_recovery_assets(
    assets: &RecoveryAssets,
    directory: &Path,
    checksums: &mut BTreeMap<String, String>,
) -> Result<(Vec<String>, Vec<&'static str>), BackupError> {
    let mut files = Vec::new();
    let mut external = Vec::new();
    for ((name, setting), source) in [
        (JWT_KEY, &assets.jwt),
        (ENCRYPTION_KEY, &assets.encryption),
        (AGENT_KEY, &assets.agent),
    ] {
        if matches!(source, KeySource::External) {
            external.push(setting);
            continue;
        }
        let root = assets.core_data_path.canonicalize().map_err(storage)?;
        let path = checked_bundle_file(&root, name).await?;
        let bytes = read_recovery_file(&path, MAX_RECOVERY_KEY_BYTES).await?;
        source.verify(name, &bytes)?;
        let relative = format!("recovery/{name}");
        let target = directory.join(&relative);
        ensure_private_root(target.parent().expect("recovery subdirectory")).await?;
        tokio::fs::write(&target, bytes.as_slice())
            .await
            .map_err(storage)?;
        set_private_file(&target)?;
        checksums.insert(relative.clone(), sha256_bytes(&bytes));
        files.push(relative);
    }
    Ok((files, external))
}
