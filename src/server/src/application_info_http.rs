use crate::{
    api::error::{error_response, no_store},
    openapi::router::OpenApiRouterExt,
};
use axum::{
    Json, Router,
    extract::Extension,
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use citadel_identity::{ActorPrincipal, IdentityError};
use serde::Serialize;

const NAME: &str = "Citadel";

const VERSION: &str = env!("CITADEL_BUILD_VERSION");

const INFORMATIONAL_VERSION: &str = env!("CITADEL_BUILD_INFORMATIONAL_VERSION");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationInfoView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_update: Option<crate::api::resources::updates::AvailableUpdate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_agent_updates: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_database_update: Option<String>,
    pub name: &'static str,
    pub version: &'static str,
    pub informational_version: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_execution: Option<ScriptExecutionDefaults>,
    pub realtime_transport: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptExecutionDefaults {
    pub default_timeout_seconds: i32,
    pub maximum_timeout_seconds: i32,
}

pub fn router(
    updates: citadel_updates::ReleaseCheckService,
    installer: Option<citadel_updates::UpdateInstallService>,
    scripts: citadel_scripts::ScriptOptions,
) -> Router {
    documented_routes()
        .split_for_parts()
        .0
        .layer(Extension(updates))
        .layer(Extension(installer))
        .layer(Extension(scripts))
}

#[utoipa::path(
    get,
    path = "/api/v1/application/info",
    operation_id = "getApplicationInfo",
    tag = "Application",
    summary = "Get application information",
    responses(
        (status = 200, description = "Success", body = crate::application_info_http::ApplicationInfoView, content_type = "application/json"),
        crate::openapi::errors::AccessErrors
    ),
    security(("Bearer" = [])),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_application_info(
    principal: Option<Extension<ActorPrincipal>>,
    Extension(updates): Extension<citadel_updates::ReleaseCheckService>,
    Extension(installer): Extension<Option<citadel_updates::UpdateInstallService>>,
    Extension(scripts): Extension<citadel_scripts::ScriptOptions>,
    headers: HeaderMap,
) -> Response {
    let Some(Extension(principal)) = principal else {
        return error_response(IdentityError::Unauthenticated, &headers);
    };
    let mut info = application_info();
    info.script_execution = Some(ScriptExecutionDefaults {
        default_timeout_seconds: scripts.default_timeout_seconds,
        maximum_timeout_seconds: scripts.max_timeout_seconds,
    });
    if principal.is_administrator() {
        info.available_update = updates.available().map(Into::into);
        info.available_agent_updates = updates.available_agent_updates().await;
        if let Some(installer) = installer.filter(|service| service.registered()) {
            info.available_database_update = installer
                .database_update(&tokio_util::sync::CancellationToken::new())
                .await
                .ok()
                .flatten()
                .map(|plan| plan.target_display());
        }
    }
    no_store(Json(info).into_response())
}

#[must_use]
pub const fn application_info() -> ApplicationInfoView {
    ApplicationInfoView {
        available_update: None,
        available_agent_updates: None,
        available_database_update: None,
        script_execution: None,
        name: NAME,
        version: VERSION,
        informational_version: INFORMATIONAL_VERSION,
        realtime_transport: "WebSocketV1",
    }
}

pub(crate) fn documented_routes() -> utoipa_axum::router::OpenApiRouter<()> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(get_application_info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_info_exposes_each_embedded_version_independently() {
        let info = application_info();
        assert_eq!(info.name, "Citadel");
        assert!(!info.version.is_empty());
        assert!(!info.informational_version.is_empty());
        assert_eq!(info.realtime_transport, "WebSocketV1");
        assert_eq!(info.version, env!("CITADEL_BUILD_VERSION"));
        assert_eq!(
            info.informational_version,
            env!("CITADEL_BUILD_INFORMATIONAL_VERSION")
        );
    }
}
