use serde_json::{Value, json};

/// Only used for Citadel's trusted global node Agent service. An empty socket
/// volume on a node without the optional integration still lets the Agent start.
pub fn node_agent_mounts(state_volume: &str, env: &[String]) -> Vec<Value> {
    let mut mounts = vec![
        json!({"Type":"bind","Source":"/var/run/docker.sock","Target":"/var/run/docker.sock","ReadOnly":false}),
        json!({"Type":"volume","Source":state_volume,"Target":"/app/data","ReadOnly":false}),
        json!({"Type":"tmpfs","Target":"/tmp","ReadOnly":false,"TmpfsOptions":{"SizeBytes":67108864,"Mode":448}}),
    ];
    if env
        .iter()
        .any(|entry| entry == citadel_platforms::node_agents::setup::NODE_AGENT_PACKAGEKIT_ENV)
    {
        mounts.push(json!({"Type":"volume","Source":format!("{state_volume}_packagekit"),"Target":"/run/citadel-packagekit","ReadOnly":true,"VolumeOptions":{"NoCopy":true,"Labels":{"com.citadel.system":"true"}}}));
    }
    mounts
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_bus_requires_explicit_opt_in_and_is_node_local() {
        assert_eq!(node_agent_mounts("state", &[]).len(), 3);
        let mounts = node_agent_mounts(
            "state",
            &[citadel_platforms::node_agents::setup::NODE_AGENT_PACKAGEKIT_ENV.into()],
        );
        assert_eq!(mounts.len(), 4);
        assert_eq!(mounts[3]["Source"], "state_packagekit");
        assert_eq!(mounts[3]["ReadOnly"], true);
        assert_eq!(
            mounts[3]["VolumeOptions"]["Labels"]["com.citadel.system"],
            "true"
        );
    }
}
