use super::*;

/// One set of labels for both sides prevents a referenced resource's rename
/// from appearing as a workflow change. Keep IDs even for missing targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkflowActivityReference {
    pub kind: String,
    pub id: Uuid,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkflowActivitySnapshot {
    pub definition: Value,
    pub previous: Option<Value>,
    pub references: Vec<WorkflowActivityReference>,
    #[serde(rename = "layoutChanged")]
    pub layout_changed: bool,
}
