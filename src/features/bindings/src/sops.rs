//! Credential and source checks shared by encrypted file bindings.
use citadel_primitives::ActorId;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

/// The resource whose access must be checked before using a file credential.
#[derive(Debug, PartialEq, Eq)]
pub enum SopsSource {
    Git(Uuid),
    WebEditor(Uuid),
    Deployment(Uuid),
    SwarmService(Uuid),
    Host { platform: Uuid, target: String },
}

#[derive(Debug)]
pub enum SopsError {
    Forbidden,
    Conflict(String),
    Validation(String),
    Storage(String),
    Cancelled,
}

/// Documents in input order and the credential revision used to open them.
pub type OpenedDocuments = (Vec<Vec<u8>>, i64);

/// A named source at one credential revision. An absent actor is only
/// permitted for an existing, persisted association during execution.
pub trait SopsResolver: Send + Sync {
    /// Only uploaded files need an additional storage envelope.
    fn seal(&self, _content: &str) -> Result<String, SopsError> {
        Err(SopsError::Forbidden)
    }
    fn unseal(&self, _sealed: &str) -> Result<Zeroizing<Vec<u8>>, SopsError> {
        Err(SopsError::Forbidden)
    }

    fn open<'a>(
        &'a self,
        actor: Option<ActorId>,
        credential: Uuid,
        source: &'a SopsSource,
        documents: Vec<&'a [u8]>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<OpenedDocuments, SopsError>>;
    fn verify<'a>(
        &'a self,
        actor: Option<ActorId>,
        credential: Uuid,
        source: &'a SopsSource,
        revision: i64,
    ) -> BoxFuture<'a, Result<(), SopsError>>;
}

/// The exact credential and source observed during resolution. Recheck this
/// evidence immediately before dispatch, including after a container recreation.
pub struct SopsEvidence {
    credential: Uuid,
    source: SopsSource,
    pub revision: i64,
}

impl SopsEvidence {
    pub async fn verify(&self, resolver: &dyn SopsResolver) -> Result<(), SopsError> {
        resolver
            .verify(None, self.credential, &self.source, self.revision)
            .await
    }
}

/// Release no plaintext to a caller until the grant and material revision
/// have been rechecked after provider I/O.
pub async fn resolve(
    resolver: &dyn SopsResolver,
    actor: Option<ActorId>,
    credential: Uuid,
    source: SopsSource,
    inputs: Vec<&[u8]>,
    cancel: &CancellationToken,
) -> Result<(Zeroizing<Vec<Vec<u8>>>, SopsEvidence), SopsError> {
    let count = inputs.len();
    // Both database reads can wait on credential changes. Bound the entire
    // operation so a stalled recheck cannot hold a review slot indefinitely.
    let (outputs, revision) = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(SopsError::Cancelled),
        () = tokio::time::sleep(Duration::from_secs(30)) =>
            return Err(SopsError::Validation("SOPS verification timed out.".into())),
        result = async {
            let (outputs, revision) = resolver.open(actor, credential, &source, inputs, cancel).await?;
            let outputs = Zeroizing::new(outputs);
            if outputs.len() != count {
                return Err(SopsError::Forbidden);
            }
            resolver.verify(actor, credential, &source, revision).await?;
            Ok((outputs, revision))
        } => result?,
    };
    Ok((
        outputs,
        SopsEvidence {
            credential,
            source,
            revision,
        },
    ))
}

/// A single sealed dotenv is delivered to Docker as literal assignments.
/// Keep them out of the regular interpolation and admission inputs.
pub struct ResolvedEnvironment {
    pub evidence: SopsEvidence,
    entries: Zeroizing<Vec<String>>,
}

pub fn check_revision(expected: Option<i64>, current: i64) -> Result<(), SopsError> {
    if expected != Some(current) {
        return Err(SopsError::Conflict(
            "The age credential changed. Test access again.".into(),
        ));
    }
    Ok(())
}

/// A saved encrypted dotenv file. Neither the upload nor its sealed storage
/// envelope belongs in a public response, a runtime spec or an activity.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadedEnvironment {
    pub path: String,
    #[serde(default)]
    pub revision: String,
    pub credential_id: Option<Uuid>,
    pub material_revision: Option<i64>,
    #[serde(skip_serializing)]
    pub content: Option<String>,
    #[serde(skip)]
    pub sealed: String,
}

/// Private persistence representation shared by Deployments and managed Swarm Services.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StoredSops {
    path: String,
    revision: String,
    credential_id: Option<Uuid>,
    material_revision: Option<i64>,
    sealed: String,
}

impl From<&UploadedEnvironment> for StoredSops {
    fn from(file: &UploadedEnvironment) -> Self {
        Self {
            path: file.path.clone(),
            revision: file.revision.clone(),
            credential_id: file.credential_id,
            material_revision: file.material_revision,
            sealed: file.sealed.clone(),
        }
    }
}
impl From<StoredSops> for UploadedEnvironment {
    fn from(file: StoredSops) -> Self {
        Self {
            path: file.path,
            revision: file.revision,
            credential_id: file.credential_id,
            material_revision: file.material_revision,
            sealed: file.sealed,
            content: None,
        }
    }
}

impl std::fmt::Debug for UploadedEnvironment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadedEnvironment")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

fn invalid(message: &str) -> SopsError {
    SopsError::Validation(message.into())
}

/// Inputs for a user-initiated test or binding change. The workload owns
/// authorization, the review limit and the shutdown signal.
pub struct UploadReview<'a> {
    pub resolver: &'a dyn SopsResolver,
    pub actor: ActorId,
    pub source: SopsSource,
    pub slots: &'a tokio::sync::Semaphore,
    pub shutdown: &'a CancellationToken,
}

impl UploadedEnvironment {
    /// Read the original SOPS document without opening the age credential.
    pub fn preview(
        saved: Option<&Self>,
        revision: Uuid,
        resolver: &dyn SopsResolver,
    ) -> Result<String, SopsError> {
        let file = saved
            .filter(|file| file.revision == revision.to_string())
            .ok_or_else(|| {
                SopsError::Conflict("The encrypted file changed. Reload and retry.".into())
            })?;
        let bytes = resolver.unseal(&file.sealed)?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| invalid("Invalid encrypted environment file."))?;
        citadel_primitives::sops::validate_upload(text).map_err(invalid)?;
        Ok(text.to_owned())
    }

    /// Test the candidate credential on a temporary copy of the saved file.
    pub async fn test_access(
        saved: Option<Self>,
        credential: Uuid,
        configured: &[String],
        review: UploadReview<'_>,
    ) -> Result<(Vec<String>, i64), SopsError> {
        let mut file = saved.ok_or_else(|| invalid("Save an encrypted environment file first."))?;
        file.credential_id = Some(credential);
        let environment = file.review(configured, review).await?;
        Ok((environment.names(), environment.evidence.revision))
    }

    async fn review(
        &self,
        configured: &[String],
        review: UploadReview<'_>,
    ) -> Result<ResolvedEnvironment, SopsError> {
        let _permit = tokio::select! {
            () = review.shutdown.cancelled() => return Err(SopsError::Cancelled),
            p = review.slots.acquire() => p.map_err(|_| SopsError::Cancelled)?,
        };
        let cancel = review.shutdown.child_token();
        let _guard = cancel.clone().drop_guard();
        self.resolve(
            review.resolver,
            Some(review.actor),
            review.source,
            configured,
            &cancel,
        )
        .await
    }

    /// Only changed associations need a fresh test. A disconnect keeps the
    /// ciphertext and never opens a credential.
    pub async fn prepare(
        &mut self,
        saved: Option<&Self>,
        configured: &[String],
        review: UploadReview<'_>,
    ) -> Result<(), SopsError> {
        if let Some(content) = self.content.take() {
            let content = Zeroizing::new(content);
            if self.path.trim().is_empty()
                || self.path.trim() != self.path
                || self.path.len() > 255
                || self.path.contains(['/', '\\'])
                || self.path.chars().any(char::is_control)
                || matches!(self.path.as_str(), "." | "..")
            {
                return Err(invalid("Use a file name without directories."));
            }
            citadel_primitives::sops::validate_upload(&content).map_err(invalid)?;
            self.sealed = review.resolver.seal(&content)?;
            self.revision = Uuid::now_v7().to_string();
            // A replacement is always pending, including when a draft echoed the old approval.
            self.credential_id = None;
            self.material_revision = None;
            return Ok(());
        }
        let old = saved.ok_or_else(|| invalid("Upload a SOPS-encrypted dotenv file."))?;
        if self.path != old.path || self.revision != old.revision {
            return Err(SopsError::Conflict(
                "The encrypted file changed. Reload and retry.".into(),
            ));
        }
        self.sealed.clone_from(&old.sealed);
        if self.credential_id.is_none() {
            self.material_revision = None;
            return Ok(());
        }
        if self == old {
            return Ok(());
        }
        let expected = self
            .material_revision
            .ok_or_else(|| invalid("Test access before connecting an age credential."))?;
        let environment = self.review(configured, review).await?;
        check_revision(Some(expected), environment.evidence.revision)
    }

    pub async fn resolve(
        &self,
        resolver: &dyn SopsResolver,
        actor: Option<ActorId>,
        source: SopsSource,
        configured: &[String],
        cancel: &CancellationToken,
    ) -> Result<ResolvedEnvironment, SopsError> {
        use citadel_primitives::sops;
        let credential = self
            .credential_id
            .ok_or_else(|| invalid("Connect an age credential in Bindings."))?;
        let ciphertext = resolver.unseal(&self.sealed)?;
        let document = sops::inspect(&ciphertext).map_err(invalid)?;
        let (files, evidence) = resolve(
            resolver,
            actor,
            credential,
            source,
            vec![&ciphertext],
            cancel,
        )
        .await?;
        if actor.is_none() {
            check_revision(self.material_revision, evidence.revision)?;
        }
        let entries =
            Zeroizing::new(sops::environment(&files[0], &document.keys).map_err(invalid)?);
        if configured.iter().any(|line| {
            let name = line.split_once('=').map_or(line.as_str(), |(name, _)| name);
            document.keys.contains(name.trim())
        }) {
            return Err(invalid(
                "An encrypted environment variable is also configured directly. Remove the duplicate before deploying.",
            ));
        }
        Ok(ResolvedEnvironment { entries, evidence })
    }
}

impl ResolvedEnvironment {
    pub fn names(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|line| line.split_once('=').map(|(key, _)| key.to_owned()))
            .collect()
    }

    pub fn summary(&self) -> String {
        citadel_primitives::sops::summary(1, self.entries.len())
    }

    pub fn inject(mut self, environment: &mut Vec<String>, redactions: &mut Vec<String>) {
        redactions.extend(
            self.entries
                .iter()
                .filter_map(|line| line.split_once('=').map(|(_, value)| value.to_owned())),
        );
        environment.append(&mut self.entries);
    }
}
