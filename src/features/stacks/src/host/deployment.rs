use super::{Capture, HostProject, SourceCaller, Target};
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Serialize)]
pub struct DeployRequest {
    pub stack: Uuid,
    pub rollback: Option<Uuid>,
    pub operation: Uuid,
    pub review: Option<Uuid>,
}
impl DeployRequest {
    pub fn purpose(self) -> &'static str {
        if self.rollback.is_some() {
            "Rollback"
        } else {
            "Apply"
        }
    }
}
pub struct HostAttempt {
    pub observed_ids: Option<Vec<String>>,
    pub executor: Option<String>,
    pub id: Uuid,
    pub requested_by: Uuid,
    pub claimed_at: i64,
    pub action: String,
    pub command: Option<String>,
    pub verification: Option<String>,
    pub decision: Option<String>,
    pub release: Option<Uuid>,
    pub current: bool,
    pub blocked: bool,
}

pub struct DeployReview {
    pub expires_at: Option<i64>,
    pub review: Option<Uuid>,
    pub operation: Uuid,
    pub changes: Vec<String>,
    pub outcome: Option<String>,
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct HostValues(pub std::collections::BTreeMap<String, String>);
impl Drop for HostValues {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        for value in self.0.values_mut() {
            value.zeroize();
        }
    }
}
pub struct DeploymentClaim {
    pub registry: Option<(Uuid, i64, bool)>,
    pub links: Vec<citadel_primitives::file_binding::FileBinding>,
    pub binding_evidence: citadel_primitives::environment::BindingEvidence,
    pub caller: SourceCaller,
    pub request: DeployRequest,
    pub id: Uuid,
    pub fence: Uuid,
    pub version: i64,
    pub target: Target,
    pub source: Capture,
}
impl DeploymentClaim {
    pub fn private_snapshot(&self) -> Result<Capture, crate::StackError> {
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(&self.source)
                .map_err(|_| crate::StackError::ProjectIdentityChanged)?,
        );
        serde_json::from_slice(&bytes).map_err(|_| crate::StackError::ProjectIdentityChanged)
    }
}
pub enum Deployment {
    Review(DeployReview),
    Claimed(Box<DeploymentClaim>),
}
pub struct DeployPermit {
    pub values: HostValues,
    pub id: Uuid,
    pub expires: i64,
}
#[derive(Clone)]
pub enum DeploymentResult {
    Rejected,
    ExecutorRejected,
    Finished {
        success: bool,
        verified: bool,
        observed: Box<HostProject>,
    },
    Unknown,
}

/// The executor requires Linux descriptor, mount and Unix peer evidence.
/// Installation, platform, actor and link authorization are checked separately.
pub const HOST_INTEGRATION: bool = cfg!(target_os = "linux");
pub(crate) fn require_integration() -> Result<(), crate::StackError> {
    if HOST_INTEGRATION {
        Ok(())
    } else {
        Err(crate::StackError::Conflict(
            "This executor has no verified Host lifecycle support.".into(),
        ))
    }
}
