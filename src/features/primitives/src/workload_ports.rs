//! Published endpoints observed in the runtime inventory for a workload.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadPort {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    pub host_port: u16,
    /// Docker's target port and transport, for example `80/tcp`.
    pub container_port: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct WorkloadPorts {
    pub bindings: Vec<WorkloadPort>,
    pub truncated: bool,
}
