//! Map stored container bindings and Swarm endpoints into the same bounded read model.
use citadel_primitives::workload_ports::{WorkloadPort, WorkloadPorts};
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_BINDINGS: usize = 100;

#[derive(Default)]
struct Ports(BTreeSet<WorkloadPort>);

impl Ports {
    fn insert(&mut self, service: Option<&str>, host: &str, target: &str) {
        let Some((number, protocol)) = target.split_once('/') else {
            return;
        };
        let (Ok(host_port), Ok(number)) = (host.parse::<u16>(), number.parse::<u16>()) else {
            return;
        };
        if host_port == 0 || number == 0 || self.0.len() > MAX_BINDINGS {
            return;
        }
        let protocol = protocol.to_ascii_lowercase();
        if matches!(protocol.as_str(), "tcp" | "udp" | "sctp") {
            self.0.insert(WorkloadPort {
                service: service.map(str::to_owned),
                host_port,
                container_port: format!("{number}/{protocol}"),
            });
        }
    }

    fn container(&mut self, service: Option<&str>, value: Value) {
        let Value::Object(ports) = citadel_docker::containers::ports::normalize(value) else {
            return;
        };
        for (target, bindings) in ports {
            if let Value::Array(bindings) = bindings {
                for binding in bindings {
                    if let Some(host) = binding["hostPort"].as_str() {
                        self.insert(service, host, &target);
                    }
                }
            }
        }
    }

    fn swarm(&mut self, service: Option<&str>, value: &Value) {
        if let Value::Array(ports) = value {
            for port in ports {
                if let Some((host, target)) = port.as_str().and_then(|s| s.split_once(':')) {
                    self.insert(service, host, target);
                }
            }
        }
    }

    fn finish(self) -> WorkloadPorts {
        WorkloadPorts {
            truncated: self.0.len() > MAX_BINDINGS,
            bindings: self.0.into_iter().take(MAX_BINDINGS).collect(),
        }
    }
}

pub(super) fn container(value: Option<Value>) -> WorkloadPorts {
    let mut ports = Ports::default();
    if let Some(value) = value {
        ports.container(None, value);
    }
    ports.finish()
}

pub(super) fn swarm(value: Option<Value>) -> WorkloadPorts {
    let mut ports = Ports::default();
    if let Some(value) = value {
        ports.swarm(None, &value);
    }
    ports.finish()
}

pub(super) fn stack(value: Option<Value>) -> WorkloadPorts {
    let mut ports = Ports::default();
    if let Some(Value::Array(rows)) = value {
        for mut row in rows {
            let bindings = row.get_mut("container").map(Value::take);
            let service = row["service"].as_str();
            if let Some(bindings) = bindings {
                ports.container(service, bindings);
            } else {
                ports.swarm(service, &row["swarm"]);
            }
            if ports.0.len() > MAX_BINDINGS {
                break;
            }
        }
    }
    ports.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ignores_exposed_only_ports_and_deduplicates_bind_addresses_and_replicas() {
        let bindings = json!({"80/tcp":[{"hostPort":"8080","hostIP":"::"},{"hostPort":"8080","hostIP":"0.0.0.0"},{"hostPort":"8081"}],"53/udp":null});
        let ports = stack(Some(json!([
            {"service":"web","container":bindings},
            {"service":"web","container":bindings},
            {"service":"dns","container":[{"PrivatePort":53,"PublicPort":5353,"Type":"udp"}]},
        ])));
        assert_eq!(ports.bindings.len(), 3);
        assert_eq!(ports.bindings[0].service.as_deref(), Some("dns"));
        assert_eq!(ports.bindings[0].container_port, "53/udp");
        assert_eq!(ports.bindings[2].host_port, 8081);
        assert!(!ports.truncated);
    }

    #[test]
    fn only_observed_nonzero_swarm_mappings_are_published() {
        let ports = swarm(Some(json!([
            "80/tcp",
            "0:443/tcp",
            "8080:80/tcp",
            "1:0/udp",
            "65536:1/tcp",
            "2:2/test",
            "malformed"
        ])));
        assert_eq!(
            ports.bindings,
            [WorkloadPort {
                service: None,
                host_port: 8080,
                container_port: "80/tcp".into()
            }]
        );
        let many: Vec<_> = (1..=MAX_BINDINGS + 1)
            .map(|p| format!("{p}:80/tcp"))
            .collect();
        let capped = swarm(Some(json!(many)));
        assert!(capped.truncated);
        assert_eq!(capped.bindings.len(), MAX_BINDINGS);
    }
}
