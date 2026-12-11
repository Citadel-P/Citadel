//! Evaluate normalized Docker configuration without retaining interpolated secrets.
use citadel_platforms::security::{PolicyMode, Protection, WorkloadAdmission, numeric_non_root};
use citadel_stacks::{LimitViolation, StackPolicyRule as Rule};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Assessment {
    pub findings: Vec<(String, Rule)>,
    pub truncated: bool,
}

pub(super) struct PolicyEvaluation<'a> {
    pub admission: &'a WorkloadAdmission,
    pub orchestration: super::StackOrchestrationMode,
    pub image_non_root: bool,
}

pub(super) fn evaluate(
    name: &str,
    service: &Value,
    volumes: &Value,
    networks: &Value,
    evaluation: PolicyEvaluation<'_>,
) -> Assessment {
    let PolicyEvaluation {
        admission,
        orchestration,
        image_non_root,
    } = evaluation;
    let policy = &admission.policy;
    if policy.mode == PolicyMode::Disabled {
        return Assessment::default();
    }
    let mut findings = Vec::new();
    let mut check = |rule, violated, field| {
        if violated && policy.protections.contains(&rule) {
            findings.push((name.to_owned(), field));
        }
    };
    let present = |v: &Value| match v {
        Value::Null => false,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        _ => true,
    };
    check(
        Protection::Privileged,
        service["privileged"] == true,
        Rule::Privileged,
    );
    for (field, privileged, user) in [
        ("post_start", Rule::PostStartPrivileged, Rule::PostStartUser),
        ("pre_stop", Rule::PreStopPrivileged, Rule::PreStopUser),
    ] {
        let hooks = service[field].as_array().into_iter().flatten();
        check(
            Protection::Privileged,
            hooks.clone().any(|h| h["privileged"] == true),
            privileged,
        );
        check(
            Protection::NonRoot,
            hooks
                .filter_map(|h| h.get("user"))
                .any(|u| !u.as_str().is_some_and(numeric_non_root)),
            user,
        );
    }
    let shares_namespace = |key: &str| {
        service[key].as_str().is_some_and(|mode| {
            mode == "host" || mode.starts_with("container:") || mode.starts_with("service:")
        })
    };
    let other_namespace = ["pid", "ipc", "uts", "userns_mode", "cgroup"]
        .into_iter()
        .any(shares_namespace);
    let host_namespace = other_namespace || shares_namespace("network_mode");
    let host_network = service["networks"]
        .as_object()
        .into_iter()
        .flatten()
        .any(|(key, _)| {
            let definition = &networks[key];
            let name = definition["name"]
                .as_str()
                .or_else(|| (definition["external"] == true).then_some(key.as_str()));
            name == Some("host") || definition["driver"] == "host"
        });
    for (field, remedy) in [
        ("pid", Rule::Pid),
        ("ipc", Rule::Ipc),
        ("uts", Rule::Uts),
        ("userns_mode", Rule::UserNamespace),
        ("cgroup", Rule::Cgroup),
        ("network_mode", Rule::NetworkMode),
    ] {
        check(Protection::HostNamespaces, shares_namespace(field), remedy);
    }
    check(
        Protection::HostNamespaces,
        orchestration == super::StackOrchestrationMode::DockerCompose
            && service["cgroup"] != "private"
            && !shares_namespace("cgroup"),
        Rule::UnverifiedCgroup,
    );
    check(Protection::HostNamespaces, host_network, Rule::HostNetwork);
    check(
        Protection::HostDevices,
        present(&service["devices"]),
        Rule::Devices,
    );
    for (value, reason) in [
        (&service["device_cgroup_rules"], Rule::DeviceRules),
        (&service["gpus"], Rule::Gpus),
        (
            &service["deploy"]["resources"]["reservations"]["devices"],
            Rule::DeviceReservations,
        ),
    ] {
        check(Protection::HostDevices, present(value), reason);
    }
    let mut host_storage = false;
    for m in service["volumes"].as_array().into_iter().flatten() {
        host_storage |= match m["type"].as_str() {
            Some("bind") => true,
            Some("tmpfs") => false,
            Some("volume") => m["source"].as_str().is_some_and(|name| {
                present(&volumes[name]["driver_opts"])
                    || volumes[name]["driver"]
                        .as_str()
                        .is_some_and(|driver| driver != "local")
            }),
            _ => true,
        };
    }
    check(Protection::HostStorage, host_storage, Rule::Volumes);
    check(
        Protection::HostStorage,
        present(&service["volumes_from"]),
        Rule::VolumesFrom,
    );
    check(
        Protection::AdditionalCapabilities,
        present(&service["cap_add"]),
        Rule::Capabilities,
    );
    let opts = service["security_opt"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let no_new = opts.clone().any(|o| {
        matches!(
            o,
            "no-new-privileges" | "no-new-privileges:true" | "no-new-privileges=true"
        )
    });
    check(
        Protection::NoNewPrivileges,
        !no_new || orchestration == super::StackOrchestrationMode::DockerSwarm,
        if orchestration == super::StackOrchestrationMode::DockerSwarm {
            Rule::SwarmNoNewPrivileges
        } else {
            Rule::NoNewPrivileges
        },
    );
    check(
        Protection::ConfinementOverride,
        opts.clone().any(|s| {
            !matches!(
                s,
                "no-new-privileges" | "no-new-privileges:true" | "no-new-privileges=true"
            )
        }),
        Rule::SecurityOptions,
    );
    check(
        Protection::ConfinementOverride,
        service["runtime"].as_str().is_some_and(|r| r != "runc"),
        Rule::Runtime,
    );
    check(
        Protection::ReadOnlyRoot,
        service["read_only"] != true,
        Rule::ReadOnly,
    );
    check(
        Protection::NonRoot,
        !service["user"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map_or(image_non_root, numeric_non_root),
        Rule::User,
    );
    let sysctls = &service["sysctls"];
    let unsafe_sysctl = if let Some(keys) = sysctls.as_object() {
        keys.keys().any(|key| {
            !matches!(
                key.as_str(),
                "net.ipv4.ip_unprivileged_port_start"
                    | "net.ipv4.ip_local_port_range"
                    | "net.ipv4.tcp_syncookies"
            ) || host_namespace
                || host_network
        })
    } else {
        present(sysctls)
    };
    check(
        Protection::UnsafeSysctls,
        unsafe_sysctl,
        if host_namespace || host_network {
            Rule::SharedSysctls
        } else {
            Rule::Sysctls
        },
    );
    let limits = &service["deploy"]["resources"]["limits"];
    // Both Compose and stack config normalize these fields, but use different scalar representations.
    let limit = |name: &str, legacy: &str| {
        if limits[name].is_null() {
            &service[legacy]
        } else {
            &limits[name]
        }
    };
    let cpus = limit("cpus", "cpus");
    let nanos = cpus
        .as_f64()
        .or_else(|| cpus.as_str()?.parse().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| (v * 1e9).round() as i64)
        .or_else(|| {
            if orchestration != super::StackOrchestrationMode::DockerCompose {
                return None;
            }
            let integer = |key: &str| {
                service[key]
                    .as_i64()
                    .or_else(|| service[key].as_str()?.parse().ok())
            };
            crate::containers::admission::quota_nanos(integer("cpu_quota"), integer("cpu_period"))
        });
    let memory = bytes(limit("memory", "mem_limit"));
    if policy.restrict_limits {
        if let Some(maximum) = policy.max_nano_cpus
            && let Some(violation) =
                LimitViolation::check(maximum, nanos, admission.support.cpu_cfs_quota)
        {
            findings.push((name.to_owned(), Rule::CpuLimit { maximum, violation }));
        }
        if let Some(maximum) = policy.max_memory_bytes
            && let Some(violation) =
                LimitViolation::check(maximum, memory, admission.support.memory_limit)
        {
            findings.push((name.to_owned(), Rule::MemoryLimit { maximum, violation }));
        }
    }
    Assessment {
        findings,
        truncated: false,
    }
}

fn bytes(v: &Value) -> Option<i64> {
    if let Some(bytes) = v.as_i64() {
        return Some(bytes);
    }
    let value = v.as_str()?.trim().to_ascii_lowercase();
    let index = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let multiplier = match &value[index..] {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1024,
        "m" | "mb" | "mib" => 1024 * 1024,
        "g" | "gb" | "gib" => 1024 * 1024 * 1024,
        _ => return None,
    };
    value[..index].parse::<i64>().ok()?.checked_mul(multiplier)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stacks::StackOrchestrationMode::{DockerCompose, DockerSwarm};
    use serde_json::json;

    #[test]
    fn host_network_checks_use_the_docker_network_name_or_driver() {
        let admission = WorkloadAdmission::default();
        for (key, definition, shares_host) in [
            ("host", json!({"driver": "bridge"}), false),
            (
                "host",
                json!({"name": "project_host", "driver": "bridge"}),
                false,
            ),
            (
                "host",
                json!({"external": true, "name": "shared_bridge"}),
                false,
            ),
            ("outside", json!({"external": true, "name": "host"}), true),
            ("host", json!({"external": true}), true),
            ("outside", json!({"driver": "host"}), true),
        ] {
            let service = json!({
                "networks": {(key): {}},
                "sysctls": {"net.ipv4.ip_unprivileged_port_start": "0"},
                "security_opt": ["no-new-privileges"]
            });
            let findings = evaluate(
                "web",
                &service,
                &Value::Null,
                &json!({(key): definition}),
                super::PolicyEvaluation {
                    admission: &admission,
                    orchestration: DockerCompose,
                    image_non_root: false,
                },
            )
            .findings;
            for field in ["networks:", "sysctls:"] {
                assert_eq!(
                    findings
                        .iter()
                        .any(|(_, rule)| rule.remedy().unwrap().starts_with(field)),
                    shares_host,
                    "{field} on {key} with {definition}"
                );
            }
        }
    }

    #[test]
    fn compose_findings_name_the_fields_without_disclosing_their_values() {
        let service = json!({
            "cgroup": "private","pid":"service:private-target", "runtime":"private-runtime",
            "device_cgroup_rules":["private-rule"], "post_start":[{"user":"private-user"}],
            "user":"1000", "security_opt":["no-new-privileges"]});
        let mut admission = WorkloadAdmission::default();
        admission.policy.protections.insert(Protection::NonRoot);
        let findings = evaluate(
            "web",
            &service,
            &Value::Null,
            &Value::Null,
            super::PolicyEvaluation {
                admission: &admission,
                orchestration: DockerCompose,
                image_non_root: false,
            },
        )
        .findings;
        assert_eq!(findings.len(), 4);
        for field in [
            "pid:",
            "runtime:",
            "device_cgroup_rules:",
            "post_start.user:",
        ] {
            assert!(
                findings
                    .iter()
                    .any(|(_, rule)| rule.remedy().unwrap().starts_with(field))
            );
        }
        assert!(
            findings
                .iter()
                .all(|(_, rule)| !rule.remedy().unwrap().contains("private-"))
        );
    }

    #[test]
    fn distinguishes_compose_hooks_and_the_swarm_converter() {
        let admission = WorkloadAdmission::default();
        let service = json!({"security_opt":["no-new-privileges:true"], "cgroup":"private"});
        let check = |service: &Value, mode| {
            evaluate(
                "web",
                service,
                &Value::Null,
                &Value::Null,
                PolicyEvaluation {
                    admission: &admission,
                    orchestration: mode,
                    image_non_root: false,
                },
            )
            .findings
        };
        assert!(check(&service, DockerCompose).is_empty());
        assert!(
            check(&service, DockerSwarm)
                .iter()
                .any(|(_, rule)| rule.remedy().unwrap().contains("cannot enforce"))
        );
        let mut service = service;
        service["post_start"] = json!([{"privileged":true}]);
        assert!(
            check(&service, DockerCompose)
                .iter()
                .any(|(_, rule)| rule.remedy().unwrap().contains("privileged execution"))
        );
    }
}

#[cfg(test)]
mod workload_protection_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compose_requires_explicit_private_cgroups_and_hides_rendered_limit_values() {
        let marker = 98_765_432;
        for mode in [PolicyMode::Evaluate, PolicyMode::Enforced] {
            let mut admission = WorkloadAdmission::default();
            admission.policy.mode = mode;
            admission.policy.restrict_limits = true;
            admission.policy.max_memory_bytes = Some(64 << 20);
            admission.support.memory_limit = Some(true);
            for (cgroup, expected) in [
                (None, Some(Rule::UnverifiedCgroup)),
                (Some("host"), Some(Rule::Cgroup)),
                (Some("private"), None),
            ] {
                let mut service =
                    json!({"mem_limit": marker, "security_opt": ["no-new-privileges:true"]});
                if let Some(value) = cgroup {
                    service["cgroup"] = json!(value);
                }
                let assessment = evaluate(
                    "api",
                    &service,
                    &Value::Null,
                    &Value::Null,
                    PolicyEvaluation {
                        admission: &admission,
                        orchestration: super::super::StackOrchestrationMode::DockerCompose,
                        image_non_root: false,
                    },
                );
                let cgroup = assessment
                    .findings
                    .iter()
                    .find(|(_, rule)| rule.id() == "Cgroup")
                    .map(|(_, rule)| rule);
                assert_eq!(cgroup, expected.as_ref());
                let (_, limit) = assessment
                    .findings
                    .iter()
                    .find(|(_, rule)| rule.id() == "MemoryLimit")
                    .unwrap();
                assert!(limit.message("api").unwrap().contains("64 MiB or less"));
                assert!(!limit.message("api").unwrap().contains(&marker.to_string()));
                assert!(
                    !serde_json::to_string(limit)
                        .unwrap()
                        .contains(&marker.to_string())
                );
            }
        }
    }

    #[test]
    fn host_devices_are_checked_for_each_service_using_the_resolved_policy() {
        let service = serde_json::json!({"devices": ["/dev/test:/dev/test"]});
        let mut admission = WorkloadAdmission::default();
        for enabled in [true, false] {
            if !enabled {
                admission
                    .policy
                    .protections
                    .remove(&Protection::HostDevices);
            }
            for name in ["web", "worker"] {
                let report = evaluate(
                    name,
                    &service,
                    &Value::Null,
                    &Value::Null,
                    PolicyEvaluation {
                        admission: &admission,
                        orchestration: super::super::StackOrchestrationMode::DockerCompose,
                        image_non_root: false,
                    },
                );
                assert_eq!(
                    report.findings.contains(&(name.into(), Rule::Devices)),
                    enabled
                );
            }
        }
    }
}
