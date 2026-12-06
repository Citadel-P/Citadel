/// Messages recorded for a workload operation, split by severity: warnings need
/// attention, notices are informational.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdmissionMessages {
    pub warnings: Vec<String>,
    pub notices: Vec<String>,
}
