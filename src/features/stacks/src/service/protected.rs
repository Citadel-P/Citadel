use super::*;
use crate::{
    host::HostRequest,
    sops::{Plan, SopsResolver, SopsReview, SopsSource},
};
use citadel_primitives::ActorId;

pub(super) async fn prepare_apply(
    resolver: Option<&dyn SopsResolver>,
    runtime: &dyn StackRuntime,
    claim: &mut StackOperationClaim,
    source: &mut StackApplySource,
    cancel: &CancellationToken,
    sender: &mpsc::Sender<StackProgressItem>,
) -> Result<Option<(Uuid, SopsSource, i64)>, StackError> {
    let spec = &claim.spec;
    let Some(config) = spec.common().sops.as_ref() else {
        // Git and Web Editor check the paths while preparing Compose inputs.
        if matches!(spec, StackSpec::Host { snapshot: Some(disk), .. } if !disk.encrypted_paths.is_empty())
        {
            return Err(validation(
                "Connect a SOPS credential before deploying protected files.",
            ));
        }
        return Ok(None);
    };
    spec.validate_sops()?;
    let mut plan = Plan::read(source, spec, true)?;
    if plan.review.needs_review || config.approval.is_none() {
        return Err(validation(
            "SOPS file access changed. Review the files and test access again.",
        ));
    }
    let verified = open(
        resolver,
        None,
        claim.platform_id,
        spec,
        source,
        &mut plan,
        cancel,
    )
    .await?;
    // Rollback already has the services verified for the frozen inputs.
    // Re-reading the live directory would validate a different release.
    if claim.operation != "Rollback" {
        validate_host(
            runtime,
            claim.platform_id,
            false,
            &mut claim.spec,
            source,
            &plan,
            cancel,
        )
        .await?;
    }
    // Count each verified input once, even when several services share it.
    // The deployment stream must not reveal the names inside private files.
    let _ = sender
        .send(StackProgressItem::system(resolution_message::sops_summary(
            plan.selected.len(),
            plan.selected.iter().map(|file| file.keys.len()).sum(),
        )))
        .await;
    // Historical releases use the current authorized material. Verify that same
    // observed revision at dispatch, even if a newer identity can open old data.
    Ok(Some(verified))
}

async fn open(
    resolver: Option<&dyn SopsResolver>,
    actor: Option<ActorId>,
    platform: Uuid,
    spec: &StackSpec,
    source: &mut StackApplySource,
    plan: &mut Plan,
    cancel: &CancellationToken,
) -> Result<(Uuid, SopsSource, i64), StackError> {
    let Some(config) = spec.common().sops.as_ref() else {
        return Err(validation("Choose an age credential."));
    };
    let credential = config.credential()?;
    let resolver = resolver.ok_or_else(|| validation("SOPS is unavailable."))?;
    let scope = spec.sops_source(platform)?;
    let inputs = plan
        .selected
        .iter()
        .map(|file| source.files[file.source].content.as_slice())
        .collect();
    let (outputs, revision) = tokio::time::timeout(
        Duration::from_secs(30),
        resolver.open(actor, credential, &scope, inputs, cancel),
    )
    .await
    .map_err(|_| validation("SOPS verification timed out."))??;
    if outputs.len() != plan.selected.len() {
        return Err(StackError::Forbidden);
    }
    for (file, plaintext) in plan.selected.iter().zip(outputs) {
        plan.check_plain(&plaintext, &file.keys)?;
        plan.review.files[file.row].names = file.keys.iter().cloned().collect();
        source.files[file.source].content = plaintext;
    }
    source.private_environment = true;
    source.protected_dotenv = true;
    resolver.verify(actor, credential, &scope, revision).await?;
    Ok((credential, scope, revision))
}

async fn validate_host(
    runtime: &dyn StackRuntime,
    platform: Uuid,
    restricted: bool,
    spec: &mut StackSpec,
    source: &StackApplySource,
    plan: &Plan,
    cancel: &CancellationToken,
) -> Result<(), StackError> {
    if let StackSpec::Host {
        host,
        snapshot,
        services,
        ..
    } = spec
    {
        let disk = snapshot
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        let inputs = plan
            .selected
            .iter()
            .map(|selected| {
                let file = &source.files[selected.source];
                Ok((
                    host.physical_input(&file.relative_path).to_owned(),
                    String::from_utf8(file.content.clone()).map_err(|_| StackError::Forbidden)?,
                ))
            })
            .collect::<Result<Vec<_>, StackError>>()?;
        let result = runtime
            .host_files(
                platform,
                HostRequest::ValidateSops {
                    restricted,
                    host: host.clone(),
                    project: disk.project.clone(),
                    revision: disk.revision.clone(),
                    inputs,
                },
                cancel,
            )
            .await?;
        if result.target != disk.target
            || result.revision != disk.revision
            || result.services.is_empty()
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        // The immutable file capture can predate the credential binding.
        // Only the release records the effective, merged service list.
        *services = result.services;
    }
    Ok(())
}

impl StackService {
    // Resolve only exact revisions of this Stack. Neither a client-provided
    // file-set ID nor another Stack's revision can be used to select a blob.
    pub(super) async fn review_files(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        spec: &mut StackSpec,
    ) -> Result<(), StackError> {
        if matches!(spec, StackSpec::Host { .. }) {
            return Ok(());
        }
        let mut saved = self
            .store
            .files(actor, admin, id, crate::files::FileRequest::Prepare)
            .await?;
        let mut files = spec
            .common_mut()
            .files
            .take()
            .unwrap_or_else(|| std::mem::take(&mut saved));
        if files.len() > 64 {
            return Err(StackError::Forbidden);
        }
        for file in &mut files {
            if file.content.is_none() {
                let revision = file.revision.ok_or(StackError::NotFound)?;
                let original = saved
                    .iter()
                    .find(|f| f.revision == Some(revision) && f.kind == file.kind)
                    .ok_or(StackError::NotFound)?;
                file.content.clone_from(&original.content);
                file.bindings.clone_from(&original.bindings);
            }
        }
        if !files.is_empty() {
            spec.common_mut().files = Some(files)
        }
        Ok(())
    }

    pub async fn review_sops(
        &self,
        (actor, admin): (ActorId, bool),
        platform: Uuid,
        existing: Option<(Uuid, i64)>,
        mut spec: StackSpec,
        test: bool,
        revision: Option<&str>,
    ) -> Result<SopsReview, StackError> {
        let _permit = self
            .operations
            .acquire()
            .await
            .map_err(|_| StackError::Cancelled)?;
        spec.derive_host_mappings();
        let mut saved_approval = None;
        if let Some((id, version)) = existing {
            let current = self.store.get_authorized(actor, admin, id).await?;
            if current.platform_id != Some(platform)
                || current.row_version != version
                || current.stack_source != spec.source()
                || matches!((&current.spec, &spec),
                    (Some(StackSpec::Host {host: saved, ..}), StackSpec::Host {host, ..})
                    if saved.directory != host.directory || saved.target != host.target)
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            if let Some(saved) = current.spec.as_ref().and_then(|s| s.common().sops.as_ref())
                && Some(saved) == spec.common().sops.as_ref()
            {
                saved_approval = saved.approval.clone();
            }
            self.review_files(actor, admin, id, &mut spec).await?;
        }
        // Structural discovery can run before a credential or registry is chosen.
        if let Some(config) = spec.common().sops.as_ref() {
            crate::sops::SopsFile::validate(&config.files)?;
        }
        if let StackSpec::Host { host, revision, .. } = &spec {
            host.validate()?;
            if revision.is_empty() {
                return Err(validation("Load the Host files first."));
            }
            let capture = self
                .preview_host_spec(actor, admin, platform, existing.map(|(id, _)| id), &spec)
                .await?;
            spec.pin_host(capture)?;
        }
        if test {
            if revision.is_none() {
                return Err(validation("Review the selected files first."));
            }
            spec.validate_sops()?;
        }
        if matches!(spec, StackSpec::Git { .. }) {
            let config = spec.common_mut().sops.take();
            spec.validate()?;
            spec.common_mut().sops = config;
        }
        let mut source = self.materialize_review_source(&spec).await?;
        let mut plan = setup_plan(&spec, &mut source, test)?;
        if revision.is_some_and(|r| r != plan.review.revision) {
            return Err(StackError::Conflict(
                "The selected files changed. Reload and retry.".into(),
            ));
        }
        let review = if test {
            self.check_sops((actor, admin), platform, &mut spec, &mut source, &mut plan)
                .await?;
            plan.review
        } else {
            plan.into_discovery(saved_approval)
        };
        if let Some((id, version)) = existing
            && self
                .store
                .get_authorized(actor, admin, id)
                .await?
                .row_version
                != version
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(review)
    }

    async fn check_sops(
        &self,
        actor: (ActorId, bool),
        platform: Uuid,
        spec: &mut StackSpec,
        source: &mut StackApplySource,
        plan: &mut Plan,
    ) -> Result<(), StackError> {
        let cancel = self.shutdown.child_token();
        let _guard = cancel.clone().drop_guard();
        let (_, _, revision) = open(
            self.sops.as_deref(),
            Some(actor.0),
            platform,
            spec,
            source,
            plan,
            &cancel,
        )
        .await?;
        validate_host(
            self.runtime.as_ref(),
            platform,
            !actor.1,
            spec,
            source,
            plan,
            &cancel,
        )
        .await?;
        let config = spec
            .common_mut()
            .sops
            .as_mut()
            .ok_or(StackError::Forbidden)?;
        config.approval.clone_from(&plan.review.approval);
        config.material_revision = Some(revision);
        Ok(())
    }

    /// Imports must validate the exact source compared with Docker. Ordinary
    /// saves may leave encrypted files pending until a credential is attached.
    pub(super) async fn prepare_sops_save(
        &self,
        actor: (ActorId, bool),
        platform: Uuid,
        spec: &mut StackSpec,
        import: Option<&mut StackApplySource>,
    ) -> Result<(), StackError> {
        let pending = import.is_none() && spec.needs_sops_credential();
        let mut review;
        let source = match import {
            Some(source) => source,
            None => {
                review = self.materialize_review_source(spec).await?;
                &mut review
            }
        };
        let mut plan = setup_plan(spec, source, true)?;
        if pending || spec.common().sops.is_none() {
            return Ok(());
        }
        if plan.review.needs_review
            && spec
                .common()
                .sops
                .as_ref()
                .is_some_and(|s| s.approval.is_some())
        {
            return Err(validation(
                "SOPS file access changed. Review the files and test access again.",
            ));
        }
        self.check_sops(actor, platform, spec, source, &mut plan)
            .await
    }
}

fn setup_plan(
    spec: &StackSpec,
    source: &mut StackApplySource,
    strict: bool,
) -> Result<Plan, StackError> {
    crate::files::stage_inputs(source, spec)?;
    Plan::read(source, spec, strict)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Resolver(AtomicUsize);

    impl SopsResolver for Resolver {
        fn open<'a>(
            &'a self,
            _: Option<ActorId>,
            _: Uuid,
            scope: &'a SopsSource,
            documents: Vec<&'a [u8]>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<crate::sops::OpenedDocuments, StackError>> {
            Box::pin(async move {
                assert!(matches!(scope, SopsSource::WebEditor(_)));
                assert_eq!(documents.len(), 1);
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok((vec![b"TOKEN=synthetic-secret".to_vec()], 42))
            })
        }
        fn verify<'a>(
            &'a self,
            _: Option<ActorId>,
            _: Uuid,
            _: &'a SopsSource,
            revision: i64,
        ) -> BoxFuture<'a, Result<(), StackError>> {
            Box::pin(async move {
                assert_eq!(revision, 42);
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn repeated_uses_open_once_and_never_mutate_the_saved_upload() {
        let text = "TOKEN=ENC[AES256_GCM,...]\nsops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,...]\n";
        let yaml =
            "services: {api: {image: test, env_file: .env}, worker: {image: test, env_file: .env}}";
        let mut spec: StackSpec = serde_json::from_value(serde_json::json!({
            "$type": "WebEditor", "composeFile":yaml,
            "sops": {"credentialId": Uuid::now_v7(),"files":[{"path":".env"}]}
        }))
        .unwrap();
        spec.common_mut().files = Some(vec![crate::files::StackFile {
            path: ".env".into(),
            kind: crate::files::FileKind::Environment,
            project: true,
            content: Some(text.into()),
            revision: Some(Uuid::now_v7()),
            bindings: None,
        }]);
        let mut input = StackApplySource {
            host: None,
            private_environment: false,
            protected_dotenv: false,
            generated_env_path: None,
            working_directory: ".".into(),
            labels_override_path: None,
            config_volumes: Default::default(),
            resolved_commit_sha: None,
            compose_paths: vec!["compose.yml".into()],
            env_file_paths: vec![],
            files: vec![StackSourceFile {
                relative_path: "compose.yml".into(),
                content: yaml.as_bytes().to_vec(),
            }],
        };
        let mut plan = setup_plan(&spec, &mut input, true).unwrap();
        let resolver = Resolver(AtomicUsize::new(0));
        open(
            Some(&resolver),
            None,
            Uuid::now_v7(),
            &spec,
            &mut input,
            &mut plan,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(resolver.0.load(Ordering::SeqCst), 1);
        assert!(input.private_environment && input.protected_dotenv);
        assert_eq!(plan.review.files[0].role, "both");
        assert_eq!(plan.review.files[0].services, ["api", "worker"]);
        assert_eq!(plan.review.files[0].names, ["TOKEN"]);
        assert!(
            !serde_json::to_string(&plan.review)
                .unwrap()
                .contains("synthetic-secret")
        );
        assert_eq!(
            spec.common().files.as_ref().unwrap()[0].content.as_deref(),
            Some(text)
        );
    }
}
