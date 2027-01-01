use crate::api::error::{ApiError, HttpResult, api_result, no_store};
use crate::api::request_validation::{ApiPath, ApiQuery, invalid_json};
use crate::api::resources::workflows::{
    PatchWorkflowMetadataInput, SaveWorkflowDefinitionInput, StartWorkflowInput,
    WorkflowCatalogQuery, WorkflowDefinitionView, WorkflowRunView, WorkflowRunsQuery,
    WorkflowSummaryView,
};
use crate::openapi::router::OpenApiRouterExt;
use axum::{
    Json, Router,
    extract::{Extension, RawQuery, State, rejection::JsonRejection},
    http::HeaderMap,
    response::IntoResponse,
};
use citadel_identity::ActorPrincipal;
use citadel_workflows::{Targets, WorkflowError, WorkflowService};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct WorkflowsHttpState {
    pub workflows: Arc<WorkflowService>,
}
pub fn router(state: WorkflowsHttpState) -> Router {
    documented_routes().split_for_parts().0.with_state(state)
}

pub(crate) fn documented_routes() -> utoipa_axum::router::OpenApiRouter<WorkflowsHttpState> {
    utoipa_axum::router::OpenApiRouter::new()
        .normalized_routes(utoipa_axum::routes!(list_workflow_definitions))
        .normalized_routes(utoipa_axum::routes!(get_workflow_definition))
        .normalized_routes(utoipa_axum::routes!(update_workflow_metadata))
        .normalized_routes(utoipa_axum::routes!(save_workflow_definition))
        .normalized_routes(utoipa_axum::routes!(delete_workflow_definition))
        .normalized_routes(utoipa_axum::routes!(list_workflow_runs))
        .normalized_routes(utoipa_axum::routes!(start_workflow))
        .normalized_routes(utoipa_axum::routes!(cancel_workflow))
}

fn actor(
    p: Option<Extension<ActorPrincipal>>,
    h: &HeaderMap,
) -> HttpResult<citadel_primitives::ActorId> {
    api_result(
        p.map(|Extension(p)| p.actor_id)
            .ok_or(ApiError::Unauthenticated),
        h,
    )
}
fn result<T>(r: Result<T, WorkflowError>, h: &HeaderMap) -> HttpResult<T> {
    api_result(
        r.map_err(|e| match e {
            WorkflowError::Forbidden => ApiError::Forbidden,
            WorkflowError::Invalid(m) => ApiError::Validation(m.into()),
            WorkflowError::Conflict | WorkflowError::Changed | WorkflowError::NotCancellable => {
                ApiError::Conflict(e.to_string())
            }
            WorkflowError::NotFound => ApiError::NotFound,
            WorkflowError::Storage(_) => ApiError::internal(e),
        }),
        h,
    )
}

#[utoipa::path(
    get,
    path = "/api/v1/workflows/runs",
    tag = "Workflows",
    security(("Bearer" = [])),
    operation_id = "listWorkflowRuns",
    params(WorkflowRunsQuery),
    responses((status=200,description="Recent runs for the current actor",body=Vec<WorkflowRunView>),crate::openapi::errors::AccessErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list_workflow_runs(
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    ApiQuery(query): ApiQuery<WorkflowRunsQuery>,
    h: HeaderMap,
) -> HttpResult {
    let actor = actor(p, &h)?;
    let rows = result(
        s.workflows
            .list(
                actor,
                query.run_id,
                query.active_stack_id,
                query.definition_id,
                query.summary.unwrap_or(false),
            )
            .await,
        &h,
    )?;
    Ok(no_store(
        Json(
            rows.into_iter()
                .map(WorkflowRunView::from)
                .collect::<Vec<_>>(),
        )
        .into_response(),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/runs",
    tag = "Workflows",
    security(("Bearer" = [])),
    operation_id = "startWorkflow",
    request_body = StartWorkflowInput,
    responses((status=200,description="Manual run accepted",body=WorkflowRunView),crate::openapi::errors::ResourceMutationErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn start_workflow(
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    h: HeaderMap,
    input: Result<Json<StartWorkflowInput>, JsonRejection>,
) -> HttpResult {
    let actor = actor(p, &h)?;
    let Json(i) = api_result(input.map_err(invalid_json), &h)?;
    let (stack_version, policy_version) = match (
        i.stack_id,
        i.backup_policy_id,
        i.stack_version,
        i.backup_policy_version,
    ) {
        (Some(_), Some(_), Some(s), Some(p)) => (s, p),
        (None, None, None, None) => (0, 0),
        _ => {
            return result(
                Err(WorkflowError::Invalid(
                    "Supply both Stack and backup policy IDs and versions, or omit all four.",
                )),
                &h,
            );
        }
    };
    let run = result(
        s.workflows
            .start(
                actor,
                i.request_id,
                Targets {
                    stack: i.stack_id,
                    policy: i.backup_policy_id,
                    rules: citadel_workflows::OutcomeRules {
                        success: i.success_rule_id,
                        failure: i.failure_rule_id,
                        cancellation: i.cancellation_rule_id,
                        unconfirmed: i.unconfirmed_rule_id,
                    },
                },
                stack_version,
                policy_version,
                i.workflow.map(|v| (v.id, v.version)),
            )
            .await,
        &h,
    )?;
    Ok(no_store(Json(WorkflowRunView::from(run)).into_response()))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/runs/{id}/cancel",
    tag = "Workflows",
    security(("Bearer" = [])),
    operation_id = "cancelWorkflow",
    params(("id"=Uuid,Path)),
    responses((status=200,description="Cancellation requested",body=WorkflowRunView),crate::openapi::errors::ResourceMutationErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn cancel_workflow(
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    ApiPath(id): ApiPath<Uuid>,
    h: HeaderMap,
) -> HttpResult {
    let actor = actor(p, &h)?;
    let run = result(s.workflows.cancel(actor, id).await, &h)?;
    Ok(no_store(Json(WorkflowRunView::from(run)).into_response()))
}

#[utoipa::path(
    get,path="/api/v1/workflows/definitions",tag="Workflows",security(("Bearer"=[])),
    operation_id="listWorkflowDefinitions",
    params(WorkflowCatalogQuery,("tags" = Option<Vec<String>>, Query, description = "Repeat to match all tag names, case-insensitively. An unknown name matches no resources.")),
    responses((status=200,description="List personal workflow definitions",body=Vec<WorkflowSummaryView>),crate::openapi::errors::AccessErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn list_workflow_definitions(
    RawQuery(query): RawQuery,
    ApiQuery(scope): ApiQuery<WorkflowCatalogQuery>,
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    h: HeaderMap,
) -> HttpResult {
    let actor = actor(p, &h)?;
    let tags = api_result(
        crate::api::request_validation::parse_tag_filters(query.as_deref()),
        &h,
    )?;
    let rows = result(
        s.workflows
            .definitions(
                actor,
                &tags,
                scope.stack_id,
                scope.deployment_id,
                scope.script_id,
                scope.backup_policy_id,
            )
            .await,
        &h,
    )?;
    Ok(no_store(
        Json(
            rows.into_iter()
                .map(WorkflowSummaryView::from)
                .collect::<Vec<_>>(),
        )
        .into_response(),
    ))
}

#[utoipa::path(
    get,path="/api/v1/workflows/definitions/{id}",tag="Workflows",security(("Bearer"=[])),
    operation_id="getWorkflowDefinition",params(("id"=Uuid,Path)),
    responses((status=200,description="Get personal workflow definition",body=WorkflowDefinitionView),crate::openapi::errors::ResourceMutationErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn get_workflow_definition(
    ApiPath(id): ApiPath<Uuid>,
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    h: HeaderMap,
) -> HttpResult {
    let actor = actor(p, &h)?;
    let saved = result(s.workflows.definition(actor, id).await, &h)?;
    Ok(no_store(
        Json(WorkflowDefinitionView::from(saved)).into_response(),
    ))
}

#[utoipa::path(
    patch,path="/api/v1/workflows/definitions/{id}",tag="Workflows",security(("Bearer"=[])),
    operation_id="updateWorkflowMetadata",params(("id"=Uuid,Path)),request_body=PatchWorkflowMetadataInput,
    responses((status=200,description="Update personal workflow metadata",body=WorkflowDefinitionView),crate::openapi::errors::ResourceMutationErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn update_workflow_metadata(
    ApiPath(id): ApiPath<Uuid>,
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    h: HeaderMap,
    input: Result<Json<PatchWorkflowMetadataInput>, JsonRejection>,
) -> HttpResult {
    let actor = actor(p, &h)?;
    let Json(input) = api_result(input.map_err(invalid_json), &h)?;
    let saved = result(
        s.workflows.update_metadata(actor, id, input.into()).await,
        &h,
    )?;
    Ok(no_store(
        Json(WorkflowDefinitionView::from(saved)).into_response(),
    ))
}

#[utoipa::path(
    put,path="/api/v1/workflows/definitions",tag="Workflows",security(("Bearer"=[])),
    operation_id="saveWorkflowDefinition",request_body=SaveWorkflowDefinitionInput,
    responses((status=200,description="Save personal workflow definition",body=WorkflowDefinitionView),crate::openapi::errors::ResourceMutationErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn save_workflow_definition(
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    h: HeaderMap,
    input: Result<Json<SaveWorkflowDefinitionInput>, JsonRejection>,
) -> HttpResult {
    let actor = actor(p, &h)?;
    let Json(input) = api_result(input.map_err(invalid_json), &h)?;
    let saved = result(s.workflows.save_definition(actor, input.into()).await, &h)?;
    Ok(no_store(
        Json(WorkflowDefinitionView::from(saved)).into_response(),
    ))
}

#[utoipa::path(
    delete,path="/api/v1/workflows/definitions/{id}/{version}",tag="Workflows",security(("Bearer"=[])),
    operation_id="deleteWorkflowDefinition",params(("id"=Uuid,Path),("version"=i64,Path)),
    responses((status=200,description="Delete personal workflow definition",body=bool),crate::openapi::errors::ResourceMutationErrors),
    extensions(("x-citadel-principal" = json!("actor")), ("x-citadel-public" = json!(false)), ("x-citadel-setup-exempt" = json!(false)))
)]
async fn delete_workflow_definition(
    State(s): State<WorkflowsHttpState>,
    p: Option<Extension<ActorPrincipal>>,
    h: HeaderMap,
    ApiPath((id, version)): ApiPath<(Uuid, i64)>,
) -> HttpResult {
    let actor = actor(p, &h)?;
    result(s.workflows.delete_definition(actor, id, version).await, &h)?;
    Ok(no_store(Json(true).into_response()))
}
