//! Private file responses shared by the single-file workload editors.
use crate::api::{
    error::{ApiError, HttpResult, api_result, no_store},
    resources::bindings::views::{WorkloadSopsFile, WorkloadSopsReview},
};
use axum::{Json, http::HeaderMap, response::IntoResponse};
use citadel_identity::{ActorPrincipal, IdentityService};
use citadel_primitives::{PermissionLevel, PermissionPolicy, ResourceType};
use uuid::Uuid;

pub(super) fn require_personal(
    identity: &IdentityService,
    principal: &ActorPrincipal,
    script: bool,
    headers: &HeaderMap,
) -> HttpResult<()> {
    if !principal.is_human() || script || identity.is_shared_user(principal.subject_id) {
        return api_result(Err(ApiError::Forbidden), headers);
    }
    Ok(())
}

pub(super) async fn preview<P: PermissionPolicy>(
    identity: &IdentityService,
    principal: &ActorPrincipal,
    id: Uuid,
    revision: Uuid,
    (platform, content): (Uuid, String),
    headers: &HeaderMap,
) -> HttpResult {
    api_result(
        identity
            .authorize_resource(
                principal,
                ResourceType::Platform,
                platform,
                PermissionLevel::Read,
                None,
            )
            .await,
        headers,
    )?;
    api_result(identity.require_resource::<P>(principal, id).await, headers)?;
    Ok(no_store(
        Json(WorkloadSopsFile { revision, content }).into_response(),
    ))
}

pub(super) async fn review<P: PermissionPolicy>(
    identity: &IdentityService,
    principal: &ActorPrincipal,
    id: Uuid,
    (names, material_revision): (Vec<String>, i64),
    headers: &HeaderMap,
) -> HttpResult {
    // Recheck the grant after provider I/O before disclosing the verified key names.
    api_result(identity.require_resource::<P>(principal, id).await, headers)?;
    Ok(no_store(
        Json(WorkloadSopsReview {
            names,
            material_revision,
        })
        .into_response(),
    ))
}
