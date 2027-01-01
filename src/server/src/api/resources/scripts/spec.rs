pub use citadel_scripts::ScriptRunStatus;

#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub struct ScriptContract {
    /// Public input names mapped to string, boolean, number or string[].
    inputs: std::collections::BTreeMap<String, String>,
    /// Public outputs derived from the Script code. A conditional output may be absent.
    outputs: std::collections::BTreeMap<String, String>,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct ScriptContractSummary {
    #[serde(flatten)]
    #[schema(value_type = ScriptContract)]
    pub contract: citadel_scripts::ScriptContract,
    #[schema(required = false)]
    pub defaults: Vec<String>,
}
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, utoipa::ToSchema)]
pub enum ScriptRunTrigger {
    Manual,
    Test,
    Schedule,
    Webhook,
    Workflow,
}

#[derive(utoipa::ToSchema)]
#[serde(tag = "kind")]
#[allow(dead_code)]
pub enum ScriptExecutorSchema {
    Core,
    Agent {
        #[serde(rename = "agentId")]
        agent_id: uuid::Uuid,
    },
    Automatic,
}
