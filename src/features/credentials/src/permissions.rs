//! Operation policies shared by API authorization and capability projection.
use citadel_primitives::{PermissionLevel, ResourceType, permission_policy};
permission_policy!(
    ReadCredential,
    ResourceType::Credential,
    PermissionLevel::Read
);
permission_policy!(
    WriteCredential,
    ResourceType::Credential,
    PermissionLevel::Write
);
permission_policy!(
    ExecuteCredential,
    ResourceType::Credential,
    PermissionLevel::Execute
);
