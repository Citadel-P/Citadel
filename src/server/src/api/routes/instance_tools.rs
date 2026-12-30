use super::instance::InstanceHttpState;
use crate::api::error::{ApiError, error_response, no_store};
use crate::api::{
    resource_access::{require_human, require_human_administrator},
    resources::instance::views::{CoreToolView, SopsAvailabilityView},
};
use crate::openapi::router::OpenApiRouterExt;
use axum::{
    Json,
    extract::{Extension, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use axum::{body::Body, http::Uri};
use citadel_identity::ActorPrincipal;
use citadel_instance::tools::{MAX_SOPS_BYTES, SopsChange};

pub(super) fn routes() -> utoipa_axum::router::OpenApiRouter<InstanceHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(inventory))
        .normalized_routes(utoipa_axum::routes!(availability))
        .normalized_routes(utoipa_axum::routes!(install))
        .normalized_routes(utoipa_axum::routes!(offline))
        .normalized_routes(utoipa_axum::routes!(remove))
}

#[utoipa::path(get, path="/api/v1/instance/tools", operation_id="getInstanceTools", tag="Instance", summary="List bundled and externally managed Core tools",
    responses((status=200,description="Success",body=[CoreToolView]),crate::openapi::errors::AccessErrors), security(("Bearer"=[])),
    extensions(("x-citadel-principal"=json!("administrator")),("x-citadel-public"=json!(false)),("x-citadel-setup-exempt"=json!(false))))]
async fn inventory(
    State(state): State<InstanceHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
) -> Response {
    if let Err(error) = require_human_administrator(principal) {
        return error_response(error, &headers);
    }
    match state.instance.tools() {
        Ok(tools) => no_store(
            Json(
                tools
                    .inventory()
                    .await
                    .into_iter()
                    .map(CoreToolView::from)
                    .collect::<Vec<_>>(),
            )
            .into_response(),
        ),
        Err(error) => error_response(error, &headers),
    }
}

#[utoipa::path(get, path="/api/v1/instance/tools/sops", operation_id="getSopsAvailability", tag="Instance", summary="Check whether Core can use SOPS",
    responses((status=200,description="Success",body=SopsAvailabilityView),crate::openapi::errors::AccessErrors), security(("Bearer"=[])),
    extensions(("x-citadel-principal"=json!("human")),("x-citadel-public"=json!(false)),("x-citadel-setup-exempt"=json!(false))))]
async fn availability(
    State(state): State<InstanceHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
) -> Response {
    let principal = match require_human(principal) {
        Ok(actor) => actor,
        Err(error) => return error_response(error, &headers),
    };
    match state.instance.tools() {
        Ok(tools) => no_store(
            Json(SopsAvailabilityView::new(
                tools.status().await,
                principal.is_administrator(),
            ))
            .into_response(),
        ),
        Err(error) => error_response(error, &headers),
    }
}

#[utoipa::path(post, path="/api/v1/instance/tools/sops/install", operation_id="installSops", tag="Instance", summary="Install the approved SOPS release from GitHub",
    responses((status=200,description="Success",body=SopsAvailabilityView),crate::openapi::errors::ResourceMutationErrors), security(("Bearer"=[])),
    extensions(("x-citadel-principal"=json!("administrator")),("x-citadel-public"=json!(false)),("x-citadel-setup-exempt"=json!(false))))]
async fn install(
    State(state): State<InstanceHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    uri: Uri,
    body: Body,
) -> Response {
    mutate(state, principal, headers, uri, body, SopsChange::Install).await
}

#[utoipa::path(post, path="/api/v1/instance/tools/sops/offline", operation_id="installOfflineSops", tag="Instance", summary="Install the approved raw SOPS binary offline",
    request_body(content=String,content_type="application/octet-stream"),
    responses((status=200,description="Success",body=SopsAvailabilityView),crate::openapi::errors::ResourceMutationErrors), security(("Bearer"=[])),
    extensions(("x-citadel-principal"=json!("administrator")),("x-citadel-public"=json!(false)),("x-citadel-setup-exempt"=json!(false))))]
async fn offline(
    State(state): State<InstanceHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    uri: Uri,
    body: Body,
) -> Response {
    mutate(
        state,
        principal,
        headers,
        uri,
        body,
        SopsChange::Offline(Vec::new()),
    )
    .await
}

#[utoipa::path(post, path="/api/v1/instance/tools/sops/remove", operation_id="removeSops", tag="Instance", summary="Remove unused SOPS from Core",
    responses((status=200,description="Success",body=SopsAvailabilityView),crate::openapi::errors::ResourceMutationErrors), security(("Bearer"=[])),
    extensions(("x-citadel-principal"=json!("administrator")),("x-citadel-public"=json!(false)),("x-citadel-setup-exempt"=json!(false))))]
async fn remove(
    State(state): State<InstanceHttpState>,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    uri: Uri,
    body: Body,
) -> Response {
    mutate(state, principal, headers, uri, body, SopsChange::Remove).await
}

async fn mutate(
    state: InstanceHttpState,
    principal: Option<Extension<ActorPrincipal>>,
    headers: HeaderMap,
    uri: Uri,
    body: Body,
    mut action: SopsChange,
) -> Response {
    let result = async {
        let principal = require_human_administrator(principal)?;
        let tools = state.instance.tools()?;
        tools.authorize(&principal).await?;
        let offline = matches!(action, SopsChange::Offline(_));
        if uri.query().is_some()
            || (offline
                && headers
                    .get(axum::http::header::CONTENT_TYPE)
                    .is_none_or(|value| value != "application/octet-stream"))
        {
            return Err(ApiError::Validation(
                "Choose the raw SOPS binary without additional parameters.".into(),
            ));
        }
        // A raw binary exceeds the normal JSON budget. Bound concurrent transfer
        // memory and read it into one allocation after authorization.
        static UPLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _transfer =
            if offline {
                Some(UPLOAD.try_lock().map_err(|_| {
                    ApiError::Conflict("Another SOPS upload is in progress.".into())
                })?)
            } else {
                None
            };
        tokio::time::timeout(
            std::time::Duration::from_secs(90),
            read_payload(body, &mut action),
        )
        .await
        .map_err(|_| ApiError::Validation("SOPS transfer timed out.".into()))??;
        let status = tools.change(&principal, action).await?;
        Ok(SopsAvailabilityView::new(status, true))
    }
    .await;
    match result {
        Ok(view) => no_store(Json(view).into_response()),
        Err(error) => error_response(error, &headers),
    }
}

async fn read_payload(body: Body, action: &mut SopsChange) -> Result<(), ApiError> {
    use futures_util::StreamExt;
    let invalid = || ApiError::Validation("Unexpected or oversized request body.".into());
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| invalid())?;
        if chunk.is_empty() {
            continue;
        }
        let SopsChange::Offline(bytes) = action else {
            return Err(invalid());
        };
        if chunk.len() > MAX_SOPS_BYTES - bytes.len() {
            return Err(invalid());
        }
        if bytes.is_empty() {
            bytes.reserve_exact(MAX_SOPS_BYTES)
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_offline_accepts_an_upload_and_preserves_binary_bytes() {
        for mut action in [SopsChange::Install, SopsChange::Remove] {
            assert!(
                read_payload(Body::from(r#"{"url":"elsewhere"}"#), &mut action)
                    .await
                    .is_err()
            );
            assert!(read_payload(Body::empty(), &mut action).await.is_ok());
        }
        let mut action = SopsChange::Offline(vec![]);
        assert!(
            read_payload(Body::from(vec![0, 255, 1]), &mut action)
                .await
                .is_ok()
        );
        assert!(matches!(action,SopsChange::Offline(bytes) if bytes==[0,255,1]));
    }
}
