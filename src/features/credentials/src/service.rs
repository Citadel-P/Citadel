use crate::*;
use citadel_primitives::{ActorId, PatchField};
use std::sync::Arc;
use uuid::Uuid;
use zeroize::Zeroizing;
type Result<T> = std::result::Result<T, CredentialError>;

fn validate(name: Option<&str>, description: Option<&str>) -> Result<()> {
    if name.is_some_and(|s| {
        !(3..=64).contains(&s.len())
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    }) {
        return Err(CredentialError::Validation(
            "Use 3 to 64 letters, digits, hyphens or underscores.".into(),
        ));
    }
    if description.is_some_and(|s| s.chars().count() > 600) {
        return Err(CredentialError::Validation(
            "Description exceeds 600 characters.".into(),
        ));
    }
    Ok(())
}
impl SealedCredential {
    fn seal(
        id: Uuid,
        scope: Scope,
        revision: i64,
        material: Material,
        protector: &dyn CredentialProtector,
    ) -> Result<Self> {
        scope.validate_material(&material)?;
        let payload = ProtectedPayload {
            id,
            scope: scope.clone(),
            revision,
            material,
        };
        let bytes =
            Zeroizing::new(serde_json::to_vec(&payload).map_err(|_| CredentialError::Credential)?);
        Ok(Self {
            scope,
            revision,
            envelope: protector.protect(&bytes)?,
        })
    }
    pub fn open(&self, id: Uuid, protector: &dyn CredentialProtector) -> Result<Material> {
        let bytes = protector.unprotect(&self.envelope)?;
        let value: ProtectedPayload =
            serde_json::from_slice(&bytes).map_err(|_| CredentialError::Credential)?;
        if value.id != id || value.scope != self.scope || value.revision != self.revision {
            return Err(CredentialError::Credential);
        }
        self.scope
            .validate_material(&value.material)
            .map_err(|_| CredentialError::Credential)?;
        Ok(value.material)
    }
}

pub struct CredentialService {
    store: Arc<dyn CredentialRepository>,
    protector: Arc<dyn CredentialProtector>,
}
impl CredentialService {
    pub fn new(
        store: Arc<dyn CredentialRepository>,
        protector: Arc<dyn CredentialProtector>,
    ) -> Self {
        Self { store, protector }
    }
    pub async fn list(&self, actor: ActorId, admin: bool) -> Result<Vec<Credential>> {
        self.store.list(actor, admin, None).await
    }
    pub async fn get(&self, actor: ActorId, admin: bool, id: Uuid) -> Result<Credential> {
        self.store
            .list(actor, admin, Some(id))
            .await?
            .pop()
            .ok_or(CredentialError::NotFound)
    }
    pub async fn usage(&self, actor: ActorId, admin: bool, id: Uuid) -> Result<Vec<CredentialUse>> {
        self.store.usage(actor, admin, id).await
    }
    pub async fn create(
        &self,
        actor: ActorId,
        admin: bool,
        mut input: CreateCredential,
    ) -> Result<Credential> {
        input.name = input.name.trim().to_owned();
        validate(Some(&input.name), input.description.as_deref())?;
        input.scope.normalize()?;
        let id = Uuid::now_v7();
        let sealed =
            SealedCredential::seal(id, input.scope, 1, input.material, self.protector.as_ref())?;
        self.store
            .create(
                actor,
                id,
                input.name,
                input.description,
                sealed,
                input.tag_ids,
            )
            .await?;
        self.get(actor, admin, id).await
    }
    pub async fn update(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        mut patch: UpdateCredential,
    ) -> Result<Credential> {
        patch.name = patch.name.map(|s| s.trim().to_owned());
        validate(
            patch.name.as_deref(),
            match &patch.description {
                PatchField::Value(s) => Some(s),
                _ => None,
            },
        )?;
        self.store.update(actor, id, patch, None).await?;
        self.get(actor, admin, id).await
    }
    pub async fn replace(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        row_version: i64,
        material: Material,
    ) -> Result<Credential> {
        let current = self.get(actor, admin, id).await?;
        if row_version != current.row_version {
            return Err(CredentialError::Conflict(
                "Credential changed. Reload and retry.".into(),
            ));
        }
        if current.scope.method == Method::SshKey
            && self
                .store
                .material(id)
                .await?
                .open(id, self.protector.as_ref())?
                .username
                != material.username
        {
            return Err(CredentialError::Validation(
                "Changing the SSH login requires a new credential.".into(),
            ));
        }
        let sealed = SealedCredential::seal(
            id,
            current.scope,
            current.material_revision + 1,
            material,
            self.protector.as_ref(),
        )?;
        self.store
            .update(
                actor,
                id,
                UpdateCredential {
                    row_version,
                    name: None,
                    description: PatchField::Missing,
                    tag_ids: None,
                },
                Some(sealed),
            )
            .await?;
        self.get(actor, admin, id).await
    }
    pub async fn configure_vault(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        input: ConfigureVault,
    ) -> Result<Credential> {
        let ConfigureVault {
            row_version,
            mut scope,
            material,
            confirm_redirect,
        } = input;
        let current = self.get(actor, admin, id).await?;
        if current.row_version != row_version {
            return Err(CredentialError::Conflict(
                "Credential changed. Reload and retry.".into(),
            ));
        }
        if current.scope.method != Method::VaultKvV2 || scope.method != Method::VaultKvV2 {
            return Err(CredentialError::Validation(
                "Expected a KV v2 credential.".into(),
            ));
        }
        scope.normalize()?;
        if current.scope != scope && !confirm_redirect {
            return Err(CredentialError::Conflict(
                "Confirm the change to referenced secrets.".into(),
            ));
        }
        let revision = current.material_revision + i64::from(material.is_some());
        let material = match material {
            Some(m) => m,
            None if current.scope.destination == scope.destination => self
                .store
                .material(id)
                .await?
                .open(id, self.protector.as_ref())?,
            None => {
                return Err(CredentialError::Validation(
                    "Supply a new token when changing the endpoint.".into(),
                ));
            }
        };
        let sealed =
            SealedCredential::seal(id, scope, revision, material, self.protector.as_ref())?;
        self.store
            .update(
                actor,
                id,
                UpdateCredential {
                    row_version,
                    name: None,
                    description: PatchField::Missing,
                    tag_ids: None,
                },
                Some(sealed),
            )
            .await?;
        self.get(actor, admin, id).await
    }
    pub async fn begin_test(
        &self,
        actor: ActorId,
        credential: &Credential,
        target_id: Uuid,
    ) -> Result<CredentialTest> {
        if credential.scope.method == Method::Custom || credential.scope.method.is_secret_provider()
        {
            return Err(CredentialError::Validation(
                "No supported read check for this target.".into(),
            ));
        }
        self.store
            .begin_test(actor, credential.id, credential.scope.method, target_id)
            .await
    }
    pub async fn record_test(&self, test: CredentialTest, success: bool) -> Result<()> {
        self.store.record_test(test, success).await
    }
    pub async fn delete(&self, actor: ActorId, ids: &[Uuid]) -> Result<()> {
        if ids.is_empty() {
            return Err(CredentialError::Validation(
                "Select at least one credential.".into(),
            ));
        }
        self.store.delete(actor, ids).await
    }
    pub async fn resolve_git(&self, id: Uuid, url: &str) -> Result<(String, Method, Material)> {
        let sealed = self.store.material(id).await?;
        git_remote(url, Some(&sealed.scope), None)?;
        let m = sealed.open(id, self.protector.as_ref())?;
        let remote = git_remote(url, Some(&sealed.scope), m.username.as_deref())?;
        Ok((remote, sealed.scope.method, m))
    }
    pub async fn resolve_registry(
        &self,
        id: Uuid,
        provider: &str,
        host: &str,
    ) -> Result<(i64, Material)> {
        let sealed = self.store.material(id).await?;
        validate_target(&sealed.scope, provider, host)?;
        Ok((sealed.revision, sealed.open(id, self.protector.as_ref())?))
    }
}

impl RegistryLogin for CredentialService {
    fn resolve_registry<'a>(
        &'a self,
        id: Uuid,
        provider: &'a str,
        host: &'a str,
    ) -> futures_util::future::BoxFuture<'a, Result<(i64, Material)>> {
        Box::pin(CredentialService::resolve_registry(
            self, id, provider, host,
        ))
    }
}
