//! Named requirements shared by inbound and transactional workload checks.
use crate::host::{HostSourceAccess, SourceAction};
use citadel_primitives::{
    EffectivePermission, PermissionLevel, PermissionPolicy, ResourceType, SpecificPermission,
    permission_policy,
};
// Stack Apply/rollback preserve the existing Execute + Apply contract.
permission_policy!(
    RevealPrivateEnvFiles,
    ResourceType::Stack,
    PermissionLevel::Read,
    SpecificPermission::RevealPrivateEnvFiles
);
permission_policy!(ReadStack, ResourceType::Stack, PermissionLevel::Read);
permission_policy!(CreateStack, ResourceType::Stack, PermissionLevel::Write);
permission_policy!(WriteStack, ResourceType::Stack, PermissionLevel::Write);
permission_policy!(DeleteStack, ResourceType::Stack, PermissionLevel::Execute);
permission_policy!(
    ApplyStack,
    ResourceType::Stack,
    PermissionLevel::Execute,
    SpecificPermission::Apply
);
permission_policy!(
    ReadStackBindings,
    ResourceType::Stack,
    PermissionLevel::Read,
    SpecificPermission::ResourceBindings
);
permission_policy!(
    WriteStackBindings,
    ResourceType::Stack,
    PermissionLevel::Write,
    SpecificPermission::ResourceBindings
);
permission_policy!(
    ViewStackReleases,
    ResourceType::Stack,
    PermissionLevel::Read,
    SpecificPermission::Releases
);
permission_policy!(
    ViewStackLogs,
    ResourceType::Stack,
    PermissionLevel::Read,
    SpecificPermission::Logs
);
permission_policy!(
    InspectStack,
    ResourceType::Stack,
    PermissionLevel::Read,
    SpecificPermission::Inspect
);
permission_policy!(
    OpenStackTerminal,
    ResourceType::Stack,
    PermissionLevel::Read,
    SpecificPermission::Terminal
);
permission_policy!(
    PullStack,
    ResourceType::Stack,
    PermissionLevel::Read,
    SpecificPermission::Pull
);
permission_policy!(
    ChangeStackState,
    ResourceType::Stack,
    PermissionLevel::Execute
);
permission_policy!(
    ReconcileStack,
    ResourceType::Stack,
    PermissionLevel::Execute
);
permission_policy!(
    RollbackStack,
    ResourceType::Stack,
    PermissionLevel::Execute,
    SpecificPermission::Apply
);
permission_policy!(
    HostStackSources,
    ResourceType::Platform,
    PermissionLevel::Read,
    SpecificPermission::HostStackSources
);
permission_policy!(
    ManageHostStackSources,
    ResourceType::Platform,
    PermissionLevel::Write,
    SpecificPermission::ManageHostStackSources
);
permission_policy!(
    DeployHostStack,
    ResourceType::Stack,
    PermissionLevel::Execute,
    SpecificPermission::DeployHostStack
);

impl HostSourceAccess {
    pub fn from_platform(permission: EffectivePermission) -> Self {
        Self {
            review: permission.allows(HostStackSources::REQUIREMENT),
            manage: permission.allows(ManageHostStackSources::REQUIREMENT),
            ..Self::default()
        }
    }

    /// The catalog and the transaction evaluate the same requirements.
    /// Session, target and membership evidence are checked separately.
    pub fn allows(&self, stack: EffectivePermission, action: SourceAction) -> bool {
        use SourceAction::*;
        let read = stack.allows(ReadStack::REQUIREMENT);
        let write = stack.allows(WriteStack::REQUIREMENT);
        match action {
            Discover | Link => {
                self.review
                    && (action == Discover || self.manage)
                    && stack.allows(CreateStack::REQUIREMENT)
            }
            Review(_) => self.review && read,
            Change(_) => self.review && self.manage && write,
            Reveal(_) | Save(_) => {
                self.review
                    && write
                    && (matches!(action, Reveal(_)) || self.manage)
                    && stack.allows(ReadStackBindings::REQUIREMENT)
                    && stack.allows(RevealPrivateEnvFiles::REQUIREMENT)
            }
            Control(_) => read && stack.allows(ChangeStackState::REQUIREMENT),
            History(_) => self.review && read && stack.allows(ViewStackReleases::REQUIREMENT),
            Deploy(_, rollback) => {
                self.review
                    && read
                    && stack.allows(ApplyStack::REQUIREMENT)
                    && stack.allows(DeployHostStack::REQUIREMENT)
                    && (!rollback
                        || (stack.allows(ViewStackReleases::REQUIREMENT)
                            && stack.allows(RollbackStack::REQUIREMENT)))
            }
            Unmanage(_) => self.manage && stack.allows(DeleteStack::REQUIREMENT),
            Revoke(_) | Project(_) => matches!(stack, EffectivePermission::Administrator),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use citadel_primitives::SpecificPermissions;
    use uuid::Uuid;

    #[test]
    fn host_operations_require_both_stack_and_source_grants() {
        let id = Uuid::now_v7();
        let execute = |bits| EffectivePermission::Granted {
            level: PermissionLevel::Execute,
            specifics: SpecificPermissions::from_bits_retain(bits),
        };
        let platform =
            HostSourceAccess::from_platform(execute(SpecificPermission::HostStackSources as u32));
        let apply = SpecificPermission::Apply as u32;
        let deploy = SpecificPermission::DeployHostStack as u32;
        let update = SourceAction::Deploy(id, false);
        let rollback = SourceAction::Deploy(id, true);
        assert!(!platform.allows(execute(apply), update));
        assert!(!platform.allows(execute(deploy), update));
        assert!(platform.allows(execute(apply | deploy), update));
        assert!(!platform.allows(execute(apply | deploy), rollback));
        assert!(platform.allows(
            execute(apply | deploy | SpecificPermission::Releases as u32),
            rollback
        ));

        let no_source = HostSourceAccess::default();
        assert!(!no_source.allows(execute(apply | deploy), update));
        assert!(no_source.allows(execute(0), SourceAction::Control(id)));
        assert!(!platform.allows(execute(0), SourceAction::Unmanage(id)));
        let private = execute(
            SpecificPermission::RevealPrivateEnvFiles as u32
                | SpecificPermission::ResourceBindings as u32,
        );
        assert!(platform.allows(private, SourceAction::Reveal(id)));
        assert!(!platform.allows(private, SourceAction::Save(id)));
        assert!(!platform.allows(execute(0), SourceAction::Reveal(id)));
    }
}
