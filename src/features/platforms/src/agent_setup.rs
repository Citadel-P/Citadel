use serde::Serialize;
use std::collections::BTreeMap;

/// Shared by the generated Direct and Edge Platform Agent install commands.
pub const STACK_ROOTS: &str = r#"[{"id":"default","hostPath":"/srv/citadel/stacks","executorPath":"/mnt/stack-roots/default","access":"readWrite"}]"#;
pub const STACK_MOUNT: &str = "  -v /srv/citadel/stacks:/mnt/stack-roots/default:rw";

/// Public installation instructions. The signing private key never enters this model.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSetupInstructions {
    pub agent_id: uuid::Uuid,
    pub hub_public_key: String,
    pub environment: BTreeMap<String, String>,
    pub agent_image: String,
    pub docker_run_command: String,
    pub requires_tls: bool,
}

impl AgentSetupInstructions {
    pub fn new(hub_public_key: String, agent_image: String, requires_tls: bool) -> Self {
        Self::for_agent(
            hub_public_key,
            agent_image,
            requires_tls,
            uuid::Uuid::now_v7(),
        )
    }

    pub fn for_agent(
        hub_public_key: String,
        agent_image: String,
        requires_tls: bool,
        agent_id: uuid::Uuid,
    ) -> Self {
        Self::for_target(
            hub_public_key,
            agent_image,
            requires_tls,
            crate::management::DirectTarget {
                id: agent_id,
                pool: false,
            },
            false,
        )
    }
    pub fn for_target(
        hub_public_key: String,
        agent_image: String,
        requires_tls: bool,
        target: crate::management::DirectTarget,
        bound: bool,
    ) -> Self {
        let agent_id = target.id;
        let requires_tls = requires_tls || bound;
        let mut environment =
            BTreeMap::from([("CITADEL_CORE_PUBLIC_KEY".into(), hub_public_key.clone())]);
        environment.insert("CITADEL_AGENT_ID".into(), agent_id.to_string());
        if requires_tls {
            environment.extend([
                ("CITADEL_AGENT_TLS_MODE".into(), "Direct".into()),
                (
                    "CITADEL_AGENT_TLS_CERTIFICATE_PATH".into(),
                    "/etc/citadel/tls/agent-fullchain.pem".into(),
                ),
                (
                    "CITADEL_AGENT_TLS_PRIVATE_KEY_PATH".into(),
                    "/etc/citadel/tls/agent-key.pem".into(),
                ),
            ]);
        }
        let mut lines = vec![
            "docker run -d".to_owned(),
            "  --name citadel-agent".into(),
            "  --restart=always".into(),
            "  --label com.citadel.system=true".into(),
            "  --label com.citadel.system-role=agent".into(),
            "  -p 9000:9000".into(),
            "  -v /var/run/docker.sock:/var/run/docker.sock".into(),
            "  -v /:/host:ro".into(),
        ];
        if !target.pool {
            environment.insert("CITADEL_STACK_HOST_ROOTS".into(), STACK_ROOTS.into());
            lines.push(STACK_MOUNT.into());
        }
        if requires_tls {
            lines.push("  -v /path/to/agent-tls:/etc/citadel/tls:ro".into());
        }
        if bound {
            environment.insert(
                "CITADEL_DIRECT_IDENTITY_FILE".into(),
                "/etc/citadel/identity/direct.key".into(),
            );
            environment.insert("CITADEL_DIRECT_TARGET_KIND".into(), target.kind().into());
            lines.push("  -v /path/to/agent-identity:/etc/citadel/identity:ro".into());
        }
        for (key, value) in &environment {
            lines.push(format!("  -e {key}=\"{}\"", quote(value)));
        }
        lines.push(format!("  \"{}\"", quote(&agent_image)));
        let docker_run_command = lines.join(" \\\n");
        Self {
            agent_id,
            hub_public_key,
            environment,
            agent_image,
            docker_run_command,
            requires_tls,
        }
    }
}

fn quote(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_agents_do_not_receive_host_stack_storage() {
        let setup = AgentSetupInstructions::for_target(
            "public-key".into(),
            "image".into(),
            false,
            crate::management::DirectTarget {
                id: uuid::Uuid::now_v7(),
                pool: true,
            },
            false,
        );
        assert!(!setup.environment.contains_key("CITADEL_STACK_HOST_ROOTS"));
        assert!(!setup.docker_run_command.contains(STACK_MOUNT));
    }

    // Ports GetAgentSetupTests.Handle_ShouldReturnRegularAgentSetupWithoutPrivateKeyMaterial.
    #[test]
    fn regular_agent_setup_preserves_the_dotnet_ui_contract() {
        let setup = AgentSetupInstructions::new(
            "public-key".into(),
            "registry.example.com/citadel-agent:1.2.3".into(),
            false,
        );
        assert_eq!(setup.environment["CITADEL_CORE_PUBLIC_KEY"], "public-key");
        assert!(!setup.requires_tls);
        assert_eq!(setup.environment["CITADEL_STACK_HOST_ROOTS"], STACK_ROOTS);
        assert!(setup.docker_run_command.contains(STACK_MOUNT));
        for expected in [
            "-p 9000:9000",
            "-v /var/run/docker.sock:/var/run/docker.sock",
            "-v /:/host:ro",
            "-e CITADEL_CORE_PUBLIC_KEY=\"public-key\"",
        ] {
            assert!(setup.docker_run_command.contains(expected));
        }
        for excluded in [
            "PRIVATE_KEY=",
            "BEGIN PRIVATE KEY",
            "CITADEL_EDGE_ENROLLMENT_TOKEN",
            "CITADEL_AGENT_TLS_MODE",
        ] {
            assert!(!setup.docker_run_command.contains(excluded));
        }
        let json = serde_json::to_value(&setup).unwrap();
        for key in [
            "hubPublicKey",
            "environment",
            "agentImage",
            "dockerRunCommand",
            "requiresTls",
        ] {
            assert!(json.get(key).is_some());
        }
    }

    #[test]
    fn tls_setup_includes_certificate_paths_but_not_certificate_contents() {
        let setup =
            AgentSetupInstructions::new("public-key".into(), "citadel-agent:1.2.3".into(), true);
        assert!(setup.requires_tls);
        assert_eq!(setup.environment["CITADEL_AGENT_TLS_MODE"], "Direct");
        assert!(
            setup
                .docker_run_command
                .contains("-v /path/to/agent-tls:/etc/citadel/tls:ro")
        );
        assert!(!setup.docker_run_command.contains("BEGIN PRIVATE KEY"));
    }
}
