use super::*;

/// A project filter alone misses IDs whose stored project or owner changed.
/// Lock those IDs on every alias too. A missing row is a failed scan.
pub(super) async fn inventory(
    tx: &mut Transaction<'_, Postgres>,
    target: &Target,
    source: &Capture,
) -> Result<(), StackError> {
    let project = source.import_candidates()?;
    let ids = project.instances.keys().cloned().collect::<Vec<_>>();
    let rows=sqlx::query("SELECT c.platformid,c.dockercontainerid,c.composeservicename,c.composereplicanumber,
        (c.stack=$2 AND NOT c.issystem AND NOT c.isswarmtask AND NOT c.hascitadelownershiplabels
          AND (c.stackid IS NULL OR EXISTS (SELECT FROM hoststacklinks WHERE generation=$4 AND stackid=c.stackid AND platformid=c.platformid))
          AND c.deploymentid IS NULL AND c.containeroperationid IS NULL AND c.projectionstalesince IS NULL AND c.projectionstalereason IS NULL AND COALESCE(c.controlstate,'Idle')='Idle' ) AS eligible
        FROM containers c JOIN platforms p ON p.id=c.platformid
        WHERE COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=$1
        AND (c.stack=$2 OR c.dockercontainerid=ANY($3)) ORDER BY c.platformid,c.dockercontainerid FOR UPDATE OF c")
        .bind(&target.daemon).bind(&project.name).bind(&ids).bind(target.link.as_ref().map(|l|l.generation)).fetch_all(&mut **tx).await.map_err(storage)?;
    let mut found = std::collections::BTreeSet::new();
    for row in rows {
        let platform: Uuid = row.try_get("platformid").map_err(storage)?;
        let id: &str = row.try_get("dockercontainerid").map_err(storage)?;
        let instance = project
            .instances
            .get(id)
            .ok_or(StackError::ProjectIdentityChanged)?;
        if row
            .try_get::<Option<bool>, _>("eligible")
            .map_err(storage)?
            != Some(true)
            || row
                .try_get::<Option<&str>, _>("composeservicename")
                .map_err(storage)?
                != Some(&instance.service)
            || (!instance.one_off
                && row
                    .try_get::<Option<String>, _>("composereplicanumber")
                    .map_err(storage)?
                    != Some(instance.replica.to_string()))
            || (platform == target.platform && !found.insert(id.to_owned()))
        {
            return Err(StackError::ProjectIdentityChanged);
        }
    }
    if found.iter().ne(ids.iter()) {
        return Err(StackError::ProjectIdentityChanged);
    }
    Ok(())
}

pub(super) async fn reserve(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    generation: Uuid,
    target: &Target,
    project: &HostProject,
    binds: &[BindEvidence],
) -> Result<(), StackError> {
    for (id, m) in &project.instances {
        if m.one_off {
            continue;
        }
        let proof = Zeroizing::new(
            serde_json::to_string(&(
                generation,
                &target.daemon,
                id,
                m,
                binds
                    .iter()
                    .filter(|b| b.effective && b.service == m.service)
                    .collect::<Vec<_>>(),
            ))
            .map_err(storage)?,
        );
        sqlx::query("INSERT INTO hoststackmembers(generation,daemonid,containerid,service,replica,proof,sealedevidence,suspended) VALUES($1,$2,$3,$4,$5,'Import',$6,true)")
            .bind(generation).bind(&target.daemon).bind(id).bind(&m.service).bind(m.replica).bind(seal(key,&proof).map_err(storage)?)
            .execute(&mut **tx).await.map_err(database_error)?;
    }
    Ok(())
}

pub(super) async fn activate(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    stack: Uuid,
    source: Capture,
) -> Result<(), StackError> {
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Change(stack)).await?;
    let sealed:String=sqlx::query_scalar("SELECT sealedbaseline FROM hoststacklinks WHERE stackid=$1 AND generation=$2 AND scansequence=0
        AND membershiprevision=0 AND selectionrevision=0 AND NOT requiresreview AND NOT EXISTS(SELECT FROM hoststackholds WHERE generation=$2) FOR UPDATE")
        .bind(stack).bind(link.generation).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::ProjectIdentityChanged)?;
    let prior = open_baseline(
        store.protector.as_deref(),
        stack,
        link.generation,
        &target,
        &sealed,
    )?;
    if prior != source {
        return Err(StackError::ProjectIdentityChanged);
    }
    inventory(&mut tx, &target, &source).await?;
    sqlx::query("UPDATE hoststackdecisions SET pendingactivation=false WHERE generation=$1 AND kind='Automatic' AND revokedat IS NULL AND pendingactivation")
        .bind(link.generation).execute(&mut *tx).await.map_err(storage)?;
    let ids = source
        .import_candidates()?
        .instances
        .iter()
        .filter(|(_, m)| !m.one_off)
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let count=sqlx::query("UPDATE hoststackmembers SET suspended=false WHERE generation=$1 AND proof='Import' AND containerid=ANY($2) AND retiredat IS NULL AND suspended")
        .bind(link.generation).bind(&ids).execute(&mut *tx).await.map_err(storage)?.rows_affected();
    if count != ids.len() as u64 {
        return Err(StackError::ProjectIdentityChanged);
    }
    let updated:Vec<Option<Uuid>>=sqlx::query_scalar("UPDATE containers SET stackid=$1,rowversion=rowversion+1 WHERE platformid=$2 AND dockercontainerid=ANY($3) AND stackid IS NULL RETURNING stackid")
        .bind(stack).bind(target.platform).bind(&ids).fetch_all(&mut *tx).await.map_err(storage)?;
    if updated.len() != ids.len() || updated.iter().any(|id| *id != Some(stack)) {
        return Err(StackError::ProjectIdentityChanged);
    }
    sqlx::query(
        "UPDATE hoststacklinks SET scansequence=1,membershiprevision=1 WHERE generation=$1",
    )
    .bind(link.generation)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    authority::record(
        &mut tx,
        caller,
        stack,
        target.platform,
        link.generation,
        "Import",
    )
    .await?;
    tx.commit().await.map_err(storage)
}

fn fingerprint(source: &Capture) -> Result<[u8; 32], StackError> {
    let bytes = Zeroizing::new(serde_json::to_vec(source).map_err(storage)?);
    Ok(Sha256::digest(&*bytes).into())
}

pub(super) async fn reservation(
    tx: &mut Transaction<'_, Postgres>,
    stack: Uuid,
    mut target: Target,
    source: &Capture,
    review: Option<(SourceCaller, HostDecision)>,
    remember_network: bool,
) -> Result<MembershipAdmission, StackError> {
    let link = target
        .link
        .as_mut()
        .ok_or(StackError::ProjectIdentityChanged)?;
    // Fence any older worker read too. Interactive and background checks
    // both use the same monotonic semantic revision for activation.
    link.sequence = sqlx::query_scalar("UPDATE hoststacklinks SET sourcesequence=sourcesequence+1 WHERE generation=$1
        RETURNING selectionrevision+membershiprevision+grantrevision+deploymentrevision+evidencerevision+policyrevision")
        .bind(link.generation).fetch_one(&mut **tx).await.map_err(storage)?;
    Ok(MembershipAdmission {
        stack,
        target,
        review,
        expected: fingerprint(source)?,
        remember_network,
    })
}

pub(super) async fn activate_members(
    store: &PostgresStackRepository,
    admission: MembershipAdmission,
    fresh: Capture,
) -> Result<(), StackError> {
    let MembershipAdmission {
        stack,
        target,
        review,
        expected,
        remember_network,
    } = admission;
    if fresh.verified_project_mapping.is_some() || fingerprint(&fresh)? != expected {
        return Err(StackError::ProjectIdentityChanged);
    }
    let project = fresh.import_candidates()?;
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let mut tx = store.pool.begin().await.map_err(storage)?;
    if let Some((caller, action)) = review {
        recheck(&mut tx, caller, &target, SourceAction::Change(stack)).await?;
        if matches!(action, HostDecision::AdmitRelease(_)) {
            ensure_access(
                &mut tx,
                caller.actor,
                caller.administrator,
                stack,
                policy::ViewStackReleases::REQUIREMENT,
            )
            .await?;
        }
        images::guard(&mut tx, caller, &fresh).await?;
    }
    reviews::lock(&mut tx, &target, stack, &fresh.selection).await?;
    let generation = link.generation;
    let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM hoststacklinks l JOIN platforms p ON p.id=l.platformid
        WHERE l.generation=$1 AND l.selectionrevision+l.membershiprevision+l.grantrevision+l.deploymentrevision+l.evidencerevision+l.policyrevision=$2
        AND p.policyrevision=$3 AND p.status='Online' AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone')
        AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid
        AND ($4 OR EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=l.generation AND d.kind='Automatic'
          AND d.revision=l.grantrevision AND d.revokedat IS NULL AND NOT d.pendingactivation))
        AND NOT EXISTS(SELECT FROM hoststackholds h JOIN hoststackmembers m USING(generation,service,replica)
          WHERE h.generation=l.generation AND m.retiredat IS NULL) FOR SHARE OF p)")
        .bind(generation).bind(link.sequence).bind(target.policy_revision).bind(review.is_some())
        .fetch_one(&mut *tx).await.map_err(storage)?;
    if !valid {
        return Err(StackError::ProjectIdentityChanged);
    }
    inventory(&mut tx, &target, &fresh).await?;
    let ids = project
        .instances
        .iter()
        .filter(|(_, m)| !m.one_off)
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    sqlx::query(
        "UPDATE hoststackmembers SET suspended=false WHERE generation=$1 AND retiredat IS NULL
        AND suspended AND NOT interrupted AND containerid=ANY($2) AND proof=$3",
    )
    .bind(generation)
    .bind(&ids)
    .bind(if review.is_some() {
        "Review"
    } else {
        "Automatic"
    })
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    let updated:Vec<Option<Uuid>>=sqlx::query_scalar("UPDATE containers SET stackid=$1,rowversion=rowversion+1
        WHERE platformid=$2 AND dockercontainerid=ANY($3) AND (stackid IS NULL OR stackid=$1) RETURNING stackid")
        .bind(stack).bind(target.platform).bind(&ids).fetch_all(&mut *tx).await.map_err(storage)?;
    if updated.len() != ids.len() || updated.iter().any(|id| *id != Some(stack)) {
        return Err(StackError::ProjectIdentityChanged);
    }
    if remember_network {
        sqlx::query("UPDATE hoststackdecisions SET observedcontinuity=$2 WHERE generation=$1 AND kind='Automatic' AND revokedat IS NULL")
            .bind(generation).bind(&project.continuity[..]).execute(&mut *tx).await.map_err(storage)?;
    }
    sqlx::query("UPDATE hoststacklinks SET lastempty=NULL,continuitylost=false,sourcesequence=sourcesequence+1 WHERE generation=$1")
        .bind(generation).execute(&mut *tx).await.map_err(storage)?;
    advance(&mut tx, generation).await?;
    if let Some((caller, action)) = review {
        authority::record(
            &mut tx,
            caller,
            stack,
            target.platform,
            generation,
            if matches!(action, HostDecision::AdmitRelease(_)) {
                "SnapshotMembersApproved"
            } else {
                "MembersApproved"
            },
        )
        .await?;
    }
    tx.commit().await.map_err(storage)
}

pub(super) async fn decide(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    target: &Target,
    source: &Capture,
    active: &[String],
    action: HostDecision,
) -> Result<(), StackError> {
    let project = source
        .project
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let binds = &source.binds;
    let generation = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?
        .generation;
    let sequence:i64=sqlx::query_scalar("UPDATE hoststacklinks SET scansequence=scansequence+1,lastempty=NULL,membershiprevision=membershiprevision+1 WHERE generation=$1 RETURNING scansequence")
        .bind(generation).fetch_one(&mut **tx).await.map_err(storage)?;
    let ids = project
        .instances
        .iter()
        .filter(|(_, m)| !m.one_off)
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    sqlx::query("UPDATE hoststackmembers SET retiredat=now(),suspended=true WHERE generation=$1 AND retiredat IS NULL AND NOT(containerid=ANY($2))")
        .bind(generation).bind(&ids).execute(&mut **tx).await.map_err(storage)?;
    for (id, m) in &project.instances {
        if m.one_off {
            continue;
        }
        let value = Zeroizing::new(
            serde_json::to_string(&(
                generation,
                &target.daemon,
                id,
                m,
                binds
                    .iter()
                    .filter(|b| b.effective && b.service == m.service)
                    .collect::<Vec<_>>(),
            ))
            .map_err(storage)?,
        );
        let sealed = seal(key, &value).map_err(storage)?;
        if action == HostDecision::Decline {
            if !active.contains(id) {
                sqlx::query("INSERT INTO hoststackholds(id,generation,service,replica,containerid,reason,scansequence,sealedevidence)
                    VALUES(uuidv7(),$1,$2,$3,$4,'Declined',$5,$6) ON CONFLICT DO NOTHING")
                    .bind(generation).bind(&m.service).bind(m.replica).bind(id).bind(sequence).bind(sealed).execute(&mut **tx).await.map_err(storage)?;
            }
            continue;
        }
        let held:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM hoststackholds WHERE generation=$1 AND service=$2 AND replica=$3 AND reason IN ('Storage','Quarantined'))")
            .bind(generation).bind(&m.service).bind(m.replica).fetch_one(&mut **tx).await.map_err(storage)?;
        if held {
            return Err(StackError::Conflict(
                "Remediate the storage or quarantine hold first.".into(),
            ));
        }
        sqlx::query("DELETE FROM hoststackholds WHERE generation=$1 AND service=$2 AND replica=$3 AND reason IN ('Candidate','Ambiguous','Declined')")
            .bind(generation).bind(&m.service).bind(m.replica).execute(&mut **tx).await.map_err(storage)?;
        // Preserve unchanged, already authorized peers and their original
        // grant. Updating suspended/grantrevision also detaches the SQL owner.
        if active.contains(id) {
            let previous: String = sqlx::query_scalar("SELECT sealedevidence FROM hoststackmembers WHERE generation=$1 AND containerid=$2")
                .bind(generation).bind(id).fetch_one(&mut **tx).await.map_err(storage)?;
            if Zeroizing::new(open(key, &previous).map_err(storage)?) == value {
                continue;
            }
        }
        let result=sqlx::query("INSERT INTO hoststackmembers(generation,daemonid,containerid,service,replica,proof,sealedevidence,suspended)
            VALUES($1,$2,$3,$4,$5,'Review',$6,true) ON CONFLICT(generation,containerid) DO UPDATE SET
            sealedevidence=EXCLUDED.sealedevidence,proof='Review',grantrevision=NULL,suspended=true,interrupted=false
            WHERE hoststackmembers.service=EXCLUDED.service AND hoststackmembers.replica=EXCLUDED.replica AND hoststackmembers.retiredat IS NULL")
            .bind(generation).bind(&target.daemon).bind(id).bind(&m.service).bind(m.replica).bind(sealed).execute(&mut **tx).await.map_err(database_error)?;
        if result.rows_affected() != 1 {
            return Err(StackError::ProjectIdentityChanged);
        }
    }
    Ok(())
}

pub(super) async fn reconcile(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    check: &Observation,
) -> Result<(bool, Option<MembershipAdmission>), StackError> {
    let mut activate = None;
    let target = &check.target;
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let generation = link.generation;
    let Some(source) = check
        .scanned
        .as_ref()
        .filter(|s| s.tree == link.tree && s.mapping == link.mapping && s.project.is_some())
    else {
        sqlx::query(
            "UPDATE hoststacklinks SET continuitylost=true,lastempty=NULL WHERE generation=$1",
        )
        .bind(generation)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
        let affected=sqlx::query("UPDATE hoststackmembers SET suspended=true,interrupted=true WHERE generation=$1 AND NOT suspended AND retiredat IS NULL")
            .bind(generation).execute(&mut **tx).await.map_err(storage)?.rows_affected();
        if affected > 0 {
            advance(tx, generation).await?;
        }
        return Ok((affected > 0, None));
    };
    let project = source
        .project
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    if project.name != source.selection.project_name() {
        return Err(StackError::ProjectIdentityChanged);
    }
    // Only a complete, newer scan can clear a vanished candidate or the old
    // side of a temporary overlap. The other ID still needs its own proof.
    // Persistent slot holds, including a declined ID, survive replacements.
    let binds = &source.binds;
    let live_ids = project.instances.keys().cloned().collect::<Vec<_>>();
    let mut changed=sqlx::query("DELETE FROM hoststackholds WHERE generation=$1 AND reason IN ('Candidate','Ambiguous') AND NOT(containerid=ANY($2))")
        .bind(generation).bind(&live_ids).execute(&mut **tx).await.map_err(storage)?.rows_affected()>0;
    let mut previous = std::collections::BTreeSet::new();
    let mut survivors = 0usize;
    let mut conflicts = false;
    let rows=sqlx::query("SELECT containerid,service,replica,sealedevidence,suspended,
        EXISTS(SELECT FROM hoststackholds h WHERE h.generation=m.generation AND h.reason='Ambiguous' AND h.containerid=m.containerid) AS overlapping,
        m.interrupted AS reconnect,
        (proof<>'Automatic' OR EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=m.generation AND d.kind='Automatic' AND d.revision=m.grantrevision AND NOT d.pendingactivation AND d.revokedat IS NULL)) AS allowed
        FROM hoststackmembers m WHERE generation=$1 AND retiredat IS NULL ORDER BY containerid FOR UPDATE")
        .bind(generation).fetch_all(&mut **tx).await.map_err(storage)?;
    for row in rows {
        let id: String = row.try_get("containerid").map_err(storage)?;
        previous.insert(id.clone());
        // Preserve the slot veto even if the old ID disappeared in the
        // same interval as the disk. Absence is not a storage repair.
        let storage_break = project
            .storage_breaks
            .contains(row.try_get::<&str, _>("service").map_err(storage)?);
        if storage_break {
            let inserted=sqlx::query("INSERT INTO hoststackholds(id,generation,service,replica,containerid,reason,scansequence,sealedevidence)
                 SELECT uuidv7(),generation,service,replica,containerid,'Storage',$3,sealedevidence FROM hoststackmembers
                 WHERE generation=$1 AND containerid=$2 ON CONFLICT DO NOTHING")
                .bind(generation).bind(&id).bind(link.sequence).execute(&mut **tx).await.map_err(storage)?;
            changed |= inserted.rows_affected() != 0;
        }
        let Some(live) = project.instances.get(&id) else {
            sqlx::query("UPDATE hoststackmembers SET suspended=true,retiredat=now() WHERE generation=$1 AND containerid=$2")
                .bind(generation).bind(&id).execute(&mut **tx).await.map_err(storage)?;
            changed = true;
            continue;
        };
        let ambiguous = project
            .instances
            .values()
            .filter(|item| {
                !item.one_off && item.service == live.service && item.replica == live.replica
            })
            .count()
            != 1;
        let prior = open(key, row.try_get("sealedevidence").map_err(storage)?)
            .ok()
            .map(Zeroizing::new);
        let prior = prior.as_ref().and_then(|bytes| {
            serde_json::from_str::<(Uuid, String, String, HostInstance, Vec<BindEvidence>)>(bytes)
                .ok()
        });
        let valid = !storage_break
            && !ambiguous
            && !live.one_off
            && row.try_get::<bool, _>("allowed").map_err(storage)?
            && prior.is_some_and(|(g, daemon, member, proof, _)| {
                g == generation
                    && daemon == target.daemon
                    && member == id
                    && proof.service == live.service
                    && proof.replica == live.replica
                    && proof.image_id == live.image_id
                    && proof.contract == live.contract
                    && proof.mounts == live.mounts
                    && proof.bind_create == live.bind_create
                    && proof.volumes == live.volumes
            });
        let was_suspended: bool = row.try_get("suspended").map_err(storage)?;
        // An overlap does not transfer an existing approval to the other ID.
        // Restore only the original proof and only after inventory converges.
        let overlapping: bool = row.try_get("overlapping").map_err(storage)?;
        if valid
            && was_suspended
            && (overlapping || row.try_get::<bool, _>("reconnect").map_err(storage)?)
            && source.model.is_some()
            && source.import_candidates().is_ok()
        {
            match inventory(tx, target, source).await {
                Ok(()) => {
                    sqlx::query("DELETE FROM hoststackholds WHERE generation=$1 AND containerid=$2 AND reason='Ambiguous'")
                        .bind(generation).bind(&id).execute(&mut **tx).await.map_err(storage)?;
                    let recovered: bool=sqlx::query_scalar("UPDATE hoststackmembers SET suspended=false,interrupted=false
                      WHERE generation=$1 AND containerid=$2 AND retiredat IS NULL AND suspended
                      AND NOT EXISTS(SELECT FROM hoststackholds h WHERE h.generation=$1 AND h.service=$3 AND h.replica=$4) RETURNING true")
                        .bind(generation).bind(&id).bind(&live.service).bind(live.replica).fetch_optional(&mut **tx).await.map_err(storage)?.unwrap_or(false);
                    if recovered {
                        let linked: Option<Uuid> = sqlx::query_scalar("UPDATE containers SET stackid=$1,rowversion=rowversion+1
                            WHERE platformid=$2 AND dockercontainerid=$3 AND stackid IS NULL RETURNING stackid")
                            .bind(check.stack).bind(target.platform).bind(&id).fetch_one(&mut **tx).await.map_err(storage)?;
                        if linked != Some(check.stack) {
                            return Err(StackError::ProjectIdentityChanged);
                        }
                        changed = true;
                        survivors += 1;
                        continue;
                    }
                }
                Err(StackError::ProjectIdentityChanged) => (),
                Err(error) => return Err(error),
            }
        }
        if !valid || was_suspended {
            conflicts = true;
            if !was_suspended {
                if ambiguous {
                    let sealed = seal(
                        key,
                        &Zeroizing::new(
                            serde_json::to_string(&(generation, &target.daemon, &id, live))
                                .map_err(storage)?,
                        ),
                    )
                    .map_err(storage)?;
                    sqlx::query("INSERT INTO hoststackholds(id,generation,service,replica,containerid,reason,scansequence,sealedevidence)
                      VALUES(uuidv7(),$1,$2,$3,$4,'Ambiguous',$5,$6) ON CONFLICT DO NOTHING")
                      .bind(generation).bind(&live.service).bind(live.replica).bind(&id).bind(link.sequence).bind(sealed)
                      .execute(&mut **tx).await.map_err(storage)?;
                }
                sqlx::query("UPDATE hoststackmembers SET suspended=true WHERE generation=$1 AND containerid=$2")
                    .bind(generation).bind(&id).execute(&mut **tx).await.map_err(storage)?;
                changed = true;
            }
        } else {
            // A complete Engine scan may have outlived a SQL inventory
            // rebuild. Repair only a verified exact ID under its old grant.
            let restored=sqlx::query("UPDATE containers SET stackid=$1,rowversion=rowversion+1
                 WHERE platformid=$2 AND dockercontainerid=$3 AND stackid IS NULL AND deploymentid IS NULL
                   AND NOT issystem AND NOT isswarmtask AND NOT hascitadelownershiplabels
                   AND projectionstalesince IS NULL AND projectionstalereason IS NULL AND containeroperationid IS NULL
                   AND stack=$4 AND composeservicename=$5 AND composereplicanumber=$6 RETURNING stackid")
                .bind(check.stack).bind(target.platform).bind(&id).bind(&project.name).bind(&live.service).bind(live.replica.to_string())
                .fetch_optional(&mut **tx).await.map_err(storage)?;
            if let Some(row) = restored {
                if row.try_get::<Option<Uuid>, _>("stackid").map_err(storage)? != Some(check.stack)
                {
                    return Err(StackError::ProjectIdentityChanged);
                }
                changed = true;
            }
            survivors += 1;
        }
    }
    let pending = project
        .instances
        .iter()
        .filter(|(id, m)| !m.one_off && !previous.contains(*id))
        .collect::<Vec<_>>();
    if project.instances.is_empty() {
        sqlx::query("UPDATE hoststacklinks SET lastempty=COALESCE(lastempty,now()) WHERE generation=$1 AND NOT continuitylost")
            .bind(generation).execute(&mut **tx).await.map_err(storage)?;
    } else if survivors > 0 && !conflicts && pending.is_empty() {
        sqlx::query(
            "UPDATE hoststacklinks SET lastempty=NULL,continuitylost=false WHERE generation=$1",
        )
        .bind(generation)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    }
    if !pending.is_empty() {
        let grant=sqlx::query("SELECT d.decisionid,d.revision,d.administratorid,d.sealedscope,d.observedcontinuity,l.evidencerevision,
            NOT l.continuitylost AS continuous,l.lastempty IS NULL AS online,COALESCE(l.lastempty>=pg_postmaster_start_time(),false) AS afterempty FROM hoststackdecisions d JOIN hoststacklinks l ON l.generation=d.generation
            WHERE l.generation=$1 AND d.kind='Automatic' AND NOT d.pendingactivation AND d.revokedat IS NULL AND l.grantrevision=d.revision AND NOT l.requiresreview
            AND NOT EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=$1 AND a.settledat IS NULL)
            AND NOT EXISTS(SELECT FROM hoststackholds h WHERE h.generation=$1 AND h.reason<>'Candidate')")
            .bind(generation).fetch_optional(&mut **tx).await.map_err(storage)?;
        // A newly discovered automatic candidate is never selectable on the
        // strength of one sample. Seal the batch (including surviving peers),
        // then require a fresh matching scan under the same decision.
        // A reconnect or incomplete observation invalidates the first
        // sample even when the subsequent Engine state looks identical.
        let evidence_revision = grant
            .as_ref()
            .map(|row| row.try_get::<i64, _>("evidencerevision"))
            .transpose()
            .map_err(storage)?;
        let batch = Sha256::digest(Zeroizing::new(
            serde_json::to_vec(&(
                generation,
                &target.daemon,
                target.policy_revision,
                evidence_revision,
                &source.model,
                &source.binds,
                project,
            ))
            .map_err(storage)?,
        ));
        let mut automatic = None;
        let mut eligible = None;
        tracing::debug!(
            active_grant = grant.is_some(),
            conflicts,
            survivors,
            verified_model = source.model.is_some(),
            "Evaluating Host membership candidates"
        );
        if let Some(grant) = grant
            && !conflicts
            && source.model.is_some()
        {
            let bytes = Zeroizing::new(
                open(key, grant.try_get("sealedscope").map_err(storage)?).map_err(storage)?,
            );
            let (action, id, owner, revision, actor, platform, daemon, policy, approved): (
                HostDecision,
                Uuid,
                Uuid,
                i64,
                Uuid,
                Uuid,
                String,
                i64,
                Capture,
            ) = serde_json::from_str(&bytes).map_err(storage)?;
            let after_empty = grant.try_get::<bool, _>("afterempty").map_err(storage)?;
            // This witness is written only on successful admission after an
            // observed empty interval with the explicit network exception.
            // It pins that network for later scans without editing consent.
            let witnessed = action.bounds().1
                && grant
                    .try_get::<Option<Vec<u8>>, _>("observedcontinuity")
                    .map_err(storage)?
                    .is_some_and(|prior| prior.as_slice() == project.continuity);
            // A continuous online recreation can retain the exact approved
            // network without a named volume. An observed empty interval
            // always requires the stronger durable storage witness.
            let online = grant.try_get::<bool, _>("online").map_err(storage)?;
            let turnover = grant.try_get::<bool, _>("continuous").map_err(storage)?
                && approved.project.as_ref().is_some_and(|prior| {
                    prior.boot == project.boot
                        && prior.volume_identity == project.volume_identity
                        && ((after_empty && prior.volume_identity.is_some())
                            || (online
                                && (witnessed || prior.continuity == project.continuity)
                                && approved
                                    .model
                                    .as_ref()
                                    .is_some_and(|m| !m.networks.is_empty())))
                });
            if action.automatic()
                && (survivors > 0 || turnover)
                && id == grant.try_get::<Uuid, _>("decisionid").map_err(storage)?
                && owner == generation
                && revision == grant.try_get::<i64, _>("revision").map_err(storage)?
                && actor
                    == grant
                        .try_get::<Uuid, _>("administratorid")
                        .map_err(storage)?
                && platform == target.platform
                && daemon == target.daemon
                && policy == target.policy_revision
                && source.import_candidates().is_ok()
                && pending.iter().all(|(_, m)| {
                    approved.permits_member(source, m, action, after_empty || witnessed)
                })
            {
                match inventory(tx, target, source).await {
                    Ok(()) => {
                        eligible = Some(revision);
                        let mut stable = true;
                        for (id, _) in &pending {
                            let prior:Option<String>=sqlx::query_scalar("SELECT sealedevidence FROM hoststackholds
                               WHERE generation=$1 AND containerid=$2 AND reason='Candidate' AND scansequence<$3")
                               .bind(generation).bind(id).bind(link.sequence).fetch_optional(&mut **tx).await.map_err(storage)?;
                            let expected = Zeroizing::new(
                                serde_json::to_string(&(generation, id, eligible, &batch[..]))
                                    .map_err(storage)?,
                            );
                            stable &= prior
                                .and_then(|s| open(key, &s).ok())
                                .is_some_and(|s| s == *expected);
                        }
                        if stable {
                            activate = Some(after_empty && action.bounds().1);
                            automatic = Some(revision);
                        }
                    }
                    Err(StackError::ProjectIdentityChanged) => {
                        tracing::debug!("Host inventory has not converged")
                    }
                    Err(error) => return Err(error),
                }
            }
            tracing::debug!(
                eligible = eligible.is_some(),
                stable = automatic.is_some(),
                "Host membership batch evaluated"
            );
        }
        for (id, m) in pending {
            if project.storage_breaks.contains(&m.service) {
                let proof = Zeroizing::new(
                    serde_json::to_string(&(generation, id, &batch[..])).map_err(storage)?,
                );
                let inserted=sqlx::query("INSERT INTO hoststackholds(id,generation,service,replica,containerid,reason,scansequence,sealedevidence)
                   VALUES(uuidv7(),$1,$2,$3,$4,'Storage',$5,$6) ON CONFLICT DO NOTHING")
                     .bind(generation).bind(&m.service).bind(m.replica).bind(id).bind(link.sequence).bind(seal(key,&proof).map_err(storage)?)
                     .execute(&mut **tx).await.map_err(storage)?;
                changed |= inserted.rows_affected() != 0;
            }
            let value = Zeroizing::new(
                if automatic.is_some() {
                    serde_json::to_string(&(
                        generation,
                        &target.daemon,
                        id,
                        m,
                        binds
                            .iter()
                            .filter(|b| b.effective && b.service == m.service)
                            .collect::<Vec<_>>(),
                    ))
                } else {
                    serde_json::to_string(&(generation, id, eligible, &batch[..]))
                }
                .map_err(storage)?,
            );
            let sealed = seal(key, &value).map_err(storage)?;
            if let Some(revision) = automatic {
                sqlx::query("INSERT INTO hoststackmembers(generation,daemonid,containerid,service,replica,proof,grantrevision,sealedevidence,suspended)
                   VALUES($1,$2,$3,$4,$5,'Automatic',$6,$7,true)")
                    .bind(generation).bind(&target.daemon).bind(id).bind(&m.service).bind(m.replica).bind(revision).bind(sealed)
                    .execute(&mut **tx).await.map_err(database_error)?;
                sqlx::query("DELETE FROM hoststackholds WHERE generation=$1 AND reason='Candidate' AND containerid=$2")
                    .bind(generation).bind(id).execute(&mut **tx).await.map_err(storage)?;
                changed = true;
            } else {
                let prior:Option<String>=sqlx::query_scalar("SELECT sealedevidence FROM hoststackholds WHERE generation=$1 AND containerid=$2 AND reason='Candidate'")
                    .bind(generation).bind(id).fetch_optional(&mut **tx).await.map_err(storage)?;
                if prior
                    .and_then(|s| open(key, &s).ok())
                    .is_none_or(|s| s != *value)
                {
                    sqlx::query("INSERT INTO hoststackholds(id,generation,service,replica,containerid,reason,scansequence,sealedevidence)
                        VALUES(uuidv7(),$1,$2,$3,$4,'Candidate',$5,$6) ON CONFLICT(generation,service,replica,containerid,reason)
                        DO UPDATE SET scansequence=EXCLUDED.scansequence,sealedevidence=EXCLUDED.sealedevidence")
                        .bind(generation).bind(&m.service).bind(m.replica).bind(id).bind(link.sequence).bind(sealed).execute(&mut **tx).await.map_err(storage)?;
                    changed = true;
                    sqlx::query("UPDATE hoststacklinks SET nextsourcecheck=LEAST(nextsourcecheck,now()+interval '3 seconds') WHERE generation=$1")
                        .bind(generation).execute(&mut **tx).await.map_err(storage)?;
                }
            }
        }
    }
    if changed {
        advance(tx, generation).await?;
    }
    let reservation = match activate {
        Some(remember) => {
            Some(reservation(tx, check.stack, target.clone(), source, None, remember).await?)
        }
        None => None,
    };
    Ok((changed, reservation))
}

async fn advance(tx: &mut Transaction<'_, Postgres>, generation: Uuid) -> Result<(), StackError> {
    sqlx::query("UPDATE hoststacklinks SET scansequence=scansequence+1,membershiprevision=membershiprevision+1 WHERE generation=$1")
        .bind(generation).execute(&mut **tx).await.map_err(storage)?;
    sqlx::query("DELETE FROM hoststackreviews WHERE generation=$1")
        .bind(generation)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    Ok(())
}
