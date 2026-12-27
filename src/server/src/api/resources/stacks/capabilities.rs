use crate::api::resources::stacks::views::StackCapabilities;
use citadel_primitives::{EffectivePermission, PermissionPolicy};
use citadel_stacks::permissions::*;

pub(crate) fn capabilities(permission: EffectivePermission) -> StackCapabilities {
    StackCapabilities {
        can_read: permission.allows(ReadStack::REQUIREMENT),
        can_write: permission.allows(WriteStack::REQUIREMENT),
        can_execute: permission.allows(ChangeStackState::REQUIREMENT),
        can_apply: permission.allows(ApplyStack::REQUIREMENT),
        can_view_logs: permission.allows(ViewStackLogs::REQUIREMENT),
        can_inspect: permission.allows(InspectStack::REQUIREMENT),
        can_view_resource_bindings: permission.allows(ReadStackBindings::REQUIREMENT),
        can_write_files: permission.allows(WriteStackBindings::REQUIREMENT),
        can_reveal_private_env_files: permission.allows(ReadStackBindings::REQUIREMENT)
            && permission.allows(RevealPrivateEnvFiles::REQUIREMENT),
        can_delete: permission.allows(DeleteStack::REQUIREMENT),
        can_unmanage: false,
        can_review_host_source: false,
        can_read_host_files: false,
        can_change_host_selection: false,
        can_revoke_host_decisions: false,
        can_review_host_members: false,
        can_open_terminal: permission.allows(OpenStackTerminal::REQUIREMENT),
        can_pull: permission.allows(PullStack::REQUIREMENT),
        can_view_releases: permission.allows(ViewStackReleases::REQUIREMENT),
    }
}

pub(super) fn stack_capabilities(
    stack: &citadel_stacks::Stack,
    permission: EffectivePermission,
) -> StackCapabilities {
    use citadel_stacks::host::{HOST_INTEGRATION, SourceAction};
    let mut caps = capabilities(permission);
    if stack.stack_source != citadel_stacks::StackSource::Host {
        return caps;
    }
    let id = stack.id;
    let access = stack.host_source_access;
    let allows = |action| access.allows(permission, action);
    let admitted = HOST_INTEGRATION
        && matches!(
            &stack.stack_update_state,
            citadel_stacks::StackUpdateState::Host {
                has_verified_members: true,
                ..
            }
        );
    caps.can_apply =
        HOST_INTEGRATION && access.deployment_enabled && allows(SourceAction::Deploy(id, false));
    caps.can_execute = admitted && allows(SourceAction::Control(id));
    caps.can_change_host_selection = allows(SourceAction::Change(id));
    caps.can_revoke_host_decisions = allows(SourceAction::Revoke(id));
    caps.can_read_host_files = HOST_INTEGRATION && allows(SourceAction::Reveal(id));
    caps.can_review_host_members = HOST_INTEGRATION && caps.can_change_host_selection;
    caps.can_review_host_source = allows(SourceAction::Review(id));
    caps.can_unmanage = allows(SourceAction::Unmanage(id));
    caps.can_view_releases &= access.has_history;
    caps.can_view_logs &= admitted;
    caps.can_inspect &= admitted;
    caps.can_open_terminal &= admitted;
    caps.can_write = false;
    caps.can_delete = false;
    caps.can_write_files = false;
    caps.can_reveal_private_env_files = false;
    caps.can_pull = false;
    caps
}

#[cfg(test)]
mod tests {
    use crate::api::resources::stacks::capabilities::*;
    use citadel_primitives::{PermissionLevel, SpecificPermission, SpecificPermissions};

    #[test]
    fn apply_and_release_permissions_preserve_the_stack_contract() {
        let read = capabilities(EffectivePermission::Granted {
            level: PermissionLevel::Read,
            specifics: SpecificPermissions::from_bits_retain(
                SpecificPermission::Apply as u32 | SpecificPermission::Releases as u32,
            ),
        });
        assert!(read.can_read && read.can_view_releases);
        assert!(!read.can_apply && !read.can_write && !read.can_delete);
        let execute = capabilities(EffectivePermission::Granted {
            level: PermissionLevel::Execute,
            specifics: SpecificPermission::Apply.into(),
        });
        assert!(execute.can_read && execute.can_write && execute.can_delete && execute.can_apply);
        assert!(!execute.can_view_releases && !execute.can_view_resource_bindings);
        let admin = capabilities(EffectivePermission::Administrator);
        assert!(admin.can_apply && admin.can_view_releases && admin.can_open_terminal);
    }
}
