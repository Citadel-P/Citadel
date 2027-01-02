use crate::*;

#[derive(Debug, Clone)]
pub struct BuildRun {
    pub id: Uuid,
    pub build_project_id: Uuid,
    pub project_name_snapshot: String,
    pub git_repository_id: Uuid,
    pub git_repository_name_snapshot: String,
    pub platform_snapshot: BuildPlatformSnapshot,
    pub branch: String,
    pub resolved_commit_sha: Option<String>,
    pub context_path: String,
    pub dockerfile_path: String,
    pub target: Option<String>,
    pub registry_id: Option<Uuid>,
    pub registry_host: String,
    pub image_repository: String,
    pub image_references: Vec<String>,
    pub trigger: String,
    pub status: BuildRunStatus,
    pub image_digest: Option<String>,
    pub timeout_seconds: i32,
    pub queued_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub exit_code: Option<i32>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub triggered_by_actor_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct BuildClaim {
    /// Verified from the linked workflow run, never from a queue request.
    pub community_workflow: bool,
    pub git_association_version: i64,
    /// Durable ownership token, replaced whenever this run is claimed again.
    pub attempt_id: Uuid,
    pub project: BuildProject,
    pub run: BuildRun,
}

#[derive(Debug, Clone)]
pub struct BuildExecutionResult {
    pub status: BuildRunStatus,
    pub exit_code: Option<i32>,
    pub image_digest: Option<String>,
    pub resolved_commit_sha: Option<String>,
    pub image_references: Vec<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub logs: Vec<BuildLog>,
}

#[derive(Debug, Clone)]
pub struct BuildLog {
    pub stream: String,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildPlatformSnapshot {
    pub id: Option<Uuid>,
    pub name: Option<String>,
    pub address: Option<String>,
    pub builder_kind: Option<String>,
    pub build_agent_pool_id: Option<Uuid>,
}

/// Scope of a committed change to Build state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildChange {
    ProjectRuns(uuid::Uuid),
    Resync,
}

impl BuildChange {
    /// A claim pass emits at most one hint, even when recovery spans many projects.
    pub fn include_project(change: &mut Option<Self>, project: Uuid) {
        *change = Some(match *change {
            None => Self::ProjectRuns(project),
            Some(Self::ProjectRuns(current)) if current == project => Self::ProjectRuns(project),
            Some(_) => Self::Resync,
        });
    }
}

#[derive(Default)]
pub struct BuildClaimOutcome {
    pub claim: Option<BuildClaim>,
    pub change: Option<BuildChange>,
}
