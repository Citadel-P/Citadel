use super::*;
use crate::api::resources::platforms::security::*;
use citadel_platforms::security::PolicyError;

fn error(e: PolicyError) -> ApiError {
    match e {
        PolicyError::NotFound => ApiError::NotFound,
        PolicyError::Conflict | PolicyError::ApplyingWorkload => ApiError::Conflict(e.to_string()),
        PolicyError::Invalid(reason) => ApiError::Validation(reason.into()),
        PolicyError::Storage(_) => ApiError::internal(e),
    }
}

#[utoipa::path(get,path="/api/v1/platforms/{id}/security",operation_id="getPlatformSecurity",summary="Get platform security",tag="Platforms",
    params(("id"=Uuid,Path)),responses((status=200,description="Platform protections",body=PlatformSecurityView),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(super) async fn get_policy(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    authorize_platform_level(&state, &actor, id, PermissionLevel::Read, &headers).await?;
    let policy = api_result(
        state.security.read_policy(id).await.map_err(error),
        &headers,
    )?;
    Ok(no_store(
        Json(policy_view(
            policy,
            state
                .identity
                .can_manage_platform_security(&actor, id)
                .await
                .map_err(|e| crate::api::error::HttpError::from_parts(e, &headers))?,
        ))
        .into_response(),
    ))
}

#[utoipa::path(put,path="/api/v1/platforms/{id}/security",operation_id="replacePlatformPolicy",summary="Replace platform policy",tag="Platforms",
    params(("id"=Uuid,Path)),request_body=ReplacePlatformPolicy,responses((status=200,description="Updated protections",body=PlatformSecurityView),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(super) async fn set_policy(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
    input: Result<Json<ReplacePlatformPolicy>, JsonRejection>,
) -> HttpResult {
    if !state
        .identity
        .can_manage_platform_security(&actor, id)
        .await
        .map_err(|e| crate::api::error::HttpError::from_parts(e, &headers))?
    {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let policy = api_result(
        state
            .security
            .replace_policy(id, input.revision, actor.actor_id.value(), input.policy)
            .await
            .map_err(error),
        &headers,
    )?;
    publish_runtime_change(&state, id, "platform", "update", &id.to_string());
    Ok(no_store(Json(policy_view(policy, true)).into_response()))
}

#[utoipa::path(get,path="/api/v1/platforms/{id}/security/workloads/{kind}/{resourceId}",operation_id="getWorkloadProtections",summary="Get workload protections",tag="Platforms",
    params(("id"=Uuid,Path),("kind"=String,Path,description="Deployment, Stack or SwarmService"),("resourceId"=Uuid,Path)),
    responses((status=200,description="Policy inherited by the authorized workload",body=InheritedProtections),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(super) async fn workload_policy(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath((platform, kind, id)): ApiPath<(Uuid, String, Uuid)>,
    headers: HeaderMap,
) -> HttpResult {
    let kind = workload_kind(&kind, &headers)?;
    if !actor.is_administrator() {
        state
            .identity
            .authorize_resource(&actor, kind, id, PermissionLevel::Read, None)
            .await
            .map_err(|e| crate::api::error::HttpError::from_parts(e, &headers))?;
    }
    let policy = api_result(
        state
            .security
            .workload_policy(platform, kind, id)
            .await
            .map_err(error),
        &headers,
    )?;
    let target = WorkloadTarget { platform, kind, id };
    let exceptions = api_result(
        state
            .security
            .limit_exceptions(target, actor.actor_id.value(), false)
            .await
            .map_err(error),
        &headers,
    )?;
    Ok(no_store(
        Json(InheritedProtections {
            exceptions: exceptions.into_iter().map(Into::into).collect(),
            policy: policy.policy,
            revision: policy.revision,
        })
        .into_response(),
    ))
}

#[utoipa::path(get,path="/api/v1/platforms/{id}/security/findings",operation_id="getPlatformFindings",summary="Get platform findings",tag="Platforms",
    params(("id"=Uuid,Path)),responses((status=200,description="Most recent workload checks with policy findings visible to this actor",body=PlatformFindings),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(super) async fn findings(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    authorize_platform_level(&state, &actor, id, PermissionLevel::Read, &headers).await?;
    let rows = api_result(
        state
            .security
            .findings(id, actor.actor_id, actor.is_administrator())
            .await
            .map_err(error),
        &headers,
    )?;
    let truncated = rows.items.len() > 50;
    let unevaluated = rows.unevaluated;
    let items = rows
        .items
        .into_iter()
        .take(50)
        .map(PlatformFinding::from)
        .collect();
    Ok(no_store(
        Json(PlatformFindings {
            items,
            truncated,
            unevaluated,
        })
        .into_response(),
    ))
}

#[utoipa::path(post,path="/api/v1/platforms/{id}/security/hostUpdates/check",operation_id="checkHostUpdates",summary="Check host updates",tag="Platforms",
    params(("id"=Uuid,Path)),responses((status=202,description="Host update check requested"),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(super) async fn check_host_updates(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath(id): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    authorize_platform_level(&state, &actor, id, PermissionLevel::Write, &headers).await?;
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let platform = required(
        state
            .platforms
            .get_platform(id)
            .await
            .map_err(platform_error),
        &headers,
    )?;
    if platform.platform_type == citadel_platforms::PlatformKind::DockerSwarm {
        use futures_util::{StreamExt, stream};
        let coverage = api_result(
            state
                .node_agent_coverage
                .read(&platform)
                .await
                .map_err(ApiError::internal),
            &headers,
        )?;
        let targets: Vec<_> = coverage
            .nodes
            .into_iter()
            .filter(|n| {
                n.docker_reachable
                    && n.compatible
                    && !n.projection_stale
                    && n.host_updates.is_some()
            })
            .map(|node| (node.data_source != "ManagerConnector").then_some(node.docker_node_id))
            .collect();
        let runtime = &state.runtime;
        let token = &cancel;
        let mut results = stream::iter(targets)
            .map(|node| async move {
                runtime
                    .request_host_update_check(id, node.as_deref(), token)
                    .await
            })
            .buffer_unordered(4);
        let mut accepted = 0usize;
        while let Some(result) = results.next().await {
            if result.is_ok() {
                accepted += 1;
            }
        }
        if accepted == 0 {
            return api_result(
                Err(ApiError::Conflict(
                    "No current Swarm collector accepted a host update check.".into(),
                )),
                &headers,
            );
        }
        return Ok(no_store(StatusCode::ACCEPTED.into_response()));
    }
    let result = state
        .runtime
        .request_host_update_check(id, None, &cancel)
        .await;
    match result {
        Ok(()) => Ok(no_store(StatusCode::ACCEPTED.into_response())),
        Err(e) => Ok(runtime_error_response(e, &headers)),
    }
}

#[utoipa::path(get,path="/api/v1/platforms/{id}/security/hostUpdates",operation_id="getHostUpdates",summary="Get host updates",tag="Platforms",
    params(("id"=Uuid,Path),("dockerNodeId"=Option<String>,Query)),responses((status=200,description="Last saved package check for the connected host",body=Option<HostUpdatesView>),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(super) async fn host_updates(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(selector): ApiQuery<DockerNodeSelector>,
    headers: HeaderMap,
) -> HttpResult {
    authorize_platform_level(&state, &actor, id, PermissionLevel::Read, &headers).await?;
    if let Some(node) = selector.docker_node_id.as_deref() {
        api_result(validate_docker_resource_id(node), &headers)?;
    }
    let value = api_result(
        state
            .security
            .host_updates(id, selector.docker_node_id.as_deref())
            .await
            .map_err(error),
        &headers,
    )?;
    Ok(no_store(
        Json(value.map(HostUpdatesView::from)).into_response(),
    ))
}

pub(super) mod exceptions;
use citadel_platforms::security::WorkloadTarget;
use exceptions::workload_kind;
