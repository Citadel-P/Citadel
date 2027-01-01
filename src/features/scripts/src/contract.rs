//! Public, bounded values which may cross Script and workflow boundaries.
use crate::ScriptError;
pub use citadel_primitives::parameters::{
    ParameterType as ScriptValueType, ParameterValues as ScriptValues, public_field_name,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptContract {
    #[serde(default)]
    pub inputs: BTreeMap<String, ScriptValueType>,
    #[serde(default)]
    pub outputs: BTreeMap<String, ScriptValueType>,
}

impl ScriptContract {
    pub fn is_empty(&self) -> bool {
        self.inputs.is_empty() && self.outputs.is_empty()
    }

    pub fn validate(&self, defaults: &Value, scheduled: bool) -> Result<(), ScriptError> {
        if self.inputs.len() > 16 || self.outputs.len() > 16 {
            return Err(ScriptError::Validation(
                "Declare at most 16 inputs and 16 outputs.".into(),
            ));
        }
        if self
            .inputs
            .keys()
            .chain(self.outputs.keys())
            .any(|name| !public_field_name(name))
            || self
                .outputs
                .keys()
                .any(|s| matches!(s.as_str(), "kind" | "exitCode" | "scriptRunId"))
        {
            return Err(ScriptError::Validation("Use public field names of up to 64 letters, digits or underscores starting with a letter. Output names kind, exitCode and scriptRunId are reserved.".into()));
        }
        self.check_args(defaults, scheduled)
    }

    fn check_args(&self, args: &Value, required: bool) -> Result<(), ScriptError> {
        let map = args.as_object().ok_or_else(|| {
            ScriptError::Validation("Script arguments must be a JSON object.".into())
        })?;
        if args.to_string().len() > 64 * 1024 {
            return Err(ScriptError::Validation(
                "Script arguments exceed 64 KiB.".into(),
            ));
        }
        if self.inputs.is_empty() {
            return Ok(());
        }
        if map
            .iter()
            .any(|(key, value)| !self.inputs.get(key).is_some_and(|ty| ty.accepts(value)))
        {
            return Err(ScriptError::Validation(
                "Use only declared Script inputs with matching public values.".into(),
            ));
        }
        if required && let Some(key) = self.inputs.keys().find(|k| !map.contains_key(*k)) {
            return Err(ScriptError::Validation(format!(
                "Supply the required Script input {key}."
            )));
        }
        Ok(())
    }

    /// Workflows can only override declared inputs. A free-form Script
    /// runs with its saved JSON object, including nested values.
    pub fn workflow_arguments(
        &self,
        defaults: Value,
        supplied: &Value,
    ) -> Result<Value, ScriptError> {
        if self.inputs.is_empty() {
            if !supplied.as_object().is_some_and(|map| map.is_empty()) {
                return Err(ScriptError::Validation(
                    "The Script declares no inputs.".into(),
                ));
            }
            self.check_args(&defaults, true)?;
            return Ok(defaults);
        }
        self.arguments(defaults, supplied)
    }

    pub fn arguments(&self, mut defaults: Value, supplied: &Value) -> Result<Value, ScriptError> {
        if self.inputs.is_empty() {
            self.check_args(supplied, true)?;
            return Ok(supplied.clone());
        }
        let Some(map) = defaults.as_object_mut() else {
            return Err(ScriptError::Validation("Invalid Script defaults.".into()));
        };
        let values = supplied.as_object().ok_or_else(|| {
            ScriptError::Validation("Script arguments must be a JSON object.".into())
        })?;
        map.extend(values.clone());
        self.check_args(&defaults, true)?;
        Ok(defaults)
    }

    /// Calls in branches and helpers may never run. A downstream binding
    /// requires the actual value, not just its name in the saved contract.
    pub fn validate_outputs(&self, outputs: &ScriptValues) -> Result<(), String> {
        if outputs.len() > 16
            || !serde_json::to_vec(outputs)
                .is_ok_and(|b| b.len() <= crate::workspace::MAX_OUTPUT_BYTES)
        {
            return Err("Script outputs exceed the size or count limit.".into());
        }
        for (name, value) in outputs {
            let Some(ty) = self.outputs.get(name) else {
                return Err("Unexpected Script output. Use a direct run.setOutput call with a literal name.".into());
            };
            if !ty.accepts(value) {
                return Err(format!(
                    "Output “{name}” must be a public {} value.",
                    match ty {
                        ScriptValueType::String => "string",
                        ScriptValueType::Number => "number",
                        ScriptValueType::Boolean => "boolean",
                        ScriptValueType::Strings => "string[]",
                    }
                ));
            }
        }
        Ok(())
    }
}
