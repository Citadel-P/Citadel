use crate::{
    api::{
        error::{ApiError, HttpResult, api_result, no_store},
        resources::credentials::{
            requests::{DeleteCredentialsInput, *},
            views::{AuthorizedCredentialView, CredentialsResponse, *},
        },
    },
    openapi::router::OpenApiRouterExt,
    realtime::RealtimeHub,
};

use axum::{
    Json, Router,
    extract::{
        Extension, Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};

use citadel_credentials::CredentialError;

use citadel_identity::{ActorPrincipal, IdentityService};

use citadel_primitives::{PermissionLevel, ResourceType};

use std::sync::Arc;

use uuid::Uuid;

#[derive(Clone)]
pub struct CredentialsHttpState {
    pub git: Arc<citadel_git::GitRepositoryExecutionService>,
    pub registries: Arc<dyn citadel_registries::RegistryRepository>,
    pub checker: Arc<dyn citadel_registries::RegistryConnectionChecker>,
    pub cancellation: tokio_util::sync::CancellationToken,
    pub identity: Arc<IdentityService>,
    pub credentials: Arc<citadel_credentials::CredentialService>,
    pub realtime: Option<RealtimeHub>,
}

pub fn router(state: CredentialsHttpState) -> Router {
    documented_routes().split_for_parts().0.with_state(state)
}

pub(crate) fn documented_routes() -> utoipa_axum::router::OpenApiRouter<CredentialsHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(list))
        .normalized_routes(utoipa_axum::routes!(create))
        .normalized_routes(utoipa_axum::routes!(delete))
        .normalized_routes(utoipa_axum::routes!(get))
        .normalized_routes(utoipa_axum::routes!(get_config))
        .normalized_routes(utoipa_axum::routes!(update))
        .normalized_routes(utoipa_axum::routes!(usage))
        .normalized_routes(utoipa_axum::routes!(test_credential))
        .normalized_routes(utoipa_axum::routes!(replace))
}

#[utoipa::path(
    get,
    path = "/api/v1/credentials",
    operation_id = "listCredentials",
    tag = "Credentials",
    summary = "List Credentials",
    responses(
        (status = 200, description = "Success", body = CredentialsResponse, content_type = "application/json"),
        crate::openapi::errors::AccessErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    headers: HeaderMap,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let global = api_result(
        state
            .identity
            .global_permission(&principal, ResourceType::Credential)
            .await,
        &headers,
    )?;
    let mut credentials = api_result(
        state
            .credentials
            .list(principal.actor_id, principal.is_administrator())
            .await
            .map_err(credential_error),
        &headers,
    )?;
    if script.is_some() {
        credentials.retain(|c| !c.scope.method.is_private());
    }
    let authorized = api_result(
        authorized_credentials(&state.identity, &principal, credentials).await,
        &headers,
    )?;
    Ok(no_store(
        Json(CredentialsResponse {
            credentials: authorized,
            capabilities: global.into(),
        })
        .into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/credentials/{id}",
    operation_id = "getCredential",
    tag = "Credentials",
    summary = "Get a Credential",
    responses(
        (status = 200, description = "Success", body = AuthorizedCredentialView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) = principal_and_id(principal, path, &headers)?;
    api_result(
        state
            .identity
            .require_resource::<citadel_credentials::permissions::ReadCredential>(&principal, id)
            .await,
        &headers,
    )?;
    let credential = api_result(
        state
            .credentials
            .get(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(credential_error),
        &headers,
    )?;
    if script.is_some() && credential.scope.method.is_private() {
        return api_result(Err(ApiError::NotFound), &headers);
    }
    let grant = api_result(
        state
            .identity
            .permission_for_resource(&principal, ResourceType::Credential, id)
            .await,
        &headers,
    )?;
    Ok(no_store(
        Json(AuthorizedCredentialView::new(
            credential,
            grant,
            principal.is_administrator(),
        ))
        .into_response(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/credentials/{id}/_cfg",
    operation_id = "getCredentialConfig",
    tag = "Credentials",
    summary = "Get Credential configuration",
    responses(
        (status = 200, description = "Success", body = AuthorizedCredentialView, content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_config(
    state: State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    get(state, principal, script, path, headers).await
}

#[utoipa::path(
    post,
    path = "/api/v1/credentials",
    operation_id = "createCredential",
    tag = "Credentials",
    summary = "Create a Credential",
    request_body = CredentialInput,
    responses(
        (status = 200, description = "Success", body = CredentialView, content_type = "application/json"),
        crate::openapi::errors::CreateErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn create(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    headers: HeaderMap,
    input: Result<Json<CredentialInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    api_result(
        state
            .identity
            .require_scope::<citadel_credentials::permissions::WriteCredential>(&principal)
            .await,
        &headers,
    )?;
    let Json(input) = api_result(
        input.map_err(|_| {
            crate::api::request_validation::validation_error("Invalid credential request.".into())
        }),
        &headers,
    )?;
    if script.is_some() && citadel_credentials::Method::from(input.method).is_private() {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let credential = api_result(
        state
            .credentials
            .create(
                principal.actor_id,
                principal.is_administrator(),
                input.into(),
            )
            .await
            .map_err(credential_error),
        &headers,
    )?;
    publish(&state, credential.id);
    if credential.scope.method.is_secret_provider()
        && let Some(hub) = &state.realtime
    {
        hub.publish_resource_change("Binding", Uuid::nil(), "secretDefinitionChanged");
    }
    Ok(no_store(
        Json(CredentialView::from(credential)).into_response(),
    ))
}

#[utoipa::path(
    patch,
    path = "/api/v1/credentials/{id}",
    operation_id = "updateCredential",
    tag = "Credentials",
    summary = "Update a Credential",
    request_body(content(
        (CredentialPatch = "application/merge-patch+json"),
        (CredentialPatch = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = CredentialView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<CredentialPatch>, JsonRejection>,
) -> HttpResult {
    let (principal, id) = principal_and_id(principal, path, &headers)?;
    if script.is_some() {
        require_script_credential(&state, &principal, id, &headers).await?;
    }
    api_result(
        state
            .identity
            .require_resource::<citadel_credentials::permissions::WriteCredential>(&principal, id)
            .await,
        &headers,
    )?;
    let Json(input) = api_result(
        input.map_err(|_| {
            crate::api::request_validation::validation_error("Invalid credential request.".into())
        }),
        &headers,
    )?;
    let credential = api_result(
        state
            .credentials
            .update(
                principal.actor_id,
                principal.is_administrator(),
                id,
                input.into(),
            )
            .await
            .map_err(credential_error),
        &headers,
    )?;
    publish(&state, credential.id);
    if credential.scope.method.is_secret_provider()
        && let Some(hub) = &state.realtime
    {
        hub.publish_resource_change("Binding", Uuid::nil(), "secretDefinitionChanged");
    }
    Ok(no_store(
        Json(CredentialView::from(credential)).into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/credentials/{id}/replace",
    operation_id = "replaceCredentialMaterial",
    tag = "Credentials",
    summary = "Replace credential material",
    request_body(content(
        (ReplaceCredentialMaterial = "application/merge-patch+json"),
        (ReplaceCredentialMaterial = "application/json")
    )),
    responses(
        (status = 200, description = "Success", body = CredentialView, content_type = "application/json"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn replace(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<ReplaceCredentialMaterial>, JsonRejection>,
) -> HttpResult {
    let (principal, id) = principal_and_id(principal, path, &headers)?;
    if script.is_some() {
        require_script_credential(&state, &principal, id, &headers).await?;
    }
    api_result(
        state
            .identity
            .require_resource::<citadel_credentials::permissions::WriteCredential>(&principal, id)
            .await,
        &headers,
    )?;
    api_result(
        state
            .identity
            .authorize_resource(
                &principal,
                ResourceType::Credential,
                id,
                PermissionLevel::Write,
                Some(citadel_primitives::SpecificPermission::ManageCredentials),
            )
            .await,
        &headers,
    )?;
    let Json(input) = api_result(
        input.map_err(|_| {
            crate::api::request_validation::validation_error("Invalid credential request.".into())
        }),
        &headers,
    )?;
    let result = match (input.destination, input.mount_path, input.material) {
        (Some(destination), Some(mount), material) => {
            state
                .credentials
                .configure_vault(
                    principal.actor_id,
                    principal.is_administrator(),
                    id,
                    citadel_credentials::ConfigureVault {
                        row_version: input.row_version,
                        scope: citadel_credentials::Scope {
                            method: citadel_credentials::Method::VaultKvV2,
                            destination,
                            project: None,
                            environment: None,
                            config: None,
                            mount_path: Some(mount),
                        },
                        material: material.map(Into::into),
                        confirm_redirect: input.confirm_redirect,
                    },
                )
                .await
        }
        (None, None, Some(material)) => {
            state
                .credentials
                .replace(
                    principal.actor_id,
                    principal.is_administrator(),
                    id,
                    input.row_version,
                    material.into(),
                )
                .await
        }
        _ => Err(citadel_credentials::CredentialError::Validation(
            "Provide material or complete KV v2 settings.".into(),
        )),
    };
    let credential = api_result(result.map_err(credential_error), &headers)?;
    publish(&state, credential.id);
    if credential.scope.method.is_secret_provider()
        && let Some(hub) = &state.realtime
    {
        hub.publish_resource_change("Binding", Uuid::nil(), "secretDefinitionChanged");
    }
    Ok(no_store(
        Json(CredentialView::from(credential)).into_response(),
    ))
}

#[utoipa::path(
    delete,
    path = "/api/v1/credentials",
    operation_id = "deleteCredentials",
    tag = "Credentials",
    summary = "Delete Credentials",
    request_body = DeleteCredentialsInput,
    responses(
        (status = 204, description = "Success"),
        crate::openapi::errors::ResourceMutationErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn delete(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    headers: HeaderMap,
    input: Result<Json<DeleteCredentialsInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Json(input) = api_result(
        input.map_err(|_| {
            crate::api::request_validation::validation_error("Invalid credential request.".into())
        }),
        &headers,
    )?;
    for id in &input.ids {
        if script.is_some() {
            require_script_credential(&state, &principal, *id, &headers).await?;
        }
        api_result(
            state
                .identity
                .require_resource::<citadel_credentials::permissions::ExecuteCredential>(
                    &principal, *id,
                )
                .await,
            &headers,
        )?;
    }
    api_result(
        state
            .credentials
            .delete(principal.actor_id, &input.ids)
            .await
            .map_err(credential_error),
        &headers,
    )?;
    publish(
        &state,
        match input.ids.as_slice() {
            [id] => *id,
            _ => Uuid::nil(),
        },
    );
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}

async fn require_script_credential(
    state: &CredentialsHttpState,
    principal: &ActorPrincipal,
    id: Uuid,
    headers: &HeaderMap,
) -> HttpResult<()> {
    let credential = api_result(
        state
            .credentials
            .get(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(credential_error),
        headers,
    )?;
    if credential.scope.method.is_private() {
        return api_result(Err(ApiError::NotFound), headers);
    }
    Ok(())
}

fn require_actor(principal: Option<Extension<ActorPrincipal>>) -> Result<ActorPrincipal, ApiError> {
    principal
        .map(|Extension(value)| value)
        .ok_or(ApiError::Unauthenticated)
}

fn principal_and_id(
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: &HeaderMap,
) -> HttpResult<(ActorPrincipal, Uuid)> {
    let principal = api_result(require_actor(principal), headers)?;
    let Path(id) = api_result(
        path.map_err(crate::api::request_validation::invalid_path),
        headers,
    )?;
    Ok((principal, id))
}

fn credential_error(error: CredentialError) -> ApiError {
    match error {
        CredentialError::Validation(message) => {
            crate::api::request_validation::validation_error(message)
        }
        CredentialError::NotFound => ApiError::NotFound,
        CredentialError::Conflict(message) => ApiError::Conflict(message),
        CredentialError::Denied => ApiError::Forbidden,
        CredentialError::Credential => ApiError::Credential,
        source @ CredentialError::Storage => ApiError::internal(source),
    }
}

fn publish(state: &CredentialsHttpState, id: Uuid) {
    if let Some(realtime) = &state.realtime {
        realtime.publish_resource_change("Credential", id, "credentialChanged");
    }
}
#[utoipa::path(
    get,
    path = "/api/v1/credentials/{id}/usage",
    operation_id = "getCredentialUsage",
    tag = "Credentials",
    summary = "List visible resources and secret names linked to a credential",
    responses(
        (status = 200, description = "Success", body = [CredentialUseView], content_type = "application/json"),
        crate::openapi::errors::ResourceErrors
    ),
    params(("id" = uuid::Uuid, Path)),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn usage(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    script: Option<Extension<crate::token_safety::ScriptRun>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
) -> HttpResult {
    let (principal, id) = principal_and_id(principal, path, &headers)?;
    if script.is_some() {
        require_script_credential(&state, &principal, id, &headers).await?;
    }
    api_result(
        state
            .identity
            .require_resource::<citadel_credentials::permissions::ReadCredential>(&principal, id)
            .await,
        &headers,
    )?;
    let rows = api_result(
        state
            .credentials
            .usage(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(credential_error),
        &headers,
    )?;
    Ok(no_store(
        Json(
            rows.into_iter()
                .map(|v| CredentialUseView {
                    id: v.id,
                    resource_type: v.resource_type,
                    secret_names: v.secret_names,
                    can_write: v.can_write,
                    supports_read_check: v.supports_read_check,
                    name: v.name,
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
    ))
}

#[utoipa::path(post,path="/api/v1/credentials/{id}/test",operation_id="testCredential",tag="Credentials",
    summary="Test read access on a linked repository or registry",
    request_body=CredentialTestInput,
    responses((status=204,description="Read succeeded"),crate::openapi::errors::ResourceMutationErrors),
    params(("id"=uuid::Uuid,Path)),security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(true)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn test_credential(
    State(state): State<CredentialsHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    headers: HeaderMap,
    input: Result<Json<CredentialTestInput>, JsonRejection>,
) -> HttpResult {
    let (principal, id) = principal_and_id(principal, path, &headers)?;
    let Json(input) = api_result(
        input.map_err(|_| {
            crate::api::request_validation::validation_error("Invalid credential request.".into())
        }),
        &headers,
    )?;
    api_result(
        state
            .identity
            .authorize_resource(
                &principal,
                ResourceType::Credential,
                id,
                PermissionLevel::Read,
                Some(citadel_primitives::SpecificPermission::Use),
            )
            .await,
        &headers,
    )?;
    let value = api_result(
        state
            .credentials
            .get(principal.actor_id, principal.is_administrator(), id)
            .await
            .map_err(credential_error),
        &headers,
    )?;
    if value.scope.method == citadel_credentials::Method::SopsAge {
        return api_result(
            Err(crate::api::error::ApiError::Validation(
                "Test SOPS access in Bindings on the Stack, Deployment or Swarm Service.".into(),
            )),
            &headers,
        );
    }
    if value.scope.method.is_secret_provider() {
        return api_result(
            Err(crate::api::error::ApiError::Validation(
                "Use Test connection for a secret provider.".into(),
            )),
            &headers,
        );
    }
    let git = value.scope.method.usage() == "Git";
    let target = if git {
        ResourceType::GitRepository
    } else {
        ResourceType::Registry
    };
    api_result(
        state
            .identity
            .authorize_resource(
                &principal,
                target,
                input.target_id,
                PermissionLevel::Write,
                None,
            )
            .await,
        &headers,
    )?;
    let test = api_result(
        state
            .credentials
            .begin_test(principal.actor_id, &value, input.target_id)
            .await
            .map_err(credential_error),
        &headers,
    )?;
    let success = if git {
        state
            .git
            .check_credential(input.target_id, id, &state.cancellation)
            .await
            .is_ok()
    } else {
        let registry = api_result(
            state
                .registries
                .get_registry(input.target_id)
                .await
                .map_err(crate::api::routes::registries::metadata_error),
            &headers,
        )?;
        if registry.credential_id != Some(id)
            || registry.status == citadel_registries::RegistryStatus::Disabled
            || value.scope.method == citadel_credentials::Method::Custom
        {
            return api_result(
                Err(ApiError::Validation(
                    "No supported read check for this target.".into(),
                )),
                &headers,
            );
        }
        let input = citadel_registries::RegistryPatch::default().apply_to(&registry);
        state.checker.check(&input).await.is_ok()
    };
    api_result(
        state
            .credentials
            .record_test(test, success)
            .await
            .map_err(credential_error),
        &headers,
    )?;
    publish(&state, id);
    if !success {
        return api_result(
            Err(ApiError::Validation(
                "Read check failed. Verify the destination and credentials.".into(),
            )),
            &headers,
        );
    }
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}
