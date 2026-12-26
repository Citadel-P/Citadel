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
        .normalized_routes(utoipa_axum::routes!(roots))
        .normalized_routes(utoipa_axum::routes!(projects))
        .normalized_routes(utoipa_axum::routes!(review))
        .normalized_routes(affects_tag_usage(utoipa_axum::routes!(unmanage)))
}

pub(super) type Connection = (
    Option<Extension<IngressTransport>>,
    Option<Extension<ConnectInfo<SocketAddr>>>,
);

pub(super) fn caller(
    principal: &ActorPrincipal,
    headers: &HeaderMap,
    action: Option<Extension<citadel_stacks::StackCaller>>,
    (ingress, peer): Connection,
) -> Result<SourceCaller, ApiError> {
    let local = peer.is_some_and(|Extension(ConnectInfo(addr))| addr.ip().is_loopback());
    let secure = match ingress.map(|v| v.0) {
        Some(IngressTransport::Tls { .. }) => true,
        Some(IngressTransport::ReverseProxy { https_reported }) => https_reported && local,
        Some(IngressTransport::Cleartext) => {
            local
                && !["forwarded", "x-forwarded-for", "x-forwarded-proto"]
                    .iter()
                    .any(|name| headers.contains_key(*name))
        }
        None => false,
    };
    if !principal.is_human()
        || principal.credential_id.is_some()
        || !secure
        || matches!(
            action,
            Some(Extension(citadel_stacks::StackCaller::Action { .. }))
        )
    {
        return Err(ApiError::Forbidden);
    }
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .ok_or(ApiError::Forbidden)?;
    let hash = Sha256::digest(bearer.as_bytes());
    let credential = Uuid::from_slice(&hash[..16]).map_err(|_| ApiError::Forbidden)?;
    Ok(SourceCaller {
        actor: principal.actor_id,
        credential,
        administrator: principal.is_administrator(),
    })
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
    responses((status=200,description="Success",body=[HostRootView],content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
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
    let actor = api_result(caller(&principal, &headers, action, connection), &headers)?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize_platform(&state, &principal, id, false, &headers).await?;

    let roots = api_result(
        state
            .stacks
            .host_roots(actor, id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    let can_link = state
        .identity
        .require_resource::<policy::ManageHostStackSources>(&principal, id)
        .await
        .is_ok();
    Ok(no_store(
        Json(
            roots
                .into_iter()
                .map(|id| HostRootView {
                    id,
                    can_link,
                    can_edit: false,
                    can_deploy: false,
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
    ))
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
    let actor = api_result(caller(&principal, &headers, action, connection), &headers)?;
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
            binds: vec![],
        }
    };
    Ok(no_store(Json(view).into_response()))
}

#[utoipa::path(
    post, path="/api/v1/stacks/{stackId}/host-source/review",operation_id="reviewHostStackSource",tag="Stacks",
    summary="Compare selected Host files with the link baseline",
    responses((status=200,description="Success",body=HostComparisonView,content_type="application/json"),crate::openapi::errors::ResourceMutationErrors),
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
) -> HttpResult {
    let principal = api_result(require_actor(principal), &headers)?;
    let actor = api_result(caller(&principal, &headers, action, connection), &headers)?;
    let Path(id) = api_result(path.map_err(invalid_path), &headers)?;
    authorize::<policy::ReadStack>(&state, &principal, id, &headers).await?;

    let comparison = api_result(
        state
            .stacks
            .review_host(actor, id)
            .await
            .map_err(stack_error),
        &headers,
    )?;
    Ok(no_store(
        Json(HostComparisonView {
            selection: comparison.selection.into(),
            changed_files: comparison.changed,
            bind_changes: comparison.bind_changes,
            bind_sources_changed: comparison.bind_sources_changed,
            binds: effective_binds(comparison.binds),
            automatic_membership: false,
            deployment_authorized: false,
        })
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
    let actor = api_result(caller(&principal, &headers, action, connection), &headers)?;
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
