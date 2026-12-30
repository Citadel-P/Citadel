use crate::{StackError, StackSpec, host::valid_selector, validation};
use citadel_primitives::ActorId;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SopsFile {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_as: Option<String>,
}

impl SopsFile {
    pub fn logical(&self) -> &str {
        self.use_as.as_deref().unwrap_or(&self.path)
    }

    pub fn validate(files: &[Self]) -> Result<(), StackError> {
        if files.len() > 64
            || files.iter().enumerate().any(|(i, f)| {
                [&f.path[..], f.logical()]
                    .iter()
                    .any(|p| !valid_selector(p) || p.contains('$'))
                    || files[..i].iter().any(|other| {
                        [other.logical(), &other.path]
                            .iter()
                            .any(|p| *p == f.path || *p == f.logical())
                    })
            })
        {
            return Err(validation("Use unique, project-relative SOPS file paths."));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SopsConfig {
    /// A Stack may save its encrypted inputs before an identity is bound.
    pub credential_id: Option<Uuid>,
    pub files: Vec<SopsFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_revision: Option<i64>,
}

impl SopsConfig {
    pub(crate) fn credential(&self) -> Result<Uuid, StackError> {
        self.credential_id.ok_or_else(|| {
            validation("Connect a SOPS credential in Bindings before using protected files.")
        })
    }
}

/// The resource whose access must be checked before using a file credential.
#[derive(Debug, PartialEq, Eq)]
pub enum SopsSource {
    Git(Uuid),
    WebEditor(Uuid),
    Host { platform: Uuid, target: String },
}

impl StackSpec {
    pub fn needs_sops_credential(&self) -> bool {
        self.common()
            .sops
            .as_ref()
            .is_some_and(|s| s.credential_id.is_none())
    }

    pub fn sops_source(&self, platform: Uuid) -> Result<SopsSource, StackError> {
        match self {
            Self::Git { git_repo_id, .. } => Ok(SopsSource::Git(*git_repo_id)),
            Self::Host { host, .. } if !host.target.is_empty() => Ok(SopsSource::Host {
                platform,
                target: host.target.clone(),
            }),
            Self::Host { .. } => Err(validation("Load the Host project before connecting SOPS.")),
            Self::WebEditor { .. } => Ok(SopsSource::WebEditor(platform)),
        }
    }

    /// Host requests carry only the path aliases the executor needs. The
    /// Stack's SOPS selection is authoritative, including when removing a mapping.
    pub(crate) fn derive_host_mappings(&mut self) {
        if let Self::Host { host, common, .. } = self {
            host.sops_files = common
                .sops
                .iter()
                .flat_map(|s| &s.files)
                .filter(|f| f.logical() != f.path)
                .cloned()
                .collect();
        }
    }

    pub(crate) fn validate_sops(&self) -> Result<(), StackError> {
        let config = self.common().sops.as_ref();
        if let Some(sops) = config {
            if sops.credential_id.is_some_and(|id| id.is_nil())
                || (sops.credential_id.is_none()
                    && (sops.approval.is_some() || sops.material_revision.is_some()))
                || sops.files.is_empty()
                || self.has_host_commands()
            {
                return Err(validation(
                    "Choose valid SOPS files and remove deployment hooks. Only bound files can have an approval.",
                ));
            }
            SopsFile::validate(&sops.files)?;
        }
        if let Self::Host { host, .. } = self {
            let mappings = config
                .into_iter()
                .flat_map(|c| &c.files)
                .filter(|f| f.logical() != f.path);
            if mappings.ne(&host.sops_files) {
                return Err(validation(
                    "Reload the Host project with the selected SOPS file mappings.",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SopsInput {
    pub path: String,
    pub role: String,
    pub services: Vec<String>,
    pub names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referenced_names: Option<Vec<String>>,
    pub required: bool,
    pub missing: bool,
    pub encrypted: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SopsReview {
    pub revision: String,
    pub files: Vec<SopsInput>,
    pub approval: Option<String>,
    pub needs_review: bool,
}

/// Documents in input order and the credential revision used to open them.
pub type OpenedDocuments = (Vec<Vec<u8>>, i64);

/// A named source at one credential revision. An absent actor is only
/// permitted for an existing, persisted association during execution.
pub trait SopsResolver: Send + Sync {
    fn open<'a>(
        &'a self,
        actor: Option<ActorId>,
        credential: Uuid,
        source: &'a SopsSource,
        documents: Vec<&'a [u8]>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<OpenedDocuments, StackError>>;
    fn verify<'a>(
        &'a self,
        actor: Option<ActorId>,
        credential: Uuid,
        source: &'a SopsSource,
        revision: i64,
    ) -> BoxFuture<'a, Result<(), StackError>>;
}
