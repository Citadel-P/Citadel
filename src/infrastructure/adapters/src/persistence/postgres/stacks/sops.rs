//! Scope and permission checks for Stack references to sealed age credentials.
use super::*;
use crate::persistence::postgres::{bindings::sops, credentials};
use citadel_primitives::ResourceType;

fn keeps_approval(
    prior: &StackSpec,
    from: Uuid,
    next: &StackSpec,
    platform: Uuid,
    rollback: bool,
) -> Result<bool, StackError> {
    Ok(prior.common().sops == next.common().sops
        && from == platform
        && prior.sops_source(from)? == next.sops_source(platform)?
        && (rollback || !prior.sops_inputs_changed(next)))
}

/// Ordinary settings changes keep the existing association. Only new protected
/// uses require the actor to re-authorize access to the private material.
pub(super) async fn associate(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    administrator: bool,
    previous: Option<(Uuid, Uuid, &StackSpec)>,
    platform: Uuid,
    next: &StackSpec,
    rollback: bool,
) -> Result<(), StackError> {
    let old = previous.and_then(|(_, _, s)| s.common().sops.as_ref());
    let new = next.common().sops.as_ref();
    if old.is_none() && new.is_none() {
        return Ok(());
    }
    if let Some((_, prior_platform, prior)) = previous
        && keeps_approval(prior, prior_platform, next, platform, rollback)?
    {
        return Ok(());
    }

    sops::authorize_edit(tx, actor, administrator, platform)
        .await
        .map_err(StackError::from_sops)?;
    if !administrator {
        let stack = previous.map(|(id, _, _)| id);
        let host = matches!(next, StackSpec::Host { .. }).then_some(platform);
        ensure_private_stack_files(tx, actor, stack, host).await?;
        // Moving it still requires access to both endpoints of the move.
        if let Some((_, from, _)) = previous
            && from != platform
            && !can_read_platform(&mut **tx, actor, from).await?
        {
            return Err(StackError::Forbidden);
        }
        if new.is_none_or(|config| config.credential_id.is_none())
            && let StackSpec::Git { git_repo_id, .. } = next
        {
            credentials::check_grant(
                tx,
                actor,
                ResourceType::GitRepository,
                *git_repo_id,
                READ,
                0,
            )
            .await
            .map_err(|_| StackError::Forbidden)?;
        }
    }
    if let Some(config) = new
        && let Some(id) = config.credential_id
    {
        if config.approval.as_ref().is_none_or(String::is_empty) || config.files.is_empty() {
            return Err(StackError::Validation(
                "Test access and review the protected Stack files.".into(),
            ));
        }
        sops::authorize_binding(
            tx,
            actor,
            &next.sops_source(platform)?,
            id,
            config.material_revision,
            rollback,
        )
        .await
        .map_err(StackError::from_sops)?;
    }
    // Host rollback runs against the snapshot without replacing the saved source.
    if !(rollback && matches!(next, StackSpec::Host { .. })) {
        credentials::usage_event(
            tx,
            actor,
            old.and_then(|c| c.credential_id),
            new.and_then(|c| c.credential_id),
        )
        .await
        .map_err(storage)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_stack_edits_and_moves_recheck_access() {
        let platform = Uuid::now_v7();
        let prior: StackSpec = serde_json::from_value(serde_json::json!({
            "$type": "Git", "gitRepoId": Uuid::now_v7(), "branch": "main",
            "composePaths": ["compose.yaml"],
            "sops": {
                "credentialId": Uuid::now_v7(), "files": [{"path": ".env"}],
                "approval": "approved", "materialRevision": 1
            }
        }))
        .unwrap();
        let mut next = prior.clone();
        next.common_mut().registry_id = Some(Uuid::now_v7());
        assert!(keeps_approval(&prior, platform, &next, platform, false).unwrap());
        assert!(!keeps_approval(&prior, platform, &next, Uuid::now_v7(), false).unwrap());
        if let StackSpec::Git { branch, .. } = &mut next {
            *branch = "other".into();
        }
        assert!(!keeps_approval(&prior, platform, &next, platform, false).unwrap());
    }
}
