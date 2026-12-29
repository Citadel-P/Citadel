use super::*;
use citadel_primitives::AuthorizedResource;
impl StackService {
    pub async fn preflight_swarm(
        &self,
        compose_files: &[String],
        bindings: &[crate::StackBuildImageBinding],
    ) -> Result<crate::SwarmStackCompatibilityReport, StackError> {
        analyze_swarm_compatibility(compose_files, bindings)
    }

    pub async fn preflight_swarm_source(
        &self,
        platform_id: Uuid,
        name: &str,
        stack_source: crate::StackSource,
        spec: &StackSpec,
        drift_policy: Option<&crate::StackDriftPolicy>,
    ) -> Result<crate::SwarmStackCompatibilityReport, StackError> {
        if spec.source() != stack_source {
            return Err(validation(
                "Stack source and specification type must match.",
            ));
        }
        spec.validate()?;
        let source = self
            .materialize_import_source(
                platform_id,
                "swarm-preflight",
                name,
                spec,
                crate::StackImportKind::SwarmStack,
            )
            .await?;
        let mut report = analyze_swarm_compatibility(
            &source.compose_contents()?,
            &spec.common().build_image_bindings,
        )?;
        let common = spec.common();
        for (invalid, code, field, message) in [
            (
                common.destroy_before_deploy,
                "stack.destroy_before_deploy",
                "spec.destroyBeforeDeploy",
                "Destroy before deploy is only available for Docker Standalone Stacks.",
            ),
            (
                common
                    .pre_deploy
                    .as_ref()
                    .is_some_and(|c| c.commands.iter().any(|c| !c.trim().is_empty())),
                "stack.pre_deploy",
                "spec.preDeploy",
                "Pre-deploy commands are only available for Docker Standalone Stacks.",
            ),
            (
                common
                    .post_deploy
                    .as_ref()
                    .is_some_and(|c| c.commands.iter().any(|c| !c.trim().is_empty())),
                "stack.post_deploy",
                "spec.postDeploy",
                "Post-deploy commands are only available for Docker Standalone Stacks.",
            ),
            (
                drift_policy.is_some_and(|p| p.mode != crate::StackDriftMode::Disabled),
                "stack.container_drift",
                "driftPolicy.mode",
                "Container drift management is only available for Docker Standalone Stacks.",
            ),
        ] {
            if invalid {
                report.is_compatible = false;
                report.issues.push(crate::SwarmStackCompatibilityIssue {
                    severity: crate::SwarmStackCompatibilitySeverity::Error,
                    code: code.into(),
                    message: message.into(),
                    field_path: Some(field.into()),
                });
            }
        }
        Ok(report)
    }

    pub async fn import_draft(
        &self,
        platform_id: Uuid,
        project_name: &str,
        import_kind: Option<crate::StackImportKind>,
    ) -> Result<ComposeProjectImportDraft, StackError> {
        let claim = self
            .runtime
            .import_claim(
                platform_id,
                project_name,
                import_kind,
                &self.shutdown.child_token(),
            )
            .await?;
        let existing = self
            .store
            .find_import_owner(platform_id, project_name)
            .await?;
        let mut issues = Vec::new();
        if existing.is_some() {
            issues.push(StackAdoptionIssue {
                code: "ExistingCitadelOwnership".to_owned(),
                message: "This runtime project is already owned by a Citadel Stack.".to_owned(),
                severity: "Error".to_owned(),
                field_path: None,
            });
        }
        let runtime_fingerprint = import_runtime_fingerprint(&claim);
        Ok(ComposeProjectImportDraft {
            import_kind: claim.import_kind,
            source: ComposeProjectImportSource {
                platform_id,
                platform_name: claim.platform_name,
                project_name: project_name.to_owned(),
                container_ids: claim.container_ids,
                container_names: claim.container_names,
                services: claim.services,
            },
            draft: ComposeProjectStackDraft {
                name: project_name.to_owned(),
                platform_id,
                description: Some(format!("Imported from Docker project '{project_name}'.")),
                drift_policy: crate::StackDriftPolicy::default(),
                tag_ids: Vec::new(),
            },
            issues,
            runtime_fingerprint,
        })
    }

    pub async fn validate_import(
        &self,
        (actor, administrator): (ActorId, bool),
        platform_id: Uuid,
        project_name: &str,
        name: &str,
        stack_source: crate::StackSource,
        spec: &StackSpec,
        import_kind: Option<crate::StackImportKind>,
    ) -> Result<ComposeProjectImportValidation, StackError> {
        let mut name = name.to_owned();
        normalize_name(&mut name)?;
        if spec.source() != stack_source {
            return Err(validation(
                "Stack source and specification type must match.",
            ));
        }
        let mut normalized = spec.clone();
        set_import_project(&mut normalized, project_name)?;
        if matches!(normalized, StackSpec::Host { .. }) {
            let capture = self
                .preview_host_spec(actor, administrator, platform_id, &normalized)
                .await?;
            normalized.link_host(capture)?;
        }
        normalized.validate()?;
        let claim = self
            .runtime
            .import_claim(
                platform_id,
                project_name,
                import_kind,
                &self.shutdown.child_token(),
            )
            .await?;
        if import_kind.is_some_and(|kind| kind != claim.import_kind) {
            return Err(validation(
                "The requested import kind does not match the Platform runtime.",
            ));
        }
        self.validate_prepared_import(&name, &normalized, &claim)
            .await
    }

    pub(super) async fn validate_prepared_import(
        &self,
        name: &str,
        spec: &StackSpec,
        claim: &StackImportClaim,
    ) -> Result<ComposeProjectImportValidation, StackError> {
        let source = self
            .materialize_import_source(
                claim.platform_id,
                &claim.project_name,
                name,
                spec,
                claim.import_kind,
            )
            .await?;
        let compose_files = source.compose_contents()?;
        let mut desired = parse_compose(&compose_files)?;
        if let StackSpec::Host { services, .. } = spec {
            desired.services.retain(|s| services.contains(&s.name));
        }
        let desired_by_name = desired
            .services
            .iter()
            .map(|service| (service.name.as_str(), service.image.clone()))
            .collect::<BTreeMap<_, _>>();
        let runtime_by_name = claim
            .services
            .iter()
            .map(|service| (service.name.as_str(), service))
            .collect::<BTreeMap<_, _>>();
        let names = desired_by_name
            .keys()
            .chain(runtime_by_name.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        let services: Vec<ComposeProjectServiceComparison> = names
            .iter()
            .map(|name| {
                let runtime = runtime_by_name.get(name);
                ComposeProjectServiceComparison {
                    name: (*name).to_owned(),
                    runtime_container_count: runtime.map_or(0, |value| value.container_count),
                    runtime_image: runtime.and_then(|value| value.image.clone()),
                    defined_in_source: desired_by_name.contains_key(name),
                    source_image: desired_by_name.get(name).cloned().flatten(),
                }
            })
            .collect();
        let mut issues = Vec::new();
        if claim.import_kind == crate::StackImportKind::SwarmStack {
            let compatibility =
                analyze_swarm_compatibility(&compose_files, &spec.common().build_image_bindings)?;
            issues.extend(compatibility.issues.into_iter().map(|issue| {
                StackAdoptionIssue {
                    code: issue.code,
                    message: issue.message,
                    severity: match issue.severity {
                        crate::SwarmStackCompatibilitySeverity::Warning => "Warning",
                        crate::SwarmStackCompatibilitySeverity::Error => "Error",
                    }
                    .to_owned(),
                    field_path: issue.field_path,
                }
            }));
        }
        for comparison in &services {
            if !comparison.defined_in_source {
                issues.push(StackAdoptionIssue {
                    code: "MissingSourceService".to_owned(),
                    message: format!(
                        "Runtime Service '{}' is not defined by the selected source.",
                        comparison.name
                    ),
                    severity: "Error".to_owned(),
                    field_path: Some(format!("services.{}", comparison.name)),
                });
            }
        }
        let spec_json =
            serde_json::to_string(spec).map_err(|error| StackError::Storage(error.to_string()))?;
        let preview_fingerprint = compose_digest(&[
            import_runtime_fingerprint(claim),
            spec_json,
            source.resolved_commit_sha.unwrap_or_default(),
        ]);
        Ok(ComposeProjectImportValidation {
            services,
            issues,
            preview_fingerprint,
            importable_sensitive_environment_names: Vec::new(),
            can_import_sensitive_environment_values: false,
        })
    }

    pub async fn import(
        &self,
        caller: impl Into<crate::StackCaller>,
        administrator: bool,
        mut input: ImportComposeProject,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        let caller = caller.into();
        let actor = caller.actor();
        normalize_name(&mut input.name)?;
        normalize_description(&mut input.description)?;
        caller.authorize_commands(&input.spec)?;
        set_import_project(&mut input.spec, &input.project_name)?;
        input.spec.validate()?;
        if matches!(input.spec, StackSpec::Host { .. }) {
            let capture = self
                .preview_host_spec(actor, administrator, input.platform_id, &input.spec)
                .await?;
            input.spec.link_host(capture)?;
        }
        let claim = self
            .runtime
            .import_claim(
                input.platform_id,
                &input.project_name,
                Some(input.import_kind),
                &self.shutdown.child_token(),
            )
            .await?;
        self.import_prepared(actor, administrator, input, claim)
            .await
    }

    pub(super) async fn import_prepared(
        &self,
        actor: ActorId,
        administrator: bool,
        input: ImportComposeProject,
        mut claim: StackImportClaim,
    ) -> Result<AuthorizedResource<crate::Stack>, StackError> {
        let source = self
            .materialize_import_source(
                input.platform_id,
                &input.project_name,
                &input.name,
                &input.spec,
                claim.import_kind,
            )
            .await?;
        let compose_files = source.compose_contents()?;
        let mut desired = parse_compose(&compose_files)?;
        if let StackSpec::Host { services, .. } = &input.spec {
            desired.services.retain(|s| services.contains(&s.name));
        }
        if claim.import_kind == crate::StackImportKind::SwarmStack
            && let Some(issue) = analyze_swarm_compatibility(
                &compose_files,
                &input.spec.common().build_image_bindings,
            )?
            .issues
            .into_iter()
            .find(|issue| issue.severity == crate::SwarmStackCompatibilitySeverity::Error)
        {
            return Err(validation(&issue.message));
        }
        let desired_names = desired
            .services
            .iter()
            .map(|service| service.name.as_str())
            .collect::<BTreeSet<_>>();
        if let Some(service) = claim
            .services
            .iter()
            .find(|service| !desired_names.contains(service.name.as_str()))
        {
            return Err(validation(&format!(
                "Runtime Service '{}' is not defined by the selected source.",
                service.name
            )));
        }
        let spec_json = serde_json::to_string(&input.spec)
            .map_err(|error| StackError::Storage(error.to_string()))?;
        let expected_fingerprint = compose_digest(&[
            import_runtime_fingerprint(&claim),
            spec_json,
            source.resolved_commit_sha.clone().unwrap_or_default(),
        ]);
        if expected_fingerprint != input.preview_fingerprint
            || claim.import_kind != input.import_kind
        {
            return Err(StackError::Conflict(
                "The runtime Stack changed after it was reviewed. Refresh the import draft."
                    .to_owned(),
            ));
        }
        claim.git_source = super::apply::git_source(
            &input.spec,
            source.resolved_commit_sha.as_deref(),
            None,
            &compose_files,
        );
        let imported = self
            .store
            .import(actor, administrator, &input, &claim)
            .await?;
        self.notifier.changed(imported.id, "imported");
        Ok(imported)
    }

    pub(super) async fn materialize_import_source(
        &self,
        platform_id: Uuid,
        project_name: &str,
        name: &str,
        spec: &StackSpec,
        import_kind: crate::StackImportKind,
    ) -> Result<crate::StackApplySource, StackError> {
        match spec {
            StackSpec::Host { host, snapshot, .. } => {
                if import_kind != crate::StackImportKind::ComposeProject {
                    return Err(validation("Host files require Standalone Docker."));
                }
                snapshot.as_ref().ok_or(StackError::Forbidden)?.source(host)
            }
            StackSpec::WebEditor { compose_file, .. } => Ok(crate::StackApplySource {
                host: None,
                config_volumes: Default::default(),
                private_environment: false,
                generated_env_path: None,
                files: vec![StackSourceFile {
                    relative_path: "compose.yml".to_owned(),
                    content: compose_file.as_bytes().to_vec(),
                }],
                compose_paths: vec!["compose.yml".to_owned()],
                env_file_paths: Vec::new(),
                working_directory: ".".to_owned(),
                labels_override_path: None,
                resolved_commit_sha: None,
            }),
            StackSpec::Git { .. } => {
                let materializer = self.source_materializer.as_ref().ok_or_else(|| {
                    validation("Git Stack source materialization is unavailable.")
                })?;
                let cancellation = self.shutdown.child_token();
                materializer
                    .materialize(
                        &StackOperationClaim {
                            registry_association: None,
                            stack_id: Uuid::nil(),
                            release_id: Uuid::nil(),
                            platform_id,
                            name: name.to_owned(),
                            project_name: project_name.to_owned(),
                            platform_type: match import_kind {
                                crate::StackImportKind::ComposeProject => {
                                    citadel_platforms::PlatformKind::Docker
                                }
                                crate::StackImportKind::SwarmStack => {
                                    citadel_platforms::PlatformKind::DockerSwarm
                                }
                            },
                            spec: spec.clone(),
                            row_version: 0,
                            actor_id: Uuid::nil(),
                            operation: "ValidateImport".to_owned(),
                            service_names: Vec::new(),
                        },
                        &cancellation,
                    )
                    .await
            }
        }
    }
}

fn set_import_project(spec: &mut StackSpec, project: &str) -> Result<(), StackError> {
    spec.validate_import_files()?;
    let name = &mut spec.common_mut().project_name;
    if name.as_deref().is_some_and(|name| name != project) {
        return Err(validation(
            "The Stack project name must match the Docker project being imported.",
        ));
    }
    *name = Some(project.to_owned());
    Ok(())
}
impl StackService {
    pub(super) async fn preview_host_spec(
        &self,
        actor: ActorId,
        administrator: bool,
        platform: Uuid,
        spec: &StackSpec,
    ) -> Result<crate::host::HostSnapshot, StackError> {
        let StackSpec::Host {
            host,
            common,
            revision,
            ..
        } = spec
        else {
            return Err(StackError::Forbidden);
        };
        if !administrator {
            self.store
                .authorize_host_files(actor, administrator, platform, None)
                .await?;
        }
        let disk = self
            .runtime
            .host_files(
                platform,
                crate::host::HostRequest::Read {
                    restricted: !administrator,
                    preview_path: None,
                    host: host.clone(),
                    project: common.project_name.clone().unwrap_or_default(),
                    approved: None,
                },
                &self.shutdown.child_token(),
            )
            .await?;
        if disk.review_revision() != *revision || disk.problem.is_some() {
            return Err(StackError::Conflict(
                "Host files changed. Load the Compose project again.".into(),
            ));
        }
        Ok(disk)
    }
}
