use crate::{
    api::{
        error::{ApiError, HttpResult, api_result, no_store},
        resource_access::{
            authorize_global, authorize_resource, capabilities, publish_resource_change,
            require_actor,
        },
        resources::bindings::{
            requests::{
                AccessTest, BindingInput, BindingSourceInput, DeleteBinding, ExternalSecretInput,
                ExternalSecretPatch, InternalSecretInput, ReplaceInternalSecretInput,
                SecretScopeQuery,
            },
            spec::ResourceBindingScope,
            views::{GlobalBindingsResponse, ResourceBindingsView, SecretDefinitionsResponse},
        },
    },
    openapi::router::OpenApiRouterExt,
    realtime::RealtimeHub,
};

use axum::{
    Json, Router,
    extract::{
        Extension, Path, Query, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};

use citadel_bindings::{BindingChange, BindingEntry, BindingSource};

use citadel_identity::{ActorPrincipal, IdentityService};

use citadel_primitives::{PermissionLevel, ResourceType, SpecificPermission};

use std::sync::Arc;

use uuid::Uuid;

#[derive(Clone)]
pub struct BindingsHttpState {
    pub identity: Arc<IdentityService>,
    pub secrets: Arc<citadel_bindings::SecretService>,
    pub realtime: Option<RealtimeHub>,
}

fn invalid_json(_: JsonRejection) -> ApiError {
    ApiError::Validation(
        "Invalid binding or secret input. Check the source and required fields.".into(),
    )
}

pub(crate) fn metadata_error(error: citadel_bindings::BindingError) -> ApiError {
    match error {
        citadel_bindings::BindingError::Validation(message) => {
            crate::api::request_validation::validation_error(message)
        }
        citadel_bindings::BindingError::NotFound => ApiError::NotFound,
        citadel_bindings::BindingError::Conflict(message) => ApiError::Conflict(message),
        citadel_bindings::BindingError::Credential => ApiError::Credential,
        source @ citadel_bindings::BindingError::Storage(_) => ApiError::internal(source),
    }
}

pub fn router(state: BindingsHttpState) -> Router {
    documented_routes().split_for_parts().0.with_state(state)
}

pub(crate) fn documented_routes() -> utoipa_axum::router::OpenApiRouter<BindingsHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(get_global_bindings))
        .normalized_routes(utoipa_axum::routes!(create_global_binding))
        .normalized_routes(utoipa_axum::routes!(update_global_binding))
        .normalized_routes(utoipa_axum::routes!(delete_global_binding))
        .normalized_routes(utoipa_axum::routes!(get_resource_bindings))
        .normalized_routes(utoipa_axum::routes!(create_resource_binding))
        .normalized_routes(utoipa_axum::routes!(update_resource_binding))
        .normalized_routes(utoipa_axum::routes!(delete_resource_binding))
        .normalized_routes(utoipa_axum::routes!(list_secrets))
        .normalized_routes(utoipa_axum::routes!(create_internal_secret))
        .normalized_routes(utoipa_axum::routes!(replace_internal_secret))
        .normalized_routes(utoipa_axum::routes!(create_external_secret))
        .normalized_routes(utoipa_axum::routes!(update_external_secret))
        .normalized_routes(utoipa_axum::routes!(delete_secret))
        .normalized_routes(utoipa_axum::routes!(test_secret_provider))
        .normalized_routes(utoipa_axum::routes!(test_external_secret))
}

#[utoipa::path(
    post,
    path = "/api/v1/credentials/vault-kv2/test",
    operation_id = "testVaultKvV2SecretProviderConnection",
    tag = "ResourceBindings",
    summary = "Test a Vault-compatible KV v2 Secret provider connection",
    request_body = crate::api::resources::bindings::requests::TestSecretProviderInput,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::schema_models::bindings::SecretTestResultSchema, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn test_secret_provider(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<
        Json<crate::api::resources::bindings::requests::TestSecretProviderInput>,
        JsonRejection,
    >,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let id = input.credential_id;
    let supplied = input.token.as_deref().is_some_and(|s| !s.is_empty());
    let authorize = || async {
        if let Some(id) = id {
            let (level, specific) = if supplied {
                (
                    PermissionLevel::Write,
                    SpecificPermission::ManageCredentials,
                )
            } else {
                (PermissionLevel::Read, SpecificPermission::Use)
            };
            authorize_resource(
                &state.identity,
                &principal,
                ResourceType::Credential,
                id,
                level,
                Some(specific),
                &headers,
            )
            .await
        } else {
            api_result(
                state
                    .identity
                    .authorize(
                        &principal,
                        ResourceType::Credential,
                        PermissionLevel::Write,
                        Some(SpecificPermission::ManageCredentials),
                    )
                    .await,
                &headers,
            )
            .map(|_| ())
        }
    };
    authorize().await?;
    let result = api_result(
        state
            .secrets
            .test_secret_provider(input.into())
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    authorize().await?;
    Ok(no_store(Json(result).into_response()))
}

#[utoipa::path(
    post,
    path = "/api/v1/resourceBindings/secrets/external/test",
    operation_id = "testExternalSecret",
    tag = "ResourceBindings",
    summary = "Test an external Secret reference",
    request_body = crate::api::resources::bindings::requests::AccessTest,
    params(("scope" = Option<crate::api::resources::bindings::spec::ResourceBindingScope>, Query), ("resourceId" = Option<uuid::Uuid>, Query)),
    responses(
        (status = 200, description = "Success", body = crate::api::resources::schema_models::bindings::SecretTestResultSchema, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn test_external_secret(
    Query(query): Query<SecretScopeQuery>,
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<AccessTest>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    if query.target_resource_type.is_some() || query.target_resource_id.is_some() {
        return api_result(
            Err(ApiError::Validation("Choose a binding scope.".into())),
            &headers,
        );
    }
    let authorize = || {
        secret_scope_authorization(
            &state,
            Some(Extension(principal.clone())),
            &query,
            PermissionLevel::Write,
            &headers,
        )
    };
    authorize().await?;
    let saved = async |id: Uuid| -> HttpResult<citadel_bindings::SecretDefinition> {
        let items = state
            .secrets
            .store()
            .list_secret_definitions(secret_creation_scope(&query, principal.actor_id))
            .await;
        api_result(
            items
                .and_then(|rows| {
                    rows.into_iter()
                        .find(|r| r.id == id && r.credential_id.is_some())
                        .ok_or(citadel_bindings::BindingError::NotFound)
                })
                .map_err(metadata_error),
            &headers,
        )
    };
    let (reference, evidence) = match input {
        AccessTest::Candidate(input) => (input.into(), None),
        AccessTest::Saved(input) => {
            let item = saved(input.secret_id).await?;
            (
                citadel_bindings::VaultReference {
                    credential_id: item.credential_id.unwrap_or_default(),
                    external_path: item.external_path.unwrap_or_default(),
                    external_key: item.external_key.unwrap_or_default(),
                    external_version: item.external_version,
                },
                Some((item.id, item.updated_at)),
            )
        }
    };
    let id = reference.credential_id;
    use_source(&state, &principal, id, &headers).await?;
    let result = api_result(
        state
            .secrets
            .test_external_secret(reference)
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    authorize().await?;
    use_source(&state, &principal, id, &headers).await?;
    if let Some((id, revision)) = evidence
        && saved(id).await?.updated_at != revision
    {
        return api_result(
            Err(ApiError::Conflict("Secret reference changed.".into())),
            &headers,
        );
    }
    Ok(no_store(Json(result).into_response()))
}

#[utoipa::path(
    get,
    path = "/api/v1/resourceBindings/global",
    operation_id = "getGlobalResourceBindings",
    tag = "ResourceBindings",
    summary = "Get global resource bindings",
    responses(
        (status = 200, description = "Success", body = GlobalBindingsResponse, content_type = "application/json"),
        crate::openapi::errors::AccessErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_global_bindings(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
) -> HttpResult {
    let principal =
        global_authorization(&state, principal, PermissionLevel::Read, &headers).await?;
    let bindings = load_bindings(&state, ResourceBindingScope::Global, None, &headers).await?;
    let usage = api_result(
        state
            .secrets
            .store()
            .global_usage(principal.actor_id, None)
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    let caps = capabilities(
        &state.identity,
        &principal,
        ResourceType::Binding,
        None,
        &headers,
    )
    .await?;
    Ok(no_store(
        Json(GlobalBindingsResponse {
            usage: usage.into_iter().map(Into::into).collect(),
            bindings,
            capabilities: caps,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/resourceBindings/global",
    operation_id = "createGlobalResourceBinding",
    tag = "ResourceBindings",
    summary = "Create a global resource binding",
    request_body = BindingInput,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::ResourceBindingsView, content_type = "application/json"),
        crate::openapi::errors::CreateErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create_global_binding(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    headers: HeaderMap,
    input: Result<Json<BindingInput>, JsonRejection>,
) -> HttpResult {
    let input = binding_input(input, script, &headers)?;
    let principal =
        global_authorization(&state, principal, PermissionLevel::Write, &headers).await?;
    let change = prepare(
        &state,
        &principal,
        citadel_bindings::ResourceBindingScope::Global,
        None,
        input,
        false,
        &headers,
    )
    .await?;
    commit_binding(&state, change, &headers).await
}

#[utoipa::path(
    patch,
    path = "/api/v1/resourceBindings/global",
    operation_id = "updateGlobalResourceBinding",
    tag = "ResourceBindings",
    summary = "Update a global resource binding",
    request_body = BindingInput,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::ResourceBindingsView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_global_binding(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    headers: HeaderMap,
    input: Result<Json<BindingInput>, JsonRejection>,
) -> HttpResult {
    let input = binding_input(input, script, &headers)?;
    let principal =
        global_authorization(&state, principal, PermissionLevel::Write, &headers).await?;
    let change = prepare(
        &state,
        &principal,
        citadel_bindings::ResourceBindingScope::Global,
        None,
        input,
        true,
        &headers,
    )
    .await?;
    commit_binding(&state, change, &headers).await
}

#[utoipa::path(
    delete,
    path = "/api/v1/resourceBindings/global/{id}",
    operation_id = "deleteGlobalResourceBinding",
    tag = "ResourceBindings",
    summary = "Delete a global resource binding",
    request_body = DeleteBinding,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::ResourceBindingsView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn delete_global_binding(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<DeleteBinding>, JsonRejection>,
) -> HttpResult {
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let Path(id) = path_value(path, &headers)?;
    let principal =
        global_authorization(&state, principal, PermissionLevel::Write, &headers).await?;
    let change = BindingChange {
        actor: principal.actor_id,
        scope: citadel_bindings::ResourceBindingScope::Global,
        resource_id: None,
        id: Some(id),
        entry: None,
        expected: Some(input.expected),
        inherited: input.inherited,
        incoming: None,
    };
    commit_binding(&state, change, &headers).await
}

#[utoipa::path(
    get,
    path = "/api/v1/resourceBindings/{scope}/{resourceId}",
    operation_id = "getResourceBindings",
    tag = "ResourceBindings",
    summary = "Get resource bindings",
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::ResourceBindingsView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("scope" = String, Path), ("resourceId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_resource_bindings(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(ResourceBindingScope, Uuid)>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, scope, id) =
        scoped_authorization(&state, principal, path, PermissionLevel::Read, &headers).await?;
    let _ = principal;
    let bindings = load_bindings(&state, scope, Some(id), &headers).await?;
    Ok(no_store(Json(bindings).into_response()))
}

#[utoipa::path(
    post,
    path = "/api/v1/resourceBindings/{scope}/{resourceId}",
    operation_id = "createResourceBinding",
    tag = "ResourceBindings",
    summary = "Create a resource binding",
    request_body = BindingInput,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::ResourceBindingsView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("scope" = String, Path), ("resourceId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create_resource_binding(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    path: Result<Path<(ResourceBindingScope, Uuid)>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<BindingInput>, JsonRejection>,
) -> HttpResult {
    let input = binding_input(input, script, &headers)?;
    let (principal, scope, id) =
        scoped_authorization(&state, principal, path, PermissionLevel::Write, &headers).await?;
    let change = prepare(
        &state,
        &principal,
        scope.into(),
        Some(id),
        input,
        false,
        &headers,
    )
    .await?;
    commit_binding(&state, change, &headers).await
}

#[utoipa::path(
    patch,
    path = "/api/v1/resourceBindings/{scope}/{resourceId}",
    operation_id = "updateResourceBinding",
    tag = "ResourceBindings",
    summary = "Update a resource binding",
    request_body = BindingInput,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::ResourceBindingsView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("scope" = String, Path), ("resourceId" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_resource_binding(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    path: Result<Path<(ResourceBindingScope, Uuid)>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<BindingInput>, JsonRejection>,
) -> HttpResult {
    let input = binding_input(input, script, &headers)?;
    let (principal, scope, id) =
        scoped_authorization(&state, principal, path, PermissionLevel::Write, &headers).await?;
    let change = prepare(
        &state,
        &principal,
        scope.into(),
        Some(id),
        input,
        true,
        &headers,
    )
    .await?;
    commit_binding(&state, change, &headers).await
}

#[utoipa::path(
    delete,
    path = "/api/v1/resourceBindings/{scope}/{resourceId}/{id}",
    operation_id = "deleteResourceBinding",
    tag = "ResourceBindings",
    summary = "Delete a resource binding",
    request_body = DeleteBinding,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::ResourceBindingsView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("scope" = String, Path), ("resourceId" = uuid::Uuid, Path), ("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn delete_resource_binding(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(ResourceBindingScope, Uuid, Uuid)>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<DeleteBinding>, JsonRejection>,
) -> HttpResult {
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let Path((scope, resource_id, id)) = api_result(
        path.map_err(|error| crate::api::error::ApiError::Validation(error.to_string())),
        &headers,
    )?;
    let principal = api_result(require_actor(principal), &headers)?;
    authorize_scope(
        &state,
        &principal,
        scope,
        resource_id,
        PermissionLevel::Write,
        &headers,
    )
    .await?;
    let change = BindingChange {
        actor: principal.actor_id,
        scope: scope.into(),
        resource_id: Some(resource_id),
        id: Some(id),
        entry: None,
        expected: Some(input.expected),
        inherited: input.inherited,
        incoming: None,
    };
    commit_binding(&state, change, &headers).await
}

#[utoipa::path(
    get,
    path = "/api/v1/resourceBindings/secrets",
    operation_id = "listSecretDefinitions",
    tag = "ResourceBindings",
    summary = "List Secret definitions",
    responses(
        (status = 200, description = "Success", body = SecretDefinitionsResponse, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("includeUnassigned" = Option<bool>, Query), ("scope" = Option<crate::api::resources::bindings::spec::ResourceBindingScope>, Query), ("resourceId" = Option<uuid::Uuid>, Query), ("targetResourceType" = Option<crate::api::resources::vocabulary::ResourceTypeSchema>, Query), ("targetResourceId" = Option<uuid::Uuid>, Query)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list_secrets(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    query: Query<SecretScopeQuery>,
    headers: HeaderMap,
) -> HttpResult {
    let Query(query) = query;
    let principal =
        secret_scope_authorization(&state, principal, &query, PermissionLevel::Read, &headers)
            .await?;
    let mut secrets = api_result(
        state
            .secrets
            .store()
            .list_secret_definitions(secret_creation_scope(&query, principal.actor_id))
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    if query.include_unassigned
        && principal.is_administrator()
        && matches!(
            secret_creation_scope(&query, principal.actor_id),
            citadel_bindings::SecretUseScope::Global
        )
    {
        secrets.extend(api_result(
            state
                .secrets
                .store()
                .unassigned_secrets(principal.actor_id)
                .await
                .map_err(metadata_error),
            &headers,
        )?);
    }
    let caps = capabilities(
        &state.identity,
        &principal,
        ResourceType::Binding,
        None,
        &headers,
    )
    .await?;
    let ids = secrets
        .iter()
        .filter_map(|s| s.credential_id)
        .collect::<Vec<_>>();
    let grants = api_result(
        state
            .identity
            .permissions_for_resources(&principal, ResourceType::Credential, &ids)
            .await,
        &headers,
    )?;
    for item in &mut secrets {
        if let Some(id) = item.credential_id
            && !principal.is_administrator()
            && !(caps.can_write
                && grants.get(&id).copied().flatten().is_some_and(|g| {
                    g.level.grants(PermissionLevel::Read) && g.has_specific(SpecificPermission::Use)
                }))
        {
            item.credential_name = None;
            item.credential_id = None;
            item.external_path = None;
            item.external_key = None;
            item.external_version = None;
        }
    }
    Ok(no_store(
        Json(SecretDefinitionsResponse {
            secrets: secrets.into_iter().map(Into::into).collect(),
            capabilities: caps,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/resourceBindings/secrets",
    operation_id = "createInternalSecret",
    tag = "ResourceBindings",
    summary = "Create an internal encrypted Secret",
    request_body = InternalSecretInput,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::SecretDefinitionView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("scope" = Option<String>, Query), ("resourceId" = Option<uuid::Uuid>, Query)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create_internal_secret(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    query: Query<SecretScopeQuery>,
    headers: HeaderMap,
    input: Result<Json<InternalSecretInput>, JsonRejection>,
) -> HttpResult {
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let Query(query) = query;
    let principal =
        secret_scope_authorization(&state, principal, &query, PermissionLevel::Write, &headers)
            .await?;
    let secret = api_result(
        state
            .secrets
            .create_internal_secret(
                &input.name,
                &input.value,
                secret_creation_scope(&query, principal.actor_id),
            )
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    match secret_creation_scope(&query, principal.actor_id) {
        citadel_bindings::SecretUseScope::Global => publish_secret_change(&state, false),
        citadel_bindings::SecretUseScope::Resource { resource_id, .. } => {
            if let Some(hub) = &state.realtime {
                hub.publish_resource_change("Binding", resource_id, "secretDefinitionChanged");
            }
        }
        citadel_bindings::SecretUseScope::Creator(_) => {}
    }
    Ok(no_store(
        Json(crate::api::resources::bindings::views::SecretDefinitionView::from(secret))
            .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/resourceBindings/secrets/external",
    operation_id = "createExternalSecret",
    tag = "ResourceBindings",
    summary = "Create an external Secret definition",
    request_body = ExternalSecretInput,
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::SecretDefinitionView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create_external_secret(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    input: Result<Json<ExternalSecretInput>, JsonRejection>,
) -> HttpResult {
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let input: citadel_bindings::ExternalSecretInput = input.into();
    let principal =
        global_authorization(&state, principal, PermissionLevel::Write, &headers).await?;
    use_source(&state, &principal, input.credential_id, &headers).await?;
    let secret = api_result(
        state
            .secrets
            .store()
            .create_external_secret(principal.actor_id, &input)
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    publish_secret_change(&state, true);
    Ok(no_store(
        Json(crate::api::resources::bindings::views::SecretDefinitionView::from(secret))
            .into_response(),
    ))
}

#[utoipa::path(
    patch,
    path = "/api/v1/resourceBindings/secrets/external/{id}",
    operation_id = "updateExternalSecret",
    tag = "ResourceBindings",
    summary = "Update an external Secret definition",
    request_body(content(
        (ExternalSecretPatch = "application/merge-patch+json"),
        (ExternalSecretPatch = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = crate::api::resources::bindings::views::SecretDefinitionView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_external_secret(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<ExternalSecretPatch>, JsonRejection>,
) -> HttpResult {
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let input: citadel_bindings::ExternalSecretPatch = input.into();
    let Path(id) = path_value(path, &headers)?;
    let principal =
        binding_resource_authorization(&state, principal, id, PermissionLevel::Write, &headers)
            .await?;
    if let Some(credential) = input.credential_id {
        use_source(&state, &principal, credential, &headers).await?;
    }
    let secret = api_result(
        state
            .secrets
            .store()
            .update_external_secret(principal.actor_id, id, &input)
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    publish_secret_change(&state, secret.credential_usage_changed);
    Ok(no_store(
        Json(crate::api::resources::bindings::views::SecretDefinitionView::from(secret.value))
            .into_response(),
    ))
}

#[utoipa::path(
    patch,
    path = "/api/v1/resourceBindings/secrets/internal/{id}",
    operation_id = "replaceInternalSecret",
    tag = "ResourceBindings",
    summary = "Replace an encrypted secret for every consumer",
    request_body = ReplaceInternalSecretInput,
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn replace_internal_secret(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<ReplaceInternalSecretInput>, JsonRejection>,
) -> HttpResult {
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let Path(id) = path_value(path, &headers)?;
    let principal =
        global_authorization(&state, principal, PermissionLevel::Write, &headers).await?;
    api_result(
        state
            .secrets
            .replace_internal_secret(
                principal.actor_id,
                id,
                &input.expected,
                input.confirm_impact,
                &input.value,
            )
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    publish_secret_change(&state, false);
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}

#[utoipa::path(
    delete,
    path = "/api/v1/resourceBindings/secrets/{id}",
    operation_id = "deleteSecretDefinition",
    tag = "ResourceBindings",
    summary = "Delete an unused Secret definition",
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn delete_secret(
    State(state): State<BindingsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let Path(id) = path_value(path, &headers)?;
    let principal =
        global_authorization(&state, principal, PermissionLevel::Write, &headers).await?;
    let result = api_result(
        state
            .secrets
            .store()
            .delete_secret_definition(principal.actor_id, id)
            .await
            .map_err(metadata_error),
        &headers,
    )?;
    publish_secret_change(&state, result.credential_usage_changed);
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}

fn publish_secret_change(state: &BindingsHttpState, credential_usage_changed: bool) {
    if credential_usage_changed {
        publish_resource_change(&state.realtime, "Credential", "credentialUsageChanged");
    }
    publish_resource_change(&state.realtime, "Binding", "secretDefinitionChanged");
}

async fn global_authorization(
    state: &BindingsHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<ActorPrincipal> {
    let principal = api_result(require_actor(principal), headers)?;
    authorize_global(
        &state.identity,
        &principal,
        ResourceType::Binding,
        level,
        headers,
    )
    .await?;
    Ok(principal)
}

async fn binding_resource_authorization(
    state: &BindingsHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    id: Uuid,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<ActorPrincipal> {
    let principal = api_result(require_actor(principal), headers)?;
    authorize_resource(
        &state.identity,
        &principal,
        ResourceType::Binding,
        id,
        level,
        None,
        headers,
    )
    .await?;
    Ok(principal)
}

async fn scoped_authorization(
    state: &BindingsHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(ResourceBindingScope, Uuid)>, PathRejection>,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<(ActorPrincipal, ResourceBindingScope, Uuid)> {
    let principal = api_result(require_actor(principal), headers)?;
    let Path((scope, id)) = api_result(
        path.map_err(|error| crate::api::error::ApiError::Validation(error.to_string())),
        headers,
    )?;
    authorize_scope(state, &principal, scope, id, level, headers).await?;
    Ok((principal, scope, id))
}

async fn secret_scope_authorization(
    state: &BindingsHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    query: &SecretScopeQuery,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<ActorPrincipal> {
    let principal = api_result(require_actor(principal), headers)?;
    if let Some(target_type) = query.target_resource_type {
        if query.scope.is_some() || query.resource_id.is_some() {
            return Err(crate::api::error::HttpError::from_parts(
                crate::api::error::ApiError::Validation(
                    "scope/resourceId cannot be combined with targetResourceType.".to_owned(),
                ),
                headers,
            ));
        }
        if !matches!(
            target_type,
            ResourceType::Build | ResourceType::BackupRepository
        ) {
            return Err(crate::api::error::HttpError::from_parts(
                crate::api::error::ApiError::Validation(format!(
                    "Secret definitions cannot be requested for resource type '{target_type:?}'."
                )),
                headers,
            ));
        }
        if let Some(resource_id) = query.target_resource_id {
            authorize_resource(
                &state.identity,
                &principal,
                target_type,
                resource_id,
                PermissionLevel::Write,
                None,
                headers,
            )
            .await?;
        } else {
            authorize_global(
                &state.identity,
                &principal,
                target_type,
                PermissionLevel::Write,
                headers,
            )
            .await?;
        }
        return Ok(principal);
    }
    if query.target_resource_id.is_some() {
        return Err(crate::api::error::HttpError::from_parts(
            crate::api::error::ApiError::Validation(
                "targetResourceType must be provided when targetResourceId is provided.".to_owned(),
            ),
            headers,
        ));
    }
    match (query.scope, query.resource_id) {
        (None, None) => {
            authorize_global(
                &state.identity,
                &principal,
                ResourceType::Binding,
                level,
                headers,
            )
            .await?
        }
        (Some(scope), Some(id)) => {
            authorize_scope(state, &principal, scope, id, level, headers).await?
        }
        _ => {
            return Err(crate::api::error::HttpError::from_parts(
                crate::api::error::ApiError::Validation(
                    "scope and resourceId must be provided together.".to_owned(),
                ),
                headers,
            ));
        }
    }
    Ok(principal)
}

async fn authorize_scope(
    state: &BindingsHttpState,
    principal: &ActorPrincipal,
    scope: ResourceBindingScope,
    resource_id: Uuid,
    level: PermissionLevel,
    headers: &HeaderMap,
) -> HttpResult<()> {
    let resource_type = match scope {
        ResourceBindingScope::Stack => ResourceType::Stack,
        ResourceBindingScope::Deployment => ResourceType::Deployment,
        ResourceBindingScope::SwarmService => ResourceType::SwarmService,
        ResourceBindingScope::Global => {
            return Err(crate::api::error::HttpError::from_parts(
                crate::api::error::ApiError::Validation(
                    "Global resource bindings do not target a resource.".to_owned(),
                ),
                headers,
            ));
        }
    };
    authorize_resource(
        &state.identity,
        principal,
        resource_type,
        resource_id,
        level,
        Some(SpecificPermission::ResourceBindings),
        headers,
    )
    .await
}

async fn use_source(
    state: &BindingsHttpState,
    principal: &ActorPrincipal,
    id: Uuid,
    headers: &HeaderMap,
) -> HttpResult<()> {
    authorize_global(
        &state.identity,
        principal,
        ResourceType::Binding,
        PermissionLevel::Write,
        headers,
    )
    .await?;
    authorize_resource(
        &state.identity,
        principal,
        ResourceType::Credential,
        id,
        PermissionLevel::Read,
        Some(SpecificPermission::Use),
        headers,
    )
    .await
}

fn binding_input(
    input: Result<Json<BindingInput>, JsonRejection>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    headers: &HeaderMap,
) -> HttpResult<BindingInput> {
    let Json(input) = api_result(input.map_err(invalid_json), headers)?;
    if script.is_some()
        && matches!(
            input.source,
            BindingSourceInput::Encrypted { .. } | BindingSourceInput::VaultKvV2 { .. }
        )
    {
        return api_result(Err(ApiError::Forbidden), headers);
    }
    Ok(input)
}

async fn prepare(
    state: &BindingsHttpState,
    principal: &ActorPrincipal,
    scope: citadel_bindings::ResourceBindingScope,
    resource_id: Option<Uuid>,
    input: BindingInput,
    edit: bool,
    headers: &HeaderMap,
) -> HttpResult<BindingChange> {
    if input.id.is_some() != edit || input.expected.is_some() != edit {
        return api_result(
            Err(ApiError::Validation(
                "Editing requires a binding ID and current revision.".into(),
            )),
            headers,
        );
    }
    let name = input.name.trim().to_owned();
    let source = match input.source {
        BindingSourceInput::Variable { value } => BindingSource::Variable(value),
        BindingSourceInput::Existing { secret_id } => BindingSource::Existing(secret_id),
        BindingSourceInput::Encrypted { value } => api_result(
            state
                .secrets
                .encrypted_source(&value)
                .map_err(metadata_error),
            headers,
        )?,
        BindingSourceInput::VaultKvV2 {
            credential_id,
            external_path,
            external_key,
            external_version,
        } => {
            use_source(state, principal, credential_id, headers).await?;
            BindingSource::VaultKvV2(citadel_bindings::ExternalSecretInput {
                name: name.clone(),
                credential_id,
                external_path,
                external_key,
                external_version,
            })
        }
    };
    Ok(BindingChange {
        actor: principal.actor_id,
        scope,
        resource_id,
        id: input.id,
        expected: input.expected,
        inherited: input.inherited,
        incoming: input.incoming,
        entry: Some(BindingEntry { name, source }),
    })
}

async fn commit_binding(
    state: &BindingsHttpState,
    change: BindingChange,
    headers: &HeaderMap,
) -> HttpResult {
    let target = change.resource_id;
    let result = api_result(
        state
            .secrets
            .store()
            .change_binding(change)
            .await
            .map_err(metadata_error),
        headers,
    )?;
    if result.credential_usage_changed {
        publish_resource_change(&state.realtime, "Credential", "credentialUsageChanged");
    }
    if let Some(id) = target {
        if let Some(hub) = &state.realtime {
            hub.publish_resource_change("Binding", id, "resourceBindingChanged");
        }
    } else {
        publish_resource_change(&state.realtime, "Binding", "resourceBindingChanged");
    }
    Ok(no_store(
        Json(ResourceBindingsView::from(result.value)).into_response(),
    ))
}

async fn load_bindings(
    state: &BindingsHttpState,
    scope: ResourceBindingScope,
    resource_id: Option<Uuid>,
    headers: &HeaderMap,
) -> HttpResult<ResourceBindingsView> {
    api_result(
        state
            .secrets
            .store()
            .get_bindings(scope.into(), resource_id)
            .await
            .map(ResourceBindingsView::from)
            .map_err(metadata_error),
        headers,
    )
}

fn path_value<T>(path: Result<Path<T>, PathRejection>, headers: &HeaderMap) -> HttpResult<Path<T>> {
    api_result(
        path.map_err(|error| crate::api::error::ApiError::Validation(error.to_string())),
        headers,
    )
}

fn secret_creation_scope(
    query: &SecretScopeQuery,
    actor: citadel_primitives::ActorId,
) -> citadel_bindings::SecretUseScope {
    use citadel_bindings::SecretUseScope;
    if let Some(resource_type) = query.target_resource_type {
        return query
            .target_resource_id
            .map_or(SecretUseScope::Creator(actor), |resource_id| {
                SecretUseScope::Resource {
                    resource_type,
                    resource_id,
                }
            });
    }
    match (query.scope, query.resource_id) {
        (Some(ResourceBindingScope::Stack), Some(resource_id)) => SecretUseScope::Resource {
            resource_type: ResourceType::Stack,
            resource_id,
        },
        (Some(ResourceBindingScope::Deployment), Some(resource_id)) => SecretUseScope::Resource {
            resource_type: ResourceType::Deployment,
            resource_id,
        },
        (Some(ResourceBindingScope::SwarmService), Some(resource_id)) => SecretUseScope::Resource {
            resource_type: ResourceType::SwarmService,
            resource_id,
        },
        _ => SecretUseScope::Global,
    }
}
