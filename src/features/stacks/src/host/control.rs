use super::{BindEvidence, HostInstance, HostSpec, LinkIdentity, SourceCaller, Target};
use crate::StackAction;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub struct ControlClaim {
    pub stack: Uuid,
    pub caller: SourceCaller,
    pub target: Target,
    pub operation: Uuid,
    pub fence: Uuid,
    pub batch: ControlBatch,
}

/// Contains only the protected evidence of the approved IDs and their
/// installed mounts. A pending Compose file cannot retarget this command.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlBatch {
    pub admission: citadel_platforms::security::WorkloadAdmission,
    pub boot: Uuid,
    pub selection: HostSpec,
    pub link: LinkIdentity,
    pub daemon: String,
    pub action: StackAction,
    pub members: BTreeMap<String, HostInstance>,
    pub binds: Vec<BindEvidence>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlPermit {
    pub job: Uuid,
    pub fence: Uuid,
    pub permit: Uuid,
    pub expires: i64,
    pub platform: Uuid,
    pub id: String,
    pub batch: ControlBatch,
}
