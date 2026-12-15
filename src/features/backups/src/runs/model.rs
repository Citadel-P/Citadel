use crate::*;

#[derive(Debug, Clone)]
pub struct BackupRun {
    pub id: Uuid,
    pub backup_policy_id: Uuid,
    pub policy_name_snapshot: String,
    pub backup_repository_id: Uuid,
    pub repository_type_snapshot: String,
    pub source_snapshot: crate::spec::BackupSourceSpec,
    pub trigger: String,
    pub status: BackupRunStatus,
    pub snapshot_availability: BackupSnapshotAvailability,
    pub restic_snapshot_id: Option<String>,
    pub parent_snapshot_id: Option<String>,
    pub files_processed: Option<i64>,
    pub bytes_processed: Option<i64>,
    pub bytes_added: Option<i64>,
    pub warnings: Vec<String>,
    pub queued_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub exit_code: Option<i32>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub triggered_by_actor_id: Uuid,
    pub items: Vec<BackupRunItem>,
}

#[derive(Debug, Clone)]
pub struct BackupRunItem {
    pub id: Uuid,
    pub backup_run_id: Uuid,
    pub platform_id: Uuid,
    pub volume_name: String,
    pub host_path: Option<String>,
    pub docker_node_id: Option<String>,
    pub node_hostname: Option<String>,
    pub status: BackupRunItemStatus,
    pub restic_snapshot_id: Option<String>,
    pub parent_snapshot_id: Option<String>,
    pub files_processed: Option<i64>,
    pub bytes_processed: Option<i64>,
    pub bytes_added: Option<i64>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub exit_code: Option<i32>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BackupLog {
    pub stream: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct BackupClaim {
    /// Earlier successful runs protected alongside the new run by this repository lease.
    pub retained_run_ids: Vec<Uuid>,
    pub attempt_id: Uuid,
    pub source_plan: Option<BackupSourcePlan>,
    pub policy: BackupPolicy,
    pub repository: BackupRepository,
    pub run: BackupRun,
}

#[derive(Debug, Clone)]
pub struct BackupRunItemResult {
    pub id: Uuid,
    pub status: BackupRunItemStatus,
    pub restic_snapshot_id: Option<String>,
    pub parent_snapshot_id: Option<String>,
    pub files_processed: Option<i64>,
    pub bytes_processed: Option<i64>,
    pub bytes_added: Option<i64>,
    pub exit_code: Option<i32>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BackupExecutionResult {
    pub retention_succeeded: bool,
    pub status: BackupRunStatus,
    pub snapshot_availability: BackupSnapshotAvailability,
    pub restic_snapshot_id: Option<String>,
    pub parent_snapshot_id: Option<String>,
    pub files_processed: Option<i64>,
    pub bytes_processed: Option<i64>,
    pub bytes_added: Option<i64>,
    pub exit_code: Option<i32>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub warnings: Vec<String>,
    pub logs: Vec<BackupLog>,
    pub items: Vec<BackupRunItemResult>,
}

/// Identifies committed changes for readers. Successful retention can also expire older runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupChange {
    Policy(Uuid),
    Run {
        policy: Uuid,
        run: Uuid,
        retention: bool,
    },
    Restore {
        policy: Uuid,
        restore: Uuid,
    },
    Resync,
}
