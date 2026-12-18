//! Operation policies shared by API authorization and capability projection.
use citadel_primitives::{PermissionLevel, ResourceType, permission_policy};
permission_policy!(
    ReadGitRepository,
    ResourceType::GitRepository,
    PermissionLevel::Read
);
permission_policy!(
    WriteGitRepository,
    ResourceType::GitRepository,
    PermissionLevel::Write
);
permission_policy!(
    ExecuteGitRepository,
    ResourceType::GitRepository,
    PermissionLevel::Execute
);
