use super::apply::*;
use super::mutations::*;
use crate::PreparedDeploymentImage;
use crate::RuntimeDeploymentResult;
use citadel_primitives::AuthorizedResource;
use futures_util::future::BoxFuture;

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::FutureExt;
use serde_json::json;
use tokio::sync::Notify;

use super::*;
use crate::DeploymentImageInfo;
use crate::UpdateBehavior;

#[test]
fn metadata_normalization_retains_deployment_specific_limits() {
    let mut name = " api.v1 ".to_owned();
    normalize_name(&mut name).unwrap();
    assert_eq!(name, "api.v1");
    for invalid in ["api service", ".api", "_api", "-api"] {
        assert!(normalize_name(&mut invalid.to_owned()).is_err());
    }
    assert!(normalize_name(&mut "a".repeat(65)).is_err());
    let mut description = Some(" \t ".to_owned());
    normalize_description(&mut description).unwrap();
    assert_eq!(description, None);
    assert!(normalize_description(&mut Some("é".repeat(300))).is_ok());
    assert!(normalize_description(&mut Some("é".repeat(301))).is_err());
}

fn spec() -> DeploymentSpec {
    DeploymentSpec {
        image: DeploymentImageInfo::Local {
            image_id: "image".to_owned(),
        },
        update_behavior: UpdateBehavior::Disabled,
        life_cycle_spec: None,
        resource_spec: None,
        security_spec: None,
        labels: None,
        ports: None,
        volumes: None,
        networks: None,
        command: None,
        config_files: None,
        sops: None,
        environment_import: Vec::new(),
        environment_variables: None,
    }
}

#[test]
fn non_external_images_cannot_enable_auto_update() {
    let mut value = spec();
    value.update_behavior = UpdateBehavior::Notify;
    assert!(value.validate().is_err());
}

#[test]
fn preserving_provenance_only_applies_to_same_build_project() {
    let project = Uuid::now_v7();
    let current = DeploymentImageInfo::Build {
        build_project_id: project,
        redeploy_on_build: false,
        resolved_image_reference: Some("repo:build".to_owned()),
        resolved_digest: Some("sha256:abc".to_owned()),
        resolved_build_run_id: Some(Uuid::now_v7()),
        applied_image_reference: None,
        applied_digest: None,
        applied_build_run_id: None,
        applied_at: None,
    };
    let next = DeploymentImageInfo::Build {
        build_project_id: project,
        redeploy_on_build: true,
        resolved_image_reference: None,
        resolved_digest: None,
        resolved_build_run_id: None,
        applied_image_reference: None,
        applied_digest: None,
        applied_build_run_id: None,
        applied_at: None,
    }
    .preserving_provenance_from(&current);
    assert!(matches!(
        next,
        DeploymentImageInfo::Build {
            resolved_digest: Some(_),
            ..
        }
    ));
}

fn build_spec(project: Uuid, redeploy_on_build: bool) -> DeploymentSpec {
    DeploymentSpec {
        image: DeploymentImageInfo::Build {
            build_project_id: project,
            redeploy_on_build,
            resolved_image_reference: None,
            resolved_digest: None,
            resolved_build_run_id: None,
            applied_image_reference: None,
            applied_digest: None,
            applied_build_run_id: None,
            applied_at: None,
        },
        ..spec()
    }
}

#[test]
fn external_image_updates_only_keep_the_stored_digest_for_the_same_registry_and_tag() {
    let current = DeploymentSpec {
        image: DeploymentImageInfo::External {
            registry_id: Uuid::from_u128(0x100),
            image_tag: "nginx:alpine".into(),
            resolved_digest: Some("nginx@sha256:applied".into()),
        },
        ports: Some(vec!["8086:8080/tcp".into()]),
        ..spec()
    };
    let update = |patch| merge_spec(&current, patch).unwrap().for_update(&current);
    let edited = update(json!({"ports":["8087:8080/tcp"]}));
    assert_eq!(edited.image, current.image);
    assert_eq!(edited.ports.unwrap(), ["8087:8080/tcp"]);
    for digest in [json!(null), json!("sha256:client")] {
        let edited = update(json!({"image":{"resolvedDigest":digest}}));
        assert_eq!(edited.image, current.image);
    }
    for patch in [
        json!({"image":{"imageTag":"nginx:latest"}}),
        json!({"image":{"registryId":Uuid::from_u128(0x200)}}),
    ] {
        assert!(matches!(
            update(patch).image,
            DeploymentImageInfo::External {
                resolved_digest: None,
                ..
            }
        ));
    }
}

#[test]
fn merge_patch_preserves_unspecified_configuration_and_accepts_lowercase_enums() {
    let current = DeploymentSpec {
        image: DeploymentImageInfo::External {
            registry_id: Uuid::from_u128(0x100),
            image_tag: "nginx:latest".to_owned(),
            resolved_digest: Some("sha256:old".to_owned()),
        },
        update_behavior: UpdateBehavior::AutoDeploy,
        ports: Some(vec!["80:80".to_owned()]),
        ..spec()
    };

    let merged = merge_spec(&current, json!({"updateBehavior":"disabled"})).unwrap();

    assert_eq!(merged.update_behavior, UpdateBehavior::Disabled);
    assert_eq!(merged.ports, current.ports);
    assert_eq!(merged.image, current.image);
}

#[test]
fn merge_patch_resets_one_protection_without_resetting_the_other() {
    let current = merge_spec(
        &spec(),
        json!({"securitySpec": {"privateCgroupNamespace": true, "noNewPrivileges": true}}),
    )
    .unwrap();
    let updated = merge_spec(
        &current,
        json!({"securitySpec": {"privateCgroupNamespace": false}}),
    )
    .unwrap();
    let security = updated.security_spec.unwrap();
    assert!(!security.private_cgroup_namespace);
    assert!(security.no_new_privileges);
}

#[test]
fn merge_patch_rejects_a_non_object_spec() {
    assert!(matches!(
        merge_spec(&spec(), json!([])),
        Err(DeploymentError::Validation(_))
    ));
}

#[test]
fn automated_operations_policy_ignores_unrelated_changes() {
    let project = Uuid::now_v7();
    let current = build_spec(project, true);
    let mut proposed = current.clone();
    proposed.labels = Some(std::collections::BTreeMap::from([(
        "env".to_owned(),
        "prod".to_owned(),
    )]));

    assert!(!expands_automated_operations(Some(&current), &proposed));
}

#[test]
fn automated_operations_policy_detects_a_build_target_change() {
    let current = build_spec(Uuid::now_v7(), true);
    let proposed = build_spec(Uuid::now_v7(), true);

    assert!(expands_automated_operations(Some(&current), &proposed));
}

#[test]
fn automated_operations_policy_allows_disabling_redeploy_on_build() {
    let project = Uuid::now_v7();
    let current = build_spec(project, true);
    let proposed = build_spec(project, false);

    assert!(!expands_automated_operations(Some(&current), &proposed));
}

#[test]
fn operational_guardrails_policy_detects_only_new_auto_deploy_authority() {
    let mut disabled = spec();
    disabled.image = DeploymentImageInfo::External {
        registry_id: Uuid::from_u128(0x100),
        image_tag: "nginx:latest".to_owned(),
        resolved_digest: None,
    };
    let mut automatic = disabled.clone();
    automatic.update_behavior = UpdateBehavior::AutoDeploy;
    let mut unrelated = automatic.clone();
    unrelated.labels = Some(std::collections::BTreeMap::from([(
        "env".to_owned(),
        "prod".to_owned(),
    )]));

    assert!(expands_operational_guardrails(Some(&disabled), &automatic));
    assert!(!expands_operational_guardrails(
        Some(&automatic),
        &unrelated
    ));
    assert!(!expands_operational_guardrails(Some(&automatic), &disabled));
}

#[test]
fn deployment_error_redaction_preserves_kind_and_formats_runtime_context_once() {
    let values = vec!["private-token".to_owned(), String::new()];
    let error = redact_error(
        DeploymentError::Runtime("Docker rejected private-token".to_owned()),
        &values,
    );
    assert_eq!(
        error.to_string(),
        "Deployment runtime is unavailable: Docker rejected ********"
    );
    assert!(matches!(error, DeploymentError::Runtime(_)));
    let error = redact_error(
        DeploymentError::Validation("Invalid private-token".to_owned()),
        &values,
    );
    assert!(
        matches!(&error, DeploymentError::Validation(message) if message == "Invalid ********")
    );
    assert_eq!(deployment_error_code(&error), 400);
    assert!(matches!(
        redact_error(DeploymentError::Cancelled, &values),
        DeploymentError::Cancelled
    ));
}

#[test]
fn runtime_error_masks_overlapping_values_without_expanding_masks() {
    let mut message = "Docker rejected clé-long and token".to_owned();
    redact_message(
        &mut message,
        &["clé".into(), "clé-long".into(), "token".into(), "*".into()],
    );
    assert_eq!(message, "Docker rejected ******** and ********");
    let mut message = "invalid *".to_owned();
    redact_message(&mut message, &["*".into(), "*".into()]);
    assert_eq!(message, "Sensitive output hidden.");
}

#[test]
fn deployment_environment_injects_only_referenced_bindings_and_masks_secrets() {
    let configured = vec![
        "LOG_LEVEL=${LOG_LEVEL}".to_owned(),
        "API_TOKEN".to_owned(),
        "UNCHANGED=value".to_owned(),
    ];
    let referenced = referenced_binding_names(&configured).unwrap();
    let resolved = ResolvedDeploymentBindings {
        evidence: Default::default(),
        entries: vec![
            resolved_binding("LOG_LEVEL", "debug", false),
            resolved_binding("API_TOKEN", "very-secret", true),
            resolved_binding("UNUSED", "must-not-be-injected", true),
        ],
    };

    let environment = build_environment(&configured, &referenced, &resolved).unwrap();

    assert_eq!(
        environment.values,
        [
            "LOG_LEVEL=debug",
            "API_TOKEN=very-secret",
            "UNCHANGED=value"
        ]
    );
    assert_eq!(environment.snapshots.len(), 2);
    assert_eq!(environment.snapshots[1].value, "********");
    assert_eq!(environment.redaction_values, ["very-secret"]);
    assert!(!format!("{:?}", environment.snapshots).contains("very-secret"));
    assert!(
        !environment
            .values
            .iter()
            .any(|entry| entry.contains("UNUSED"))
    );
}

#[test]
fn deployment_environment_rejects_undefined_and_malformed_references() {
    let missing = vec!["TOKEN=${MISSING}".to_owned()];
    let referenced = referenced_binding_names(&missing).unwrap();
    assert!(
        build_environment(
            &missing,
            &referenced,
            &ResolvedDeploymentBindings::default()
        )
        .is_err()
    );
    assert!(referenced_binding_names(&["TOKEN=${BROKEN".to_owned()]).is_err());
}

#[test]
fn successful_build_apply_records_the_exact_resolved_run_and_image() {
    let project_id = Uuid::now_v7();
    let run_id = Uuid::now_v7();
    let mut image = DeploymentImageInfo::Build {
        build_project_id: project_id,
        redeploy_on_build: true,
        resolved_image_reference: None,
        resolved_digest: None,
        resolved_build_run_id: None,
        applied_image_reference: None,
        applied_digest: None,
        applied_build_run_id: None,
        applied_at: None,
    };
    apply_resolved_build(
        &mut image,
        &PreparedDeploymentImage {
            docker_image_id: "sha256:local".to_owned(),
            digest: Some("registry/app@sha256:pulled".to_owned()),
            resolved_build: Some(crate::ResolvedDeploymentBuild {
                image_reference: "registry/app:main".to_owned(),
                digest: Some("sha256:built".to_owned()),
                build_run_id: run_id,
            }),
        },
    )
    .unwrap();
    let DeploymentImageInfo::Build {
        resolved_image_reference,
        resolved_digest,
        resolved_build_run_id,
        applied_image_reference,
        applied_digest,
        applied_build_run_id,
        applied_at,
        ..
    } = image
    else {
        unreachable!();
    };
    assert_eq!(
        resolved_image_reference.as_deref(),
        Some("registry/app:main")
    );
    assert_eq!(resolved_digest.as_deref(), Some("sha256:built"));
    assert_eq!(resolved_build_run_id, Some(run_id));
    assert_eq!(
        applied_image_reference.as_deref(),
        Some("registry/app:main")
    );
    assert_eq!(
        applied_digest.as_deref(),
        Some("registry/app@sha256:pulled")
    );
    assert_eq!(applied_build_run_id, Some(run_id));
    assert!(applied_at.is_some());
}

fn resolved_binding(name: &str, value: &str, secret: bool) -> crate::ResolvedDeploymentBinding {
    crate::ResolvedDeploymentBinding {
        name: name.to_owned(),
        value: zeroize::Zeroizing::new(value.to_owned()),
        secret,
        snapshot: DeploymentBindingSnapshot {
            name: name.to_owned(),
            kind: if secret { "Secret" } else { "Variable" }.to_owned(),
            scope: "Deployment".to_owned(),
            value: if secret { "********" } else { value }.to_owned(),
            secret_id: secret.then(Uuid::now_v7),
            secret_delivery_mode: secret.then(|| "Environment".to_owned()),
            target_path: None,
        },
    }
}

struct TimeoutStore {
    claim: DeletionClaim,
    releases: Arc<AtomicUsize>,
    apply_claim: Option<ApplyClaim>,
    apply_completions: Arc<AtomicUsize>,
    completion_storage_failures: usize,
    apply_failures: Arc<AtomicUsize>,
}

impl DeploymentRepository for TimeoutStore {
    fn running_terminal_container(
        &self,
        _: ActorId,
        _: bool,
        _: Uuid,
    ) -> BoxFuture<'_, Result<Option<String>, DeploymentError>> {
        unreachable!("apply timeout fixture")
    }

    fn list_authorized<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: &'a DeploymentFilter,
    ) -> BoxFuture<'a, Result<Vec<AuthorizedResource<crate::Deployment>>, DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn get_authorized<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: Uuid,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Deployment>, DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn create<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: &'a CreateDeployment,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Deployment>, DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn update_config<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: Uuid,
        _: i64,
        _: &'a DeploymentSpec,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Deployment>, DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn update_metadata<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: Uuid,
        _: &'a UpdateDeploymentMetadata,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Deployment>, DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn rename<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: Uuid,
        _: &'a str,
    ) -> BoxFuture<'a, Result<AuthorizedResource<crate::Deployment>, DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn duplicate_draft<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: Uuid,
    ) -> BoxFuture<'a, Result<DeploymentDuplicateDraft, DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn claim_delete<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: &'a [Uuid],
    ) -> BoxFuture<'a, Result<Vec<DeletionClaim>, DeploymentError>> {
        let claim = self.claim.clone();
        async move { Ok(vec![claim]) }.boxed()
    }

    fn complete_delete<'a>(
        &'a self,
        _: ActorId,
        _: &'a [DeletionClaim],
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        async { unreachable!() }.boxed()
    }

    fn release_delete<'a>(
        &'a self,
        _: &'a [DeletionClaim],
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        self.releases.fetch_add(1, Ordering::Relaxed);
        async { Ok(()) }.boxed()
    }

    fn claim_apply<'a>(
        &'a self,
        _: ActorId,
        _: bool,
        _: Uuid,
    ) -> BoxFuture<'a, Result<ApplyClaim, DeploymentError>> {
        let claim = self.apply_claim.clone();
        async move {
            claim.ok_or_else(|| {
                DeploymentError::Runtime("Apply is unavailable in this fixture.".to_owned())
            })
        }
        .boxed()
    }

    fn claim_apply_versioned(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        expected_version: Option<citadel_primitives::auto_update::ApplyVersion>,
    ) -> BoxFuture<'_, Result<ApplyClaim, DeploymentError>> {
        if let Some(version) = expected_version
            && self
                .apply_claim
                .as_ref()
                .is_none_or(|claim| claim.row_version != version.row_version + 1)
        {
            return Box::pin(async { Err(DeploymentError::Conflict("Stale deployment".into())) });
        }
        self.claim_apply(actor, administrator, id)
    }

    fn save_apply_findings<'a>(
        &'a self,
        _actor: ActorId,
        _claim: &'a ApplyClaim,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        Box::pin(async { Ok(()) })
    }
    fn complete_apply<'a>(
        &'a self,
        _: ActorId,
        _: &'a ApplyClaim,
        result: &'a RuntimeDeploymentResult,
        digest: Option<&'a str>,
        _: &'a [DeploymentBindingSnapshot],
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        let attempt = self.apply_completions.fetch_add(1, Ordering::Relaxed);
        if self.completion_storage_failures > 0 {
            assert_eq!(result.docker_container_id, "container");
            assert_eq!(digest, Some("repo@sha256:applied"));
        }
        async move {
            if attempt < self.completion_storage_failures {
                Err(DeploymentError::Storage(
                    "database temporarily unavailable".into(),
                ))
            } else {
                Ok(())
            }
        }
        .boxed()
    }

    fn fail_apply<'a>(
        &'a self,
        _: ActorId,
        _: &'a ApplyClaim,
        _: &'a str,
        _: Option<&'a RuntimeDeploymentResult>,
        _: &'a [DeploymentBindingSnapshot],
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        self.apply_failures.fetch_add(1, Ordering::Relaxed);
        async { Ok(()) }.boxed()
    }

    fn stale_apply_claims<'a>(
        &'a self,
        _: i64,
        _: i64,
    ) -> BoxFuture<'a, Result<Vec<(ActorId, ApplyClaim)>, DeploymentError>> {
        let claim = self.apply_claim.clone();
        async move {
            Ok(claim
                .map(|claim| (ActorId::new(Uuid::from_u128(1)), claim))
                .into_iter()
                .collect())
        }
        .boxed()
    }
}

struct PendingRuntime;

impl DeploymentRuntime for PendingRuntime {
    fn admit_container<'a>(
        &'a self,
        _platform: Uuid,
        _actor: Uuid,
        _command: &'a mut RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Vec<crate::DeploymentAdmissionMessage>, DeploymentError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn delete_container<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
        _: Option<&'a str>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        std::future::pending().boxed()
    }
}

struct SignalledPendingRuntime(Arc<Notify>);

impl DeploymentRuntime for SignalledPendingRuntime {
    fn admit_container<'a>(
        &'a self,
        _platform: Uuid,
        _actor: Uuid,
        _command: &'a mut RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Vec<crate::DeploymentAdmissionMessage>, DeploymentError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn delete_container<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
        _: Option<&'a str>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        async move {
            self.0.notify_one();
            std::future::pending().await
        }
        .boxed()
    }
}

#[derive(Default)]
struct SuccessfulApplyRuntime {
    occupied_name: Option<String>,
    reject_at_deletion_count: Option<usize>,
    start_error: Option<String>,
    deletions: AtomicUsize,
    commands: Arc<Mutex<Vec<RuntimeDeploymentCommand>>>,
}

impl DeploymentRuntime for SuccessfulApplyRuntime {
    fn admit_container<'a>(
        &'a self,
        _platform: Uuid,
        _actor: Uuid,
        _command: &'a mut RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Vec<crate::DeploymentAdmissionMessage>, DeploymentError>,
    > {
        Box::pin(async move {
            if self.reject_at_deletion_count == Some(self.deletions.load(Ordering::Relaxed)) {
                return Err(DeploymentError::Validation("Admission unavailable".into()));
            }
            Ok(Vec::new())
        })
    }
    fn delete_container<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
        replacement_name: Option<&'a str>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        if replacement_name.is_some() && replacement_name == self.occupied_name.as_deref() {
            return Box::pin(async { Err(DeploymentError::Conflict("Name in use".into())) });
        }
        self.deletions.fetch_add(1, Ordering::Relaxed);
        async { Ok(()) }.boxed()
    }

    fn prepare_image<'a>(
        &'a self,
        _: Uuid,
        _: &'a DeploymentImageInfo,
        _registry_association: Option<(Uuid, i64)>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<PreparedDeploymentImage, DeploymentError>> {
        async {
            Ok(PreparedDeploymentImage {
                docker_image_id: "sha256:image".to_owned(),
                digest: Some("repo@sha256:applied".into()),
                resolved_build: None,
            })
        }
        .boxed()
    }

    fn apply_container<'a>(
        &'a self,
        _: Uuid,
        command: &'a RuntimeDeploymentCommand,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeDeploymentResult, DeploymentError>> {
        self.commands.lock().unwrap().push(command.clone());
        async move {
            Ok(RuntimeDeploymentResult {
                docker_container_id: "container".to_owned(),
                docker_image_id: "sha256:image".to_owned(),
                state: if command.create_only || self.start_error.is_some() {
                    RuntimeContainerState::Created
                } else {
                    RuntimeContainerState::Running
                },
                start_error: self.start_error.clone(),
            })
        }
        .boxed()
    }
}

struct PendingApplyRuntime;

impl DeploymentRuntime for PendingApplyRuntime {
    fn admit_container<'a>(
        &'a self,
        _platform: Uuid,
        _actor: Uuid,
        _command: &'a mut RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Vec<crate::DeploymentAdmissionMessage>, DeploymentError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn delete_container<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
        _: Option<&'a str>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        async { Ok(()) }.boxed()
    }

    fn prepare_image<'a>(
        &'a self,
        _: Uuid,
        _: &'a DeploymentImageInfo,
        _registry_association: Option<(Uuid, i64)>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<PreparedDeploymentImage, DeploymentError>> {
        async {
            Ok(PreparedDeploymentImage {
                docker_image_id: "sha256:image".to_owned(),
                digest: None,
                resolved_build: None,
            })
        }
        .boxed()
    }

    fn apply_container<'a>(
        &'a self,
        _: Uuid,
        _: &'a RuntimeDeploymentCommand,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<RuntimeDeploymentResult, DeploymentError>> {
        std::future::pending().boxed()
    }
}

struct ObservedApplyRuntime(Option<RuntimeDeploymentResult>, Option<bool>);

impl DeploymentRuntime for ObservedApplyRuntime {
    fn admit_container<'a>(
        &'a self,
        _platform: Uuid,
        _actor: Uuid,
        _command: &'a mut RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Vec<crate::DeploymentAdmissionMessage>, DeploymentError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn delete_container<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
        _: Option<&'a str>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        async { Ok(()) }.boxed()
    }

    fn verify_stopped_replacement<'a>(
        &'a self,
        _: &'a ApplyClaim,
        _: Uuid,
        id: &'a str,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<bool, DeploymentError>> {
        assert_eq!(id, "recovered");
        Box::pin(async {
            self.1
                .ok_or_else(|| DeploymentError::Runtime("offline".into()))
        })
    }

    fn observe_deployment<'a>(
        &'a self,
        _: Uuid,
        _: Uuid,
        _: i64,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<RuntimeDeploymentResult>, DeploymentError>> {
        let result = self.0.clone();
        async move { Ok(result) }.boxed()
    }
}

struct AllowEntitlements;

impl DeploymentEntitlementPort for AllowEntitlements {
    fn enabled(&self, _: LicenseCapability) -> BoxFuture<'_, Result<bool, DeploymentError>> {
        async { Ok(true) }.boxed()
    }
}

struct DenyEntitlements;

impl DeploymentEntitlementPort for DenyEntitlements {
    fn enabled(&self, _: LicenseCapability) -> BoxFuture<'_, Result<bool, DeploymentError>> {
        async { Ok(false) }.boxed()
    }
}

#[tokio::test]
async fn timed_out_delete_releases_its_claim() {
    let deployment_id = Uuid::now_v7();
    let releases = Arc::new(AtomicUsize::new(0));
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(TimeoutStore {
            claim: DeletionClaim {
                id: deployment_id,
                platform_id: Uuid::now_v7(),
                name: "web".to_owned(),
                docker_container_ids: vec!["container".to_owned()],
                row_version: 1,
                previous_status: crate::DeploymentStatus::Healthy,
                description: None,
                spec: spec(),
            },
            releases: Arc::clone(&releases),
            apply_claim: None,
            apply_completions: Arc::new(AtomicUsize::new(0)),
            completion_storage_failures: 0,
            apply_failures: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(PendingRuntime),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    )
    .with_delete_timeout(Duration::from_millis(5));

    let error = service
        .delete(ActorId::new(Uuid::now_v7()), true, vec![deployment_id])
        .await
        .unwrap_err();

    assert!(matches!(error, DeploymentError::Runtime(message) if message.contains("timed out")));
    assert_eq!(releases.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn dropping_the_request_does_not_cancel_claim_recovery() {
    let deployment_id = Uuid::now_v7();
    let releases = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let owner = Arc::new(TestTasks::default());
    let service = DeploymentService::new(
        owner.clone(),
        Arc::new(TimeoutStore {
            claim: DeletionClaim {
                id: deployment_id,
                platform_id: Uuid::now_v7(),
                name: "web".to_owned(),
                docker_container_ids: vec!["container".to_owned()],
                row_version: 1,
                previous_status: crate::DeploymentStatus::Healthy,
                description: None,
                spec: spec(),
            },
            releases: Arc::clone(&releases),
            apply_claim: None,
            apply_completions: Arc::new(AtomicUsize::new(0)),
            completion_storage_failures: 0,
            apply_failures: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(SignalledPendingRuntime(Arc::clone(&started))),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    )
    .with_delete_timeout(Duration::from_millis(20));
    let runtime_started = started.notified();
    let request = tokio::spawn(async move {
        service
            .delete(ActorId::new(Uuid::now_v7()), true, vec![deployment_id])
            .await
    });

    runtime_started.await;
    assert_eq!(owner.tracker.len(), 1);
    request.abort();
    tokio::time::timeout(Duration::from_secs(1), async {
        while releases.load(Ordering::Relaxed) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    owner.tracker.close();
    tokio::time::timeout(Duration::from_secs(1), owner.tracker.wait())
        .await
        .unwrap();
    assert_eq!(owner.tracker.len(), 0);
    assert_eq!(releases.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn recreate_preserves_existing_container_when_binding_resolution_fails() {
    let id = Uuid::now_v7();
    let failures = Arc::new(AtomicUsize::new(0));
    let mut store = apply_store(id, Arc::default(), failures.clone());
    let claim = store.apply_claim.as_mut().unwrap();
    claim.existing_docker_container_id = Some("original".into());
    claim.spec.environment_variables = Some(vec!["TOKEN=${MISSING}".into()]);
    let runtime = Arc::new(SuccessfulApplyRuntime::default());
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(store),
        runtime.clone(),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    );
    let mut progress = service
        .apply(ActorId::new(Uuid::now_v7()), true, id, true)
        .await
        .unwrap();
    while progress.recv().await.is_some() {}
    assert_eq!(failures.load(Ordering::Relaxed), 1);
    assert_eq!(runtime.deletions.load(Ordering::Relaxed), 0);
    assert!(runtime.commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn recreate_rejects_overlapping_config_mounts_before_delete() {
    for volume in [
        "/app/config/cache",
        "cache:/app/config:ro",
        "/host:/app",
        "/app/./config/",
        "/app/temp/../config",
    ] {
        let id = Uuid::now_v7();
        let failures = Arc::new(AtomicUsize::new(0));
        let mut store = apply_store(id, Arc::default(), failures.clone());
        let claim = store.apply_claim.as_mut().unwrap();
        claim.existing_docker_container_id = Some("original".into());
        claim.spec.volumes = Some(vec![volume.into()]);
        claim.spec.config_files = Some(vec![citadel_primitives::config_file::ConfigFile {
            path: "config".into(),
            target: "/app/config".into(),
            revision: Some(Uuid::now_v7()),
            content: Some("data".into()),
            bindings: None,
        }]);
        let runtime = Arc::new(SuccessfulApplyRuntime::default());
        let service = DeploymentService::new(
            Arc::new(TestTasks::default()),
            Arc::new(store),
            runtime.clone(),
            Arc::new(AllowEntitlements),
            Arc::new(crate::EmptyDeploymentBindingResolver),
            CancellationToken::new(),
        );
        let mut progress = service
            .apply(ActorId::new(Uuid::now_v7()), true, id, true)
            .await
            .unwrap();
        while progress.recv().await.is_some() {}
        assert_eq!(runtime.deletions.load(Ordering::Relaxed), 0, "{volume}");
        assert_eq!(failures.load(Ordering::Relaxed), 1);
    }
}

#[tokio::test]
async fn rejected_start_reports_the_reason_once_and_masks_secrets() {
    struct Bindings;
    impl DeploymentBindingResolverPort for Bindings {
        fn resolve<'a>(
            &'a self,
            _: Uuid,
            _: &'a [String],
            _: &'a [citadel_primitives::file_binding::FileBinding],
            _: Option<i64>,
        ) -> BoxFuture<'a, Result<ResolvedDeploymentBindings, DeploymentError>> {
            Box::pin(async {
                Ok(ResolvedDeploymentBindings {
                    evidence: Default::default(),
                    entries: vec![resolved_binding("TOKEN", "private-token", true)],
                })
            })
        }
    }
    let id = Uuid::now_v7();
    let failures = Arc::new(AtomicUsize::new(0));
    let mut store = apply_store(id, Arc::default(), failures.clone());
    store
        .apply_claim
        .as_mut()
        .unwrap()
        .spec
        .environment_variables = Some(vec!["TOKEN".into()]);
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(store),
        Arc::new(SuccessfulApplyRuntime {
            start_error: Some("invalid command private-token".into()),
            ..Default::default()
        }),
        Arc::new(AllowEntitlements),
        Arc::new(Bindings),
        CancellationToken::new(),
    );
    let mut progress = service
        .apply(ActorId::new(Uuid::now_v7()), true, id, true)
        .await
        .unwrap();
    let mut errors = Vec::new();
    while let Some(item) = progress.recv().await {
        assert!(!format!("{item:?}").contains("private-token"));
        errors.extend(item.error_message);
    }
    assert_eq!(errors, ["Deployment failed: invalid command ********"]);
    assert_eq!(failures.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn manual_and_automatic_redeploy_check_the_replacement_name_before_deletion() {
    for automatic in [false, true] {
        for (name, occupied, expected_error) in [
            ("renamed", false, None),
            ("renamed", true, Some(409)),
            (".invalid", false, Some(400)),
        ] {
            let actor = ActorId::new(Uuid::now_v7());
            let id = Uuid::now_v7();
            let failures = Arc::new(AtomicUsize::new(0));
            let mut store = apply_store(id, Arc::default(), failures.clone());
            let claim = store.apply_claim.as_mut().unwrap();
            claim.existing_docker_container_id = Some("original".into());
            claim.name = name.into();
            let runtime = Arc::new(SuccessfulApplyRuntime {
                occupied_name: occupied.then(|| claim.name.clone()),
                ..Default::default()
            });
            let service = DeploymentService::new(
                Arc::new(TestTasks::default()),
                Arc::new(store),
                runtime.clone(),
                Arc::new(AllowEntitlements),
                Arc::new(crate::EmptyDeploymentBindingResolver),
                CancellationToken::new(),
            );
            let mut progress = if automatic {
                assert!(matches!(
                    service.redeploy_versioned(actor, true, id, 42).await,
                    Err(DeploymentError::Conflict(_))
                ));
                service
                    .redeploy_versioned(actor, true, id, 0)
                    .await
                    .unwrap()
            } else {
                service.apply(actor, true, id, true).await.unwrap()
            };
            let mut errors = Vec::new();
            while let Some(item) = progress.recv().await {
                errors.extend(item.error.map(|error| error.code));
            }
            assert_eq!(errors, expected_error.into_iter().collect::<Vec<_>>());
            assert_eq!(
                runtime.deletions.load(Ordering::Relaxed),
                usize::from(expected_error.is_none())
            );
            assert_eq!(
                runtime.commands.lock().unwrap().len(),
                usize::from(expected_error.is_none())
            );
            assert_eq!(
                failures.load(Ordering::Relaxed),
                usize::from(expected_error.is_some())
            );
        }
    }
}

#[tokio::test]
async fn recreate_requires_admission_before_delete_and_again_before_create() {
    for expected_deletions in [0, 1] {
        let id = Uuid::now_v7();
        let failures = Arc::new(AtomicUsize::new(0));
        let mut store = apply_store(id, Arc::default(), failures.clone());
        store
            .apply_claim
            .as_mut()
            .unwrap()
            .existing_docker_container_id = Some("original".into());
        let runtime = Arc::new(SuccessfulApplyRuntime {
            reject_at_deletion_count: Some(expected_deletions),
            ..Default::default()
        });
        let service = DeploymentService::new(
            Arc::new(TestTasks::default()),
            Arc::new(store),
            runtime.clone(),
            Arc::new(AllowEntitlements),
            Arc::new(crate::EmptyDeploymentBindingResolver),
            CancellationToken::new(),
        );
        let mut progress = service
            .apply(ActorId::new(Uuid::now_v7()), true, id, true)
            .await
            .unwrap();
        while progress.recv().await.is_some() {}
        assert_eq!(
            runtime.deletions.load(Ordering::Relaxed),
            expected_deletions
        );
        assert!(runtime.commands.lock().unwrap().is_empty());
        assert_eq!(failures.load(Ordering::Relaxed), 1);
    }
}

#[tokio::test]
async fn redeploy_of_an_intentionally_stopped_container_does_not_request_start() {
    let id = Uuid::now_v7();
    let completions = Arc::new(AtomicUsize::new(0));
    let failures = Arc::new(AtomicUsize::new(0));
    let mut store = apply_store(id, completions.clone(), failures.clone());
    let claim = store.apply_claim.as_mut().unwrap();
    claim.existing_docker_container_id = Some("old".into());
    claim.stop_requested_at = Some(1234);
    let runtime = Arc::new(SuccessfulApplyRuntime::default());
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(store),
        runtime.clone(),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    );
    let mut progress = service
        .apply(ActorId::new(Uuid::now_v7()), true, id, true)
        .await
        .unwrap();
    let mut terminal = None;
    while let Some(item) = progress.recv().await {
        assert!(item.error.is_none());
        terminal = item.progress_message;
    }
    assert_eq!(
        terminal.as_deref(),
        Some("Deployment updated and remains stopped.")
    );
    assert_eq!(runtime.deletions.load(Ordering::Relaxed), 1);
    assert!(runtime.commands.lock().unwrap()[0].create_only);
    assert_eq!(completions.load(Ordering::Relaxed), 1);
    assert_eq!(failures.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn dropping_apply_progress_does_not_cancel_the_claimed_operation() {
    let deployment_id = Uuid::now_v7();
    let completions = Arc::new(AtomicUsize::new(0));
    let commands = Arc::new(Mutex::new(Vec::new()));
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(apply_store(
            deployment_id,
            Arc::clone(&completions),
            Arc::new(AtomicUsize::new(0)),
        )),
        Arc::new(SuccessfulApplyRuntime {
            commands: Arc::clone(&commands),
            ..Default::default()
        }),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    );

    let progress = service
        .apply(ActorId::new(Uuid::now_v7()), true, deployment_id, false)
        .await
        .unwrap();
    drop(progress);
    tokio::time::timeout(Duration::from_secs(1), async {
        while completions.load(Ordering::Relaxed) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    assert_eq!(completions.load(Ordering::Relaxed), 1);
    let commands = commands.lock().unwrap();
    assert_eq!(commands[0].deployment_id, deployment_id);
    assert_eq!(
        commands[0].spec.labels.as_ref().unwrap()[crate::APPLY_VERSION_LABEL],
        "1"
    );
}

#[tokio::test]
async fn timed_out_apply_leaves_the_claim_for_bounded_reconciliation() {
    let deployment_id = Uuid::now_v7();
    let failures = Arc::new(AtomicUsize::new(0));
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(apply_store(
            deployment_id,
            Arc::new(AtomicUsize::new(0)),
            Arc::clone(&failures),
        )),
        Arc::new(PendingApplyRuntime),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    )
    .with_apply_timeout(Duration::from_millis(5));

    let mut progress = service
        .apply(ActorId::new(Uuid::now_v7()), true, deployment_id, false)
        .await
        .unwrap();
    let mut terminal = None;
    while let Some(item) = progress.recv().await {
        terminal = item.error_message;
    }

    assert_eq!(failures.load(Ordering::Relaxed), 0);
    assert!(terminal.is_some_and(|message| message.contains("timed out")));
}

#[tokio::test]
async fn stale_apply_reconciliation_requires_the_claimed_runtime_state() {
    use RuntimeContainerState::{Created, Running};
    for (stop, state, verified, completions_expected, failures_expected) in [
        (None, Running, None, 1, 0),
        (None, Created, None, 0, 1),
        (Some(1234), Created, Some(true), 1, 0),
        (Some(1234), Created, Some(false), 0, 1),
        (Some(1234), Created, None, 0, 0),
        (Some(1234), Running, None, 0, 1),
    ] {
        let deployment_id = Uuid::now_v7();
        let completions = Arc::new(AtomicUsize::new(0));
        let failures = Arc::new(AtomicUsize::new(0));
        let mut store = apply_store(deployment_id, completions.clone(), failures.clone());
        store.apply_claim.as_mut().unwrap().stop_requested_at = stop;
        let service = DeploymentService::new(
            Arc::new(TestTasks::default()),
            Arc::new(store),
            Arc::new(ObservedApplyRuntime(
                Some(RuntimeDeploymentResult {
                    docker_container_id: "recovered".to_owned(),
                    docker_image_id: "sha256:image".to_owned(),
                    state,
                    start_error: None,
                }),
                verified,
            )),
            Arc::new(AllowEntitlements),
            Arc::new(crate::EmptyDeploymentBindingResolver),
            CancellationToken::new(),
        );

        assert_eq!(
            service.reconcile_stale_applies(1, 10).await.unwrap(),
            completions_expected + failures_expected
        );
        assert_eq!(completions.load(Ordering::Relaxed), completions_expected);
        assert_eq!(failures.load(Ordering::Relaxed), failures_expected);
    }
}

#[tokio::test]
async fn stale_apply_reconciliation_fails_an_unconfirmed_runtime_outcome() {
    let deployment_id = Uuid::now_v7();
    let completions = Arc::new(AtomicUsize::new(0));
    let failures = Arc::new(AtomicUsize::new(0));
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(apply_store(
            deployment_id,
            Arc::clone(&completions),
            Arc::clone(&failures),
        )),
        Arc::new(ObservedApplyRuntime(None, None)),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    );

    assert_eq!(service.reconcile_stale_applies(1, 10).await.unwrap(), 1);
    assert_eq!(completions.load(Ordering::Relaxed), 0);
    assert_eq!(failures.load(Ordering::Relaxed), 1);
}

fn apply_store(
    deployment_id: Uuid,
    completions: Arc<AtomicUsize>,
    failures: Arc<AtomicUsize>,
) -> TimeoutStore {
    TimeoutStore {
        claim: DeletionClaim {
            id: deployment_id,
            platform_id: Uuid::now_v7(),
            name: "web".to_owned(),
            docker_container_ids: Vec::new(),
            row_version: 1,
            previous_status: crate::DeploymentStatus::Created,
            description: None,
            spec: spec(),
        },
        releases: Arc::new(AtomicUsize::new(0)),
        apply_claim: Some(ApplyClaim {
            registry_association: None,
            previous_container_removed: false,
            stop_requested_at: None,
            admission_messages: Vec::new(),
            id: deployment_id,
            platform_id: Uuid::now_v7(),
            platform_address: "local".to_owned(),
            name: "web".to_owned(),
            row_version: 1,
            description: None,
            spec: spec(),
            existing_container_id: None,
            existing_docker_container_id: None,
        }),
        apply_completions: completions,
        completion_storage_failures: 0,
        apply_failures: failures,
    }
}

#[tokio::test]
async fn create_rejects_new_auto_deploy_without_its_entitlement() {
    let deployment_id = Uuid::now_v7();
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(TimeoutStore {
            claim: DeletionClaim {
                id: deployment_id,
                platform_id: Uuid::now_v7(),
                name: "web".to_owned(),
                docker_container_ids: Vec::new(),
                row_version: 1,
                previous_status: crate::DeploymentStatus::Created,
                description: None,
                spec: spec(),
            },
            releases: Arc::new(AtomicUsize::new(0)),
            apply_claim: None,
            apply_completions: Arc::new(AtomicUsize::new(0)),
            completion_storage_failures: 0,
            apply_failures: Arc::new(AtomicUsize::new(0)),
        }),
        Arc::new(PendingRuntime),
        Arc::new(DenyEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    );
    let input = CreateDeployment {
        name: "web".to_owned(),
        platform_id: Uuid::now_v7(),
        description: None,
        spec: DeploymentSpec {
            image: DeploymentImageInfo::External {
                registry_id: Uuid::now_v7(),
                image_tag: "nginx:latest".to_owned(),
                resolved_digest: None,
            },
            update_behavior: UpdateBehavior::AutoDeploy,
            life_cycle_spec: None,
            resource_spec: None,
            security_spec: None,
            labels: None,
            ports: None,
            volumes: None,
            networks: None,
            command: None,
            config_files: None,
            sops: None,
            environment_import: Vec::new(),
            environment_variables: None,
        },
        tag_ids: Vec::new(),
        duplicate_source: None,
    };

    assert!(matches!(
        service
            .create(ActorId::new(Uuid::now_v7()), true, input)
            .await,
        Err(DeploymentError::LicenseRequired("operational-guardrails"))
    ));
}

#[derive(Default)]
struct TestTasks {
    reject: bool,
    tracker: tokio_util::task::TaskTracker,
}
impl crate::DeploymentTaskSpawner for TestTasks {
    fn spawn(
        &self,
        name: &'static str,
        operation: BoxFuture<'static, Result<(), DeploymentError>>,
    ) -> bool {
        if self.reject {
            return false;
        }
        self.tracker.spawn(async move {
            if let Err(error) = operation.await {
                tracing::error!(name,%error,"Deployment test task failed");
            }
        });
        true
    }
}

#[tokio::test]
async fn rejected_task_admission_releases_delete_and_apply_claims_without_runtime_work() {
    let id = Uuid::now_v7();
    let completions = Arc::new(AtomicUsize::new(0));
    let failures = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(apply_store(id, completions.clone(), failures.clone()));
    let releases = store.releases.clone();
    let service = DeploymentService::new(
        Arc::new(TestTasks {
            reject: true,
            ..Default::default()
        }),
        store,
        Arc::new(PendingRuntime),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    );
    let actor = ActorId::new(Uuid::now_v7());
    assert!(matches!(
        service.delete(actor, true, vec![id]).await,
        Err(DeploymentError::Cancelled)
    ));
    assert_eq!(releases.load(Ordering::Relaxed), 1);
    assert!(matches!(
        service.apply(actor, true, id, false).await,
        Err(DeploymentError::Cancelled)
    ));
    assert_eq!(failures.load(Ordering::Relaxed), 1);
    assert_eq!(completions.load(Ordering::Relaxed), 0);
    assert_eq!(service.apply_slots.available_permits(), 4);
}

#[tokio::test]
async fn completion_retries_preserve_successful_docker_work_and_do_not_fail_the_claim() {
    for failures_before_success in [2, usize::MAX] {
        let id = Uuid::now_v7();
        let completions = Arc::new(AtomicUsize::new(0));
        let failures = Arc::new(AtomicUsize::new(0));
        let commands = Arc::new(Mutex::new(Vec::new()));
        let mut store = apply_store(id, completions.clone(), failures.clone());
        store.completion_storage_failures = failures_before_success;
        let service = DeploymentService::new(
            Arc::new(TestTasks::default()),
            Arc::new(store),
            Arc::new(SuccessfulApplyRuntime {
                commands: commands.clone(),
                ..Default::default()
            }),
            Arc::new(AllowEntitlements),
            Arc::new(crate::EmptyDeploymentBindingResolver),
            CancellationToken::new(),
        );
        let mut progress = service
            .apply(ActorId::new(Uuid::now_v7()), true, id, true)
            .await
            .unwrap();
        let mut messages = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(message) = progress.recv().await {
                messages.push(message);
            }
        })
        .await
        .unwrap();
        assert_eq!(completions.load(Ordering::Relaxed), 3);
        assert_eq!(failures.load(Ordering::Relaxed), 0);
        assert_eq!(
            commands.lock().unwrap().len(),
            1,
            "completion retries must never recreate the container"
        );
        let output = format!("{messages:?}");
        let stages: Vec<_> = messages
            .iter()
            .filter_map(|message| message.status.as_deref())
            .collect();
        if failures_before_success == 2 {
            assert_eq!(stages, ["Configuring", "Applying", "Saving", "Completed"]);
            assert!(output.contains("Deployment is now running."), "{output}");
        } else {
            assert_eq!(stages, ["Configuring", "Applying", "Saving"]);
            assert!(
                output.contains("Container is running, but saving the deployment result failed."),
                "{output}"
            );
        }
    }
}

struct UnavailableObservationRuntime;
impl DeploymentRuntime for UnavailableObservationRuntime {
    fn admit_container<'a>(
        &'a self,
        _platform: Uuid,
        _actor: Uuid,
        _command: &'a mut RuntimeDeploymentCommand,
        _cancel: &'a tokio_util::sync::CancellationToken,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Vec<crate::DeploymentAdmissionMessage>, DeploymentError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn delete_container<'a>(
        &'a self,
        _: Uuid,
        _: &'a str,
        _: Option<&'a str>,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), DeploymentError>> {
        unreachable!("recovery must only observe Docker")
    }
    fn observe_deployment<'a>(
        &'a self,
        _: Uuid,
        _: Uuid,
        _: i64,
        _: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<RuntimeDeploymentResult>, DeploymentError>> {
        async { Err(DeploymentError::Runtime("daemon unavailable".into())) }.boxed()
    }
}

#[tokio::test]
async fn stale_apply_keeps_its_claim_when_the_runtime_cannot_be_observed() {
    let id = Uuid::now_v7();
    let completions = Arc::new(AtomicUsize::new(0));
    let failures = Arc::new(AtomicUsize::new(0));
    let service = DeploymentService::new(
        Arc::new(TestTasks::default()),
        Arc::new(apply_store(id, completions.clone(), failures.clone())),
        Arc::new(UnavailableObservationRuntime),
        Arc::new(AllowEntitlements),
        Arc::new(crate::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    );
    assert_eq!(service.reconcile_stale_applies(1, 10).await.unwrap(), 0);
    assert_eq!(completions.load(Ordering::Relaxed), 0);
    assert_eq!(failures.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn sops_apply_checks_conflicts_and_rotation_before_replacing_a_container() {
    #[derive(Default)]
    struct Alerts(AtomicUsize);
    impl AlertEventSink for Alerts {
        fn observe<'a>(
            &'a self,
            observation: &'a AlertObservation,
        ) -> BoxFuture<'a, Result<Option<citadel_alerts::AlertEvent>, citadel_alerts::AlertError>>
        {
            assert_eq!(
                observation.alert_type,
                "DeploymentConfigurationResolutionFailed"
            );
            assert!(!observation.info.to_string().contains("literal"));
            self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Ok(None) })
        }
    }

    struct Bindings {
        checks: AtomicUsize,
        reject_check: usize,
    }
    impl DeploymentBindingResolverPort for Bindings {
        fn resolve<'a>(
            &'a self,
            _: Uuid,
            _: &'a [String],
            _: &'a [citadel_primitives::file_binding::FileBinding],
            _: Option<i64>,
        ) -> BoxFuture<'a, Result<ResolvedDeploymentBindings, DeploymentError>> {
            Box::pin(async {
                Ok(ResolvedDeploymentBindings {
                    entries: vec![],
                    evidence: Default::default(),
                })
            })
        }
        fn sops(&self) -> Result<&dyn SopsResolver, DeploymentError> {
            Ok(self)
        }
    }

    use citadel_bindings::sops::{OpenedDocuments, SopsError, SopsResolver, SopsSource};
    impl SopsResolver for Bindings {
        fn unseal(&self, _: &str) -> Result<zeroize::Zeroizing<Vec<u8>>, SopsError> {
            Ok(zeroize::Zeroizing::new(b"APP_MODE=ENC[AES256_GCM,...]\nsops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,...]\n".to_vec()))
        }

        fn open<'a>(
            &'a self,
            actor: Option<ActorId>,
            _: Uuid,
            source: &'a SopsSource,
            _: Vec<&'a [u8]>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<OpenedDocuments, SopsError>> {
            assert!(actor.is_none());
            assert!(matches!(source, SopsSource::Deployment(_)));
            Box::pin(async { Ok((vec![b"APP_MODE=literal=${NAME}".to_vec()], 1)) })
        }
        fn verify<'a>(
            &'a self,
            _: Option<ActorId>,
            _: Uuid,
            _: &'a SopsSource,
            revision: i64,
        ) -> BoxFuture<'a, Result<(), SopsError>> {
            assert_eq!(revision, 1);
            Box::pin(async move {
                if self.checks.fetch_add(1, Ordering::Relaxed) + 1 == self.reject_check {
                    return Err(SopsError::Forbidden);
                }
                Ok(())
            })
        }
    }
    // Revocation after decryption or first admission preserves the old
    // container. Revocation after deletion must still prevent dispatch.
    for (name, revision, reject_check, deleted, accepted) in [
        ("APP_MODE", 1, 0, false, false),
        ("OTHER", 2, 0, false, false),
        ("OTHER", 1, 1, false, false),
        ("OTHER", 1, 2, false, false),
        ("OTHER", 1, 3, true, false),
        ("OTHER", 1, 0, true, true),
    ] {
        let id = Uuid::now_v7();
        let mut store = apply_store(id, Arc::default(), Arc::default());
        let claim = store.apply_claim.as_mut().unwrap();
        claim.existing_docker_container_id = Some("original".into());
        claim.spec.environment_variables = Some(vec![format!("{name}=configured")]);
        claim.spec.sops = Some(
            serde_json::from_value(serde_json::json!({
                "path":".env","credentialId":Uuid::now_v7(),"materialRevision":revision
            }))
            .unwrap(),
        );
        let runtime = Arc::new(SuccessfulApplyRuntime {
            start_error: Some("invalid literal=${NAME}".into()),
            ..Default::default()
        });
        let alerts = Arc::new(Alerts::default());
        let service = DeploymentService::new(
            Arc::new(TestTasks::default()),
            Arc::new(store),
            runtime.clone(),
            Arc::new(AllowEntitlements),
            Arc::new(Bindings {
                checks: AtomicUsize::new(0),
                reject_check,
            }),
            CancellationToken::new(),
        )
        .with_alerts(alerts.clone());
        let mut progress = service
            .apply(ActorId::new(Uuid::now_v7()), true, id, true)
            .await
            .unwrap();
        while let Some(item) = progress.recv().await {
            assert!(!format!("{item:?}").contains("literal"));
        }
        assert_eq!(alerts.0.load(Ordering::Relaxed), usize::from(!accepted));
        assert_eq!(
            runtime.deletions.load(Ordering::Relaxed),
            usize::from(deleted)
        );
        let commands = runtime.commands.lock().unwrap();
        assert_eq!(commands.len(), usize::from(accepted));
        if accepted {
            assert_eq!(
                commands[0].environment_variables,
                ["OTHER=configured", "APP_MODE=literal=${NAME}"]
            );
            assert!(commands[0].spec.sops.is_none());
            assert_eq!(
                commands[0].spec.labels.as_ref().unwrap()[citadel_primitives::SOPS_ENV_LABEL],
                "true"
            );
        }
    }
}
