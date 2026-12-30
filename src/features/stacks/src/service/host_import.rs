//! Bulk adoption coordinates independent, ordinary Stack transactions.
//! Only the reviewed identities travel back from the browser, never file contents.
use super::*;
use crate::{
    StackImportKind, StackSource, StackSpecCommon, StackUpdateBehavior,
    host::{HostRequest, HostSelection, HostSnapshot},
};

pub struct HostImport {
    pub host: HostSelection,
    pub project: String,
    pub revision: String,
    /// Absent only for an explicitly reviewed files-only link.
    pub preview_fingerprint: Option<String>,
}

pub struct HostImportReview {
    pub project: String,
    pub services: usize,
    pub containers: Vec<String>,
    pub status: &'static str,
    pub detail: Option<String>,
    pub revision: Option<String>,
    pub preview_fingerprint: Option<String>,
}

pub enum HostImportProgress {
    Importing(usize),
    Finished(usize, Result<Uuid, StackError>),
}

fn prepare(platform_id: Uuid, disk: HostSnapshot) -> Result<CreateStack, StackError> {
    let mut name = disk.project.clone();
    normalize_name(&mut name)?;
    let mut spec = StackSpec::Host {
        host: disk.selection.clone(),
        update_behavior: StackUpdateBehavior::Disabled,
        revision: String::new(),
        source_problem: None,
        needs_container_review: false,
        changed_files: vec![],
        applied: false,
        services: vec![],
        snapshot: None,
        common: StackSpecCommon {
            project_name: Some(name.clone()),
            ..Default::default()
        },
    };
    spec.link_host(disk)?;
    spec.validate()?;
    Ok(CreateStack {
        name,
        platform_id,
        spec,
        stack_source: StackSource::Host,
        description: None,
        drift_policy: Some(Default::default()),
        tag_ids: vec![],
        duplicate_source: None,
    })
}

// Keep the reviewed operation bound to the same Platform and runtime evidence.
// A lost fingerprint cannot silently turn adoption into a files-only link.
fn import_revision(platform: Uuid, revision: String, fingerprint: Option<&str>) -> String {
    compose_digest(&[
        platform.to_string(),
        revision,
        fingerprint.unwrap_or_default().to_owned(),
    ])
}

impl StackService {
    async fn read_import_project(
        &self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        host: HostSelection,
    ) -> Result<HostSnapshot, StackError> {
        host.validate()?;
        // A batch can outlive the permissions in the original HTTP request.
        // Admit each project independently before reading its host files.
        self.store
            .authorize_host_files(actor, admin, platform, None)
            .await?;
        let cancel = self.shutdown.child_token();
        let _guard = cancel.clone().drop_guard();
        // Always infer the actual project and confine the scan to configured roots,
        // including for administrators who can type arbitrary paths in Add Stack.
        let disk = self
            .runtime
            .host_files(
                platform,
                HostRequest::Read {
                    restricted: true,
                    host: host.clone(),
                    project: String::new(),
                    preview_path: None,
                    approved: None,
                },
                &cancel,
            )
            .await?;
        // The executor fills in the directory identity. All other inputs must
        // match the files the user selected, including override order.
        let mut expected = host;
        expected.target.clone_from(&disk.target);
        if disk.selection != expected {
            return Err(StackError::Conflict(
                "The host selection changed. Rescan before importing.".into(),
            ));
        }
        Ok(disk)
    }

    pub async fn review_host_import(
        &self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        host: HostSelection,
    ) -> Result<HostImportReview, StackError> {
        let _permit = self
            .operations
            .acquire()
            .await
            .map_err(|_| StackError::Cancelled)?;
        let disk = self
            .read_import_project(actor, admin, platform, host)
            .await?;
        let mut review = HostImportReview {
            project: disk.project.clone(),
            services: disk.services.len(),
            containers: vec![],
            status: "Invalid file",
            detail: disk.problem.clone(),
            revision: None,
            preview_fingerprint: None,
        };
        if disk.problem.is_some() || disk.revision.is_empty() {
            if !disk.encrypted_paths.is_empty()
                || disk.files.iter().any(|f| {
                    f.required
                        && f.revision.is_empty()
                        && matches!(f.role.as_str(), "project" | "env_file")
                })
            {
                review.status = "Review files";
                review.detail =
                    Some("Review the missing or encrypted environment files in Add Stack.".into());
            }
            return Ok(review);
        }
        let revision = disk.review_revision();
        let daemon = disk
            .target
            .rsplitn(3, ':')
            .nth(2)
            .filter(|s| !s.is_empty())
            .ok_or(StackError::ProjectIdentityChanged)?
            .to_owned();
        let protected = !disk.encrypted_paths.is_empty();
        let input = prepare(platform, disk)?;
        let managed = self
            .store
            .find_import_owner(platform, &input.name)
            .await?
            .is_some();
        let creation = if managed {
            Err(StackError::ProjectInUse)
        } else {
            self.store
                .check_host_creation(actor, admin, &input, &daemon)
                .await
        };
        match creation {
            Ok(()) => {}
            Err(StackError::ProjectInUse) => {
                let inventory = self
                    .runtime
                    .runtime_snapshot(
                        platform,
                        &input.name,
                        StackOrchestrationMode::DockerCompose,
                        &self.shutdown.child_token(),
                    )
                    .await?;
                review.containers = inventory.containers.into_iter().map(|c| c.state).collect();
                review.status = "Already managed";
                return Ok(review);
            }
            Err(StackError::Conflict(message)) => {
                review.status = "Conflict";
                review.detail = Some(message);
                return Ok(review);
            }
            Err(error) => return Err(error),
        }
        if protected {
            review.status = "Review files";
            review.detail =
                Some("SOPS setup required. Connect an age credential in Add Stack.".into());
            return Ok(review);
        }
        let StackSpec::Host { host, .. } = &input.spec else {
            return Err(StackError::Forbidden);
        };
        let claim = match self
            .runtime
            .host_import_claim(platform, &input.name, host, &self.shutdown.child_token())
            .await
        {
            Ok(claim) => claim,
            Err(error @ StackError::HostImportReviewRequired) => {
                review.status = "Review files";
                review.detail = Some(error.to_string());
                return Ok(review);
            }
            Err(StackError::Conflict(message)) => {
                review.status = "Conflict";
                review.detail = Some(message);
                return Ok(review);
            }
            Err(error) => return Err(error),
        };
        if let Some(claim) = claim {
            review.containers = claim
                .services
                .iter()
                .flat_map(|service| service.states.iter().cloned())
                .collect();
            let validation = self
                .validate_prepared_import(actor, &input.spec, &claim)
                .await?;
            if let Some(issue) = validation
                .issues
                .into_iter()
                .find(|i| i.severity == "Error")
            {
                review.status = "Conflict";
                review.detail = Some(issue.message);
                return Ok(review);
            }
            review.preview_fingerprint = Some(validation.preview_fingerprint);
            review.status = "Ready";
        } else {
            review.status = "Files only";
        }
        review.revision = Some(import_revision(
            platform,
            revision,
            review.preview_fingerprint.as_deref(),
        ));
        Ok(review)
    }

    async fn import_host_project(
        &self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        item: HostImport,
    ) -> Result<Uuid, StackError> {
        let disk = self
            .read_import_project(actor, admin, platform, item.host)
            .await?;
        if !disk.encrypted_paths.is_empty()
            || disk.problem.is_some()
            || disk.project != item.project
            || disk.revision.is_empty()
            || import_revision(
                platform,
                disk.review_revision(),
                item.preview_fingerprint.as_deref(),
            ) != item.revision
        {
            return Err(StackError::Conflict(
                "The host project changed. Rescan before importing.".into(),
            ));
        }
        let claim = self
            .runtime
            .host_import_claim(
                platform,
                &item.project,
                &disk.selection,
                &self.shutdown.child_token(),
            )
            .await?;
        let input = prepare(platform, disk)?;
        let stack = match (item.preview_fingerprint, claim) {
            (Some(preview_fingerprint), Some(claim)) => {
                self.import_prepared(
                    actor,
                    admin,
                    ImportComposeProject {
                        name: input.name,
                        platform_id: platform,
                        project_name: item.project,
                        spec: input.spec,
                        description: None,
                        tag_ids: vec![],
                        import_kind: StackImportKind::ComposeProject,
                        preview_fingerprint,
                        detected_secret_values: BTreeMap::new(),
                    },
                    claim,
                )
                .await?
            }
            (None, None) => self.persist_creation(actor, admin, &input, false).await?,
            _ => {
                return Err(StackError::Conflict(
                    "The project containers changed. Rescan before importing.".into(),
                ));
            }
        };
        Ok(stack.id)
    }

    pub fn import_host_stacks(
        &self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        projects: Vec<HostImport>,
    ) -> Result<mpsc::Receiver<HostImportProgress>, StackError> {
        if projects.is_empty() || projects.len() > 256 {
            return Err(validation("Select between 1 and 256 projects."));
        }
        let mut directories = BTreeSet::new();
        let mut names = BTreeSet::new();
        for item in &projects {
            if !directories.insert(&item.host.directory) || !names.insert(&item.project) {
                return Err(validation(
                    "Select each directory and Compose project name only once.",
                ));
            }
        }
        let permit = self.reserve_apply_capacity()?;
        // At most two events per project. A disconnected or slow observer must
        // never stall accepted work or a subsequent transaction.
        let (tx, rx) = mpsc::channel(projects.len() * 2);
        let service = self.clone();
        if !self.tasks.spawn(
            "stack-host-import",
            Box::pin(async move {
                let _permit = permit;
                for (index, item) in projects.into_iter().enumerate() {
                    if service.shutdown.is_cancelled() {
                        return Err(StackError::Cancelled);
                    }
                    let _ = tx.try_send(HostImportProgress::Importing(index));
                    let result = service
                        .import_host_project(actor, admin, platform, item)
                        .await;
                    let _ = tx.try_send(HostImportProgress::Finished(index, result));
                }
                Ok(())
            }),
        ) {
            return Err(StackError::Cancelled);
        }
        Ok(rx)
    }
}
