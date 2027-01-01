//! Connection-local permission decisions, valid only for the bound
//! actor generation. Safety authentication clears them before revalidation.
use super::RealtimeReadError;
use citadel_identity::{ActorPrincipal, IdentityError, IdentityService};
use citadel_primitives::{ActorId, PermissionLevel, ResourceType, SpecificPermission};
use citadel_runtime::runtime_metrics::RuntimeWork;
use std::{collections::BTreeMap, sync::Mutex};
use tokio::sync::watch;
use uuid::Uuid;

type Key = (ResourceType, Option<Uuid>, i32, Option<i32>);
const MAX_DECISIONS: usize = 1024;

pub struct AuthorizationLease {
    actor: ActorId,
    generation: Option<watch::Receiver<Uuid>>,
    decisions: Mutex<BTreeMap<Key, bool>>,
    scopes: Mutex<BTreeMap<String, Uuid>>,
}
impl AuthorizationLease {
    pub(super) fn new(actor: ActorId, generation: Option<watch::Receiver<Uuid>>) -> Self {
        Self {
            actor,
            generation,
            decisions: Mutex::new(BTreeMap::new()),
            scopes: Default::default(),
        }
    }
    pub(crate) fn belongs_to(&self, actor: Uuid) -> bool {
        self.actor.value() == actor
    }
    pub(super) fn tracked(&self) -> bool {
        self.generation.is_some()
    }
    pub(super) fn clear(&self) {
        self.decisions.lock().unwrap().clear();
    }
    pub(crate) fn set_scope(&self, group: &str, owner: Uuid) {
        let mut scopes = self.scopes.lock().unwrap();
        if scopes.len() >= 64 && !scopes.contains_key(group) {
            scopes.clear();
        }
        scopes.insert(group.to_owned(), owner);
    }
    pub(crate) fn scope(&self, group: &str) -> Option<Uuid> {
        self.scopes.lock().unwrap().get(group).copied()
    }
    pub(crate) fn matches_scope(&self, group: &str, owner: Uuid) -> bool {
        self.scope(group).is_none_or(|id| id == owner)
    }
    fn current(&self, principal: &ActorPrincipal) -> Result<(), RealtimeReadError> {
        if principal.actor_id != self.actor
            || self
                .generation
                .as_ref()
                .is_some_and(|generation| generation.has_changed().unwrap_or(true))
        {
            return Err(RealtimeReadError::Authorization);
        }
        Ok(())
    }
    pub(crate) async fn platform_capabilities(
        &self,
        identity: &IdentityService,
        principal: &ActorPrincipal,
        id: Uuid,
    ) -> Result<crate::api::resources::platforms::views::PlatformCapabilitiesView, RealtimeReadError>
    {
        use crate::api::resources::platforms::views::PlatformCapabilitiesView;
        use PermissionLevel::{Execute, Read, Write};
        use SpecificPermission::*;
        self.authorize(
            identity,
            principal,
            ResourceType::Platform,
            Some(id),
            Read,
            None,
        )
        .await?;
        let allowed = |kind, level, specific| async move {
            match self
                .authorize(identity, principal, kind, Some(id), level, specific)
                .await
            {
                Ok(()) => Ok(true),
                Err(RealtimeReadError::Authorization) => {
                    self.current(principal)?;
                    Ok(false)
                }
                Err(error) => Err(error),
            }
        };
        let platform = PlatformCapabilitiesView {
            can_read: true,
            can_write: allowed(ResourceType::Platform, Write, None).await?,
            can_execute: allowed(ResourceType::Platform, Execute, None).await?,
            can_view_logs: allowed(ResourceType::Platform, Read, Some(Logs)).await?,
            can_inspect: allowed(ResourceType::Platform, Read, Some(Inspect)).await?,
            can_open_terminal: allowed(ResourceType::Platform, Read, Some(Terminal)).await?,
            can_pull: allowed(ResourceType::Platform, Read, Some(Pull)).await?,
            can_manage_node_agents: allowed(
                ResourceType::Platform,
                Execute,
                Some(ManageNodeAgents),
            )
            .await?,
            can_manage_host_stack_files: allowed(
                ResourceType::Platform,
                Read,
                Some(ManageHostStackFiles),
            )
            .await?,
        };
        Ok(platform)
    }

    pub(crate) async fn daemon_capabilities(
        &self,
        identity: &IdentityService,
        principal: &ActorPrincipal,
        id: Uuid,
    ) -> Result<
        (
            crate::api::resources::platforms::views::PlatformCapabilitiesView,
            crate::api::resources::platforms::views::VolumeCapabilitiesView,
        ),
        RealtimeReadError,
    > {
        use crate::api::resources::platforms::views::VolumeCapabilitiesView;
        use PermissionLevel::Read;
        use SpecificPermission::{Browse, Download};
        let platform = self.platform_capabilities(identity, principal, id).await?;
        let allowed = |specific| async move {
            match self
                .authorize(
                    identity,
                    principal,
                    ResourceType::Volume,
                    Some(id),
                    Read,
                    Some(specific),
                )
                .await
            {
                Ok(()) => Ok(true),
                Err(RealtimeReadError::Authorization) => {
                    self.current(principal)?;
                    Ok(false)
                }
                Err(error) => Err(error),
            }
        };
        let volume = VolumeCapabilitiesView {
            can_read: platform.can_read,
            can_write: platform.can_write,
            can_execute: platform.can_execute,
            can_inspect: platform.can_inspect,
            can_browse: allowed(Browse).await?,
            can_download: allowed(Download).await?,
        };
        Ok((platform, volume))
    }

    pub(crate) async fn authorize(
        &self,
        identity: &IdentityService,
        principal: &ActorPrincipal,
        kind: ResourceType,
        id: Option<Uuid>,
        level: PermissionLevel,
        specific: Option<SpecificPermission>,
    ) -> Result<(), RealtimeReadError> {
        let _lookup = RuntimeWork::RealtimePermissionLookup.start();
        self.current(principal)?;
        if principal.is_administrator() {
            return Ok(());
        }
        let key = (kind, id, level as i32, specific.map(|s| s as i32));
        if self.tracked() {
            let decisions = self.decisions.lock().unwrap();
            let decision = decisions.get(&key).copied().or_else(|| {
                decisions
                    .get(&(kind, None, key.2, key.3))
                    .copied()
                    .filter(|allowed| *allowed)
            });
            if let Some(allowed) = decision {
                RuntimeWork::RealtimePermissionLookup.units(1);
                return if allowed {
                    Ok(())
                } else {
                    Err(RealtimeReadError::Authorization)
                };
            }
            // Fail closed rather than retain unbounded authorization state or
            // repeatedly thrash decisions at runtime-event frequency.
            if decisions.len() >= MAX_DECISIONS {
                return Err(RealtimeReadError::Authorization);
            }
        }
        let _miss = RuntimeWork::RealtimePermissionMiss.start();
        let result = match id {
            Some(id) => {
                identity
                    .authorize_resource(principal, kind, id, level, specific)
                    .await
            }
            None => identity.authorize(principal, kind, level, specific).await,
        };
        self.current(principal)?;
        let allowed = match result {
            Ok(()) => true,
            Err(IdentityError::Forbidden) => false,
            Err(error) => return Err(RealtimeReadError::Storage(error.to_string())),
        };
        if self.tracked() {
            self.decisions.lock().unwrap().insert(key, allowed);
        }
        if allowed {
            Ok(())
        } else {
            Err(RealtimeReadError::Authorization)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn principal(actor: ActorId) -> ActorPrincipal {
        ActorPrincipal {
            subject_id: Uuid::now_v7(),
            actor_id: actor,
            name: "lease".into(),
            principal_type: citadel_identity::AuthenticatedPrincipalType::User,
            credential_id: None,
            roles: vec![],
        }
    }
    #[test]
    fn workflow_invalidations_follow_only_the_initiating_actor() {
        let actor = Uuid::now_v7();
        let lease = AuthorizationLease::new(ActorId::new(actor), None);
        let hub = crate::realtime::RealtimeHub::new(
            8,
            std::sync::Arc::new(crate::metrics::Metrics::default()),
        );
        let mut receiver = hub.subscribe();
        let group = crate::realtime_groups::Group::parse("workflow-runs").unwrap();
        let run = Uuid::now_v7();
        hub.publish_workflow_run(ActorId::new(Uuid::now_v7()), run, None);
        assert!(!group.affected_with_lease(&receiver.try_recv().unwrap(), &lease));
        hub.publish_workflow_run(ActorId::new(actor), run, None);
        let change = receiver.try_recv().unwrap();
        assert_eq!(change.payload, serde_json::json!({"runId":run}));
        assert!(group.affected_with_lease(&change, &lease));
        for resource in ["WorkflowRun", "WorkflowDefinition"] {
            let callback = crate::realtime::owner_change_callback(Some(hub.clone()), resource);
            callback(Some(Uuid::now_v7()));
            assert!(!group.affected_with_lease(&receiver.try_recv().unwrap(), &lease));
            callback(Some(actor));
            assert!(group.affected_with_lease(&receiver.try_recv().unwrap(), &lease));
        }
    }

    #[test]
    fn operation_groups_follow_only_the_authorized_target() {
        use crate::realtime_groups::Group;
        let lease = AuthorizationLease::new(ActorId::new(Uuid::now_v7()), None);
        let hub = crate::realtime::RealtimeHub::new(
            8,
            std::sync::Arc::new(crate::metrics::Metrics::default()),
        );
        let mut receiver = hub.subscribe();
        let target = Uuid::now_v7();
        let other = Uuid::now_v7();
        for (resource, kind) in [("Deployment", "deployment"), ("Stack", "stack")] {
            let group = Group::parse(&format!("operation:{kind}-{target}-42")).unwrap();
            lease.set_scope(&group.name, target);
            hub.publish_resource_changes(resource, &[other]);
            assert!(!group.affected_with_lease(&receiver.try_recv().unwrap(), &lease));
            hub.publish_resource_changes(resource, &[other, target]);
            assert!(group.affected_with_lease(&receiver.try_recv().unwrap(), &lease));
        }
        let pull = Group::parse(&format!("operation:pull-{}", Uuid::now_v7())).unwrap();
        lease.set_scope(&pull.name, target);
        for (platform, resource, expected) in [
            (other, "platform", false),
            (target, "containerStats", false),
            (target, "platform", true),
        ] {
            hub.publish_runtime_change(platform, resource, "update", platform.to_string());
            assert_eq!(
                pull.affected_with_lease(&receiver.try_recv().unwrap(), &lease),
                expected
            );
        }
    }

    #[test]
    fn actor_fences_are_targeted_and_closed_watches_fail_closed() {
        let alice = principal(ActorId::new(Uuid::now_v7()));
        let bob = principal(ActorId::new(Uuid::now_v7()));
        let (alice_changes, alice_watch) = watch::channel(Uuid::now_v7());
        let (bob_changes, bob_watch) = watch::channel(Uuid::now_v7());
        let alice_lease = AuthorizationLease::new(alice.actor_id, Some(alice_watch));
        let bob_lease = AuthorizationLease::new(bob.actor_id, Some(bob_watch));
        assert!(alice_lease.current(&alice).is_ok());
        assert!(alice_lease.current(&bob).is_err());
        alice_changes.send_replace(Uuid::now_v7());
        assert!(alice_lease.current(&alice).is_err());
        assert!(bob_lease.current(&bob).is_ok());
        // Clearing decisions must never acknowledge an invalid generation.
        alice_lease.clear();
        assert!(alice_lease.current(&alice).is_err());
        drop(bob_changes);
        assert!(bob_lease.current(&bob).is_err());
    }
}
