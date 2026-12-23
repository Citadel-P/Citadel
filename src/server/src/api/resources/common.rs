use serde::Serialize;
use uuid::Uuid;

pub(crate) fn enabled_by_default() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResourceInfo {
    pub id: Uuid,
    pub name: String,
    #[schema(required = true)]
    pub group: Option<String>,
}

impl From<ResourceInfo> for citadel_identity::ResourceInfo {
    fn from(value: ResourceInfo) -> Self {
        Self {
            id: value.id,
            name: value.name,
            group: value.group,
        }
    }
}

impl From<citadel_identity::ResourceInfo> for ResourceInfo {
    fn from(value: citadel_identity::ResourceInfo) -> Self {
        Self {
            id: value.id,
            name: value.name,
            group: value.group,
        }
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PagedResult<T> {
    pub items: Vec<T>,
    pub total_count: i64,
    pub page: i64,
    pub page_size: i64,
}

impl<T, V: From<T>> From<citadel_identity::PagedResult<T>> for PagedResult<V> {
    fn from(value: citadel_identity::PagedResult<T>) -> Self {
        Self {
            items: value.items.into_iter().map(V::from).collect(),
            total_count: value.total_count,
            page: value.page,
            page_size: value.page_size,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateSourceInput {
    #[schema(value_type = crate::api::resources::vocabulary::ActivityResourceTypeSchema)]
    pub resource_type: citadel_activities::ActivityResourceType,
    pub resource_id: Uuid,
    pub resource_name: String,
}

/// Core's end of one connection. No claim about TLS beyond a proxy.
#[derive(Serialize, utoipa::ToSchema)]
#[serde(tag = "kind")]
pub enum IngressTransportView {
    Tls {
        version: &'static str,
        cipher: Option<&'static str>,
        #[serde(rename = "keyExchange")]
        key_exchange: Option<&'static str>,
    },
    ReverseProxy {
        /// A trusted proxy reported HTTPS for this request. The public TLS handshake is not visible.
        #[serde(rename = "httpsReported")]
        https_reported: bool,
    },
    Cleartext,
}

impl From<citadel_platforms::edge_management::IngressTransport> for IngressTransportView {
    fn from(value: citadel_platforms::edge_management::IngressTransport) -> Self {
        use citadel_platforms::edge_management::IngressTransport;
        match value {
            IngressTransport::Tls {
                version,
                cipher,
                key_exchange,
            } => Self::Tls {
                version,
                cipher,
                key_exchange,
            },
            IngressTransport::ReverseProxy { https_reported } => {
                Self::ReverseProxy { https_reported }
            }
            IngressTransport::Cleartext => Self::Cleartext,
        }
    }
}

/// Runtime inventory bindings, shared by HTTP and realtime workload details.
#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadPort {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    pub host_port: u16,
    pub container_port: String,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct WorkloadPorts {
    pub bindings: Vec<WorkloadPort>,
    pub truncated: bool,
}
