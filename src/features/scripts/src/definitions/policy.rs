use crate::*;

/// Retained configuration can be edited or disabled after license expiry;
/// selecting Automatic placement requires the entitlement.
pub fn changes_paid_configuration(
    current: Option<&Script>,
    proposed: &ScriptConfiguration,
) -> bool {
    if matches!(proposed.executor, ScriptExecutor::Automatic)
        && current.is_none_or(|script| script.executor != proposed.executor)
    {
        return true;
    }
    let webhook = proposed
        .webhook
        .as_ref()
        .is_some_and(|config| config.enabled);
    let Some(current) = current else {
        return webhook;
    };
    proposed.enabled && webhook && (!current.enabled || proposed.webhook != current.webhook)
}
