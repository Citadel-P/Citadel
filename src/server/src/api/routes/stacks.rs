//! Stacks HTTP routes, authorization and local request handling.
use crate::api::mutation_notifications::affects_tag_usage;
use crate::api::resource_access::collection_capabilities;
use crate::{
    api::{
        error::{ApiError, HttpResult, api_result, no_store},
        request_validation::{WorkloadQuery, invalid_json, invalid_path, invalid_query},
        resources::stacks::{
            requests::{
                ImportDraftQuery, ImportRequest, StackDriftPolicyInput, StackListOptions,
                SwarmPreflightInput, ValidateImportRequest, *,
            },
            spec::*,
            views::*,
        },
    },
    openapi::router::OpenApiRouterExt,
};

use axum::{
    Json, Router,
    extract::{
        Extension, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};

use citadel_identity::{ActorPrincipal, IdentityService};

use citadel_primitives::{PermissionLevel, PermissionPolicy, ResourceType};

use citadel_stacks::{
    ImportComposeProject, StackAction, StackError, StackFilter, StackService, permissions as policy,
};

use serde_json::Value;

use std::sync::Arc;

use uuid::Uuid;

#[derive(Clone)]
pub struct StacksHttpState {
    pub copy_eligibility: Option<Arc<citadel_resource_copies::CopyService>>,
    pub backup_coverage:
        Option<Arc<crate::api::resources::backups::coverage::BackupCoverageService>>,
    pub identity: Arc<IdentityService>,
    pub stacks: Arc<StackService>,
    pub platforms: Arc<citadel_platforms::PlatformReadService>,
}

pub fn router(state: StacksHttpState) -> Router {
    documented_routes().split_for_parts().0.with_state(state)
}

pub(crate) fn documented_routes() -> utoipa_axum::router::OpenApiRouter<StacksHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(list))
        .workload_write(affects_tag_usage(utoipa_axum::routes!(create)))
        .normalized_routes(utoipa_axum::routes!(delete))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(detach)))
        .normalized_routes(utoipa_axum::routes!(rename))
        .normalized_routes(utoipa_axum::routes!(apply))
        .normalized_routes(utoipa_axum::routes!(rollback))
        .normalized_routes(utoipa_axum::routes!(preflight))
        .normalized_routes(utoipa_axum::routes!(start))
        .normalized_routes(utoipa_axum::routes!(stop))
        .normalized_routes(utoipa_axum::routes!(pause))
        .normalized_routes(utoipa_axum::routes!(resume))
        .normalized_routes(utoipa_axum::routes!(restart))
        .normalized_routes(utoipa_axum::routes!(get))
        .normalized_routes(utoipa_axum::routes!(check_updates))
        .normalized_routes(utoipa_axum::routes!(get_config))
        .normalized_routes(utoipa_axum::routes!(files))
        .workload_write(utoipa_axum::routes!(host_stack_files))
        .workload_write(utoipa_axum::routes!(review_stack_sops))
        .normalized_routes(utoipa_axum::routes!(review_host_import))
        .normalized_routes(utoipa_axum::routes!(import_host_stacks))
        .normalized_routes(utoipa_axum::routes!(duplicate_draft))
        .normalized_routes(utoipa_axum::routes!(releases))
        .normalized_routes(utoipa_axum::routes!(release_files))
        .normalized_routes(utoipa_axum::routes!(activity_files))
        .workload_write(utoipa_axum::routes!(update))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(update_metadata)))
        .normalized_routes(utoipa_axum::routes!(drift))
        .normalized_routes(utoipa_axum::routes!(update_drift_policy))
        .normalized_routes(utoipa_axum::routes!(reconcile))
        .normalized_routes(utoipa_axum::routes!(import_draft))
        .normalized_routes(utoipa_axum::routes!(validate_import_draft))
        .normalized_routes(utoipa_axum::routes!(import))
}

// Source metadata is platform-scoped even when the caller may create Stacks.
async fn authorize_import_platform(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    platform_id: Uuid,
    headers: &HeaderMap,
) -> Result<(), crate::api::error::HttpError> {
    api_result(
        state
            .identity
            .authorize_resource(
                principal,
                ResourceType::Platform,
                platform_id,
                PermissionLevel::Read,
                None,
            )
            .await,
        headers,
    )
}

async fn authorize_host_management(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    platform: Uuid,
    unlinked: bool,
    headers: &HeaderMap,
) -> Result<(), crate::api::error::HttpError> {
    if state.identity.is_shared_user(principal.subject_id) {
        return api_result(Err(ApiError::Forbidden), headers);
    }
    if principal.is_administrator() {
        return Ok(());
    }
    let requirement = citadel_identity::permissions::MANAGE_HOST_STACK_FILES;
    api_result(
        state
            .identity
            .authorize_resource(
                principal,
                requirement.resource_type,
                platform,
                requirement.level,
                requirement.specific,
            )
            .await,
        headers,
    )?;
    if unlinked
        && !api_result(
            state.identity.authorization_snapshot(principal).await,
            headers,
        )?
        .can_create_host_stack()
    {
        return api_result(Err(ApiError::Forbidden), headers);
    }
    Ok(())
}

async fn authorize_stack_source(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    platform: Uuid,
    spec: &StackSpec,
    headers: &HeaderMap,
) -> Result<(), crate::api::error::HttpError> {
    if matches!(spec, StackSpec::Host { .. }) {
        return authorize_host_management(state, principal, platform, true, headers).await;
    }
    let StackSpec::Git { git_repo_id, .. } = spec else {
        return Ok(());
    };
    api_result(
        state
            .identity
            .authorize_resource(
                principal,
                ResourceType::GitRepository,
                *git_repo_id,
                PermissionLevel::Read,
                None,
            )
            .await,
        headers,
    )
}

async fn authorize_git_patch_source(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    spec: Option<&Value>,
    headers: &HeaderMap,
) -> Result<(), crate::api::error::HttpError> {
    let Some(git_repository_id) = spec
        .and_then(Value::as_object)
        .and_then(|spec| spec.get("gitRepoId").or_else(|| spec.get("GitRepoId")))
        .and_then(Value::as_str)
        .and_then(|value| Uuid::parse_str(value).ok())
    else {
        return Ok(());
    };
    api_result(
        state
            .identity
            .authorize_resource(
                principal,
                ResourceType::GitRepository,
                git_repository_id,
                PermissionLevel::Read,
                None,
            )
            .await,
        headers,
    )
}

macro_rules! state_action {
    ($(#[$name_attr:meta])* $name:ident,$action:expr) => {
        $(#[$name_attr])*
        async fn $name(
            State(state): State<StacksHttpState>,
            principal: Option<Extension<ActorPrincipal>>,
            headers: HeaderMap,
            input: Result<Json<Vec<Uuid>>, JsonRejection>,
        ) -> HttpResult {
            let principal = api_result(require_actor(principal), &headers)?;
            let Json(ids) = api_result(input.map_err(invalid_json), &headers)?;
            for id in &ids {
                authorize::<policy::ChangeStackState>(
                    &state,
                    &principal,
                    *id,

                    &headers,
                )
                .await?;
            }
            let outcome = api_result(
                state
                    .stacks
                    .change_state(
                        principal.actor_id,
                        principal.is_administrator(),
                        &ids,
                        $action,
                    )
                    .await
                    .map_err(stack_error),
                &headers,
            )?;
            Ok(crate::api::routes::platforms::container_action_response(outcome))
        }
    };
}

state_action!(
    #[utoipa::path(
    post,
    path = "/api/v1/stacks/start",
    operation_id = "startStacks",
    tag = "Stacks",
    summary = "Start Stacks",
    request_body = Vec<Uuid>,
    responses(
        (status = 200, description = "Completed with policy findings", body = crate::api::resources::platforms::operation_views::ContainerActionOutcomeView),
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
    start,
    StackAction::Start
);

state_action!(
    #[utoipa::path(
    post,
    path = "/api/v1/stacks/stop",
    operation_id = "stopStacks",
    tag = "Stacks",
    summary = "Stop Stacks",
    request_body = Vec<Uuid>,
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
    stop,
    StackAction::Stop
);

state_action!(
    #[utoipa::path(
    post,
    path = "/api/v1/stacks/pause",
    operation_id = "pauseStacks",
    tag = "Stacks",
    summary = "Pause Stacks",
    request_body = Vec<Uuid>,
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
    pause,
    StackAction::Pause
);

state_action!(
    #[utoipa::path(
    post,
    path = "/api/v1/stacks/resume",
    operation_id = "resumeStacks",
    tag = "Stacks",
    summary = "Resume Stacks",
    request_body = Vec<Uuid>,
    responses(
        (status = 200, description = "Completed with policy findings", body = crate::api::resources::platforms::operation_views::ContainerActionOutcomeView),
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
    resume,
    StackAction::Resume
);

state_action!(
    #[utoipa::path(
    post,
    path = "/api/v1/stacks/restart",
    operation_id = "restartStacks",
    tag = "Stacks",
    summary = "Restart Stacks",
    request_body = Vec<Uuid>,
    responses(
        (status = 200, description = "Completed with policy findings", body = crate::api::resources::platforms::operation_views::ContainerActionOutcomeView),
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
    restart,
    StackAction::Restart
);

fn progress_response(
    receiver: tokio::sync::mpsc::Receiver<citadel_stacks::StackProgressItem>,
) -> axum::response::Response {
    use futures_util::StreamExt;
    crate::api::progress::json_response(
        tokio_stream::wrappers::ReceiverStream::new(receiver).map(StackStreamItem::from),
    )
}

#[cfg(test)]
mod progress_tests {
    use super::*;
    use citadel_stacks::{StackProgressItem, StackReleaseStatus};
    use futures_util::StreamExt;

    #[tokio::test(start_paused = true)]
    async fn idle_apply_and_rollback_progress_preserves_terminal_status() {
        for status in [StackReleaseStatus::Healthy, StackReleaseStatus::Failed] {
            let (sender, receiver) = tokio::sync::mpsc::channel(1);
            let response = progress_response(receiver);
            assert_eq!(response.headers()["x-accel-buffering"], "no");
            let mut stream = response.into_body().into_data_stream();
            let mut body = stream.next().await.unwrap().unwrap().to_vec();
            for _ in 0..9 {
                let started = tokio::time::Instant::now();
                let chunk = stream.next().await.unwrap().unwrap();
                assert_eq!(chunk.as_ref(), b"\n");
                assert_eq!(started.elapsed(), std::time::Duration::from_secs(15));
                body.extend_from_slice(&chunk);
            }
            let terminal = StackProgressItem::completed(status, "Finished");
            sender.send(terminal.clone()).await.unwrap();
            drop(sender);
            while let Some(chunk) = stream.next().await {
                body.extend_from_slice(&chunk.unwrap());
            }
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                serde_json::json!([StackStreamItem::from(terminal)])
            );
        }
    }
}

async fn actor_and_id<P: PermissionPolicy>(
    state: &StacksHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: &HeaderMap,
) -> HttpResult<(ActorPrincipal, Uuid)> {
    let principal = api_result(require_actor(principal), headers)?;
    let Path(id) = api_result(path.map_err(invalid_path), headers)?;
    authorize::<P>(state, &principal, id, headers).await?;
    Ok((principal, id))
}

async fn authorize<P: PermissionPolicy>(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    id: Uuid,
    headers: &HeaderMap,
) -> HttpResult<()> {
    if principal.is_administrator() {
        return Ok(());
    }
    state
        .identity
        .require_resource::<P>(principal, id)
        .await
        .map_err(|error| crate::api::error::HttpError::from_parts(error, headers))
}

fn stack_error(error: StackError) -> ApiError {
    match error {
        StackError::Validation(message) => {
            crate::api::request_validation::validation_error(message)
        }
        StackError::NotFound => ApiError::NotFound,
        StackError::Forbidden => ApiError::Forbidden,
        StackError::LicenseRequired(capability) => ApiError::LicenseRequired(capability),
        StackError::ProjectInUse
        | StackError::HostImportReviewRequired
        | StackError::ProjectIdentityChanged
        | StackError::ProjectOwnership { .. } => ApiError::Conflict(error.to_string()),
        StackError::Conflict(message)
        | StackError::RuntimeRejected(message)
        | StackError::PartialState(message)
        | StackError::Runtime(message) => ApiError::Conflict(message),
        source @ StackError::Storage(_) => ApiError::internal(source),
        StackError::Cancelled => {
            ApiError::Conflict("The Stack operation was cancelled.".to_owned())
        }
    }
}

fn require_actor(principal: Option<Extension<ActorPrincipal>>) -> Result<ActorPrincipal, ApiError> {
    principal
        .map(|Extension(value)| value)
        .ok_or(ApiError::Unauthenticated)
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/preflight/swarm",
    operation_id = "preflightSwarmStack",
    tag = "Stacks",
    summary = "Validate Docker Swarm Stack compatibility",
    request_body = SwarmPreflightInput,
    responses(
        (status = 200, description = "Success", body = SwarmStackCompatibilityReport, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn preflight(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<SwarmPreflightInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    api_result(
        state
            .identity
            .require_scope::<policy::CreateStack>(&principal)
            .await,
        &headers,
    )?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_stack_source(&state, &principal, input.platform_id, &input.spec, &headers).await?;
    if input.spec.common().sops.is_some() {
        authorize_new_private_stack(&state, &principal, &headers).await?;
    }
    authorize_import_platform(&state, &principal, input.platform_id, &headers).await?;
    let platform = api_result(
        state
            .platforms
            .get_platform(input.platform_id)
            .await
            .map_err(crate::api::error::ApiError::internal),
        &headers,
    )?
    .ok_or_else(|| {
        crate::api::error::HttpError::from_parts(crate::api::error::ApiError::NotFound, &headers)
    })?;
    if platform.platform_type != citadel_platforms::PlatformKind::DockerSwarm {
        return Err(crate::api::error::HttpError::from_parts(
            crate::api::error::ApiError::Validation(
                "Swarm preflight requires a Docker Swarm platform.".into(),
            ),
            &headers,
        ));
    }
    let mut value = api_result(
        state
            .stacks
            .preflight_swarm_source(
                principal.actor_id,
                &input.name,
                input.stack_source,
                &input.spec,
                input.drift_policy.as_ref(),
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    let descriptor = &platform.platform_descriptor.routing;
    for (invalid, code, message) in [
        (
            platform.status != citadel_primitives::PlatformStatus::Online,
            "platform.offline",
            "The selected Swarm platform is offline.",
        ),
        (
            !descriptor.control_available
                || !descriptor
                    .local_node_state
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("active")),
            "platform.manager_required",
            "The selected connector must target an active Swarm manager.",
        ),
    ] {
        if invalid {
            value.is_compatible = false;
            value
                .issues
                .push(citadel_stacks::SwarmStackCompatibilityIssue {
                    severity: citadel_stacks::SwarmStackCompatibilitySeverity::Error,
                    code: code.into(),
                    message: message.into(),
                    field_path: Some("platformId".into()),
                });
        }
    }

    Ok(no_store(
        Json(SwarmStackCompatibilityReport::from(value)).into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/platforms/{platformId}/unmanaged-compose-projects/{projectName}",
    operation_id = "getComposeProjectImportDraft",
    tag = "Platforms",
    summary = "Get a Compose or Swarm Stack import draft",
    responses(
        (status = 200, description = "Success", body = ComposeProjectImportDraftView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("platformId" = uuid::Uuid, Path), ("projectName" = String, Path), ("importKind" = Option<StackImportKind>, Query)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn import_draft(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    query: Result<Query<ImportDraftQuery>, QueryRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Path((platform_id, project_name)) = api_result(path.map_err(invalid_path), &headers)?;
    let Query(query) = api_result(query.map_err(invalid_query), &headers)?;
    authorize_import_platform(&state, &principal, platform_id, &headers).await?;
    let value = api_result(
        state
            .stacks
            .import_draft(
                platform_id,
                &project_name,
                query.import_kind.map(Into::into),
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(ComposeProjectImportDraftView::from(value)).into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/platforms/{platformId}/unmanaged-compose-projects/{projectName}/import-draft",
    operation_id = "validateComposeProjectImportDraft",
    tag = "Platforms",
    summary = "Validate a source for an unmanaged Compose project",
    request_body = ValidateImportRequest,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::schema_models::stacks::ComposeProjectImportValidationSchema, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("platformId" = uuid::Uuid, Path), ("projectName" = String, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn validate_import_draft(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<ValidateImportRequest>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Path((platform_id, project_name)) = api_result(path.map_err(invalid_path), &headers)?;
    api_result(
        state
            .identity
            .require_scope::<policy::CreateStack>(&principal)
            .await,
        &headers,
    )?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_import_platform(&state, &principal, platform_id, &headers).await?;
    authorize_stack_source(&state, &principal, platform_id, &input.spec, &headers).await?;
    if input.spec.common().sops.is_some() {
        authorize_new_private_stack(&state, &principal, &headers).await?;
    }
    let value = api_result(
        state
            .stacks
            .validate_import(
                (principal.actor_id, principal.is_administrator()),
                platform_id,
                &project_name,
                &input.name,
                (input.stack_source, input.spec),
                input.import_kind.map(Into::into),
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(Json(value).into_response()))
}

#[utoipa::path(
    post,
    path = "/api/v1/platforms/{platformId}/unmanaged-compose-projects/{projectName}/import",
    operation_id = "importComposeProject",
    tag = "Platforms",
    summary = "Import a Compose project or Swarm Stack",
    request_body = ImportRequest,
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("platformId" = uuid::Uuid, Path), ("projectName" = String, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn import(
    State(state): State<StacksHttpState>,
    caller: Option<Extension<citadel_stacks::StackCaller>>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<ImportRequest>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Path((platform_id, project_name)) = api_result(path.map_err(invalid_path), &headers)?;
    api_result(
        state
            .identity
            .require_scope::<policy::CreateStack>(&principal)
            .await,
        &headers,
    )?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_import_platform(&state, &principal, platform_id, &headers).await?;
    authorize_stack_source(&state, &principal, platform_id, &input.spec, &headers).await?;
    if input.spec.common().sops.is_some() {
        authorize_new_private_stack(&state, &principal, &headers).await?;
    }
    if input.stack_source != input.spec.clone().source() {
        return Err(crate::api::error::HttpError::from_parts(
            ApiError::Validation("Stack source and specification type must match.".to_owned()),
            &headers,
        ));
    }
    if input.import_sensitive_environment_as_secrets {
        return Err(crate::api::error::HttpError::from_parts(
            ApiError::Validation(
                "Importing newly detected sensitive values as secrets is not supported.".to_owned(),
            ),
            &headers,
        ));
    }
    let import_kind = match input.import_kind {
        Some(value) => value.into(),
        None => {
            // Inferring the kind reads Docker before the import service runs.
            api_result(
                input.spec.validate_import_files().map_err(stack_error),
                &headers,
            )?;
            api_result(
                state
                    .stacks
                    .import_draft(platform_id, &project_name, None)
                    .await
                    .map_err(stack_error),
                &headers,
            )?
            .import_kind
        }
    };
    let input = ImportComposeProject {
        name: input.name,
        platform_id,
        project_name,
        description: input.description,
        spec: input.spec,
        tag_ids: input.tag_ids,
        import_kind,
        preview_fingerprint: input.preview_fingerprint,
        detected_secret_values: std::collections::BTreeMap::new(),
    };
    let value = api_result(
        state
            .stacks
            .import(
                caller
                    .map(|Extension(value)| value)
                    .filter(|c| c.actor() == principal.actor_id)
                    .unwrap_or_else(|| principal.actor_id.into()),
                principal.is_administrator(),
                input,
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(api_result(
            StackView::try_from(value).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks",
    operation_id = "createStack",
    tag = "Stacks",
    summary = "Create a Stack",
    request_body = CreateStackInput,
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create(
    State(state): State<StacksHttpState>,
    caller: Option<Extension<citadel_stacks::StackCaller>>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<CreateStackInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    api_result(
        state
            .identity
            .require_scope::<policy::CreateStack>(&principal)
            .await,
        &headers,
    )?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_stack_source(&state, &principal, input.platform_id, &input.spec, &headers).await?;
    if input.spec.common().sops.is_some() {
        authorize_new_private_stack(&state, &principal, &headers).await?;
    }
    let mut input = input;
    let new_files = input.new_host_files.take().map(|files| {
        files
            .into_iter()
            .map(|file| citadel_stacks::host::HostEdit {
                kind: None,
                path: file.path,
                content: file.content,
                revision: String::new(),
            })
            .collect()
    });
    let input = api_result(
        citadel_stacks::CreateStack::try_from(input).map_err(stack_error),
        &headers,
    )?;
    let value = api_result(
        state
            .stacks
            .create_with_host_files(
                caller
                    .map(|Extension(value)| value)
                    .filter(|c| c.actor() == principal.actor_id)
                    .unwrap_or_else(|| principal.actor_id.into()),
                principal.is_administrator(),
                input,
                new_files,
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(api_result(
            StackView::try_from(value).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

async fn stack_move_caller(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    caller: Option<Extension<citadel_stacks::StackCaller>>,
    may_move: bool,
    headers: &HeaderMap,
) -> HttpResult<citadel_stacks::StackCaller> {
    let caller = caller
        .map(|Extension(value)| value)
        .filter(|value| value.actor() == principal.actor_id)
        .unwrap_or_else(|| principal.actor_id.into());
    if may_move
        && !principal.is_administrator()
        && principal.is_human()
        && matches!(caller, citadel_stacks::StackCaller::Principal(_))
        && api_result(
            state.identity.platform_security_delegation_enabled().await,
            headers,
        )?
    {
        return Ok(citadel_stacks::StackCaller::SecurityDelegate(
            principal.actor_id,
        ));
    }
    Ok(caller)
}

#[utoipa::path(
    patch,
    path = "/api/v1/stacks/{stackId}",
    operation_id = "updateStack",
    tag = "Stacks",
    summary = "Update Stack configuration",
    request_body(content(
        (PatchStackInput = "application/merge-patch+json"),
        (PatchStackInput = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update(
    State(state): State<StacksHttpState>,
    caller: Option<Extension<citadel_stacks::StackCaller>>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<PatchStackInput>, JsonRejection>,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::WriteStack>(&state, principal, path, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_git_patch_source(&state, &principal, input.spec.as_ref(), &headers).await?;
    let caller = stack_move_caller(
        &state,
        &principal,
        caller,
        input.platform_id.is_some(),
        &headers,
    )
    .await?;
    let value = api_result(
        state
            .stacks
            .update(caller, principal.is_administrator(), id, input.into())
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(api_result(
            StackView::try_from(value).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

#[utoipa::path(
    patch,
    path = "/api/v1/stacks/{id}/_metadata",
    operation_id = "updateStackMetadata",
    tag = "Stacks",
    summary = "Update Stack metadata",
    request_body(content(
        (PatchStackMetadataInput = "application/merge-patch+json"),
        (PatchStackMetadataInput = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_metadata(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<PatchStackMetadataInput>, JsonRejection>,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::WriteStack>(&state, principal, path, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let description = match input.description {
        Some(description) => description,
        None => {
            return crate::api::routes::stacks::get(
                State(state),
                Some(Extension(principal)),
                Ok(Path(id)),
                headers,
            )
            .await;
        }
    };
    let value = api_result(
        state
            .stacks
            .update_metadata(
                principal.actor_id,
                principal.is_administrator(),
                id,
                description,
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(api_result(
            StackView::try_from(value).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/rename",
    operation_id = "renameStack",
    tag = "Stacks",
    summary = "Rename a Stack",
    request_body = RenameStackInput,
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn rename(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<RenameStackInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, input.id, &headers).await?;
    let value = api_result(
        state
            .stacks
            .rename(
                principal.actor_id,
                principal.is_administrator(),
                input.id,
                input.name,
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(api_result(
            StackView::try_from(value).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/{stackId}/detach",
    operation_id = "detachStack",
    tag = "Stacks",
    summary = "Stop managing a Stack without removing runtime resources",
    request_body = DetachStackInput,
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn detach(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<DetachStackInput>, JsonRejection>,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::DeleteStack>(&state, principal, path, &headers).await?;
    authorize::<policy::ReadStack>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    api_result(
        state
            .stacks
            .detach(
                principal.actor_id,
                principal.is_administrator(),
                id,
                input.row_version,
                input.confirmation,
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[utoipa::path(
    delete,
    path = "/api/v1/stacks",
    operation_id = "deleteStacks",
    tag = "Stacks",
    summary = "Delete Stacks",
    request_body = Vec<Uuid>,
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::UnavailableResourceErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn delete(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<Vec<Uuid>>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(ids) = api_result(input.map_err(invalid_json), &headers)?;
    for id in &ids {
        authorize::<policy::DeleteStack>(&state, &principal, *id, &headers).await?;
    }
    api_result(
        state
            .stacks
            .delete(principal.actor_id, principal.is_administrator(), &ids)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/{stackId}/check-updates",
    operation_id = "checkStackUpdates",
    tag = "Stacks",
    summary = "Check a Stack source for updates",
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ExternalResourceErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn check_updates(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::WriteStack>(&state, principal, path, &headers).await?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let value = api_result(
        state
            .stacks
            .check_updates(
                principal.actor_id,
                principal.is_administrator(),
                id,
                &cancel,
            )
            .await
            .map_err(|error| match error {
                StackError::Runtime(message) => ApiError::External(message),
                other => stack_error(other),
            }),
        &headers,
    )?;
    Ok(no_store(
        Json(api_result(
            StackView::try_from(value).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/apply",
    operation_id = "applyStack",
    tag = "Stacks",
    summary = "Apply a Stack and stream progress",
    request_body = ApplyStackInput,
    responses(
        (status = 200, description = "Success", body = Vec<StackStreamItem>, content_type = "application/json"),
        crate::openapi::errors::UnavailableResourceErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn apply(
    State(state): State<StacksHttpState>,
    caller: Option<Extension<citadel_stacks::StackCaller>>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<ApplyStackInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize::<policy::ApplyStack>(&state, &principal, input.id, &headers).await?;
    let (version, receiver) = api_result(
        state
            .stacks
            .apply_selected_tracked(
                principal.actor_id,
                principal.is_administrator(),
                input.id,
                citadel_stacks::StackApplyOptions {
                    caller: Some(
                        caller
                            .map(|Extension(value)| value)
                            .filter(|c| c.actor() == principal.actor_id)
                            .unwrap_or_else(|| principal.actor_id.into()),
                    ),
                    host_revision: input.host_revision,
                    ..Default::default()
                },
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(crate::api::progress::tracked(
        progress_response(receiver),
        format!("stack-{}-{version}", input.id),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/rollback",
    operation_id = "rollbackStack",
    tag = "Stacks",
    summary = "Roll back a Stack and stream progress",
    request_body = RollbackStackInput,
    responses(
        (status = 200, description = "Success", body = Vec<StackStreamItem>, content_type = "application/json"),
        crate::openapi::errors::UnavailableResourceErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn rollback(
    State(state): State<StacksHttpState>,
    caller: Option<Extension<citadel_stacks::StackCaller>>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<RollbackStackInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize::<policy::RollbackStack>(&state, &principal, input.stack_id, &headers).await?;
    let caller = stack_move_caller(&state, &principal, caller, true, &headers).await?;
    let stack_id = input.stack_id;
    let (version, receiver) = api_result(
        state
            .stacks
            .rollback_tracked(caller, principal.is_administrator(), input.into())
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(crate::api::progress::tracked(
        progress_response(receiver),
        format!("stack-{stack_id}-{version}"),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/stacks/{stackId}/drift",
    operation_id = "getStackDrift",
    tag = "Stacks",
    summary = "Get Stack drift",
    responses(
        (status = 200, description = "Success", body = StackDriftReport, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn drift(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ReadStack>(&state, principal, path, &headers).await?;
    let value = api_result(
        state
            .stacks
            .drift(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(StackDriftReport::from(value)).into_response(),
    ))
}

#[utoipa::path(
    put,
    path = "/api/v1/stacks/{stackId}/drift-policy",
    operation_id = "updateStackDriftPolicy",
    tag = "Stacks",
    summary = "Update Stack drift policy",
    request_body = StackDriftPolicyInput,
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_drift_policy(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<StackDriftPolicyInput>, JsonRejection>,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::WriteStack>(&state, principal, path, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let value = api_result(
        state
            .stacks
            .update_drift_policy(
                principal.actor_id,
                principal.is_administrator(),
                id,
                citadel_stacks::StackDriftPolicy::from(input),
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(api_result(
            StackView::try_from(value).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/{stackId}/reconcile",
    operation_id = "reconcileStack",
    tag = "Stacks",
    summary = "Reconcile safe Stack drift",
    responses(
        (status = 200, description = "Success", body = StackReconciliationResult, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn reconcile(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ReconcileStack>(&state, principal, path, &headers).await?;
    let value = api_result(
        state
            .stacks
            .reconcile_drift(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(StackReconciliationResult::from(value)).into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/stacks",
    operation_id = "listStacks",
    tag = "Stacks",
    summary = "List authorized Stacks",
    responses(
        (status = 200, description = "Success", body = StacksView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("tags" = Option<Vec<String>>, Query, description = "Repeat to match all tag names, case-insensitively. An unknown name matches no resources."), ("platformId" = Option<uuid::Uuid>, Query), ("catalog" = Option<bool>, Query, description = "Omit release configuration and include Git catalog metadata")),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    options: Result<Query<StackListOptions>, QueryRejection>,
    filter: Result<WorkloadQuery, crate::api::error::HttpError>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let filter = filter?;
    let Query(options) = api_result(options.map_err(invalid_query), &headers)?;
    let filter = StackFilter {
        catalog: options.catalog,
        tags: filter.tags,
        platform_id: filter.platform_id,
        ..Default::default()
    };
    let capabilities =
        collection_capabilities(&state.identity, &principal, ResourceType::Stack, &headers).await?;
    let value = api_result(
        state
            .stacks
            .list(principal.actor_id, principal.is_administrator(), &filter)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    let views = api_result(
        value
            .into_iter()
            .map(StackView::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApiError::internal),
        &headers,
    )?;
    let views = crate::api::resources::stacks::views::decorate_list(
        &principal,
        views,
        state.backup_coverage.as_deref(),
        state.copy_eligibility.as_deref(),
        None,
    )
    .await;
    Ok(no_store(
        Json(StacksView {
            stacks: views,
            capabilities,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/stacks/{stackId}",
    operation_id = "getStack",
    tag = "Stacks",
    summary = "Get a Stack",
    responses(
        (status = 200, description = "Success", body = StackView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ReadStack>(&state, principal, path, &headers).await?;
    let value = api_result(
        state
            .stacks
            .get(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    let view = api_result(
        StackView::try_from(value).map_err(ApiError::internal),
        &headers,
    )?;
    let view = crate::api::resources::stacks::views::decorate_detail(
        &principal,
        view,
        state.backup_coverage.as_deref(),
        state.copy_eligibility.as_deref(),
        None,
    )
    .await;
    Ok(no_store(Json(view).into_response()))
}

#[utoipa::path(
    get,
    path = "/api/v1/stacks/{stackId}/_cfg",
    operation_id = "getStackConfig",
    tag = "Stacks",
    summary = "Get Stack configuration",
    responses(
        (status = 200, description = "Success", body = StackConfigView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_config(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ReadStack>(&state, principal, path, &headers).await?;
    let value = api_result(
        state
            .stacks
            .get_config(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(Json(StackConfigView::from(value)).into_response()))
}

#[utoipa::path(
    get,
    path = "/api/v1/stacks/{stackId}/duplicate-draft",
    operation_id = "getStackDuplicateDraft",
    tag = "Stacks",
    summary = "Build a Stack duplicate draft",
    responses(
        (status = 200, description = "Success", body = StackDuplicateDraftView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn duplicate_draft(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ReadStackBindings>(&state, principal, path, &headers).await?;
    let value = api_result(
        state
            .stacks
            .duplicate_draft(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(StackDuplicateDraftView::from(value)).into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/stacks/{stackId}/releases",
    operation_id = "listStackReleases",
    tag = "Stacks",
    summary = "List the current deployed Stack release and previous healthy versions",
    responses(
        (status = 200, description = "Success", body = StackReleasesView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn releases(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ViewStackReleases>(&state, principal, path, &headers).await?;
    let value = api_result(
        state
            .stacks
            .releases(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(StackReleasesView {
            releases: api_result(
                value
                    .into_iter()
                    .map(StackReleaseView::try_from)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(ApiError::internal),
                &headers,
            )?,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/stacks/{stackId}/files",
    operation_id = "getStackFiles",
    tag = "Stacks",
    summary = "List attached Stack files or open a current revision",
    responses(
        (status = 200, description = "Authorized files", body = [StackFileView], content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("stackId" = uuid::Uuid, Path),("revision" = Option<uuid::Uuid>,Query), ("download" = Option<bool>, Query)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn files(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<StackFilesQuery>, QueryRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ReadStack>(&state, principal, path, &headers).await?;
    let Query(query) = api_result(query.map_err(invalid_query), &headers)?;
    let result = api_result(
        state
            .stacks
            .files(
                principal.actor_id,
                principal.is_administrator(),
                id,
                match query.revision {
                    Some(revision) if query.download => {
                        citadel_stacks::files::FileRequest::Download(revision)
                    }
                    Some(revision) => citadel_stacks::files::FileRequest::Reveal(revision),
                    None => citadel_stacks::files::FileRequest::Metadata,
                },
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(
            result
                .into_iter()
                .map(StackFileView::from)
                .collect::<Vec<_>>(),
        )
        .into_response(),
    ))
}

#[utoipa::path(post,path="/api/v1/platforms/{platformId}/host-stack-files",operation_id="hostStackFiles",tag="Platforms",
 summary="Review and edit selected Host Compose inputs",request_body=HostFilesRequest,
 responses((status=200,description="Success",body=HostFilesView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
 params(("platformId"=Uuid,Path)),security(("Bearer"=[])),
 extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false))))]
async fn host_stack_files(
    State(state): State<StacksHttpState>,
    caller: Option<Extension<citadel_stacks::StackCaller>>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<HostFilesRequest>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Path(platform) = api_result(path.map_err(invalid_path), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let admin = principal.is_administrator();
    authorize_import_platform(&state, &principal, platform, &headers).await?;
    if let Some(id) = input.stack_id {
        authorize::<policy::ReadStack>(&state, &principal, id, &headers).await?;
        if input.path.is_some() || input.action == "Save" {
            authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
            authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
            authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;
        }
        if input.action == "Save" {
            authorize::<policy::WriteStackBindings>(&state, &principal, id, &headers).await?
        }
    }
    if input.stack_id.is_none() || input.action == "Save" {
        authorize_host_management(
            &state,
            &principal,
            platform,
            input.stack_id.is_none(),
            &headers,
        )
        .await?;
    } else if !admin && input.action != "Read" {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let path = input.path.clone();
    let settings = if let Some(patch) = input.settings {
        if input.action != "Save" || input.stack_id.is_none() {
            return api_result(
                Err(stack_error(StackError::Validation(
                    "Settings require a linked Stack file save.".into(),
                ))),
                &headers,
            );
        }
        authorize_git_patch_source(&state, &principal, patch.spec.as_ref(), &headers).await?;
        let caller = stack_move_caller(&state, &principal, caller, false, &headers).await?;
        Some((caller, patch.into()))
    } else {
        None
    };
    let query = citadel_stacks::host::HostQuery {
        settings,
        stack: input.stack_id,
        selection: input.host,
        project: input.project.unwrap_or_default(),
        path: input.path,
        version: input.row_version,
        revision: input.revision,
        edits: input
            .edits
            .unwrap_or_default()
            .into_iter()
            .map(|e| citadel_stacks::host::HostEdit {
                kind: e.kind,
                path: e.path,
                content: e.content,
                revision: e.revision,
            })
            .collect(),
    };
    let data = api_result(
        state
            .stacks
            .host_files(principal.actor_id, admin, platform, &input.action, query)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    if let Some(id) = input.stack_id
        && path.is_some()
    {
        authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
        authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
        authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;
    }
    if input.stack_id.is_none() {
        authorize_host_management(&state, &principal, platform, true, &headers).await?;
    }
    let d = data.disk;
    let mut original = data.original;
    let files = d
        .files
        .into_iter()
        .map(|f| HostFileView {
            encrypted: d.encrypted_paths.contains(&f.path),
            path: f.path.clone(),
            role: f.role,
            required: f.required,
            present: !f.revision.is_empty(),
            revision: f.revision,
            writable: f.writable,
            original: if path.as_deref() == Some(&f.path) {
                original.take()
            } else {
                None
            },
            content: f.content,
        })
        .collect();
    Ok(no_store(
        Json(HostFilesView {
            target: (!d.target.is_empty() && matches!(input.action.as_str(), "Preview" | "Read"))
                .then_some(d.target),
            settings_error: data.settings_error.map(|error| match error {
                StackError::Validation(message) | StackError::Conflict(message) => message,
                _ => "Review your Stack settings and permissions before retrying.".to_owned(),
            }),
            new_project: d.new_project,
            can_add_files: d.can_add_files && input.stack_id.is_some(),
            compose_path: (input.action == "Inspect" && !d.new_project)
                .then(|| {
                    d.selection
                        .compose_paths
                        .first()
                        .map(|file| format!("{}/{}", d.selection.directory, file))
                })
                .flatten(),
            files,
            project: d.project,
            revision: d.revision,
            projects: d.projects,
            project_directories: d.project_directories,
            discovery_configured: d.discovery_configured,
            services: d.services,
            changed_files: data.changed,
            problem: d.problem,
            containers: data.containers,
            existing_stack_id: data.owner,
            saved: d.saved,
            uncertain: d.uncertain,
        })
        .into_response(),
    ))
}

async fn authorize_host_comparison(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    id: Uuid,
    platform: Uuid,
    headers: &HeaderMap,
) -> HttpResult<()> {
    authorize_import_platform(state, principal, platform, headers).await?;
    authorize::<policy::WriteStack>(state, principal, id, headers).await?;
    authorize::<policy::ReadStackBindings>(state, principal, id, headers).await?;
    authorize::<policy::RevealPrivateEnvFiles>(state, principal, id, headers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/{stackId}/releases/host-files",
    operation_id = "compareStackReleaseFiles",
    tag = "Stacks",
    summary = "Compare a private Host file from deployed Stack releases",
    request_body = StackReleaseFilesRequest,
    responses(
        (status = 200, description = "Release files with text for the selected path", body = [StackReleaseFileView], content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn release_files(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<StackReleaseFilesRequest>, JsonRejection>,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ViewStackReleases>(&state, principal, path, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_host_comparison(&state, &principal, id, input.platform_id, &headers).await?;
    let files = api_result(
        state
            .stacks
            .release_files(
                principal.actor_id,
                principal.is_administrator(),
                id,
                citadel_stacks::host::ReleaseFilesQuery {
                    platform_id: input.platform_id,
                    release_id: input.release_id,
                    base_release_id: input.base_release_id,
                    path: input.path,
                },
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    authorize_host_comparison(&state, &principal, id, input.platform_id, &headers).await?;
    authorize::<policy::ViewStackReleases>(&state, &principal, id, &headers).await?;
    private_file_comparison(files)
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/{stackId}/activities/files",
    operation_id = "compareStackActivityFiles",
    tag = "Stacks",
    summary = "Read a historical Stack file or compare its recorded revisions",
    request_body = StackActivityFilesRequest,
    responses(
        (status = 200, description = "Saved files with text for the selected path", body = [StackReleaseFileView], content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("stackId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn activity_files(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<StackActivityFilesRequest>, JsonRejection>,
) -> HttpResult {
    let (principal, id) =
        actor_and_id::<policy::ReadStack>(&state, principal, path, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    if input.stack_source == StackSource::Host {
        authorize_host_comparison(&state, &principal, id, input.platform_id, &headers).await?;
    }
    let files = api_result(
        state
            .stacks
            .activity_files(
                principal.actor_id,
                principal.is_administrator(),
                id,
                citadel_stacks::files::ActivityFilesQuery {
                    stack_source: input.stack_source,
                    platform_id: input.platform_id,
                    activity_id: input.activity_id,
                    path: input.path,
                },
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    if input.stack_source == StackSource::Host {
        authorize_host_comparison(&state, &principal, id, input.platform_id, &headers).await?;
    } else {
        authorize::<policy::ReadStack>(&state, &principal, id, &headers).await?;
        if files.iter().any(|file| file.role == "environment") {
            authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
            authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;
        }
    }
    private_file_comparison(files)
}

fn private_file_comparison(files: Vec<citadel_stacks::files::FileComparison>) -> HttpResult {
    Ok(no_store(
        Json(
            files
                .into_iter()
                .map(|f| StackReleaseFileView {
                    path: f.path,
                    role: f.role,
                    changed: f.changed,
                    original: f.original,
                    content: f.content,
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
    ))
}

async fn authorize_host_import(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    platform: Uuid,
    headers: &HeaderMap,
) -> HttpResult<()> {
    api_result(
        state
            .identity
            .require_scope::<policy::CreateStack>(principal)
            .await,
        headers,
    )?;
    authorize_import_platform(state, principal, platform, headers).await?;
    authorize_host_management(state, principal, platform, true, headers).await
}

#[utoipa::path(
    post, path="/api/v1/platforms/{platformId}/host-stack-imports/review",
    operation_id="reviewHostImport", tag="Stacks",
    summary="Check a discovered Compose project without returning source contents",
    request_body=HostImportSelection,
    params(("platformId"=Uuid,Path)),
    responses((status=200,description="Success",body=HostImportReviewView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn review_host_import(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<HostImportSelection>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Path(platform) = api_result(path.map_err(invalid_path), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_host_import(&state, &principal, platform, &headers).await?;
    let review = api_result(
        state
            .stacks
            .review_host_import(
                principal.actor_id,
                principal.is_administrator(),
                platform,
                input.into(),
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    authorize_host_management(&state, &principal, platform, true, &headers).await?;
    Ok(no_store(
        Json(HostImportReviewView::from(review)).into_response(),
    ))
}

#[utoipa::path(
    post, path="/api/v1/stacks/import-host",
    operation_id="importHostStacks", tag="Stacks",
    summary="Import selected Host projects and stream independent results",
    request_body=HostImportRequest,
    responses((status=200,description="Success",body=Vec<HostImportStreamItem>,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn import_host_stacks(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<HostImportRequest>, JsonRejection>,
) -> HttpResult {
    use futures_util::StreamExt;
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    authorize_host_import(&state, &principal, input.platform_id, &headers).await?;
    let receiver = api_result(
        state
            .stacks
            .import_host_stacks(
                principal.actor_id,
                principal.is_administrator(),
                input.platform_id,
                input.projects.into_iter().map(Into::into).collect(),
            )
            .map_err(stack_error),
        &headers,
    )?;
    Ok(crate::api::progress::json_response(
        tokio_stream::wrappers::ReceiverStream::new(receiver).map(HostImportStreamItem::from),
    ))
}

async fn authorize_new_private_stack(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    headers: &HeaderMap,
) -> HttpResult<()> {
    if state.identity.is_shared_user(principal.subject_id) {
        return api_result(Err(ApiError::Forbidden), headers);
    }
    // As with existing Stack file access, administrators have implicit
    // private-file capabilities. Shared accounts remain excluded above.
    if principal.is_administrator() {
        return Ok(());
    }
    api_result(
        state
            .identity
            .require_scope::<policy::ReadStackBindings>(principal)
            .await,
        headers,
    )?;
    api_result(
        state
            .identity
            .require_scope::<policy::RevealPrivateEnvFiles>(principal)
            .await,
        headers,
    )
}

async fn authorize_sops_review(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    platform: Uuid,
    id: Option<Uuid>,
    spec: &StackSpec,
    headers: &HeaderMap,
) -> HttpResult<()> {
    if state.identity.is_shared_user(principal.subject_id) {
        return api_result(Err(ApiError::Forbidden), headers);
    }
    if let Some(id) = id {
        authorize_host_comparison(state, principal, id, platform, headers).await?;
        if matches!(spec, StackSpec::Host { .. }) {
            return authorize_host_management(state, principal, platform, false, headers).await;
        }
    } else {
        api_result(
            state
                .identity
                .require_scope::<policy::CreateStack>(principal)
                .await,
            headers,
        )?;
        authorize_import_platform(state, principal, platform, headers).await?;
        authorize_new_private_stack(state, principal, headers).await?;
    }
    authorize_stack_source(state, principal, platform, spec, headers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/stacks/sops",
    operation_id = "reviewStackSops",
    tag = "Stacks",
    summary = "Review protected Stack inputs or test an age credential",
    request_body = StackSopsReviewRequest,
    responses(
        (status = 200, description = "Selected inputs and verified names only", body = crate::api::resources::schema_models::stacks::StackSopsReviewSchema, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn review_stack_sops(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<StackSopsReviewRequest>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    if input.stack_id.is_some() != input.row_version.is_some() {
        return api_result(
            Err(ApiError::Validation(
                "Include the current Stack version.".into(),
            )),
            &headers,
        );
    }
    let authorize = || {
        authorize_sops_review(
            &state,
            &principal,
            input.platform_id,
            input.stack_id,
            &input.spec,
            &headers,
        )
    };
    authorize().await?;
    let value = api_result(
        state
            .stacks
            .review_sops(
                (principal.actor_id, principal.is_administrator()),
                input.platform_id,
                input.stack_id.zip(input.row_version),
                input.spec.clone(),
                input.test,
                input.revision.as_deref(),
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    authorize().await?;
    Ok(no_store(Json(value).into_response()))
}
