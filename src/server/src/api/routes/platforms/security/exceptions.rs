use super::*;
use crate::api::resources::platforms::limit_exceptions::*;
use citadel_platforms::security::{ExceptionChange, ExceptionKind, LimitAllowance};

pub(super) fn workload_kind(kind: &str, headers: &HeaderMap) -> HttpResult<ResourceType> {
    match kind {
        "Deployment" => Ok(ResourceType::Deployment),
        "Stack" => Ok(ResourceType::Stack),
        "SwarmService" => Ok(ResourceType::SwarmService),
        _ => api_result(Err(ApiError::NotFound), headers),
    }
}

#[utoipa::path(get,path="/api/v1/platforms/{id}/security/exceptions",operation_id="listPlatformExceptionWorkloads",summary="List platform exception workloads",tag="Platforms",
    params(("id"=Uuid,Path)),responses((status=200,description="Visible workloads with active exceptions",body=PlatformExceptionWorkloads),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(crate) async fn exception_workloads(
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
    let revision = api_result(
        state.security.read_policy(platform).await.map_err(error),
        &headers,
    )?
    .revision;
    let rows = api_result(
        state
            .security
            .exception_workloads(platform, actor.actor_id, actor.is_administrator())
            .await
            .map_err(error),
        &headers,
    )?;
    Ok(no_store(
        Json(PlatformExceptionWorkloads {
            revision,
            items: rows
                .into_iter()
                .map(|row| WorkloadExceptionSummaryView {
                    id: row.id,
                    name: row.name,
                    kind: format!("{:?}", row.kind),
                    expires_at: row.expires_at,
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

#[utoipa::path(get,path="/api/v1/platforms/{id}/security/workloads/{kind}/{resourceId}/exceptions",operation_id="listWorkloadLimitExceptions",summary="List workload exceptions",tag="Platforms",
    params(("id"=Uuid,Path),("kind"=String,Path),("resourceId"=Uuid,Path)),responses((status=200,description="Active and recent workload exceptions",body=WorkloadLimitExceptions),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(crate) async fn list_limit_exceptions(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath((platform, kind, id)): ApiPath<(Uuid, String, Uuid)>,
    headers: HeaderMap,
) -> HttpResult {
    let target = management_target(&state, &actor, platform, &kind, id, &headers).await?;
    let stored = api_result(
        state
            .security
            .workload_policy(platform, target.kind, id)
            .await
            .map_err(error),
        &headers,
    )?;
    let records = api_result(
        state
            .security
            .limit_exceptions(target, actor.actor_id.value(), true)
            .await
            .map_err(error),
        &headers,
    )?;
    let requests = api_result(
        state.security.host_requests(target).await.map_err(error),
        &headers,
    )?;
    let can_delegate = api_result(
        state.identity.platform_security_delegation_enabled().await,
        &headers,
    )?;
    Ok(no_store(
        Json(WorkloadLimitExceptions {
            revision: stored.revision,
            can_delegate,
            requests: requests.into_iter().map(Into::into).collect(),
            items: records.into_iter().map(Into::into).collect(),
        })
        .into_response(),
    ))
}
#[utoipa::path(post,path="/api/v1/platforms/{id}/security/workloads/{kind}/{resourceId}/exceptions",operation_id="grantWorkloadLimitException",summary="Grant workload exception",tag="Platforms",
    params(("id"=Uuid,Path),("kind"=String,Path),("resourceId"=Uuid,Path)),request_body=GrantLimitException,responses((status=204,description="Exception granted"),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(crate) async fn grant_limit_exception(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath((platform, kind, id)): ApiPath<(Uuid, String, Uuid)>,
    headers: HeaderMap,
    input: Result<Json<GrantLimitException>, JsonRejection>,
) -> HttpResult {
    let target = management_target(&state, &actor, platform, &kind, id, &headers).await?;
    let Json(input) = api_result(input.map_err(invalid_json), &headers)?;
    match (&input.scope, input.principal) {
        (ExceptionScope::AuthorizedWorkloadExecutions, None) => {}
        (ExceptionScope::SelectedPrincipal, Some(_)) => {
            if !api_result(
                state.identity.platform_security_delegation_enabled().await,
                &headers,
            )? {
                return api_result(Err(ApiError::Forbidden), &headers);
            }
        }
        _ => {
            return api_result(
                Err(ApiError::Validation(
                    "Choose a user or team only for selected-principal scope.".into(),
                )),
                &headers,
            );
        }
    }
    let metric: ExceptionKind = input.metric.into();
    let host_request = match (metric, input.fingerprint.as_deref()) {
        (
            ExceptionKind::HostNetwork | ExceptionKind::HostDevice | ExceptionKind::HostPath,
            Some(token),
        ) => {
            let requests = api_result(
                state.security.host_requests(target).await.map_err(error),
                &headers,
            )?;
            Some(api_result(
                requests
                    .into_iter()
                    .find(|r| {
                        r.metric == metric && r.fingerprint == token && r.service == input.service
                    })
                    .ok_or_else(|| {
                        ApiError::Validation(
                            "Select a request from the latest workload check.".into(),
                        )
                    }),
                &headers,
            )?)
        }
        (ExceptionKind::Cpu | ExceptionKind::Memory, None) => None,
        _ => {
            return api_result(
                Err(ApiError::Validation(
                    "Select a matching exception type and request.".into(),
                )),
                &headers,
            );
        }
    };
    let allowance = LimitAllowance {
        metric,
        host_request,
        maximum: input.maximum,
        service: input.service,
        expires_at: input.expires_at,
    };
    api_result(
        state
            .security
            .change_exception(
                target,
                actor.actor_id.value(),
                input.revision,
                ExceptionChange::Grant {
                    allowance: Box::new(allowance),
                    principal: input.principal,
                    reason: input.reason,
                },
            )
            .await
            .map_err(error),
        &headers,
    )?;
    publish_runtime_change(
        &state,
        platform,
        "platform",
        "update",
        &platform.to_string(),
    );
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}
#[utoipa::path(delete,path="/api/v1/platforms/{id}/security/workloads/{kind}/{resourceId}/exceptions/{exceptionId}",operation_id="revokeWorkloadLimitException",summary="Revoke workload exception",tag="Platforms",
    params(("id"=Uuid,Path),("kind"=String,Path),("resourceId"=Uuid,Path),("exceptionId"=Uuid,Path),("revision"=i64,Query)),responses((status=204,description="Exception revoked"),crate::openapi::errors::ResourceErrors),
    security(("Bearer"=[])),extensions(("x-citadel-principal"=json!("actor")),("x-citadel-public"=json!(true)),("x-citadel-setup-exempt"=json!(false))))]
pub(crate) async fn revoke_limit_exception(
    State(state): State<PlatformsHttpState>,
    AuthenticatedActor(actor): AuthenticatedActor,
    ApiPath((platform, kind, id, exception)): ApiPath<(Uuid, String, Uuid, Uuid)>,
    ApiQuery(input): ApiQuery<RevokeLimitException>,
    headers: HeaderMap,
) -> HttpResult {
    let target = management_target(&state, &actor, platform, &kind, id, &headers).await?;
    api_result(
        state
            .security
            .change_exception(
                target,
                actor.actor_id.value(),
                input.revision,
                ExceptionChange::Revoke(exception),
            )
            .await
            .map_err(error),
        &headers,
    )?;
    publish_runtime_change(
        &state,
        platform,
        "platform",
        "update",
        &platform.to_string(),
    );
    Ok(no_store(StatusCode::NO_CONTENT.into_response()))
}
