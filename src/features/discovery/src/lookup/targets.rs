use super::LookupError;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub enum TargetKind {
    Deployment,
    DeploymentAction,
    StackAction,
    Platform,
    ContainerAction,
    Script,
    GitSync,
    Build,
}

pub struct TargetQuery {
    pub kind: TargetKind,
    pub platform_id: Option<Uuid>,
    pub search: String,
    pub offset: u32,
    pub references: Vec<String>,
}

impl TargetQuery {
    pub const PAGE: i64 = 20;
    // Saved graph and edited YAML can each reference 32 steps and an event source.
    pub const MAX_REFERENCES: usize = 66;
    pub fn validate(&self) -> Result<(), LookupError> {
        if self.search.len() > 256
            || self.references.len() > Self::MAX_REFERENCES
            || self
                .references
                .iter()
                .any(|r| r.is_empty() || r.len() > 256)
            || (!self.references.is_empty() && (!self.search.is_empty() || self.offset != 0))
        {
            return Err(LookupError::Validation(
                "Invalid target search or reference list.".into(),
            ));
        }
        // An existing graph can span platforms. Only exact inventory UUIDs
        // can be resolved across them. Browsing always requires a platform.
        if matches!(self.kind, TargetKind::ContainerAction)
            && self.platform_id.is_none()
            && (self.references.is_empty()
                || self.references.iter().any(|r| Uuid::parse_str(r).is_err()))
        {
            return Err(LookupError::Validation(
                "Choose a Platform before searching for Containers.".into(),
            ));
        }
        Ok(())
    }
}

pub struct Target {
    pub id: Uuid,
    pub name: String,
    pub platform_id: Option<Uuid>,
    pub platform_name: Option<String>,
    pub default_branch: Option<String>,
    pub builder_kind: Option<String>,
    /// Last observed resource state, latest run status, or default branch sync status.
    pub status: Option<String>,
    /// Completion time of the latest run or time of the default branch check, when available.
    pub status_at: Option<chrono::DateTime<chrono::Utc>>,
    pub contract: Option<citadel_scripts::ScriptContract>,
    pub defaults: Vec<String>,
}
