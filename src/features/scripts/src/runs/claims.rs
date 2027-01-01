/// Committed queue work, including stale runs recovered even when no run is claimable.
pub struct ScriptClaimResult {
    pub claim: Option<ScriptRunClaim>,
    pub recovered_scripts: Vec<uuid::Uuid>,
}

use crate::*;

#[derive(Debug, Clone)]
pub struct ScriptRunClaim {
    pub run: ScriptRun,
}

pub struct ScriptRunResult {
    pub outputs: ScriptValues,
    pub status: ScriptRunStatus,
    pub exit_code: Option<i32>,
    pub logs: String,
    pub error: Option<String>,
}

impl ScriptRunResult {
    /// Apply identical transport limits on Core and Agent. Check the decoded
    /// strings too, so JSON escaping cannot hide a run credential.
    pub fn decode_outputs(bytes: &[u8], token: &str) -> Option<ScriptValues> {
        use ScriptValueType::{Boolean, Number, String as Text, Strings};

        if bytes.is_empty() {
            return Some(Default::default());
        }
        if bytes.len() > crate::workspace::MAX_OUTPUT_BYTES {
            return None;
        }
        let values = serde_json::from_slice::<ScriptValues>(bytes).ok()?;
        let encoded = serde_json::to_string(&values).ok()?;
        if encoded.len() > crate::workspace::MAX_OUTPUT_BYTES
            || (!token.is_empty() && encoded.contains(token))
            || values.len() > 16
            || values.keys().any(|name| !public_field_name(name))
            || values.values().any(|value| {
                ![Boolean, Number, Text, Strings]
                    .iter()
                    .any(|kind| kind.accepts(value))
            })
        {
            return None;
        }
        Some(values)
    }

    pub(crate) fn success(exit_code: Option<i32>, logs: String) -> Self {
        Self {
            outputs: Default::default(),
            status: crate::ScriptRunStatus::Succeeded,
            exit_code,
            logs,
            error: None,
        }
    }
    pub(crate) fn failed(exit_code: Option<i32>, message: String) -> Self {
        Self {
            outputs: Default::default(),
            status: crate::ScriptRunStatus::Failed,
            exit_code,
            logs: message.clone(),
            error: Some(message),
        }
    }
    pub(crate) fn cancelled() -> Self {
        Self {
            outputs: Default::default(),
            status: crate::ScriptRunStatus::Cancelled,
            exit_code: None,
            logs: String::new(),
            error: Some("Script run was cancelled.".to_owned()),
        }
    }
    pub(crate) fn timed_out() -> Self {
        Self {
            outputs: Default::default(),
            status: crate::ScriptRunStatus::TimedOut,
            exit_code: None,
            logs: String::new(),
            error: Some("Script run timed out.".to_owned()),
        }
    }
}
