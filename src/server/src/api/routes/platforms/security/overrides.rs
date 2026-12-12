use super::*;
use crate::api::resources::platforms::overrides::*;

pub(super) fn workload_kind(kind: &str, headers: &HeaderMap) -> HttpResult<ResourceType> {
    match kind {
        "Deployment" => Ok(ResourceType::Deployment),
        "Stack" => Ok(ResourceType::Stack),
        "SwarmService" => Ok(ResourceType::SwarmService),
        _ => api_result(Err(ApiError::NotFound), headers),
    }
}

#[utoipa::path(get,path="/api/v1/platforms/{id}/security/overrides",operation_id="listPlatformWorkloadOverrides",summary="List platform workload overrides",tag="Platforms",
    params(("id"=Uuid,Path)),responses((status=200,description="Visible workloads with explicit overrides",body=OverrideWorkloads),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(crate) async fn override_workloads(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath(platform): ApiPath<Uuid>,
    headers: HeaderMap,
) -> HttpResult {
    if !api_result(
        state
            .identity
            .can_manage_platform_security(&actor, platform)
            .await,
        &headers,
    )? {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    let (revision, rows) = api_result(
        state
            .security
            .override_workloads(platform, actor.actor_id, actor.is_administrator())
            .await
            .map_err(error),
        &headers,
    )?;
    Ok(no_store(
        Json(OverrideWorkloads {
            revision,
            can_edit: api_result(
                state.identity.platform_security_delegation_enabled().await,
                &headers,
            )?,
            items: rows
                .into_iter()
                .map(|row| OverrideWorkload {
                    id: row.id,
                    name: row.name,
                    kind: format!("{:?}", row.kind),
                    count: row.count,
                })
                .collect(),
        })
        .into_response(),
    ))
}

async fn management_target(
    state: &PlatformsHttpState,
    actor: &ActorPrincipal,
    platform: Uuid,
    kind: &str,
    id: Uuid,
    headers: &HeaderMap,
) -> HttpResult<WorkloadTarget> {
    let kind = workload_kind(kind, headers)?;
    if !api_result(
        state
            .identity
            .can_manage_platform_security(actor, platform)
            .await,
        headers,
    )? {
        return api_result(Err(ApiError::Forbidden), headers);
    }
    if !actor.is_administrator() {
        api_result(
            state
                .identity
                .authorize_resource(actor, kind, id, PermissionLevel::Read, None)
                .await,
            headers,
        )?;
    }
    Ok(WorkloadTarget { platform, kind, id })
}

#[utoipa::path(get,path="/api/v1/platforms/{id}/security/workloads/{kind}/{resourceId}/overrides",operation_id="getWorkloadOverrides",summary="Get workload overrides",tag="Platforms",
    params(("id"=Uuid,Path),("kind"=String,Path),("resourceId"=Uuid,Path)),responses((status=200,description="Effective settings and edit permissions",body=WorkloadOverridesView),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(crate) async fn get_overrides(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath((platform, kind, id)): ApiPath<(Uuid, String, Uuid)>,
    headers: HeaderMap,
) -> HttpResult {
    let target = management_target(&state, &actor, platform, &kind, id, &headers).await?;
    let (base, overrides) = api_result(
        state
            .security
            .workload_policy(platform, target.kind, id)
            .await
            .map_err(error),
        &headers,
    )?;
    let policy = api_result(overrides.resolve(&base.policy).map_err(error), &headers)?;
    Ok(no_store(
        Json(WorkloadOverridesView {
            policy,
            platform: base.policy,
            revision: base.revision,
            overrides,
            can_edit: api_result(
                state.identity.platform_security_delegation_enabled().await,
                &headers,
            )?,
            can_reset: true,
        })
        .into_response(),
    ))
}

#[utoipa::path(put,path="/api/v1/platforms/{id}/security/workloads/{kind}/{resourceId}/overrides",operation_id="replaceWorkloadOverrides",summary="Replace workload overrides",tag="Platforms",
    params(("id"=Uuid,Path),("kind"=String,Path),("resourceId"=Uuid,Path)),request_body=ReplaceWorkloadOverrides,responses((status=204,description="Overrides saved"),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(crate) async fn replace_overrides(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath((platform, kind, id)): ApiPath<(Uuid, String, Uuid)>,
    headers: HeaderMap,
    input: Result<Json<ReplaceWorkloadOverrides>, JsonRejection>,
) -> HttpResult {
    let target = management_target(&state, &actor, platform, &kind, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    let can_edit = api_result(
        state.identity.platform_security_delegation_enabled().await,
        &headers,
    )?;
    if !can_edit && !actor.is_administrator() {
        return api_result(Err(ApiError::Forbidden), &headers);
    }
    if api_result(
        state
            .security
            .replace_overrides(
                target,
                actor.actor_id.value(),
                input.revision,
                input.overrides,
                input.reason.unwrap_or_default(),
                can_edit,
            )
            .await
            .map_err(error),
        &headers,
    )? {
        publish_runtime_change(
            &state,
            platform,
            "platform",
            "update",
            &platform.to_string(),
        );
    }
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}
