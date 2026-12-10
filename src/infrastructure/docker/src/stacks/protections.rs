//! Evaluate normalized Docker configuration without retaining interpolated secrets.
use citadel_platforms::security::{PolicyMode, Protection, WorkloadAdmission, numeric_non_root};
use citadel_stacks::{LimitViolation, StackPolicyRule as Rule};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Assessment {
    pub findings: Vec<(String, Rule)>,
    pub truncated: bool,
    pub valid_until: Option<chrono::DateTime<chrono::Utc>>,
    pub used_exception: bool,
    pub requests: Vec<citadel_platforms::security::HostRequest>,
}

pub(super) struct PolicyEvaluation<'a> {
    pub admission: &'a WorkloadAdmission,
    pub orchestration: super::StackOrchestrationMode,
    pub image_non_root: bool,
    pub literal_service: Option<&'a Value>,
}

fn literal_read_only(mount: &Value) -> Option<bool> {
    match mount.get("read_only") {
        None => Some(false),
        Some(Value::Bool(value)) => Some(*value),
        Some(Value::String(value)) => match value.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "y" => Some(true),
            "false" | "no" | "off" | "n" => Some(false),
            _ => None,
        },
        _ => None,
    }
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
        literal_service,
    } = evaluation;
    let policy = admission.effective_policy(Some(name), chrono::Utc::now());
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
    let mut requests = Vec::new();
    let mut used_host_exception = false;
    let mut unverified_review = false;
    let has_volume = service["volumes_from"]
        .as_array()
        .is_some_and(|sources| !sources.is_empty())
        || service["volumes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|mount| mount["type"] == "volume");
    let mut approved = |rule: Protection, metric, access: &str| {
        if orchestration != super::StackOrchestrationMode::DockerCompose
            || !policy.protections.contains(&rule)
            || !service["build"].is_null()
            || present(&service["configs"])
            || present(&service["secrets"])
            || !service["image"]
                .as_str()
                .is_some_and(|image| image.contains("@sha256:"))
        {
            return false;
        }
        let image = service["image"].as_str().unwrap_or_default();
        let verified = literal_service.is_some_and(|literal| {
            literal["image"].as_str() == Some(image)
                && match metric {
                    citadel_platforms::security::ExceptionKind::HostNetwork => {
                        literal["network_mode"] == "host"
                    }
                    citadel_platforms::security::ExceptionKind::HostDevice => {
                        single_device(&literal["devices"]).as_deref() == Some(access)
                    }
                    citadel_platforms::security::ExceptionKind::HostPath => literal["volumes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|mount| {
                            mount["type"] == "bind"
                                && mount["source"]
                                    .as_str()
                                    .zip(mount["target"].as_str())
                                    .is_some_and(|(source, target)| {
                                        literal_read_only(mount).is_some_and(|read_only| {
                                            citadel_platforms::security::bind_access(
                                                source, target, read_only,
                                            ) == access
                                        })
                                    })
                        }),
                    _ => false,
                }
        });
        if !verified {
            unverified_review |= admission.review_key.is_some();
            return false;
        }
        let mut config = service.clone();
        if let Some(labels) = config["labels"].as_object_mut() {
            labels.remove("com.citadel.release-id");
        }
        let Some(request) =
            admission.host_request(metric, Some(name), access, image, &config, has_volume)
        else {
            return false;
        };
        let allowed = admission.approves_host_request(&request);
        requests.push(request);
        used_host_exception |= allowed;
        allowed
    };
    use citadel_platforms::security::ExceptionKind;
    let network_allowed = service["network_mode"] == "host"
        && !other_namespace
        && !host_network
        && approved(
            Protection::HostNamespaces,
            ExceptionKind::HostNetwork,
            "Host networking",
        );
    for (field, remedy) in [
        ("pid", Rule::Pid),
        ("ipc", Rule::Ipc),
        ("uts", Rule::Uts),
        ("userns_mode", Rule::UserNamespace),
        ("cgroup", Rule::Cgroup),
        ("network_mode", Rule::NetworkMode),
    ] {
        check(
            Protection::HostNamespaces,
            shares_namespace(field) && !network_allowed,
            remedy,
        );
    }
    check(
        Protection::HostNamespaces,
        orchestration == super::StackOrchestrationMode::DockerCompose
            && service["cgroup"] != "private"
            && !shares_namespace("cgroup"),
        Rule::UnverifiedCgroup,
    );
    check(Protection::HostNamespaces, host_network, Rule::HostNetwork);
    let other_devices = present(&service["device_cgroup_rules"])
        || present(&service["gpus"])
        || present(&service["deploy"]["resources"]["reservations"]["devices"]);
    let device_allowed = !other_devices
        && orchestration == super::StackOrchestrationMode::DockerCompose
        && single_device(&service["devices"]).is_some_and(|access| {
            approved(Protection::HostDevices, ExceptionKind::HostDevice, &access)
        });
    check(
        Protection::HostDevices,
        present(&service["devices"]) && !device_allowed,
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
            Some("bind") => match (m["source"].as_str(), m["target"].as_str()) {
                (Some(source), Some(target)) => !approved(
                    Protection::HostStorage,
                    ExceptionKind::HostPath,
                    &citadel_platforms::security::bind_access(
                        source,
                        target,
                        m["read_only"] == true,
                    ),
                ),
                _ => true,
            },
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
    if unverified_review {
        findings.push((name.to_owned(), Rule::UnverifiedHostRequest));
    }
    Assessment {
        valid_until: admission.required_grant_deadline(Some(name), nanos, memory, &requests),
        findings,
        truncated: false,
        requests,
        used_exception: used_host_exception
            || policy.uses_raised_limit(&admission.policy, nanos, memory, &admission.support),
    }
}

// Docker defaults an omitted device permission set to rwm. Include the effective
// permissions in the scope the operator reviews.
fn single_device(devices: &Value) -> Option<String> {
    let [device] = devices.as_array()?.as_slice() else {
        return None;
    };
    let (source, target, permissions) = if let Some(short) = device.as_str() {
        let mut parts = short.split(':');
        let source = parts.next()?;
        let result = (
            source,
            parts.next().unwrap_or(source),
            parts.next().unwrap_or("rwm"),
        );
        if parts.next().is_some() {
            return None;
        }
        result
    } else {
        (
            device["source"].as_str()?,
            device["target"].as_str()?,
            device["permissions"].as_str().unwrap_or("rwm"),
        )
    };
    let valid_path = |p: &str| {
        p.strip_prefix("/dev/").is_some_and(|suffix| {
            p.len() <= 255
                && suffix.split('/').all(|c| {
                    !c.is_empty()
                        && c != "."
                        && c != ".."
                        && c.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                })
        })
    };
    let supported = [
        "/dev/dri/renderD",
        "/dev/ttyUSB",
        "/dev/ttyACM",
        "/dev/video",
    ]
    .into_iter()
    .any(|prefix| {
        source
            .strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    if !supported
        || !valid_path(source)
        || !valid_path(target)
        || permissions.is_empty()
        || permissions.len() > 3
        || !permissions.bytes().all(|b| b"rwm".contains(&b))
    {
        return None;
    }
    Some(format!("{source} → {target} ({permissions})"))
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
                    literal_service: Some(&service),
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
                literal_service: Some(&service),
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
                    literal_service: Some(service),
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
mod host_exception_tests {
    use super::*;
    use citadel_platforms::security::{ExceptionKind, LimitAllowance};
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
                        literal_service: Some(&service),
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
    fn requests_with_sensitive_display_values_are_withheld_even_if_previously_approved() {
        let mut admission = WorkloadAdmission {
            review_key: Some(uuid::Uuid::now_v7()),
            ..Default::default()
        };
        let service = json!({
            "image": format!("example.invalid/privatefixture/app@sha256:{}", "a".repeat(64)),
            "cgroup": "private",
            "security_opt": ["no-new-privileges:true"],
            "network_mode": "host"
        });
        let assess = |admission: &WorkloadAdmission, literal_service: Option<&Value>| {
            evaluate(
                "api",
                &service,
                &Value::Null,
                &Value::Null,
                PolicyEvaluation {
                    admission,
                    orchestration: super::super::StackOrchestrationMode::DockerCompose,
                    image_non_root: false,
                    literal_service,
                },
            )
        };
        let request = assess(&admission, Some(&service)).requests.remove(0);
        admission.allowances.push(LimitAllowance {
            metric: request.metric,
            maximum: None,
            service: request.service.clone(),
            expires_at: None,
            host_request: Some(request),
        });
        assert!(assess(&admission, Some(&service)).findings.is_empty());
        let mut interpolated = service.clone();
        interpolated["image"] = json!("example.invalid/${PATH_SEGMENT}/app@sha256:example");
        for mode in [PolicyMode::Evaluate, PolicyMode::Enforced] {
            admission.policy.mode = mode;
            let assessment = assess(&admission, Some(&interpolated));
            assert!(assessment.requests.is_empty());
            assert!(!assessment.used_exception);
            assert!(
                assessment
                    .findings
                    .iter()
                    .any(|(_, rule)| *rule == Rule::NetworkMode)
            );
        }
    }

    #[test]
    fn exact_mount_approval_cannot_change_source_destination_or_mode() {
        let mut admission = WorkloadAdmission {
            review_key: Some(uuid::Uuid::now_v7()),
            ..Default::default()
        };
        let mut service = json!({"image":format!("example@sha256:{}","a".repeat(64)), "security_opt":["no-new-privileges"], "cgroup":"private",
            "volumes":[{"type":"bind","source":"/srv/example","target":"/data","read_only":true}]});
        let assess = |service: &Value, admission: &WorkloadAdmission| {
            evaluate(
                "example",
                service,
                &Value::Null,
                &Value::Null,
                PolicyEvaluation {
                    admission,
                    orchestration: super::super::StackOrchestrationMode::DockerCompose,
                    image_non_root: false,
                    literal_service: Some(service),
                },
            )
        };
        let result = assess(&service, &admission);
        assert_eq!(result.requests.len(), 1);
        let request = result.requests[0].clone();
        assert_eq!(request.access, "/srv/example → /data (read-only)");
        admission
            .allowances
            .push(citadel_platforms::security::LimitAllowance {
                metric: request.metric,
                maximum: None,
                service: request.service.clone(),
                expires_at: None,
                host_request: Some(request),
            });
        assert!(assess(&service, &admission).findings.is_empty());
        for (field, change) in [
            ("source", json!("/srv/other")),
            ("target", json!("/other")),
            ("read_only", json!(false)),
        ] {
            let mut changed = service.clone();
            changed["volumes"][0][field] = change;
            assert!(!assess(&changed, &admission).findings.is_empty());
        }
        service["configs"] = json!(["startup"]);
        assert!(assess(&service, &admission).requests.is_empty());
    }
    #[test]
    fn host_grants_bind_one_service_and_configuration_without_disabling_other_protections() {
        let mut admission = WorkloadAdmission {
            review_key: Some(uuid::Uuid::now_v7()),
            ..Default::default()
        };
        let mut service = json!({
            "image": format!("example@sha256:{}", "a".repeat(64)),
            "network_mode": "host", "security_opt": ["no-new-privileges"], "cgroup":"private",
            "labels": {"com.citadel.release-id": "previous"},
            "devices": ["/dev/dri/renderD128:/dev/dri/renderD128:rw"]
        });
        let assess = |name, service: &Value, admission: &WorkloadAdmission| {
            evaluate(
                name,
                service,
                &Value::Null,
                &Value::Null,
                PolicyEvaluation {
                    admission,
                    orchestration: super::super::StackOrchestrationMode::DockerCompose,
                    image_non_root: false,
                    literal_service: Some(service),
                },
            )
        };
        let result = assess("camera", &service, &admission);
        assert_eq!(result.requests.len(), 2);
        for request in result.requests {
            admission.allowances.push(LimitAllowance {
                metric: request.metric,
                maximum: None,
                service: request.service.clone(),
                expires_at: None,
                host_request: Some(request),
            });
        }
        service["labels"]["com.citadel.release-id"] = json!("next");
        let allowed = assess("camera", &service, &admission);
        assert!(allowed.findings.is_empty() && allowed.used_exception);
        assert_eq!(assess("other", &service, &admission).requests.len(), 2);
        for (field, value) in [
            ("command", json!("different")),
            ("configs", json!(["settings"])),
            ("secrets", json!(["credentials"])),
            ("privileged", json!(true)),
            ("pid", json!("host")),
            ("environment", json!({"MODE":"changed"})),
        ] {
            let mut changed = service.clone();
            changed[field] = value;
            assert!(!assess("camera", &changed, &admission).used_exception);
            assert!(!assess("camera", &changed, &admission).findings.is_empty());
        }
        for mapping in [
            "/dev/sda:/dev/data:rw",
            "/dev:/dev:rwm",
            "/dev/dri/renderD128:/dev/dri/renderD128:r",
        ] {
            let mut changed = service.clone();
            changed["devices"] = json!([mapping]);
            let checked = assess("camera", &changed, &admission);
            assert!(
                checked
                    .findings
                    .iter()
                    .any(|(_, rule)| rule.remedy().unwrap().starts_with("devices:"))
            );
            if !mapping.starts_with("/dev/dri/") {
                assert!(
                    !checked
                        .requests
                        .iter()
                        .any(|r| r.metric == ExceptionKind::HostDevice)
                );
            }
        }
        for grant in &mut admission.allowances {
            grant.expires_at = Some(chrono::Utc::now());
        }
        assert!(!assess("camera", &service, &admission).used_exception);
        service["image"] = json!("example:latest");
        assert!(assess("camera", &service, &admission).requests.is_empty());
    }
}
