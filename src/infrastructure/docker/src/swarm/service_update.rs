//! Scale and Force Update operate on the inspected Service. Rebuilding the
//! task from desired settings would publish unrelated pending edits.
use crate::client::DockerError;
use serde_json::{Value, json};

// Scale and Force Update send the live environment without resolving the file
// again. Only the Docker client sees that template on both Core and Agent.
pub(crate) fn mutation_result(
    spec: &Value,
    mut result: Result<Value, DockerError>,
) -> Result<Value, DockerError> {
    if super::inspection::protected_service(spec) {
        match &mut result {
            Ok(response)
                if response["Warnings"]
                    .as_array()
                    .is_some_and(|w| !w.is_empty()) =>
            {
                response["Warnings"] = json!([
                    "Docker returned warnings. Details are hidden for this protected Service."
                ]);
            }
            Err(DockerError::Api { message, .. }) => {
                *message =
                    "Docker returned an error. Details are hidden for this protected Service."
                        .into();
            }
            _ => {}
        }
    }
    result
}

/// Service labels are not inherited by task containers. Mirror the protection
/// marker on full applies only. Scale and force update retain the live task.
pub fn sync_task_protection(mut spec: Value) -> Value {
    use citadel_primitives::SOPS_ENV_LABEL;
    let protected = spec["Labels"][SOPS_ENV_LABEL] == "true";
    let container = &mut spec["TaskTemplate"]["ContainerSpec"];
    if protected {
        container["Labels"][SOPS_ENV_LABEL] = json!("true");
    } else if let Some(labels) = container.get_mut("Labels").and_then(Value::as_object_mut) {
        labels.remove(SOPS_ENV_LABEL);
    }
    spec
}

pub fn update_live(
    mut spec: Value,
    owner: &str,
    operation: &str,
    replicas: Option<i32>,
) -> Result<Value, &'static str> {
    if owner.is_empty()
        || operation.is_empty()
        || spec["Labels"]["com.citadel.service-id"].as_str() != Some(owner)
        || !spec["TaskTemplate"]["ContainerSpec"].is_object()
    {
        return Err("Cannot verify the managed Service. Apply the Service first.");
    }
    if let Some(count) = replicas {
        if count < 0 || !spec["Mode"]["Replicated"].is_object() {
            return Err("Scaling requires a replicated Service and a non-negative replica count.");
        }
        spec["Mode"]["Replicated"]["Replicas"] = json!(count);
    } else {
        let force = match spec["TaskTemplate"].get("ForceUpdate") {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|n| *n >= 0)
                .ok_or("Invalid ForceUpdate counter.")?,
        };
        spec["TaskTemplate"]["ForceUpdate"] = json!(
            force
                .checked_add(1)
                .ok_or("ForceUpdate counter overflow.")?
        );
    }
    spec["Labels"]["com.citadel.operation-id"] = json!(operation);
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_operations_keep_docker_status_and_hide_protected_diagnostics() {
        let live = json!({
            "Labels":{"com.citadel.service-id":"app"},
            "Mode":{"Replicated":{"Replicas":1}},
            "TaskTemplate":{"ContainerSpec":{
                "Labels":{(citadel_primitives::SOPS_ENV_LABEL):"true"},
                "Env":["TOKEN=private"]
            }}
        });
        let response = json!({"ID":"app","Warnings":["TOKEN=private"]});
        for replicas in [None, Some(2)] {
            let spec = update_live(live.clone(), "app", "op", replicas).unwrap();
            let result = mutation_result(&spec, Ok(response.clone())).unwrap();
            assert_eq!(result["ID"], "app");
            assert!(!result["Warnings"].as_array().unwrap().is_empty());
            assert!(!result.to_string().contains("private"));
            let status = reqwest::StatusCode::CONFLICT;
            let error = DockerError::Api {
                status,
                message: "TOKEN=private".into(),
            };
            let error = mutation_result(&spec, Err(error)).unwrap_err();
            assert!(!error.to_string().contains("private"));
            assert!(matches!(error, DockerError::Api { status: actual, .. } if actual == status));
        }
        assert_eq!(
            mutation_result(&json!({}), Ok(response.clone())).unwrap(),
            response
        );
    }
    #[test]
    fn scale_and_force_keep_the_live_task_and_both_config_references() {
        let live = json!({
            "Labels":{"com.citadel.service-id":"app"},
            "Mode":{"Replicated":{"Replicas":2}},
            "TaskTemplate":{"ForceUpdate":7,"ContainerSpec":{
                "Image":"app:v1","Configs":[{"ConfigID":"managed-v1"},{"ConfigID":"external"}]
            }}
        });
        let scaled = update_live(live.clone(), "app", "scale", Some(0)).unwrap();
        assert_eq!(scaled["Mode"]["Replicated"]["Replicas"], 0);
        assert_eq!(scaled["TaskTemplate"], live["TaskTemplate"]);
        let forced = update_live(scaled, "app", "force", None).unwrap();
        assert_eq!(forced["Mode"]["Replicated"]["Replicas"], 0);
        assert_eq!(forced["TaskTemplate"]["ForceUpdate"], 8);
        assert_eq!(
            forced["TaskTemplate"]["ContainerSpec"],
            live["TaskTemplate"]["ContainerSpec"]
        );
        assert!(update_live(live, "other", "scale", Some(1)).is_err());
    }
}
