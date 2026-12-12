//! Scale and Force Update operate on the inspected Service. Rebuilding the
//! task from desired settings would publish unrelated pending edits.
use serde_json::{Value, json};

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
