use super::stacks::{StacksHttpState, authorize, require_actor, stack_error};
use crate::{
    api::{
        error::{ApiError, HttpResult, api_result, no_store},
        mutation_notifications::affects_tag_usage,
        request_validation::{invalid_json, invalid_path},
        resources::stacks::host::*,
    },
    openapi::router::OpenApiRouterExt,
};
use axum::{
    Extension, Json,
    extract::{
        ConnectInfo, Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use citadel_identity::ActorPrincipal;
use citadel_platforms::edge_management::IngressTransport;
use citadel_stacks::{StackSpec, host::SourceCaller, permissions as policy};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use uuid::Uuid;

pub(super) fn routes() -> utoipa_axum::router::OpenApiRouter<StacksHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(roots, change_directory))
        .normalized_routes(utoipa_axum::routes!(projects))
        .normalized_routes(utoipa_axum::routes!(review))
        .normalized_routes(utoipa_axum::routes!(selection))
        .normalized_routes(utoipa_axum::routes!(read_automatic, ownership))
        .normalized_routes(utoipa_axum::routes!(
            read_deployment,
            deployment,
            revoke_deployment
        ))
        .normalized_routes(utoipa_axum::routes!(open_file, save_file))
        .normalized_routes(utoipa_axum::routes!(save_status))
        .normalized_routes(utoipa_axum::routes!(resolve_save))
        .normalized_routes(utoipa_axum::routes!(recover_attempt))
        .normalized_routes(utoipa_axum::routes!(revoke_automatic))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(unmanage)))
}

pub(super) type Connection = (
    Option<Extension<IngressTransport>>,
    Option<Extension<ConnectInfo<SocketAddr>>>,
    Option<Extension<citadel_stacks::host::SourceSession>>,
    Option<Extension<std::sync::Arc<crate::transport::DockerLoopback>>>,
);

pub(super) async fn caller(
    principal: &ActorPrincipal,
    headers: &HeaderMap,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
) -> Result<SourceCaller, ApiError> {
    let (actor, secure) = source_session(principal, headers, action, connection).await?;
    if !secure {
        return Err(ApiError::SecureConnectionRequired);
    }
    Ok(actor)
}

// Only the list of configured directory IDs and capabilities may use an
// authenticated HTTP session. Project discovery and every other operation
// must go through caller(), including operations on an existing Stack.
async fn source_session(
    principal: &ActorPrincipal,
    headers: &HeaderMap,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    (ingress, peer, session, docker): Connection,
) -> Result<(SourceCaller, bool), ApiError> {
    if !principal.is_human()
        || principal.credential_id.is_some()
        || matches!(
            action,
            Some(Extension(citadel_stacks::StackCaller::Action { .. }))
        )
    {
        return Err(ApiError::Forbidden);
    }
    let session = session.ok_or(ApiError::Forbidden)?.0;
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .ok_or(ApiError::Forbidden)?;
    if headers
        .get_all(axum::http::header::AUTHORIZATION)
        .iter()
        .count()
        != 1
        || !bearer
            .to_str()
            .ok()
            .and_then(|value| value.split_once(' '))
            .is_some_and(|(scheme, token)| {
                scheme.eq_ignore_ascii_case("Bearer") && !token.trim().is_empty()
            })
    {
        return Err(ApiError::Forbidden);
    }
    let hash = Sha256::digest(bearer.as_bytes());
    let credential = Uuid::from_slice(&hash[..16]).map_err(|_| ApiError::Forbidden)?;
    let peer = peer.map(|Extension(ConnectInfo(addr))| addr.ip().to_canonical());
    let secure = match ingress.map(|v| v.0) {
        Some(IngressTransport::Tls { .. }) => true,
        // Core only sets this after verifying the immediate proxy and the
        // forwarded HTTPS report. Docker may present the bridge gateway.
        Some(IngressTransport::ReverseProxy {
            https_reported: true,
        }) if peer.is_some() => true,
        Some(IngressTransport::Cleartext) if !crate::transport::has_forwarding_headers(headers) => {
            let peer = peer.ok_or(ApiError::SecureConnectionRequired)?;
            if peer.is_loopback() {
                true
            } else if let Some(Extension(docker)) = docker {
                docker.allows(headers, peer).await
            } else {
                false
            }
        }
        _ => return Err(ApiError::SecureConnectionRequired),
    };
    Ok((
        SourceCaller {
            session,
            actor: principal.actor_id,
            credential,
            administrator: principal.is_administrator(),
        },
        secure,
    ))
}

pub(super) async fn authorize_platform(
    state: &StacksHttpState,
    principal: &ActorPrincipal,
    id: Uuid,
    manage: bool,
    headers: &HeaderMap,
) -> HttpResult<()> {
    api_result(
        state
            .identity
            .require_scope::<policy::CreateStack>(principal)
            .await,
        headers,
    )?;
    authorize::<policy::HostStackSources>(state, principal, id, headers).await?;
    if manage {
        authorize::<policy::ManageHostStackSources>(state, principal, id, headers).await?;
    }
    Ok(())
}

#[utoipa::path(
    get, path="/api/v1/platforms/{platformId}/host-stack-roots",operation_id="getHostStackRoots",tag="Platforms",
    summary="List eligible Host Stack roots",
    responses((status=200,description="Success",body=HostRootsView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("platformId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn roots(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize_platform(&state, &principal, id, false, &headers).await?;
    let (actor, secure) = api_result(
        source_session(&principal, &headers, action, connection).await,
        &headers,
    )?;

    let roots = api_result(
        state
            .stacks
            .host_roots(actor, id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    let can_manage = state
        .identity
        .require_resource::<policy::ManageHostStackSources>(&principal, id)
        .await
        .is_ok();
    Ok(no_store(
        Json(HostRootsView::for_discovery(
            roots,
            secure,
            can_manage,
            actor.administrator,
        ))
        .into_response(),
    ))
}

#[utoipa::path(
    post, path="/api/v1/platforms/{platformId}/host-stack-roots",operation_id="changeHostStackDirectory",tag="Platforms",
    summary="Approve or remove a read-only Host Compose directory",request_body=HostDirectoryInput,
    responses((status=204,description="Success"),crate::openapi::errors::ResourceMutationErrors),
    params(("platformId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn change_directory(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostDirectoryInput>, JsonRejection>,
) -> HttpResult {
    use citadel_stacks::host::DirectoryChange;
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    if !actor.administrator {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize_platform(&state, &principal, id, true, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let change = match input {
        HostDirectoryInput::Add { path } => DirectoryChange::Add(path),
        HostDirectoryInput::Remove { id } => DirectoryChange::Remove(id),
    };
    api_result(
        state
            .stacks
            .change_host_directory(actor, id, change)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}

#[utoipa::path(
    post, path="/api/v1/platforms/{platformId}/host-stack-projects",operation_id="reviewHostStackProjects",tag="Platforms",
    summary="Discover or review an unlinked Host project", request_body=HostProjectsInput,
    responses((status=200,description="Success",body=HostProjectsView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("platformId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn projects(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostProjectsInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize_platform(&state, &principal, id, false, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let view = if let Some(spec) = input.selection {
        let StackSpec::Host(selection) = spec else {
            return api_result(Err(ApiError::Forbidden), &headers);
        };
        if selection.root_id != input.root_id {
            return api_result(Err(ApiError::Forbidden), &headers);
        }
        let review_id = api_result(
            state
                .stacks
                .preview_host_link(actor, id, selection)
                .await
                .map_err(stack_error),
            &headers,
        )?;
        HostProjectsView {
            candidates: vec![],
            incomplete: false,
            link_review_id: Some(review_id.id),
            suggested_name: review_id.suggested_name,
            binds: effective_binds(review_id.binds),
        }
    } else {
        let page = api_result(
            state
                .stacks
                .host_projects(actor, id, &input.root_id)
                .await
                .map_err(stack_error),
            &headers,
        )?;
        HostProjectsView {
            candidates: page
                .candidates
                .into_iter()
                .map(|c| HostProjectView {
                    directory: c.directory,
                    files: c.files,
                })
                .collect(),
            incomplete: page.incomplete,
            link_review_id: None,
            suggested_name: None,
            binds: vec![],
        }
    };
    Ok(no_store(Json(view).into_response()))
}

#[utoipa::path(
    post, path="/api/v1/stacks/{stackId}/host-source/review",operation_id="reviewHostStackSource",tag="Stacks",
    summary="Compare selected Host files with the link baseline",
    request_body=Option<HostPreviewInput>,
    responses((status=200,description="Success",body=HostPreview,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn review(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Option<Json<HostPreviewInput>>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::ReadStack>(&state, &principal, id, &headers).await?;

    let input = api_result(input.map_err(invalid_json), &headers)?
        .map(|Json(i)| i)
        .unwrap_or_default();
    if input.history.is_some() || input.documents.is_some() {
        if input.operation_id.is_some()
            || input.rollback_release_id.is_some()
            || input.status_review_id.is_some()
        {
            return api_result(Err(ApiError::Forbidden), &headers);
        }
        let reply = match (input.history, input.documents) {
            (Some(true), None) => {
                let attempts = api_result(
                    state
                        .stacks
                        .host_attempts(actor, id)
                        .await
                        .map_err(stack_error),
                    &headers,
                )?;
                HostPreview::History {
                    attempts: attempts.into_iter().map(Into::into).collect(),
                }
            }
            (None, Some(true)) => {
                let (documents, pending_save) = api_result(
                    state
                        .stacks
                        .selected_documents(actor, id)
                        .await
                        .map_err(stack_error),
                    &headers,
                )?;
                HostPreview::Documents {
                    pending_save,
                    documents: documents
                        .into_iter()
                        .map(|(file_id, path)| HostDocumentView { file_id, path })
                        .collect(),
                }
            }
            _ => return api_result(Err(ApiError::Forbidden), &headers),
        };
        return Ok(no_store(Json(reply).into_response()));
    }
    if let Some(operation) = input.operation_id {
        let request = citadel_stacks::host::DeployRequest {
            stack: id,
            operation,
            rollback: input.rollback_release_id,
            review: input.status_review_id,
        };
        let result = if input.status_review_id.is_some() {
            state.stacks.host_deployment_status(actor, request).await
        } else {
            state.stacks.host_deployment(actor, request).await
        };
        let result = api_result(result.map_err(stack_error), &headers)?;
        return Ok(no_store(
            Json(HostPreview::Deployment(HostDeploymentPreview {
                expires_at: result.expires_at,
                operation_id: result.operation,
                review_id: result.review,
                changes: result.changes,
                outcome: result.outcome,
            }))
            .into_response(),
        ));
    }
    if input.rollback_release_id.is_some() || input.status_review_id.is_some() {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let comparison = api_result(
        state
            .stacks
            .review_host(actor, id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(HostPreview::Comparison(Box::new(HostComparisonView {
            summary: comparison.summary,
            file_ids: comparison.files,
            selection: comparison.selection.into(),
            changed_files: comparison.changed,
            bind_changes: comparison.bind_changes,
            bind_sources_changed: comparison.bind_sources_changed,
            binds: effective_binds(comparison.binds),
            selection_changed: comparison.selection_changed,
            requires_review: comparison.requires_review,
            cli: comparison.cli,
            compose_version: comparison.compose_version,
            automatic_membership: comparison.automatic,
            deployment_authorized: comparison.deployment,
        })))
        .into_response(),
    ))
}

#[utoipa::path(
    post, path="/api/v1/stacks/{stackId}/unmanage",operation_id="unmanageHostStack",tag="Stacks",
    summary="Remove a Host Stack link without changing Docker or files", request_body=UnmanageStackInput,
    responses((status=204,description="Success"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn unmanage(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<UnmanageStackInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::DeleteStack>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    api_result(
        state
            .stacks
            .unmanage_host(actor, id, input.row_version, input.project_name)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}

#[utoipa::path(
    post, path="/api/v1/stacks/{stackId}/host-source/relink",operation_id="reviewHostStackSelection",tag="Stacks",
    summary="Review or confirm a files-only Host selection", request_body=HostSelectionInput,
    responses((status=200,description="Success",body=HostSelectionReviewView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn selection(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostSelectionInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;

    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let selection = match (input.selection, input.revalidate) {
        (Some(StackSpec::Host(selection)), None) => Some(selection),
        (None, Some(true)) if actor.administrator => None,
        _ => return api_result(Err(ApiError::Forbidden), &headers),
    };
    let result = api_result(
        state
            .stacks
            .change_host_selection(actor, id, selection, input.review_id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(HostSelectionReviewView {
            review_id: result.review,
            changed_files: result.changed,
            selection_changed: result.selection_changed,
            binds: effective_binds(result.binds),
        })
        .into_response(),
    ))
}

#[utoipa::path(
    get, path="/api/v1/stacks/{stackId}/host-source/ownership",operation_id="getHostStackOwnership",tag="Stacks",
    summary="Check current Host approvals without contacting the executor",
    responses((status=200,description="Success",body=HostDecisionsView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn read_automatic(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    if !actor.administrator {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;

    let current = api_result(
        state
            .stacks
            .host_decisions(actor, id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(HostDecisionsView {
            automatic: current.automatic,
            pending_count: current.pending_count,
            last_verified: current.last_verified,
            reason: current.reason,
            deployment: None,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    delete, path="/api/v1/stacks/{stackId}/host-source/ownership/grant",operation_id="revokeHostStackOwnership",tag="Stacks",
    summary="Revoke one current Host approval offline", request_body=RevokeHostDecisionInput,
    responses((status=204,description="Success"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn revoke_automatic(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<RevokeHostDecisionInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    if !actor.administrator {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    api_result(
        state
            .stacks
            .revoke_host_decision(
                actor,
                id,
                input.decision_id,
                citadel_stacks::host::HostDecision::Automatic,
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}

#[utoipa::path(
    get, path="/api/v1/stacks/{stackId}/host-source/deployment-authorization",operation_id="getHostStackDeploymentAuthorization",tag="Stacks",
    summary="Check current Host approvals without contacting the executor",
    responses((status=200,description="Success",body=HostDecisionsView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn read_deployment(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    if !actor.administrator {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;

    let current = api_result(
        state
            .stacks
            .host_decisions(actor, id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(HostDecisionsView {
            automatic: None,
            pending_count: current.pending_count,
            last_verified: current.last_verified,
            reason: current.reason,
            deployment: current.deployment,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    delete, path="/api/v1/stacks/{stackId}/host-source/deployment-authorization",operation_id="revokeHostStackDeploymentAuthorization",tag="Stacks",
    summary="Revoke one current Host approval offline", request_body=RevokeHostDecisionInput,
    responses((status=204,description="Success"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn revoke_deployment(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<RevokeHostDecisionInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    if !actor.administrator {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    api_result(
        state
            .stacks
            .revoke_host_decision(
                actor,
                id,
                input.decision_id,
                citadel_stacks::host::HostDecision::Deployment,
            )
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}

#[utoipa::path(
    put, path="/api/v1/stacks/{stackId}/host-source/ownership",operation_id="reviewHostOwnership",tag="Stacks",
    summary="Review or confirm Host ownership",request_body=HostPolicyInput,
    responses((status=200,description="Success",body=HostPolicyReviewView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn ownership(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostPolicyInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    if input.acknowledge != input.review_id.is_some()
        || matches!(input.action, HostReviewAction::Deployment)
    {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    policy_review(state, actor, id, input, headers).await
}

#[utoipa::path(
    put, path="/api/v1/stacks/{stackId}/host-source/deployment-authorization",operation_id="reviewHostDeploymentAuthorization",tag="Stacks",
    summary="Review or confirm Host deployment",request_body=HostPolicyInput,
    responses((status=200,description="Success",body=HostPolicyReviewView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn deployment(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostPolicyInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    if input.acknowledge != input.review_id.is_some()
        || !matches!(input.action, HostReviewAction::Deployment)
    {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    policy_review(state, actor, id, input, headers).await
}

async fn policy_review(
    state: StacksHttpState,
    actor: SourceCaller,
    id: Uuid,
    input: HostPolicyInput,
    headers: HeaderMap,
) -> HttpResult {
    use citadel_stacks::host::HostDecision;
    if input.release_id.is_some() && !matches!(input.action, HostReviewAction::Admit) {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let bounded = input.max_replicas_per_service.is_some()
        || input.allow_default_network_replacement.is_some()
        || input.allowed_literal.is_some();
    if bounded && !matches!(input.action, HostReviewAction::Automatic) {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let action = match input.action {
        HostReviewAction::Admit => input
            .release_id
            .map(HostDecision::AdmitRelease)
            .unwrap_or(HostDecision::Admit),
        HostReviewAction::Decline => HostDecision::Decline,
        HostReviewAction::Automatic if bounded => {
            if input
                .max_replicas_per_service
                .is_some_and(|n| !(1..=128).contains(&n))
                || input.allowed_literal.as_ref().is_some_and(|l| {
                    l.service.is_empty()
                        || l.service.len() > 128
                        || l.name.is_empty()
                        || l.name.len() > 128
                        || l.value.len() > 256
                        || !l
                            .service
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                        || !l
                            .name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        || l.value.chars().any(|c| c.is_control() || c == '$')
                })
            {
                return api_result(Err(ApiError::Forbidden), &headers);
            }
            HostDecision::Bounded {
                max_replicas: input.max_replicas_per_service.unwrap_or(0),
                private_network: input.allow_default_network_replacement.unwrap_or(false),
                literal: input
                    .allowed_literal
                    .as_ref()
                    .map(|l| HostDecision::literal(&l.service, &l.name, &l.value)),
            }
        }
        HostReviewAction::Automatic => HostDecision::Automatic,
        HostReviewAction::Deployment => HostDecision::Deployment,
    };
    let review = api_result(
        state
            .stacks
            .host_policy(actor, id, action, input.review_id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(HostPolicyReviewView {
            review_id: review.review,
            members: review.members,
            effects: review.effects,
            expires_at: review.expires_at,
            services: review.services,
        })
        .into_response(),
    ))
}

#[utoipa::path(
    post, path="/api/v1/stacks/{stackId}/host-source/file",operation_id="openHostStackFile",tag="Stacks",
    summary="Read a selected private Compose document",request_body=HostFileInput,
    responses((status=200,description="Success",body=HostFileView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn open_file(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostFileInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
    authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let value = api_result(
        state
            .stacks
            .open_host_file(actor, id, input.file_id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    let view = HostFileView {
        contents: value.contents,
        original: value.original,
        guard: value.guard,
        row_version: value.version,
        writable: value.writable,
    };
    Ok(no_store(Json(view).into_response()))
}

#[utoipa::path(
    put, path="/api/v1/stacks/{stackId}/host-source/file",operation_id="saveHostStackFile",tag="Stacks",
    summary="Review or confirm a conditional Compose save",request_body=HostFileSaveInput,
    responses((status=200,description="Success",body=HostSaveView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn save_file(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<Uuid>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostFileSaveInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
    authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let command = citadel_stacks::host::SaveFile {
        file: input.file_id,
        operation: input.operation_id,
        guard: input.guard,
        review: input.review_id,
        version: input.row_version,
        contents: input.contents,
    };
    let view = HostSaveView::from(api_result(
        state
            .stacks
            .save_host_file(actor, id, command)
            .await
            .map_err(stack_error),
        &headers,
    )?);
    Ok(no_store(Json(view).into_response()))
}

#[utoipa::path(
    get, path="/api/v1/stacks/{stackId}/host-source/saves/{operationId}",operation_id="getHostStackSave",tag="Stacks",
    summary="Read the outcome of an existing Host save",
    responses((status=200,description="Success",body=HostSaveView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path),("operationId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn save_status(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path((id, op)) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
    authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;

    let view = HostSaveView::from(api_result(
        state
            .stacks
            .host_save_status(actor, id, op)
            .await
            .map_err(stack_error),
        &headers,
    )?);
    Ok(no_store(Json(view).into_response()))
}

#[utoipa::path(
    post, path="/api/v1/stacks/{stackId}/host-source/saves/{operationId}/resolve",operation_id="resolveHostStackSave",tag="Stacks",
    summary="Review or acknowledge the existing file after a save conflict",
    request_body=HostRecoveryInput,
    responses((status=200,description="Success",body=HostSaveView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path),("operationId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn resolve_save(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostRecoveryInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path((id, op)) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
    authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;

    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let view = HostSaveView::from(api_result(
        state
            .stacks
            .resolve_host_save(actor, id, op, input.review_id)
            .await
            .map_err(stack_error),
        &headers,
    )?);
    Ok(no_store(Json(view).into_response()))
}

#[utoipa::path(
    post, path="/api/v1/stacks/{stackId}/host-source/attempts/{attemptId}/resolve",operation_id="resolveHostStackAttempt",tag="Stacks",
    summary="Review or acknowledge an interrupted Host command",
    request_body=HostRecoveryInput,
    responses((status=200,description="Success",body=HostExecutionRecoveryView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
    params(("stackId"=uuid::Uuid,Path),("attemptId"=uuid::Uuid,Path)),
    security(("Bearer"=[])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn recover_attempt(
    State(state): State<StacksHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    connection: Connection,
    headers: HeaderMap,
    input: Result<Json<HostRecoveryInput>, JsonRejection>,
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(
        caller(&principal, &headers, action, connection).await,
        &headers,
    )?;
    let Path((id, op)) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::WriteStack>(&state, &principal, id, &headers).await?;
    authorize::<policy::ReadStackBindings>(&state, &principal, id, &headers).await?;
    authorize::<policy::RevealPrivateEnvFiles>(&state, &principal, id, &headers).await?;

    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let review_id = api_result(
        state
            .stacks
            .recover_host_attempt(actor, id, op, input.review_id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(HostExecutionRecoveryView { review_id }).into_response(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_identity::AuthenticatedPrincipalType;

    #[test]
    fn host_stacks_metadata_over_http_never_enables_actions() {
        let root = citadel_stacks::host::HostRoot {
            identity: None,
            id: "apps".into(),
            writable: true,
            can_render: true,
        };
        let view = HostRootView::for_discovery(root, false, true, true);
        assert!(view.requires_secure_connection);
        assert!(view.writable && view.can_render);
        assert!(!view.can_link && !view.can_edit && !view.can_deploy && !view.can_import);
    }

    #[test]
    fn only_a_secure_admin_session_sees_host_directory_approvals() {
        for (secure, manage, admin) in [
            (true, true, true),
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let listing = citadel_stacks::host::HostDirectories {
                roots: vec![],
                managed: vec![citadel_stacks::host::HostDirectory {
                    id: "apps".into(),
                    approval: Uuid::now_v7(),
                    path: "/opt/hidden-path".into(),
                    identity: Some("private-identity".into()),
                }],
            };
            let view = HostRootsView::for_discovery(listing, secure, manage, admin);
            let visible = secure && manage && admin;
            assert_eq!(view.can_manage_directories, visible);
            assert_eq!(view.requires_secure_connection, !secure);
            let body = serde_json::to_string(&view).unwrap();
            assert_eq!(body.contains("hidden-path"), visible);
            assert!(!body.contains("private-identity"));
        }
        for invalid in [
            serde_json::json!({"action":"Add","path":"/opt/stacks","access":"readWrite"}),
            serde_json::json!({"action":"Add","path":"/opt/stacks","executorPath":"/etc"}),
        ] {
            assert!(serde_json::from_value::<HostDirectoryInput>(invalid).is_err());
        }
    }

    #[tokio::test]
    async fn untrusted_ingress_is_distinct_from_an_unauthorized_caller() {
        let mut principal = ActorPrincipal {
            subject_id: Uuid::now_v7(),
            actor_id: citadel_primitives::ActorId::new(Uuid::now_v7()),
            name: "user".into(),
            principal_type: AuthenticatedPrincipalType::User,
            roles: vec![],
            credential_id: None,
        };
        let connection = |peer: &str| {
            (
                Some(Extension(IngressTransport::Cleartext)),
                Some(Extension(ConnectInfo(peer.parse().unwrap()))),
                Some(Extension(citadel_stacks::host::SourceSession {
                    id: Uuid::now_v7(),
                    expires: chrono::Utc::now().timestamp() + 60,
                })),
                None,
            )
        };
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer fixture".parse().unwrap(),
        );
        assert!(
            caller(&principal, &headers, None, connection("127.0.0.1:8080"))
                .await
                .is_ok()
        );
        assert!(matches!(
            caller(&principal, &headers, None, connection("192.0.2.1:8080")).await,
            Err(ApiError::SecureConnectionRequired)
        ));
        assert!(matches!(
            source_session(&principal, &headers, None, connection("192.0.2.1:8080")).await,
            Ok((_, false))
        ));
        for peer in ["127.0.0.1:8080", "172.19.0.1:8080"] {
            let mut proxy = connection(peer);
            proxy.0 = Some(Extension(IngressTransport::ReverseProxy {
                https_reported: true,
            }));
            assert!(caller(&principal, &headers, None, proxy).await.is_ok());
        }
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        let mut proxy = connection("172.19.0.1:8080");
        proxy.0 = Some(Extension(IngressTransport::ReverseProxy {
            https_reported: false,
        }));
        assert!(matches!(
            caller(&principal, &headers, None, proxy).await,
            Err(ApiError::SecureConnectionRequired)
        ));
        assert!(matches!(
            caller(&principal, &headers, None, connection("127.0.0.1:8080")).await,
            Err(ApiError::SecureConnectionRequired)
        ));
        assert!(matches!(
            source_session(&principal, &headers, None, connection("127.0.0.1:8080")).await,
            Err(ApiError::SecureConnectionRequired)
        ));
        headers.clear();
        assert!(matches!(
            source_session(&principal, &headers, None, connection("192.0.2.1:8080")).await,
            Err(ApiError::Forbidden)
        ));
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer fixture".parse().unwrap(),
        );
        principal.credential_id = Some(Uuid::now_v7());
        assert!(matches!(
            caller(&principal, &headers, None, connection("127.0.0.1:8080")).await,
            Err(ApiError::Forbidden)
        ));
    }
}
