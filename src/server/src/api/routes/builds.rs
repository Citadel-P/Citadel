//! Builds HTTP routes, authorization and local request handling.
use crate::api::mutation_notifications::CommittedOwner;
use crate::api::mutation_notifications::affects_tag_usage;
use crate::api::resources::builds::authorized::{authorized_pools, authorized_projects};
use crate::api::resources::builds::patch::typed_patch;
use crate::{
    api::{
        error::{ApiError, HttpResult, api_result, no_store},
        request_validation::{ApiPath, ApiQuery, ValidatedJson, invalid_json},
        resources::{
            builds::{
                capabilities::{granted, pool_capabilities, project_capabilities},
                patch::{BuildMetadataPatch, UpdateBuildAgentPoolInput, UpdateBuildProjectInput},
                requests::{QueueInput, RenamePool, RunFilter, *},
                views::{AuthorizedPool, AuthorizedProject, Logs, Pools, Projects, Runs, *},
            },
            capabilities::ResourceCapabilitiesView,
        },
    },
    openapi::router::OpenApiRouterExt,
};

use axum::{
    Json, Router,
    extract::{Extension, RawQuery, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};

use citadel_builds::{BuildError, BuildProjectConfiguration, BuildService};

use citadel_identity::{ActorPrincipal, IdentityService};

use citadel_primitives::{EffectivePermission, PermissionLevel, ResourceType};

use std::sync::Arc;

use uuid::Uuid;

#[derive(Clone)]
pub struct BuildsHttpState {
    pub identity: Arc<IdentityService>,
    pub builds: Arc<BuildService>,
}

pub fn router(state: BuildsHttpState) -> Router {
    crate::api::mutation_notifications::notify_mutations(
        documented_routes()
            .split_for_parts()
            .0
            .with_state(state.clone()),
        "Build",
    )
    .merge(crate::api::mutation_notifications::notify_mutations(
        pool_definition_routes()
            .split_for_parts()
            .0
            .with_state(state.clone()),
        "BuildAgentPool",
    ))
    // The owned test task publishes both the claim and completion.
    .merge(pool_test_routes().split_for_parts().0.with_state(state))
}

pub(crate) fn documented_routes() -> utoipa_axum::router::OpenApiRouter<BuildsHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(list_projects))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(create_project)))
        .normalized_routes(utoipa_axum::routes!(get_project))
        .normalized_routes(utoipa_axum::routes!(duplicate_draft))
        .normalized_routes(utoipa_axum::routes!(update_project))
        .normalized_routes(utoipa_axum::routes!(rename_project))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(
            update_project_metadata
        )))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(archive_project)))
        .normalized_routes(utoipa_axum::routes!(queue_run))
        .normalized_routes(utoipa_axum::routes!(list_runs))
        .normalized_routes(utoipa_axum::routes!(get_run))
        .normalized_routes(utoipa_axum::routes!(get_logs))
        .normalized_routes(utoipa_axum::routes!(cancel_run))
        .normalized_routes(utoipa_axum::routes!(get_run_recovery))
        .normalized_routes(utoipa_axum::routes!(resolve_run_cleanup))
}

pub(crate) fn documented_pool_routes() -> utoipa_axum::router::OpenApiRouter<BuildsHttpState> {
    pool_definition_routes().merge(pool_test_routes())
}

fn pool_test_routes() -> utoipa_axum::router::OpenApiRouter<BuildsHttpState> {
    utoipa_axum::router::OpenApiRouter::new().normalized_routes(utoipa_axum::routes!(test_pool))
}

fn pool_definition_routes() -> utoipa_axum::router::OpenApiRouter<BuildsHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(list_pools))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(create_pool)))
        .normalized_routes(utoipa_axum::routes!(get_pool))
        .normalized_routes(utoipa_axum::routes!(pool_agent_setup))
        .normalized_routes(utoipa_axum::routes!(update_pool))
        .normalized_routes(utoipa_axum::routes!(rename_pool))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(
            update_pool_metadata
        )))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(archive_pool)))
        .normalized_routes(utoipa_axum::routes!(enroll_pool))
        .normalized_routes(utoipa_axum::routes!(pool_edge_status))
        .normalized_routes(utoipa_axum::routes!(revoke_pool_edge))
}

fn actor(
    value: Option<Extension<ActorPrincipal>>,
    headers: &HeaderMap,
) -> HttpResult<ActorPrincipal> {
    api_result(
        value
            .map(|Extension(value)| value)
            .ok_or(ApiError::Unauthenticated),
        headers,
    )
}

async fn authorize_global(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<()> {
    authorize_global_for(state, principal, ResourceType::Build, level, headers).await
}

async fn authorize_global_for(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    resource_type: ResourceType,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<()> {
    api_result(
        match (resource_type, level) {
            (ResourceType::Build, PermissionLevel::Read) => {
                state
                    .identity
                    .require_scope::<citadel_builds::permissions::ReadBuild>(principal)
                    .await
            }
            (ResourceType::Build, PermissionLevel::Write) => {
                state
                    .identity
                    .require_scope::<citadel_builds::permissions::WriteBuild>(principal)
                    .await
            }
            (ResourceType::Build, PermissionLevel::Execute) => {
                state
                    .identity
                    .require_scope::<citadel_builds::permissions::ExecuteBuild>(principal)
                    .await
            }
            (ResourceType::BuildAgentPool, PermissionLevel::Read) => {
                state
                    .identity
                    .require_scope::<citadel_builds::permissions::ReadBuildAgentPool>(principal)
                    .await
            }
            (ResourceType::BuildAgentPool, PermissionLevel::Write) => {
                state
                    .identity
                    .require_scope::<citadel_builds::permissions::WriteBuildAgentPool>(principal)
                    .await
            }
            (ResourceType::BuildAgentPool, PermissionLevel::Execute) => {
                state
                    .identity
                    .require_scope::<citadel_builds::permissions::ExecuteBuildAgentPool>(principal)
                    .await
            }
            _ => {
                state
                    .identity
                    .authorize(principal, resource_type, level, None)
                    .await
            }
        },
        headers,
    )?;
    Ok(())
}

async fn authorize(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    id: Uuid,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<()> {
    authorize_for(state, principal, ResourceType::Build, id, level, headers).await
}

async fn authorize_for(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    resource_type: ResourceType,
    id: Uuid,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<()> {
    api_result(
        match (resource_type, level) {
            (ResourceType::Build, PermissionLevel::Read) => {
                state
                    .identity
                    .require_resource::<citadel_builds::permissions::ReadBuild>(principal, id)
                    .await
            }
            (ResourceType::Build, PermissionLevel::Write) => {
                state
                    .identity
                    .require_resource::<citadel_builds::permissions::WriteBuild>(principal, id)
                    .await
            }
            (ResourceType::Build, PermissionLevel::Execute) => {
                state
                    .identity
                    .require_resource::<citadel_builds::permissions::ExecuteBuild>(principal, id)
                    .await
            }
            (ResourceType::BuildAgentPool, PermissionLevel::Read) => {
                state
                    .identity
                    .require_resource::<citadel_builds::permissions::ReadBuildAgentPool>(
                        principal, id,
                    )
                    .await
            }
            (ResourceType::BuildAgentPool, PermissionLevel::Write) => {
                state
                    .identity
                    .require_resource::<citadel_builds::permissions::WriteBuildAgentPool>(
                        principal, id,
                    )
                    .await
            }
            (ResourceType::BuildAgentPool, PermissionLevel::Execute) => {
                state
                    .identity
                    .require_resource::<citadel_builds::permissions::ExecuteBuildAgentPool>(
                        principal, id,
                    )
                    .await
            }
            _ => {
                state
                    .identity
                    .authorize_resource(principal, resource_type, id, level, None)
                    .await
            }
        },
        headers,
    )?;
    Ok(())
}

fn map_error(error: BuildError) -> ApiError {
    match error {
        BuildError::LicenseRequired(capability) => {
            ApiError::LicenseRequired(capability.as_license_key())
        }
        BuildError::Validation(message) => ApiError::Validation(message),
        BuildError::Forbidden => ApiError::Forbidden,
        BuildError::NotFound => ApiError::NotFound,
        BuildError::Conflict(message) => ApiError::Conflict(message),
        source @ BuildError::Storage(_) => ApiError::internal(source),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/buildAgentPools",
    operation_id = "listBuildAgentPools",
    tag = "BuildAgentPools",
    summary = "List Build Agent Pools",
    responses(
        (status = 200, description = "Success", body = Pools, content_type = "application/json"),
        crate::openapi::errors::AccessErrors
    ),
    params(("tags" = Option<Vec<String>>, Query, description = "Repeat to match all tag names, case-insensitively. An unknown name matches no resources.")),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list_pools(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    let tags = api_result(
        crate::api::request_validation::parse_tag_filters(query.as_deref()),
        &headers,
    )?;
    let build_agent_pools = api_result(
        state
            .builds
            .store()
            .list_pools(
                principal.actor_id,
                principal.is_administrator(),
                &tags,
                None,
            )
            .await
            .map_err(map_error),
        &headers,
    )?;
    let pools = api_result(
        authorized_pools(state.builds.store().as_ref(), &principal, build_agent_pools)
            .await
            .map_err(map_error),
        &headers,
    )?;
    let capabilities = pool_permissions(&state, &principal, None, &headers).await?;
    Ok(no_store(
        Json(Pools {
            pools,
            capabilities,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/buildAgentPools",
    operation_id = "createBuildAgentPool",
    tag = "BuildAgentPools",
    summary = "Create a Build Agent Pool",
    request_body = BuildAgentPoolInput,
    responses(
        (status = 200, description = "Success", body = AuthorizedPool, content_type = "application/json"),
        crate::openapi::errors::CreateErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create_pool(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<BuildAgentPoolInput>, JsonRejection>,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_global_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        PermissionLevel::Write,
        &headers,
    )
    .await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let mut input: citadel_builds::BuildAgentPoolConfiguration = input.into();
    api_result(input.validate().map_err(map_error), &headers)?;
    let pool = api_result(
        state
            .builds
            .store()
            .create_pool(principal.actor_id, &input)
            .await
            .map_err(map_error),
        &headers,
    )?;
    pool_response(&state, &principal, pool, &headers).await
}

#[utoipa::path(
    get,
    path = "/api/v1/buildAgentPools/{id}",
    operation_id = "getBuildAgentPool",
    tag = "BuildAgentPools",
    summary = "Get a Build Agent Pool",
    responses(
        (status = 200, description = "Success", body = AuthorizedPool, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_pool(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Read,
        &headers,
    )
    .await?;
    let pool = api_result(
        state.builds.store().get_pool(id).await.map_err(map_error),
        &headers,
    )?;
    pool_response(&state, &principal, pool, &headers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/buildAgentPools/{id}/test",
    operation_id = "testBuildAgentPool",
    tag = "BuildAgentPools",
    summary = "Test a Build Agent Pool",
    responses(
        (status = 200, description = "Success", body = AuthorizedPool, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn test_pool(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Write,
        &headers,
    )
    .await?;
    let pool = api_result(
        state
            .builds
            .test_pool(id, principal.actor_id)
            .await
            .map_err(map_error),
        &headers,
    )?;
    pool_response(&state, &principal, pool, &headers).await
}

#[utoipa::path(
    patch,
    path = "/api/v1/buildAgentPools/{id}",
    operation_id = "updateBuildAgentPool",
    tag = "BuildAgentPools",
    summary = "Update a Build Agent Pool",
    request_body(content(
        (UpdateBuildAgentPoolInput = "application/merge-patch+json"),
        (UpdateBuildAgentPoolInput = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = AuthorizedPool, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_pool(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    patch: Result<Json<serde_json::Value>, JsonRejection>,
) -> HttpResult {
    save_pool(
        &state,
        principal,
        id,
        patch.map(|Json(v)| v).map_err(invalid_json),
        None,
        false,
        &headers,
    )
    .await
}

#[utoipa::path(
    patch,
    path = "/api/v1/buildAgentPools/{id}/_metadata",
    operation_id = "updateBuildAgentPoolMetadata",
    tag = "BuildAgentPools",
    summary = "Update Build Agent Pool metadata",
    request_body(content(
        (BuildMetadataPatch = "application/merge-patch+json"),
        (BuildMetadataPatch = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = AuthorizedPool, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_pool_metadata(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    patch: Result<Json<serde_json::Value>, JsonRejection>,
) -> HttpResult {
    save_pool(
        &state,
        principal,
        id,
        patch.map(|Json(v)| v).map_err(invalid_json),
        None,
        true,
        &headers,
    )
    .await
}

#[utoipa::path(
    post,
    path = "/api/v1/buildAgentPools/rename",
    operation_id = "renameBuildAgentPool",
    tag = "BuildAgentPools",
    summary = "Rename a Build Agent Pool",
    request_body = RenamePool,
    responses(
        (status = 200, description = "Success", body = AuthorizedPool, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn rename_pool(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    ValidatedJson(input): ValidatedJson<RenamePool>,
) -> HttpResult {
    save_pool(
        &state,
        principal,
        input.id,
        Ok(serde_json::json!({})),
        Some(input.name),
        true,
        &headers,
    )
    .await
}

async fn save_pool(
    state: &BuildsHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    id: Uuid,
    patch: Result<serde_json::Value, ApiError>,
    name: Option<String>,
    metadata_only: bool,
    headers: &HeaderMap,
) -> HttpResult {
    let principal = actor(principal, headers)?;
    authorize_for(
        state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Write,
        headers,
    )
    .await?;
    let patch = api_result(patch, headers)?;
    let patch = api_result(
        if metadata_only {
            typed_patch::<BuildMetadataPatch>(patch)
        } else {
            typed_patch::<UpdateBuildAgentPoolInput>(patch)
        },
        headers,
    )?;
    let current = api_result(
        state.builds.store().get_pool(id).await.map_err(map_error),
        headers,
    )?;
    if current.archived_at.is_some() {
        return api_result(Err(ApiError::NotFound), headers);
    }
    let mut input = api_result(
        current.apply_patch(patch, metadata_only).map_err(map_error),
        headers,
    )?;
    if let Some(name) = name {
        input.name = name;
    }
    api_result(input.validate_update(&current).map_err(map_error), headers)?;
    let pool = api_result(
        state
            .builds
            .store()
            .update_pool(&current, &input, principal.actor_id)
            .await
            .map_err(map_error),
        headers,
    )?;
    pool_response(state, &principal, pool, headers).await
}

async fn pool_permissions(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    id: Option<Uuid>,
    headers: &HeaderMap,
) -> HttpResult<ResourceCapabilitiesView> {
    if principal.is_administrator() {
        return Ok(pool_capabilities(EffectivePermission::Administrator));
    }
    let permission = match id {
        Some(id) => {
            state
                .identity
                .permission_for_resource(principal, ResourceType::BuildAgentPool, id)
                .await
        }
        None => {
            state
                .identity
                .global_permission(principal, ResourceType::BuildAgentPool)
                .await
        }
    };
    Ok(pool_capabilities(granted(
        api_result(permission, headers)?.map_or(PermissionLevel::None, |grant| grant.level),
    )))
}

async fn pool_response(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    pool: citadel_builds::BuildAgentPool,
    headers: &HeaderMap,
) -> HttpResult {
    let capabilities = pool_permissions(state, principal, Some(pool.id), headers).await?;
    Ok(no_store(
        (
            Extension(CommittedOwner(pool.id)),
            Json(AuthorizedPool {
                pool: api_result(
                    BuildAgentPoolView::try_from(pool).map_err(ApiError::internal),
                    headers,
                )?,
                capabilities,
            }),
        )
            .into_response(),
    ))
}

#[utoipa::path(
    delete,
    path = "/api/v1/buildAgentPools/{id}",
    operation_id = "archiveBuildAgentPool",
    tag = "BuildAgentPools",
    summary = "Archive a Build Agent Pool",
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn archive_pool(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Write,
        &headers,
    )
    .await?;
    api_result(
        state
            .builds
            .store()
            .archive_pool(id, principal.actor_id)
            .await
            .map_err(map_error),
        &headers,
    )?;
    Ok((Extension(CommittedOwner(id)), StatusCode::NO_CONTENT).into_response())
}

#[utoipa::path(
    post,
    path = "/api/v1/buildAgentPools/{id}/edge/enrollments",
    operation_id = "createBuildAgentPoolEdgeEnrollment",
    tag = "BuildAgentPools",
    summary = "Create build pool Edge Agent enrollment",
    responses(
        (status = 200, description = "Success", body = crate::api::resources::platforms::operation_views::EdgeEnrollmentView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn enroll_pool(
    State(state): State<BuildsHttpState>,
    Extension(edge): Extension<crate::api::resources::platforms::edge::EdgeHttpContext>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Write,
        &headers,
    )
    .await?;
    let enrollment = api_result(
        edge.enrollment(
            citadel_platforms::edge_management::EdgeTarget::build_pool(id),
            principal.actor_id.value(),
        )
        .await,
        &headers,
    )?;
    Ok(no_store(
        (Extension(CommittedOwner(id)), Json(enrollment)).into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/buildAgentPools/{id}/edge/status",
    operation_id = "getBuildAgentPoolEdgeStatus",
    tag = "BuildAgentPools",
    summary = "Get build pool Edge Agent status",
    responses(
        (status = 200, description = "Success", body = crate::api::resources::platforms::operation_views::EdgeStatusView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn pool_edge_status(
    State(state): State<BuildsHttpState>,
    Extension(edge): Extension<crate::api::resources::platforms::edge::EdgeHttpContext>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Read,
        &headers,
    )
    .await?;
    let status = api_result(
        edge.store
            .status(&citadel_platforms::edge_management::EdgeTarget::build_pool(
                id,
            ))
            .await
            .map_err(crate::api::resources::platforms::edge::EdgeHttpContext::error),
        &headers,
    )?;
    Ok(no_store(
        Json(crate::api::resources::platforms::operation_views::EdgeStatusView::from(status))
            .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/buildAgentPools/{id}/edge/revoke",
    operation_id = "revokeBuildAgentPoolEdgeAgent",
    tag = "BuildAgentPools",
    summary = "Revoke build pool Edge Agent",
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn revoke_pool_edge(
    State(state): State<BuildsHttpState>,
    Extension(edge): Extension<crate::api::resources::platforms::edge::EdgeHttpContext>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Execute,
        &headers,
    )
    .await?;
    let target = citadel_platforms::edge_management::EdgeTarget::build_pool(id);
    api_result(
        citadel_platforms::edge_management::revoke(
            edge.store.as_ref(),
            edge.registry.as_ref(),
            &target,
        )
        .await
        .map_err(crate::api::resources::platforms::edge::EdgeHttpContext::error),
        &headers,
    )?;
    Ok(no_store(
        (Extension(CommittedOwner(id)), StatusCode::NO_CONTENT).into_response(),
    ))
}

async fn project_response(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    project: citadel_builds::BuildProject,
    headers: &HeaderMap,
) -> HttpResult {
    let owner = CommittedOwner(project.id);
    let mut projects = api_result(
        authorized_projects(state.builds.store().as_ref(), principal, vec![project])
            .await
            .map_err(map_error),
        headers,
    )?;
    Ok(no_store(
        (Extension(owner), Json(projects.remove(0))).into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/buildProjects",
    operation_id = "listBuildProjects",
    tag = "BuildProjects",
    summary = "List Build Projects",
    responses(
        (status = 200, description = "Success", body = Projects, content_type = "application/json"),
        crate::openapi::errors::AccessErrors
    ),
    params(("tags" = Option<Vec<String>>, Query, description = "Repeat to match all tag names, case-insensitively. An unknown name matches no resources.")),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list_projects(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    let tags = api_result(
        crate::api::request_validation::parse_tag_filters(query.as_deref()),
        &headers,
    )?;
    let projects = api_result(
        state
            .builds
            .store()
            .list(principal.actor_id, principal.is_administrator(), &tags)
            .await
            .map_err(map_error),
        &headers,
    )?;
    let projects = api_result(
        authorized_projects(state.builds.store().as_ref(), &principal, projects)
            .await
            .map_err(map_error),
        &headers,
    )?;
    let permission = api_result(
        state
            .identity
            .global_permission(&principal, ResourceType::Build)
            .await,
        &headers,
    )?;
    let capabilities = project_capabilities(if principal.is_administrator() {
        EffectivePermission::Administrator
    } else {
        granted(permission.map_or(PermissionLevel::None, |grant| grant.level))
    });
    Ok(no_store(
        Json(Projects {
            projects,
            capabilities,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/buildProjects",
    operation_id = "createBuildProject",
    tag = "BuildProjects",
    summary = "Create a Build Project",
    request_body = BuildProjectInput,
    responses(
        (status = 200, description = "Success", body = AuthorizedProject, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create_project(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<BuildProjectInput>, JsonRejection>,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_global(&state, &principal, PermissionLevel::Write, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let mut input: citadel_builds::BuildProjectConfiguration = input.into();
    if let Some(source_id) = input.duplicate_source_id {
        authorize(
            &state,
            &principal,
            source_id,
            PermissionLevel::Read,
            &headers,
        )
        .await?;
    }
    api_result(input.validate().map_err(map_error), &headers)?;
    authorize_build_dependencies(&state, &principal, &input, &headers).await?;
    validate_configuration_entitlements(&state, None, &input, true, &headers).await?;
    let project = api_result(
        state
            .builds
            .store()
            .create(principal.actor_id, &input)
            .await
            .map_err(map_error),
        &headers,
    )?;
    project_response(&state, &principal, project, &headers).await
}

async fn validate_configuration_entitlements(
    state: &BuildsHttpState,
    current: Option<&citadel_builds::BuildProject>,
    input: &BuildProjectConfiguration,
    updates_webhook: bool,
    headers: &HeaderMap,
) -> HttpResult<()> {
    if input.builder_kind == "BuildAgentPool"
        && current.is_none_or(|value| {
            value.builder_kind != input.builder_kind
                || value.build_agent_pool_id != input.build_agent_pool_id
        })
    {
        api_result(
            state
                .builds
                .ensure_entitled(citadel_licensing::LicenseCapability::ElasticBuildExecution)
                .await
                .map_err(map_error),
            headers,
        )?;
    }
    if updates_webhook && input.webhook.as_ref().is_some_and(|value| value.enabled) {
        api_result(
            state
                .builds
                .ensure_entitled(citadel_licensing::LicenseCapability::AutomatedOperations)
                .await
                .map_err(map_error),
            headers,
        )?;
    }
    Ok(())
}

async fn authorize_build_dependencies(
    state: &BuildsHttpState,
    principal: &ActorPrincipal,
    input: &BuildProjectConfiguration,
    headers: &HeaderMap,
) -> HttpResult<()> {
    authorize_for(
        state,
        principal,
        ResourceType::GitRepository,
        input.git_repository_id,
        PermissionLevel::Read,
        headers,
    )
    .await?;
    if let Some(registry_id) = input.registry_id {
        authorize_for(
            state,
            principal,
            ResourceType::Registry,
            registry_id,
            PermissionLevel::Read,
            headers,
        )
        .await?;
    }
    if let Some(platform_id) = input.platform_id {
        authorize_for(
            state,
            principal,
            ResourceType::Platform,
            platform_id,
            PermissionLevel::Read,
            headers,
        )
        .await?;
    }
    if let Some(pool_id) = input.build_agent_pool_id {
        authorize_for(
            state,
            principal,
            ResourceType::BuildAgentPool,
            pool_id,
            PermissionLevel::Read,
            headers,
        )
        .await?;
    }
    if input
        .build_secrets
        .as_ref()
        .is_some_and(|secrets| !secrets.is_empty())
    {
        authorize_global_for(
            state,
            principal,
            ResourceType::Binding,
            PermissionLevel::Read,
            headers,
        )
        .await?;
    }
    Ok(())
}

#[utoipa::path(
    get,
    path = "/api/v1/buildProjects/{id}",
    operation_id = "getBuildProject",
    tag = "BuildProjects",
    summary = "Get a Build Project",
    responses(
        (status = 200, description = "Success", body = AuthorizedProject, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_project(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize(&state, &principal, id, PermissionLevel::Read, &headers).await?;
    let project = api_result(
        state.builds.store().get(id).await.map_err(map_error),
        &headers,
    )?;
    project_response(&state, &principal, project, &headers).await
}

#[utoipa::path(
    delete,
    path = "/api/v1/buildProjects/{id}",
    operation_id = "archiveBuildProject",
    tag = "BuildProjects",
    summary = "Archive a Build Project",
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn archive_project(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize(&state, &principal, id, PermissionLevel::Write, &headers).await?;
    api_result(
        state
            .builds
            .store()
            .archive(id, principal.actor_id)
            .await
            .map_err(map_error),
        &headers,
    )?;
    Ok((Extension(CommittedOwner(id)), StatusCode::NO_CONTENT).into_response())
}

#[utoipa::path(
    patch,
    path = "/api/v1/buildProjects/{id}",
    operation_id = "updateBuildProject",
    tag = "BuildProjects",
    summary = "Update Build Project",
    request_body(content(
        (UpdateBuildProjectInput = "application/merge-patch+json"),
        (UpdateBuildProjectInput = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = AuthorizedProject, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_project(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    patch: Result<Json<serde_json::Value>, JsonRejection>,
) -> HttpResult {
    save_project(
        &state,
        principal,
        id,
        patch.map(|Json(v)| v).map_err(invalid_json),
        None,
        false,
        &headers,
    )
    .await
}

#[utoipa::path(
    patch,
    path = "/api/v1/buildProjects/{id}/_metadata",
    operation_id = "updateBuildMetadata",
    tag = "BuildProjects",
    summary = "Update Build Project",
    request_body(content(
        (BuildMetadataPatch = "application/merge-patch+json"),
        (BuildMetadataPatch = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = AuthorizedProject, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_project_metadata(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    patch: Result<Json<serde_json::Value>, JsonRejection>,
) -> HttpResult {
    save_project(
        &state,
        principal,
        id,
        patch.map(|Json(v)| v).map_err(invalid_json),
        None,
        true,
        &headers,
    )
    .await
}

#[utoipa::path(
    post,
    path = "/api/v1/buildProjects/rename",
    operation_id = "renameBuild",
    tag = "BuildProjects",
    summary = "Update Build Project",
    request_body = RenamePool,
    responses(
        (status = 200, description = "Success", body = AuthorizedProject, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn rename_project(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    ValidatedJson(input): ValidatedJson<RenamePool>,
) -> HttpResult {
    save_project(
        &state,
        principal,
        input.id,
        Ok(serde_json::json!({})),
        Some(input.name),
        false,
        &headers,
    )
    .await
}

async fn save_project(
    state: &BuildsHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    id: Uuid,
    patch: Result<serde_json::Value, ApiError>,
    name: Option<String>,
    metadata_only: bool,
    headers: &HeaderMap,
) -> HttpResult {
    let principal = actor(principal, headers)?;
    authorize(state, &principal, id, PermissionLevel::Write, headers).await?;
    let patch = api_result(patch, headers)?;
    let patch = api_result(
        if metadata_only {
            typed_patch::<BuildMetadataPatch>(patch)
        } else {
            typed_patch::<UpdateBuildProjectInput>(patch)
        },
        headers,
    )?;
    let updates_webhook = patch.get("webhook").is_some();
    let current = api_result(
        state.builds.store().get(id).await.map_err(map_error),
        headers,
    )?;
    let mut input = api_result(
        current.apply_patch(patch, metadata_only).map_err(map_error),
        headers,
    )?;
    if let Some(name) = name {
        input.name = name;
    }
    api_result(input.validate().map_err(map_error), headers)?;
    if !metadata_only {
        authorize_build_dependencies(state, &principal, &input, headers).await?;
        validate_configuration_entitlements(
            state,
            Some(&current),
            &input,
            updates_webhook,
            headers,
        )
        .await?;
    }
    let project = api_result(
        state
            .builds
            .store()
            .update(&current, &input, principal.actor_id, metadata_only)
            .await
            .map_err(map_error),
        headers,
    )?;
    project_response(state, &principal, project, headers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/buildProjects/{id}/runs",
    operation_id = "queueBuildRun",
    tag = "BuildProjects",
    summary = "Queue a Build Run",
    request_body = Option<QueueInput>,
    responses(
        (status = 200, description = "Success", body = BuildRunView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn queue_run(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    input: Result<Option<Json<QueueInput>>, JsonRejection>,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    api_result(
        state
            .identity
            .require_resource::<citadel_builds::permissions::QueueBuildRun>(&principal, id)
            .await,
        &headers,
    )?;
    let trigger = api_result(input.map_err(invalid_json), &headers)?
        .and_then(|Json(value)| value.trigger)
        .unwrap_or_default()
        .as_str();
    let project = api_result(
        state.builds.store().get(id).await.map_err(map_error),
        &headers,
    )?;
    api_result(
        state
            .builds
            .ensure_execution_entitlements(&project, trigger)
            .await
            .map_err(map_error),
        &headers,
    )?;
    let run = api_result(
        state
            .builds
            .store()
            .enqueue(principal.actor_id, id, trigger)
            .await
            .map_err(map_error),
        &headers,
    )?;
    Ok(no_store(
        (
            Extension(CommittedOwner(id)),
            Json(api_result(
                BuildRunView::try_from(run).map_err(ApiError::internal),
                &headers,
            )?),
        )
            .into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/buildRuns",
    operation_id = "listBuildRuns",
    tag = "BuildRuns",
    summary = "List Build Runs",
    responses(
        (status = 200, description = "Success", body = Runs, content_type = "application/json"),
        crate::openapi::errors::AccessErrors
    ),
    params(("projectId" = Option<uuid::Uuid>, Query), ("limit" = Option<i32>, Query, minimum = 1, maximum = 100, extensions(("x-citadel-default" = json!(50))))),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list_runs(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiQuery(filter): ApiQuery<RunFilter>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    if let Some(id) = filter.project_id {
        authorize(&state, &principal, id, PermissionLevel::Read, &headers).await?;
    }
    let runs = api_result(
        state
            .builds
            .store()
            .list_runs(
                principal.actor_id,
                principal.is_administrator(),
                filter.project_id,
                filter.limit.unwrap_or(50),
            )
            .await
            .map_err(map_error),
        &headers,
    )?;
    Ok(no_store(
        Json(Runs {
            runs: api_result(
                runs.into_iter()
                    .map(BuildRunView::try_from)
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
    path = "/api/v1/buildRuns/{id}",
    operation_id = "getBuildRun",
    tag = "BuildRuns",
    summary = "Get a Build Run",
    responses(
        (status = 200, description = "Success", body = BuildRunView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_run(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    let run = api_result(
        state.builds.store().get_run(id).await.map_err(map_error),
        &headers,
    )?;
    authorize(
        &state,
        &principal,
        run.build_project_id,
        PermissionLevel::Read,
        &headers,
    )
    .await?;
    Ok(no_store(
        Json(api_result(
            BuildRunView::try_from(run).map_err(ApiError::internal),
            &headers,
        )?)
        .into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/buildRuns/{id}/logs",
    operation_id = "getBuildRunLogs",
    tag = "BuildRuns",
    summary = "Get Build Run logs",
    responses(
        (status = 200, description = "Success", body = Logs, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_logs(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    let run = api_result(
        state.builds.store().get_run(id).await.map_err(map_error),
        &headers,
    )?;
    authorize(
        &state,
        &principal,
        run.build_project_id,
        PermissionLevel::Read,
        &headers,
    )
    .await?;
    let logs = api_result(
        state.builds.store().logs(id).await.map_err(map_error),
        &headers,
    )?;
    Ok(no_store(
        Json(Logs {
            run_id: id,
            logs: logs.into_iter().map(Into::into).collect(),
        })
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/buildRuns/{id}/cancel",
    operation_id = "cancelBuildRun",
    tag = "BuildRuns",
    summary = "Cancel a Build Run",
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn cancel_run(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    let run = api_result(
        state.builds.store().get_run(id).await.map_err(map_error),
        &headers,
    )?;
    api_result(
        state
            .identity
            .require_resource::<citadel_builds::permissions::CancelBuildRun>(
                &principal,
                run.build_project_id,
            )
            .await,
        &headers,
    )?;
    api_result(state.builds.cancel(id).await.map_err(map_error), &headers)?;
    Ok((
        Extension(CommittedOwner(run.build_project_id)),
        StatusCode::NO_CONTENT,
    )
        .into_response())
}

#[utoipa::path(
    get, path = "/api/v1/buildProjects/{id}/duplicate-draft", operation_id = "getBuildProjectDuplicateDraft",
    tag = "BuildProjects", summary = "Prepare a disabled configuration copy",
    responses((status = 200, description = "Editable configuration without activation or runtime state", body = BuildProjectDuplicateDraftView), crate::openapi::errors::ResourceErrors),
    params(("id" = uuid::Uuid, Path)), security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn duplicate_draft(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_global(&state, &principal, PermissionLevel::Write, &headers).await?;
    authorize(&state, &principal, id, PermissionLevel::Read, &headers).await?;
    let source = api_result(
        state.builds.store().get(id).await.map_err(map_error),
        &headers,
    )?;
    let draft = api_result(
        BuildProjectInput::try_from(source.duplicate_configuration())
            .map_err(|e| map_error(BuildError::Storage(e.to_string()))),
        &headers,
    )?;
    Ok(no_store(
        Json(BuildProjectDuplicateDraftView {
            source_name: source.name,
            draft,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/buildAgentPools/{id}/agent/setup",
    operation_id = "getBuildAgentPoolAgentSetup",
    tag = "BuildAgentPools",
    summary = "Get Direct Build Agent installation instructions",
    responses(
        (status = 200, description = "Success", body = crate::api::resources::platforms::views::AgentSetupView),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn pool_agent_setup(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    setup: Option<Extension<crate::api::routes::platforms::AgentSetupContext>>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = actor(principal, &headers)?;
    authorize_for(
        &state,
        &principal,
        ResourceType::BuildAgentPool,
        id,
        PermissionLevel::Write,
        &headers,
    )
    .await?;
    let pool = api_result(
        state.builds.store().get_pool(id).await.map_err(map_error),
        &headers,
    )?;
    if !matches!(
        citadel_builds::pool_target(&pool.provider_spec),
        Ok(citadel_builds::BuildPoolTarget::Inbound(_))
    ) {
        return api_result(
            Err(ApiError::Validation(
                "Direct Agent setup requires an inbound Build Pool.".into(),
            )),
            &headers,
        );
    }
    let Extension(setup) = api_result(
        setup.ok_or_else(|| ApiError::Storage("Agent setup is not configured.".into())),
        &headers,
    )?;
    Ok(no_store(
        Json(setup.direct_view(citadel_platforms::management::DirectTarget { id, pool: true }))
            .into_response(),
    ))
}

#[utoipa::path(
    get, path = "/api/v1/buildRuns/{id}/recovery", operation_id = "getBuildRunRecovery",
    tag = "BuildRuns", summary = "Inspect retained Build capacity (administrators only)",
    responses((status = 200, description = "Retained reservation, if any", body = BuildRunRecoveryView), crate::openapi::errors::ResourceErrors),
    params(("id" = uuid::Uuid, Path)), security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("administrator")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_run_recovery(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    api_result(
        crate::api::resource_access::require_human_administrator(principal),
        &headers,
    )?;
    let reservation = api_result(
        state
            .builds
            .retained_reservation(id)
            .await
            .map_err(map_error),
        &headers,
    )?;
    Ok(no_store(
        Json(BuildRunRecoveryView {
            reservation: reservation.map(|r| BuildRetainedReservationView {
                attempt_id: r.attempt_id,
                daemon_id: r.daemon_id,
                authority_id: r.authority_id,
            }),
        })
        .into_response(),
    ))
}

#[utoipa::path(
    post, path = "/api/v1/buildRuns/{id}/recovery", operation_id = "resolveBuildRunCleanup",
    tag = "BuildRuns", summary = "Resolve retained Build capacity after manual cleanup and Agent restart",
    request_body = ResolveBuildCleanupInput,
    responses((status = 204, description = "Capacity released and operator acknowledgment audited; run outcome unchanged"), crate::openapi::errors::ResourceMutationErrors),
    params(("id" = uuid::Uuid, Path)), security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("administrator")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn resolve_run_cleanup(
    State(state): State<BuildsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    input: Result<Json<ResolveBuildCleanupInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(
        crate::api::resource_access::require_human_administrator(principal),
        &headers,
    )?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    api_result(
        state
            .builds
            .resolve_cleanup(
                id,
                input.attempt_id,
                principal.actor_id,
                &input.reason,
                input.acknowledged,
            )
            .await
            .map_err(map_error),
        &headers,
    )?;
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}
