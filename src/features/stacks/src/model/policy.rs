use serde::{Deserialize, Serialize};

/// Policy reporting carries the configured ceiling and violation category, never rendered limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "rule", deny_unknown_fields)]
pub enum StackPolicyRule {
    Privileged,
    PostStartPrivileged,
    PostStartUser,
    PreStopPrivileged,
    PreStopUser,
    Pid,
    Ipc,
    Uts,
    UserNamespace,
    Cgroup,
    UnverifiedCgroup,
    UnverifiedHostRequest,
    NetworkMode,
    HostNetwork,
    Devices,
    DeviceRules,
    Gpus,
    DeviceReservations,
    Volumes,
    VolumesFrom,
    Capabilities,
    SwarmNoNewPrivileges,
    NoNewPrivileges,
    SecurityOptions,
    Runtime,
    ReadOnly,
    User,
    SharedSysctls,
    Sysctls,
    HostNetworkDriver,
    UnknownNetworkDriver,
    CpuLimit {
        maximum: i64,
        violation: LimitViolation,
    },
    MemoryLimit {
        maximum: i64,
        violation: LimitViolation,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitViolation {
    Unsupported,
    Unverified,
    ExceedsMaximum,
    Missing,
}

impl LimitViolation {
    pub fn check(maximum: i64, actual: Option<i64>, supported: Option<bool>) -> Option<Self> {
        Some(match (supported, actual) {
            (Some(false), _) => Self::Unsupported,
            (None, _) => Self::Unverified,
            (Some(true), Some(actual)) if actual > maximum => Self::ExceedsMaximum,
            (Some(true), Some(actual)) if actual > 0 => return None,
            _ => Self::Missing,
        })
    }

    fn remedy(self, resource: &str, ceiling: String) -> String {
        match self {
            Self::Unsupported => format!(
                "The target reports that it cannot enforce a {resource} limit. Select a target that supports this limit."
            ),
            Self::Unverified => format!(
                "Citadel could not verify {resource} limit support on the target. Check the target daemon and workload placement."
            ),
            Self::ExceedsMaximum => format!(
                "The {resource} hard limit exceeds the configured ceiling. Reduce it to {ceiling} or less."
            ),
            Self::Missing => format!(
                "The workload has no positive {resource} hard limit. Set one at or below {ceiling}."
            ),
        }
    }
}

impl StackPolicyRule {
    pub fn id(&self) -> &str {
        match self {
            Self::Privileged => "Privileged",
            Self::PostStartPrivileged => "PostStartPrivileged",
            Self::PostStartUser => "PostStartUser",
            Self::PreStopPrivileged => "PreStopPrivileged",
            Self::PreStopUser => "PreStopUser",
            Self::Pid => "Pid",
            Self::Ipc => "Ipc",
            Self::Uts => "Uts",
            Self::UserNamespace => "UserNamespace",
            Self::Cgroup | Self::UnverifiedCgroup => "Cgroup",
            Self::UnverifiedHostRequest => "UnverifiedHostRequest",
            Self::NetworkMode => "NetworkMode",
            Self::HostNetwork => "HostNetwork",
            Self::Devices => "Devices",
            Self::DeviceRules => "DeviceRules",
            Self::Gpus => "Gpus",
            Self::DeviceReservations => "DeviceReservations",
            Self::Volumes => "Volumes",
            Self::VolumesFrom => "VolumesFrom",
            Self::Capabilities => "Capabilities",
            Self::SwarmNoNewPrivileges => "SwarmNoNewPrivileges",
            Self::NoNewPrivileges => "NoNewPrivileges",
            Self::SecurityOptions => "SecurityOptions",
            Self::Runtime => "Runtime",
            Self::ReadOnly => "ReadOnly",
            Self::User => "User",
            Self::SharedSysctls => "SharedSysctls",
            Self::Sysctls => "Sysctls",
            Self::HostNetworkDriver => "HostNetworkDriver",
            Self::UnknownNetworkDriver => "UnknownNetworkDriver",
            Self::CpuLimit { .. } => "CpuLimit",
            Self::MemoryLimit { .. } => "MemoryLimit",
        }
    }

    pub fn remedy(&self) -> Option<String> {
        use citadel_platforms::security::{cpu_limit, memory_limit, network_isolation_finding};
        Some(match self {
            Self::Privileged => "privileged: remove privileged: true from the service",
            Self::PostStartPrivileged => "post_start.privileged: disable privileged execution in the post-start hook",
            Self::PostStartUser => "post_start.user: set the hook user to a numeric, non-zero UID",
            Self::PreStopPrivileged => "pre_stop.privileged: disable privileged execution in the pre-stop hook",
            Self::PreStopUser => "pre_stop.user: set the hook user to a numeric, non-zero UID",
            Self::Pid => "pid: remove the shared process namespace setting",
            Self::Ipc => "ipc: remove the shared IPC setting or use private IPC",
            Self::Uts => "uts: remove the shared hostname namespace setting",
            Self::UserNamespace => "userns_mode: remove the shared user namespace setting",
            Self::Cgroup => "cgroup: this service shares its cgroup namespace. Set `cgroup: private` in the Compose service definition",
            Self::UnverifiedCgroup => "cgroup: Citadel could not verify a private namespace for this service. Set `cgroup: private` in the Compose service definition",
            Self::UnverifiedHostRequest => "Citadel could not verify the literal image and host access for approval. Specify the digest and host setting directly in this service.",
            Self::NetworkMode => "network_mode: remove the shared network mode and use an isolated Docker network",
            Self::HostNetwork => "networks: replace the host network attachment with an isolated Docker network",
            Self::Devices => "devices: remove host device mappings from the service",
            Self::DeviceRules => "device_cgroup_rules: remove rules that grant access to host devices",
            Self::Gpus => "gpus: remove the GPU request from the service",
            Self::DeviceReservations => "deploy.resources.reservations.devices: remove the device reservation",
            Self::Volumes => "volumes: use tmpfs or a managed local volume without driver options",
            Self::VolumesFrom => "volumes_from: attach the required volumes directly instead of inheriting mounts",
            Self::Capabilities => "cap_add: remove additional Linux capabilities",
            Self::SwarmNoNewPrivileges => "security_opt: Docker stack deploy cannot enforce no-new-privileges for a Swarm Stack. Use a native Swarm Service if this protection is required",
            Self::NoNewPrivileges => "security_opt: this service lacks no-new-privileges. Add \"no-new-privileges:true\" to its security_opt list",
            Self::SecurityOptions => "security_opt: remove overrides other than no-new-privileges to keep the default security profiles",
            Self::Runtime => "runtime: remove the custom runtime or select runc",
            Self::ReadOnly => "read_only: the root filesystem is writable. Set read_only to true and mount writable storage where the service writes data",
            Self::User => "user: Citadel could not verify a non-root user. Set user to the numeric UID your service runs as. The UID must be greater than zero",
            Self::SharedSysctls => "sysctls: remove the sysctl settings or isolate the service namespaces before using approved network sysctls",
            Self::Sysctls => "sysctls: use only net.ipv4.ip_unprivileged_port_start, net.ipv4.ip_local_port_range or net.ipv4.tcp_syncookies",
            Self::HostNetworkDriver => network_isolation_finding(Some("host"))?,
            Self::UnknownNetworkDriver => network_isolation_finding(None)?,
            Self::CpuLimit { maximum, violation } => return Some(violation.remedy("CPU", cpu_limit(*maximum))),
            Self::MemoryLimit { maximum, violation } => return Some(violation.remedy("memory", memory_limit(*maximum))),
        }.into())
    }

    pub fn message(&self, service: &str) -> Option<String> {
        Some(format!(
            "Service {service}: {}.",
            self.remedy()?.trim_end_matches('.')
        ))
    }
}
