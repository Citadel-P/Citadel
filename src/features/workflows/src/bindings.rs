//! A binding is either a whole JSON literal or a single named output.
//! No expressions execute and no values are substituted into Script source.
use crate::{Definition, Node, Plan, WorkflowError as Error, WorkflowLink};
use citadel_primitives::parameters::{ParameterType, ParameterValues, public_field_name};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Borrowed from an authorized resource during planning. Default values stay
/// with the resource and are applied under its version check at admission.
#[derive(Clone, Copy)]
pub(crate) struct StepContract<'a> {
    pub inputs: &'a BTreeMap<String, ParameterType>,
    pub defaults: &'a BTreeSet<String>,
    pub outputs: &'a BTreeMap<String, ParameterType>,
}

fn reference(value: &Value) -> Result<Option<(&str, &str)>, Error> {
    let Some(text) = value.as_str().filter(|v| v.contains("${{")) else {
        return Ok(None);
    };
    let (id, field) = text
        .strip_prefix("${{")
        .and_then(|v| v.strip_suffix("}}"))
        .and_then(|v| v.trim().strip_prefix("steps."))
        .and_then(|v| v.split_once(".outputs."))
        .filter(|(_, field)| public_field_name(field))
        .ok_or(Error::Invalid(
            "Use one step output reference as the entire input value.",
        ))?;
    Ok(Some((id, field)))
}

impl WorkflowLink {
    pub(crate) fn validate_inputs(
        &self,
        node: Node,
        prior: &[Self],
        ancestors: u32,
    ) -> Result<usize, Error> {
        if self.inputs.is_empty() {
            return Ok(0);
        }
        if !node.accepts_inputs() || self.inputs.len() > 16 {
            return Err(Error::Invalid(
                "Use up to 16 inputs on a step that supports them.",
            ));
        }
        let bytes = serde_json::to_vec(&self.inputs)
            .expect("JSON input values")
            .len();
        if bytes > 8192 {
            return Err(Error::Invalid("Limit input settings to 8 KiB per step."));
        }
        for (name, value) in &self.inputs {
            if !public_field_name(name) {
                return Err(Error::Invalid("Use public input names only."));
            }
            if let Some((id, _)) = reference(value)?
                && !prior
                    .iter()
                    .enumerate()
                    .any(|(i, link)| link.id == id && ancestors & (1 << i) != 0)
            {
                return Err(Error::Invalid(
                    "Only connected upstream steps can supply inputs.",
                ));
            }
        }
        Ok(bytes)
    }
}

impl Definition {
    pub(crate) fn validate_bindings(
        &self,
        contracts: &[Option<StepContract<'_>>],
    ) -> Result<(), Error> {
        let links = self.links();
        for (i, node) in self.nodes.iter().enumerate() {
            if !node.accepts_inputs() {
                continue;
            }
            let target = contracts.get(i).copied().flatten().ok_or(Error::NotFound)?;
            let settings = &links[i].inputs;
            if settings.keys().any(|key| !target.inputs.contains_key(key)) {
                return Err(Error::Invalid(
                    "This step does not declare this input. Review the step settings.",
                ));
            }
            for (name, ty) in target.inputs {
                let Some(value) = settings.get(name) else {
                    if target.defaults.contains(name) {
                        continue;
                    }
                    return Err(Error::Invalid(
                        "Provide every required input or set a default.",
                    ));
                };
                if let Some((id, field)) = reference(value)? {
                    let source = links[..i]
                        .iter()
                        .position(|link| link.id == id)
                        .and_then(|j| {
                            self.nodes[j]
                                .step()
                                .output_type(field)
                                .or_else(|| contracts[j]?.outputs.get(field).copied())
                        });
                    if source != Some(*ty) {
                        return Err(Error::Invalid(
                            "Choose an existing upstream output of the same type as the input.",
                        ));
                    }
                } else if !ty.accepts(value) {
                    return Err(Error::Invalid(
                        "The input must be a public value of its declared type.",
                    ));
                }
            }
        }
        Ok(())
    }
}

impl Plan {
    /// Resolve from the frozen plan only. The native claim stores these arguments
    /// together with the child ID so recovery never re-resolves an admitted step.
    pub(crate) fn step_inputs(&self, index: usize) -> Option<ParameterValues> {
        if self.definition.graph.is_empty() {
            return Some(ParameterValues::new());
        }
        let link = self.definition.graph.get(index)?;
        let mut inputs = ParameterValues::new();
        for (key, value) in &link.inputs {
            let resolved = if let Some((id, field)) = reference(value).ok()? {
                let (producer, state) = self
                    .definition
                    .nodes
                    .get(..index)?
                    .iter()
                    .zip(self.steps.get(..index)?)
                    .find(|(_, step)| step.id == id)?;
                state
                    .output
                    .as_ref()?
                    .field(producer.step(), state.status, field)?
            } else {
                value.clone()
            };
            inputs.insert(key.clone(), resolved);
        }
        Some(inputs)
    }
}
