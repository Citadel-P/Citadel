use super::*;

pub(super) fn changed_files(prior: &Capture, source: &Capture) -> Vec<String> {
    let mut changes = std::collections::BTreeSet::new();
    for input in source.inputs.iter().chain(&prior.inputs) {
        let same = |other: &&Input| other.role == input.role && other.path == input.path;
        if prior.inputs.iter().find(same).map(|p| &p.contents)
            != source.inputs.iter().find(same).map(|p| &p.contents)
        {
            changes.insert(input.path.clone());
        }
    }
    changes.into_iter().collect()
}

/// Retain private paths and inodes without authorizing the monitor to
/// follow new dependencies. Called with the link locked, before issuing
/// a write permit or committing a consent decision.
pub(super) async fn retain_private_inputs(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    stack: Uuid,
    target: &mut Target,
    source: &Capture,
) -> Result<(), StackError> {
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let mut restricted = link.private_inputs.clone();
    restricted.remember(&source.inputs, &source.binds)?;
    if restricted == link.private_inputs {
        return Ok(());
    }
    let sealed: String = sqlx::query_scalar(
        "SELECT COALESCE(sealedgraph,sealedapplied,sealedbaseline)
         FROM hoststacklinks WHERE stackid=$1 AND generation=$2 FOR UPDATE",
    )
    .bind(stack)
    .bind(link.generation)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    let mut graph = open_baseline(key, stack, link.generation, target, &sealed)?;
    graph.private_inputs = restricted;
    // Fence both earlier reads and in-flight monitoring, even if execution
    // is later refused. Only this claim follows the stricter permissions.
    let sealed = seal_baseline(key, stack, link.generation, target, &graph)?;
    let link = target
        .link
        .as_mut()
        .ok_or(StackError::ProjectIdentityChanged)?;
    link.sequence = sqlx::query_scalar(
        "UPDATE hoststacklinks SET sealedgraph=$2, evidencerevision=evidencerevision+1,
         sourcesequence=sourcesequence+1, nextsourcecheck=now() WHERE generation=$1
         RETURNING selectionrevision+membershiprevision+grantrevision+deploymentrevision+evidencerevision+policyrevision",
    )
    .bind(link.generation)
    .bind(sealed)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    link.private_inputs = graph.private_inputs;
    Ok(())
}

// Emergency revocation needs neither a live executor nor decryption. Resolve
// the actual Platform here rather than accepting a Platform ID from the caller.
async fn admin_link(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    stack: Uuid,
) -> Result<(Uuid, Uuid), StackError> {
    if !caller.administrator {
        return Err(StackError::Forbidden);
    }
    let platform: Uuid =
        sqlx::query_scalar("SELECT platformid FROM hoststacklinks WHERE stackid=$1")
            .bind(stack)
            .fetch_optional(&mut **tx)
            .await
            .map_err(storage)?
            .ok_or(StackError::NotFound)?;
    access(tx, caller, platform, SourceAction::Revoke(stack)).await?;
    let generation = sqlx::query_scalar(
        "SELECT generation FROM hoststacklinks WHERE stackid=$1 AND platformid=$2 FOR UPDATE",
    )
    .bind(stack)
    .bind(platform)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?
    .ok_or(StackError::NotFound)?;
    Ok((platform, generation))
}

pub(super) async fn decisions(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    stack: Uuid,
) -> Result<HostDecisions, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let (_, generation) = admin_link(&mut tx, caller, stack).await?;
    let (pending_count,last_verified,reason):(i64,Option<i64>,Option<String>)=sqlx::query_as(
        "SELECT (SELECT count(*) FROM hoststackholds WHERE generation=$1),
        floor(extract(epoch FROM l.lastsuccessfulcheck))::bigint,
        CASE WHEN l.requiresreview THEN 'Review the restored source mapping and access'
             WHEN p.status<>'Online' THEN 'The executor is offline'
             WHEN EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=$1 AND d.pendingactivation AND d.revokedat IS NULL) THEN 'Import verification pending. If verification fails, revoke Automatic and review the current members.'
             WHEN EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=$1 AND a.settledat IS NULL) THEN 'An operation is still pending'
             WHEN EXISTS(SELECT FROM hoststackholds h WHERE h.generation=$1 AND h.reason IN ('Storage','Quarantined')) THEN 'Resolve the storage or quarantine hold'
             WHEN EXISTS(SELECT FROM hoststackmembers m WHERE m.generation=$1 AND m.suspended AND m.retiredat IS NULL) THEN 'Review suspended members'
             WHEN EXISTS(SELECT FROM hoststackholds h WHERE h.generation=$1 AND h.reason='Candidate')
                AND EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=$1 AND d.kind='Automatic' AND d.revokedat IS NULL)
                THEN CASE WHEN l.continuitylost THEN 'Monitoring was interrupted. Review replacements without a verified survivor.'
                          WHEN l.lastempty IS NOT NULL THEN 'The project was empty. Automatic admission requires the approved named storage and network policy.'
                          ELSE 'Checking replacements. Review current IDs if the approved settings or network changed.' END
             WHEN EXISTS(SELECT FROM hoststackholds h WHERE h.generation=$1) THEN 'Verify pending containers'
             WHEN l.sourcestate IN ('AccessDenied','Unavailable','Invalid','Missing') THEN 'Verify the selected source files'
        END FROM hoststacklinks l JOIN platforms p ON p.id=l.platformid WHERE l.generation=$1")
        .bind(generation).fetch_one(&mut *tx).await.map_err(storage)?;
    let mut result = HostDecisions {
        pending_count,
        last_verified,
        reason,
        ..Default::default()
    };
    for (kind, id) in sqlx::query_as::<_, (String, Uuid)>(
        "SELECT kind,decisionid FROM hoststackdecisions WHERE generation=$1 AND revokedat IS NULL",
    )
    .bind(generation)
    .fetch_all(&mut *tx)
    .await
    .map_err(storage)?
    {
        match kind.as_str() {
            "Automatic" => result.automatic = Some(id),
            "Deployment" => result.deployment = Some(id),
            _ => return Err(StackError::ProjectIdentityChanged),
        }
    }
    tx.commit().await.map_err(storage)?;
    Ok(result)
}

pub(super) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    stack: Uuid,
    platform: Uuid,
    generation: Uuid,
    action: &str,
) -> Result<(), StackError> {
    let name:String=sqlx::query_scalar("UPDATE stacks SET rowversion=rowversion+1 WHERE id=$1 AND stacksource='Host' RETURNING name")
        .bind(stack).fetch_one(&mut **tx).await.map_err(storage)?;
    // A scan started before a decision or journal change cannot reactivate
    // old evidence, even when the visible source bytes have not changed.
    sqlx::query("UPDATE hoststacklinks SET sourcesequence=sourcesequence+1,nextsourcecheck=LEAST(nextsourcecheck,now()+interval '3 seconds') WHERE generation=$1")
        .bind(generation)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    sqlx::query("DELETE FROM hoststackreviews WHERE generation=$1")
        .bind(generation)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    insert_stack_activity(
        tx,
        stack,
        &name,
        platform,
        caller.actor,
        ActivityEventInfo::StackHostAuthorityChanged {
            action: action.into(),
        },
        ActivityStatus::Success,
    )
    .await
}

pub(super) async fn revoke(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    stack: Uuid,
    decision: Uuid,
    expected: HostDecision,
) -> Result<(), StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let (platform, generation) = admin_link(&mut tx, caller, stack).await?;
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM hoststackdecisions WHERE generation=$1 AND decisionid=$2 AND kind=$3 AND revokedat IS NOT NULL)")
        .bind(generation).bind(decision).bind(expected.purpose()).fetch_one(&mut *tx).await.map_err(storage)?{
        return tx.commit().await.map_err(storage);
    }
    let kind: String = sqlx::query_scalar(
        "UPDATE hoststackdecisions SET revokedat=clock_timestamp()
        WHERE generation=$1 AND decisionid=$2 AND kind=$3 AND revokedat IS NULL RETURNING kind",
    )
    .bind(generation)
    .bind(decision)
    .bind(expected.purpose())
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?
    .ok_or_else(|| StackError::Conflict("This Host decision is no longer current.".into()))?;
    let action = if kind == "Automatic" {
        sqlx::query("UPDATE hoststackmembers SET suspended=true WHERE generation=$1 AND retiredat IS NULL AND proof='Automatic'")
            .bind(generation).execute(&mut *tx).await.map_err(storage)?;
        sqlx::query("UPDATE hoststacklinks SET grantrevision=grantrevision+1,membershiprevision=membershiprevision+1,
            scansequence=scansequence+1 WHERE generation=$1")
            .bind(generation).execute(&mut *tx).await.map_err(storage)?;
        "AutomaticRevoked"
    } else {
        sqlx::query(
            "UPDATE hoststacklinks SET deploymentrevision=deploymentrevision+1 WHERE generation=$1",
        )
        .bind(generation)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
        "DeploymentRevoked"
    };
    // Never mark an in-flight command as settled or revoke an unrelated save.
    sqlx::query(
        "UPDATE hoststackattempts SET permitid=NULL,permitexpiresat=NULL
        WHERE generation=$1 AND purpose IN ('Apply','Rollback') AND settledat IS NULL AND permitusedat IS NULL",
    )
    .bind(generation)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    record(&mut tx, caller, stack, platform, generation, action).await?;
    tx.commit().await.map_err(storage)
}

pub(super) async fn change_selection(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    stack: Uuid,
    source: Capture,
    review: Option<Uuid>,
) -> Result<SelectionReview, StackError> {
    let key = store.protector.as_deref();
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let remap = link.mapping != source.mapping;
    if (remap && (!caller.administrator || source.project.is_none() || !HOST_INTEGRATION))
        || link.tree != source.tree
        || source.verified_project_mapping.is_some()
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Change(stack)).await?;
    images::guard(&mut tx, caller, &source).await?;
    let row=sqlx::query("SELECT COALESCE(l.sealedapplied,l.sealedbaseline) sealedbaseline,l.desiredselection,l.requiresreview,
             jsonb_build_array(s.rowversion,l.selectionrevision,l.policyrevision,l.grantrevision,l.deploymentrevision,
               l.membershiprevision,l.evidencerevision,l.confirmedreleaseid) AS revisions
        FROM hoststacklinks l JOIN stacks s ON s.id=l.stackid
        WHERE s.id=$1 AND l.generation=$2 AND s.controlstate='Idle' AND l.project=$3
          AND NOT EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=l.generation AND a.settledat IS NULL)
          AND NOT EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=l.generation AND d.revokedat IS NULL)
          AND ($4 OR NOT EXISTS(SELECT FROM hoststackmembers m WHERE m.generation=l.generation AND m.retiredat IS NULL))
        FOR UPDATE OF l,s")
        .bind(stack).bind(link.generation).bind(source.selection.project_name()).bind(source.project.is_some()).fetch_optional(&mut *tx).await.map_err(storage)?
        .ok_or_else(|| StackError::Conflict("Finish the pending operation and revoke both approvals before changing the selection.".into()))?;
    if source
        .project
        .as_ref()
        .is_some_and(|p| !p.instances.is_empty())
    {
        members::inventory(&mut tx, &target, &source).await?;
    }
    let mut baseline = open_baseline(
        key,
        stack,
        link.generation,
        &target,
        row.try_get("sealedbaseline").map_err(storage)?,
    )?;
    // A revalidation can use an updated installation mapping. Keep the
    // prior private roles even when the new mapping has no prior proof.
    let mut source = source;
    for input in source.inputs.iter().filter(|input| input.role == "compose") {
        let object = input
            .identity
            .split(':')
            .take(2)
            .collect::<Vec<_>>()
            .join(":");
        if !link.private_inputs.allows_document(&input.path, &object) {
            return Err(StackError::Forbidden);
        }
    }
    source.private_inputs.clone_from(&link.private_inputs);
    source
        .private_inputs
        .remember(&source.inputs, &source.binds)?;
    let next = StackSpec::Host(source.selection.clone()).to_storage_value()?;
    let current: Value = row.try_get("desiredselection").map_err(storage)?;
    let restore: bool = row.try_get("requiresreview").map_err(storage)?;
    if baseline.selection.root_id != source.selection.root_id
        || baseline.selection.project_directory != source.selection.project_directory
        || baseline.selection.project_name() != source.selection.project_name()
        || ((restore || remap) && current != next)
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    let held:Vec<String>=sqlx::query_scalar("SELECT containerid FROM hoststackholds WHERE generation=$1 AND reason='Storage' FOR UPDATE")
        .bind(link.generation).fetch_all(&mut *tx).await.map_err(storage)?;
    if !held.is_empty()
        && (!caller.administrator
            || source
                .project
                .as_ref()
                .is_none_or(|p| held.iter().any(|id| p.instances.contains_key(id))))
    {
        return Err(StackError::Conflict("Verify the storage and replace the affected containers outside Citadel before an administrator reviews the mapping.".into()));
    }
    let replaced_services = source
        .bind_changes_since(&baseline)
        .into_iter()
        .filter(|change| change.kind == BindChangeKind::Replaced)
        .map(|change| change.service)
        .collect::<Vec<_>>();
    let replaced = !held.is_empty() || !replaced_services.is_empty();
    if replaced && !caller.administrator {
        return Err(StackError::Forbidden);
    }
    let purpose = if restore || remap {
        "Mapping"
    } else if replaced {
        "DataIdentity"
    } else {
        "Selection"
    };
    let id = review.unwrap_or_else(Uuid::now_v7);
    let versions: Value = row.try_get("revisions").map_err(storage)?;
    let manifest = Zeroizing::new(
        serde_json::to_vec(&(
            "HostSelectionV1",
            purpose,
            id,
            stack,
            link.generation,
            caller.actor.value(),
            caller.credential,
            target.platform,
            &target.daemon,
            target.policy_revision,
            versions,
            &current,
            &source,
        ))
        .map_err(storage)?,
    );
    let proof =
        serde_json::to_string(&<[u8; 32]>::from(Sha256::digest(&*manifest))).map_err(storage)?;
    let changed = changed_files(&baseline, &source);
    let selection_changed = source.selection != baseline.selection;
    if review.is_none() {
        sqlx::query("DELETE FROM hoststackreviews WHERE expiresat<=clock_timestamp()")
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        sqlx::query("INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,generation,purpose,expiresat,sealedevidence)
            VALUES($1,$2,$3,$4,$5,$6,now()+interval '5 minutes',$7)")
            .bind(id).bind(caller.actor.value()).bind(caller.credential).bind(target.platform).bind(link.generation)
            .bind(purpose).bind(seal(key,&proof).map_err(storage)?).execute(&mut *tx).await.map_err(storage)?;
    } else {
        let saved:String=sqlx::query_scalar("DELETE FROM hoststackreviews WHERE id=$1 AND actorid=$2 AND credentialid=$3
            AND platformid=$4 AND generation=$5 AND purpose=$6 AND expiresat>clock_timestamp() RETURNING sealedevidence")
            .bind(id).bind(caller.actor.value()).bind(caller.credential).bind(target.platform).bind(link.generation)
            .bind(purpose).fetch_optional(&mut *tx).await.map_err(storage)?
            .ok_or_else(||StackError::Conflict("Refresh the Host selection review.".into()))?;
        if open(key, &saved).map_err(storage)? != proof {
            return Err(StackError::ProjectIdentityChanged);
        }
        let graph_changed = baseline
            .inputs
            .iter()
            .map(|i| (&i.path, &i.role, i.optional))
            .ne(source.inputs.iter().map(|i| (&i.path, &i.role, i.optional)));
        if remap {
            // Rewrap the old comparison bytes, never today's edited inputs.
            // Retain importmapping and all immutable release snapshots.
            baseline.mapping.clone_from(&source.mapping);
            sqlx::query(
                "UPDATE hoststacklinks SET mappingrevision=$2,
                sealedbaseline=CASE WHEN sealedapplied IS NULL THEN $3 ELSE sealedbaseline END,
                sealedapplied=CASE WHEN sealedapplied IS NOT NULL THEN $3 END WHERE generation=$1",
            )
            .bind(link.generation)
            .bind(&source.mapping)
            .bind(seal_baseline(
                key,
                stack,
                link.generation,
                &target,
                &baseline,
            )?)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        }
        if !held.is_empty() {
            sqlx::query("DELETE FROM hoststackholds WHERE generation=$1 AND reason='Storage' AND containerid=ANY($2)")
                .bind(link.generation).bind(&held).execute(&mut *tx).await.map_err(storage)?;
        }
        if remap || replaced || restore {
            // The held IDs have all gone. A data identity review does not
            // withdraw independently verified access to an unaffected slot.
            // A mapping change or database restore invalidates the whole link.
            sqlx::query(
                "UPDATE hoststackmembers SET suspended=true WHERE generation=$1
                AND retiredat IS NULL AND NOT suspended AND ($2 OR service=ANY($3))",
            )
            .bind(link.generation)
            .bind(remap || restore)
            .bind(&replaced_services)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        }
        // Even when the selection returns to its baseline, an intervening
        // private input must never become readable through the editor.
        let graph = if selection_changed
            || graph_changed
            || replaced
            || source.private_inputs != baseline.private_inputs
        {
            Some(seal_baseline(
                key,
                stack,
                link.generation,
                &target,
                &source,
            )?)
        } else {
            None
        };
        let state = if selection_changed || !changed.is_empty() {
            "Changed"
        } else {
            "Unchanged"
        };
        sqlx::query("UPDATE hoststacklinks SET desiredselection=$2,sealedgraph=$3,selectionrevision=selectionrevision+1,
            sourcesequence=sourcesequence+1,sourcestate=$4,lastsuccessfulcheck=now(),nextsourcecheck=now(),
            requiresreview=false WHERE generation=$1")
            .bind(link.generation).bind(next).bind(graph).bind(state).execute(&mut *tx).await.map_err(storage)?;
        record(
            &mut tx,
            caller,
            stack,
            target.platform,
            link.generation,
            if restore || remap {
                "MappingRevalidated"
            } else if replaced {
                "DataIdentityRevalidated"
            } else {
                "SelectionChanged"
            },
        )
        .await?;
    }
    tx.commit().await.map_err(storage)?;
    Ok(SelectionReview {
        review: review.is_none().then_some(id),
        changed,
        binds: source.binds,
        selection_changed,
    })
}
