use super::*;
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StackActivitySnapshot {
    #[serde(rename = "Id")]
    pub id: Uuid,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Description")]
    pub description: Option<String>,
    #[serde(rename = "StackSource")]
    pub stack_source: String,
    #[serde(rename = "DriftPolicy")]
    pub drift_policy: Value,
    #[serde(rename = "StackRelease")]
    pub stack_release: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StackResultActivitySnapshot {
    #[serde(rename = "ContainerIds")]
    pub container_ids: Option<Vec<String>>,
    #[serde(rename = "Message")]
    pub message: Option<String>,
    #[serde(rename = "ResourceBindings")]
    pub resource_bindings: Option<Value>,
    #[serde(rename = "Warnings")]
    pub warnings: Vec<String>,
    #[serde(rename = "Notices")]
    pub notices: Vec<String>,
}

impl StackResultActivitySnapshot {
    #[must_use]
    pub fn new(
        container_ids: Option<Vec<String>>,
        message: Option<String>,
        resource_bindings: Option<Value>,
        messages: AdmissionMessages,
    ) -> Self {
        let AdmissionMessages { warnings, notices } = messages;
        Self {
            container_ids,
            message,
            resource_bindings,
            warnings,
            notices,
        }
    }
}
