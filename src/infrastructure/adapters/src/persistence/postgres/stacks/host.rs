use super::super::{
    authorization::{EFFECTIVE_RESOURCE_PERMISSION, ENABLED_HUMAN_ADMINISTRATOR},
    protected_fields::{open, seal},
};
use super::*;
use citadel_primitives::ResourceType;
use citadel_stacks::host::*;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

async fn access(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    platform: Uuid,
    action: SourceAction,
) -> Result<Target, StackError> {
    if caller.credential.is_nil() {
        return Err(StackError::Forbidden);
    }
    crate::persistence::postgres::identity::users::repository::lock_identity_mutations(tx)
        .await
        .map_err(storage)?;
    let human:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM actors a JOIN users u ON u.actorid=a.id WHERE a.id=$1 AND a.type='User' AND a.isenabled)")
        .bind(caller.actor.value()).fetch_one(&mut **tx).await.map_err(storage)?;
    if !human {
        return Err(StackError::Forbidden);
    }
    if caller.administrator {
        if !sqlx::query_scalar::<_, bool>(ENABLED_HUMAN_ADMINISTRATOR)
            .bind(caller.actor.value())
            .bind(citadel_identity::ADMIN_ROLE_ID)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?
        {
            return Err(StackError::Forbidden);
        }
    } else {
        let (level, bits) = sqlx::query_as::<_, (i32, i32)>(EFFECTIVE_RESOURCE_PERMISSION)
            .bind(caller.actor.value())
            .bind(ResourceType::Platform as i32)
            .bind(platform)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?;
        let p = decode_permission(false, level, bits)?;
        if (!matches!(action, SourceAction::Unmanage(_))
            && !p.allows(policy::HostStackSources::REQUIREMENT))
            || (matches!(action, SourceAction::Link | SourceAction::Unmanage(_))
                && !p.allows(policy::ManageHostStackSources::REQUIREMENT))
        {
            return Err(StackError::Forbidden);
        }
        match action {
            SourceAction::Discover | SourceAction::Link => {
                let level:i32=sqlx::query_scalar(concat!(include_str!("../enabled_actor_scope.sql"),
                    " SELECT COALESCE(max(p.permissionlevel),0)::integer FROM actor_scope a JOIN actorroles ar ON ar.actorid=a.actorid JOIN permissions p ON p.roleid=ar.roleid WHERE p.resourcetype=$2"))
                    .bind(caller.actor.value()).bind(ResourceType::Stack as i32).fetch_one(&mut **tx).await.map_err(storage)?;
                if !decode_permission(false, level, 0)?.allows(policy::CreateStack::REQUIREMENT) {
                    return Err(StackError::Forbidden);
                }
            }
            SourceAction::Review(id) => {
                ensure_access(tx, caller.actor, false, id, policy::ReadStack::REQUIREMENT).await?
            }
            SourceAction::Unmanage(id) => {
                ensure_access(
                    tx,
                    caller.actor,
                    false,
                    id,
                    policy::DeleteStack::REQUIREMENT,
                )
                .await?
            }
        }
    }
    let row=sqlx::query("SELECT platformdescriptor->>'$type' AS kind, COALESCE(platformdescriptor->>'daemonId',platformdescriptor->>'DaemonId','') AS daemon,connectortype,policyrevision,status FROM platforms WHERE id=$1 FOR SHARE")
        .bind(platform).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
    let daemon: String = row.try_get("daemon").map_err(storage)?;
    if !matches!(action, SourceAction::Unmanage(_))
        && (daemon.is_empty()
            || !matches!(
                row.try_get::<&str, _>("kind").map_err(storage)?,
                "Docker" | "DockerStandalone"
            )
            || row.try_get::<&str, _>("connectortype").map_err(storage)? != "Local"
            || row.try_get::<&str, _>("status").map_err(storage)? != "Online")
    {
        return Err(StackError::Conflict(
            "Host sources require an eligible online Local Docker Platform.".into(),
        ));
    }
    let mut target = Target {
        platform,
        daemon,
        policy_revision: row.try_get("policyrevision").map_err(storage)?,
        link: None,
    };
    if let SourceAction::Review(id) = action {
        let row = sqlx::query(
            "SELECT generation,sourcesequence,mappingrevision,treeidentity FROM hoststacklinks
             WHERE stackid=$1 AND platformid=$2 AND daemonid=$3 FOR SHARE",
        )
        .bind(id)
        .bind(platform)
        .bind(&target.daemon)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?
        .ok_or(StackError::ProjectIdentityChanged)?;
        target.link = Some(link_identity(&row)?);
    }
    Ok(target)
}

fn link_identity(row: &PgRow) -> Result<LinkIdentity, StackError> {
    Ok(LinkIdentity {
        generation: row.try_get("generation").map_err(storage)?,
        sequence: row.try_get("sourcesequence").map_err(storage)?,
        mapping: row.try_get("mappingrevision").map_err(storage)?,
        tree: row.try_get("treeidentity").map_err(storage)?,
    })
}

async fn recheck(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    target: &Target,
    action: SourceAction,
) -> Result<(), StackError> {
    let fresh = access(tx, caller, target.platform, action).await?;
    if fresh != *target {
        return Err(StackError::ProjectIdentityChanged);
    }
    Ok(())
}

fn evidence(
    id: Uuid,
    caller: SourceCaller,
    target: &Target,
    source: &Capture,
) -> Result<Zeroizing<String>, StackError> {
    // The preview needs equality evidence only. Keep source bytes in the
    // protected link baseline, never in an expired or abandoned preview.
    let manifest = Zeroizing::new(
        serde_json::to_vec(&(
            "HostLinkV1",
            id,
            caller.actor.value(),
            caller.credential,
            target.platform,
            &target.daemon,
            target.policy_revision,
            source,
        ))
        .map_err(storage)?,
    );
    serde_json::to_string(&<[u8; 32]>::from(Sha256::digest(&*manifest)))
        .map(Zeroizing::new)
        .map_err(storage)
}

async fn vacant(
    tx: &mut Transaction<'_, Postgres>,
    target: &Target,
    source: &Capture,
) -> Result<(), StackError> {
    let project = source.selection.project_name();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,213))")
        .bind(format!("{}/{project}", target.daemon))
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    let occupied:bool=sqlx::query_scalar("WITH targets AS (SELECT id FROM platforms WHERE COALESCE(platformdescriptor->>'daemonId',platformdescriptor->>'DaemonId')=$1)
        SELECT EXISTS(SELECT FROM stackswarmnamespacereservations WHERE platformid IN (SELECT id FROM targets) AND namespace=$2)
        OR EXISTS(SELECT FROM containers WHERE platformid IN (SELECT id FROM targets) AND stack=$2)
        OR EXISTS(SELECT FROM hoststacklinks WHERE daemonid=$1 AND (project=$2 OR treeidentity=$3))
        OR EXISTS(SELECT FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE r.platformid IN (SELECT id FROM targets)
            AND COALESCE(r.spec->>'ProjectName',r.spec->>'projectName',
                NULLIF(trim(both '-' FROM lower(regexp_replace(s.name COLLATE \"C\",'[^a-zA-Z0-9_-]','-','g'))),''),
                'stack-' || replace(s.id::text,'-',''))=$2)")
        .bind(&target.daemon).bind(project).bind(&source.tree).fetch_one(&mut **tx).await.map_err(storage)?;
    if occupied {
        return Err(StackError::ProjectInUse);
    }
    Ok(())
}

fn open_baseline(
    key: Protector<'_>,
    stack: Uuid,
    generation: Uuid,
    target: &Target,
    sealed: &str,
) -> Result<Capture, StackError> {
    let bytes = Zeroizing::new(open(key, sealed).map_err(storage)?);
    let (owner, original, daemon, prior): (Uuid, Uuid, String, Capture) =
        serde_json::from_str(&bytes).map_err(|_| StackError::ProjectIdentityChanged)?;
    if owner != stack
        || generation != original
        || daemon != target.daemon
        || !target.link.as_ref().is_some_and(|link| {
            link.generation == generation
                && link.mapping == prior.mapping
                && link.tree == prior.tree
        })
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    Ok(prior)
}

impl HostRepository for PostgresStackRepository {
    fn next_observation(&self) -> SourceResult<'_, Option<Observation>> {
        Box::pin(async move {
            // Reserve a due check in one short statement. Neither offline
            // targets nor a restart can strand a check in Processing.
            let row = sqlx::query(
                "WITH due AS (
                    SELECT stackid FROM hoststacklinks WHERE nextsourcecheck<=now()
                    ORDER BY nextsourcecheck,stackid LIMIT 1 FOR UPDATE SKIP LOCKED
                )
                UPDATE hoststacklinks l SET sourcesequence=sourcesequence+1,
                    nextsourcecheck=now()+interval '5 minutes'
                FROM due d, platforms p WHERE l.stackid=d.stackid AND l.platformid=p.id
                RETURNING l.stackid,l.generation,l.platformid,l.daemonid,l.mappingrevision,
                    l.treeidentity,l.sourcesequence,p.policyrevision,l.project,
                    CASE WHEN p.status='Online' AND p.connectortype='Local'
                         AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone')
                         AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid
                         THEN l.sealedbaseline END AS baseline"
            ).fetch_optional(&self.pool).await.map_err(storage)?;
            let Some(row) = row else { return Ok(None) };
            let stack = row.try_get("stackid").map_err(storage)?;
            let generation = row.try_get("generation").map_err(storage)?;
            let target = Target {
                platform: row.try_get("platformid").map_err(storage)?,
                daemon: row.try_get("daemonid").map_err(storage)?,
                policy_revision: row.try_get("policyrevision").map_err(storage)?,
                link: Some(link_identity(&row)?),
            };
            let project: String = row.try_get("project").map_err(storage)?;
            let baseline = row
                .try_get::<Option<&str>, _>("baseline")
                .map_err(storage)?
                .and_then(|sealed| {
                    open_baseline(
                        self.protector.as_deref(),
                        stack,
                        generation,
                        &target,
                        sealed,
                    )
                    .ok()
                })
                .filter(|capture| capture.selection.project_name() == project);
            Ok(Some(Observation {
                stack,
                target,
                baseline,
            }))
        })
    }

    fn finish_observation(&self, check: Observation, state: SourceState) -> SourceResult<'_, bool> {
        Box::pin(async move {
            let Some(link) = check.target.link else {
                return Err(StackError::ProjectIdentityChanged);
            };
            // Consume this sequence once. A manual review fences a slow scan.
            let changed = sqlx::query_scalar::<_,bool>(
                "WITH current AS (
                    SELECT l.stackid,l.sourcestate FROM hoststacklinks l JOIN platforms p ON p.id=l.platformid
                    WHERE l.stackid=$1 AND l.generation=$2 AND l.sourcesequence=$3 AND l.platformid=$4
                      AND l.daemonid=$5 AND l.mappingrevision=$6 AND l.treeidentity=$7 AND p.policyrevision=$8
                      AND ($9='Unavailable' OR (p.status='Online' AND p.connectortype='Local'
                        AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone')
                        AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid))
                    FOR UPDATE OF l
                )
                UPDATE hoststacklinks l SET sourcestate=$9,sourcesequence=sourcesequence+1,
                    lastsuccessfulcheck=CASE WHEN $9 IN ('Changed','Unchanged') THEN now() ELSE lastsuccessfulcheck END,
                    nextsourcecheck=CASE WHEN $9='Unavailable' THEN now()+interval '15 minutes' ELSE nextsourcecheck END
                FROM current c WHERE c.stackid=l.stackid RETURNING c.sourcestate<>$9"
            ).bind(check.stack).bind(link.generation).bind(link.sequence)
                .bind(check.target.platform).bind(check.target.daemon).bind(link.mapping).bind(link.tree)
                .bind(check.target.policy_revision).bind(state.as_str())
                .fetch_optional(&self.pool).await.map_err(storage)?;
            Ok(changed.unwrap_or(false))
        })
    }

    fn authorize_source(
        &self,
        caller: SourceCaller,
        platform: Uuid,
        action: SourceAction,
    ) -> SourceResult<'_, Target> {
        Box::pin(async move {
            if self.protector.is_none() {
                return Err(StackError::Conflict(
                    "Host sources require protected storage.".into(),
                ));
            }
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let target = access(&mut tx, caller, platform, action).await?;
            tx.commit().await.map_err(storage)?;
            Ok(target)
        })
    }

    fn preview_link(
        &self,
        caller: SourceCaller,
        target: Target,
        source: Capture,
    ) -> SourceResult<'_, Uuid> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let sealed = seal(
                self.protector.as_deref(),
                &evidence(id, caller, &target, &source)?,
            )
            .map_err(storage)?;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            recheck(&mut tx, caller, &target, SourceAction::Discover).await?;
            vacant(&mut tx, &target, &source).await?;
            sqlx::query("DELETE FROM hoststackreviews WHERE expiresat<=now() OR (actorid=$1 AND platformid=$2 AND purpose='Link')")
                .bind(caller.actor.value()).bind(target.platform).execute(&mut *tx).await.map_err(storage)?;
            sqlx::query("INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,expiresat,sealedevidence) VALUES($1,$2,$3,$4,'Link',now()+interval '5 minutes',$5)")
                .bind(id).bind(caller.actor.value()).bind(caller.credential).bind(target.platform).bind(sealed).execute(&mut *tx).await.map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(id)
        })
    }

    fn link(
        &self,
        caller: SourceCaller,
        target: Target,
        input: CreateStack,
        source: Capture,
        review: Uuid,
    ) -> SourceResult<'_, Uuid> {
        Box::pin(async move {
            if input.platform_id != target.platform
                || input.spec != StackSpec::Host(source.selection.clone())
                || input.stack_source != StackSource::Host
                || input.duplicate_source.is_some()
            {
                return Err(StackError::Forbidden);
            }
            let id = Uuid::now_v7();
            let generation = Uuid::now_v7();
            let key = self.protector.as_deref();
            let expected = evidence(review, caller, &target, &source)?;
            let baseline = Zeroizing::new(
                serde_json::to_string(&(id, generation, &target.daemon, &source))
                    .map_err(storage)?,
            );
            let sealed = seal(key, &baseline).map_err(storage)?;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            recheck(&mut tx, caller, &target, SourceAction::Link).await?;
            vacant(&mut tx, &target, &source).await?;
            let saved:String=sqlx::query_scalar("DELETE FROM hoststackreviews WHERE id=$1 AND actorid=$2 AND credentialid=$3 AND platformid=$4 AND purpose='Link' AND expiresat>clock_timestamp() RETURNING sealedevidence")
                .bind(review).bind(caller.actor.value()).bind(caller.credential).bind(target.platform).fetch_optional(&mut *tx).await.map_err(storage)?
                .ok_or_else(||StackError::Conflict("Refresh the Host link review.".into()))?;
            if Zeroizing::new(open(key, &saved).map_err(storage)?) != expected {
                return Err(StackError::ProjectIdentityChanged);
            }
            insert_stack(key, &mut tx, caller.actor, caller.administrator, id, &input).await?;
            sqlx::query("INSERT INTO hoststacklinks(stackid,generation,platformid,daemonid,project,treeidentity,mappingrevision,sealedbaseline) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind(id).bind(generation).bind(target.platform).bind(&target.daemon).bind(source.selection.project_name()).bind(source.tree).bind(source.mapping).bind(sealed)
                .execute(&mut *tx).await.map_err(database_error)?;
            sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace) VALUES($1,$2,$3)")
                .bind(id).bind(target.platform).bind(source.selection.project_name()).execute(&mut *tx).await.map_err(database_error)?;
            tx.commit().await.map_err(storage)?;
            Ok(id)
        })
    }

    fn compare(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        source: Capture,
    ) -> SourceResult<'_, Comparison> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            recheck(&mut tx, caller, &target, SourceAction::Review(stack)).await?;
            let (generation,sealed):(Uuid,String)=sqlx::query_as("SELECT generation,sealedbaseline FROM hoststacklinks WHERE stackid=$1 AND platformid=$2 AND daemonid=$3 AND treeidentity=$4 AND mappingrevision=$5 FOR SHARE")
                .bind(stack).bind(target.platform).bind(&target.daemon).bind(&source.tree).bind(&source.mapping)
                .fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::ProjectIdentityChanged)?;
            let mut prior = open_baseline(
                self.protector.as_deref(),
                stack,
                generation,
                &target,
                &sealed,
            )?;
            if prior.selection != source.selection {
                return Err(StackError::ProjectIdentityChanged);
            }
            // The reader can narrow an exact, verified whole-root fingerprint
            // to this project. Preserve the originally linked inputs and bind
            // identities, even if the current review found edits.
            let remapped = if let Some(mapping) = source.verified_project_mapping.as_ref() {
                prior.mapping.clone_from(mapping);
                let bytes = Zeroizing::new(
                    serde_json::to_string(&(stack, generation, &target.daemon, &prior))
                        .map_err(storage)?,
                );
                Some(seal(self.protector.as_deref(), &bytes).map_err(storage)?)
            } else {
                None
            };
            let changed = source
                .inputs
                .iter()
                .chain(&prior.inputs)
                .filter(|input| {
                    let same =
                        |other: &&Input| other.role == input.role && other.path == input.path;
                    prior.inputs.iter().find(same).map(|p| &p.contents)
                        != source.inputs.iter().find(same).map(|p| &p.contents)
                })
                .map(|i| i.path.clone())
                .collect::<std::collections::BTreeSet<_>>();
            let state = if changed.is_empty() {
                SourceState::Unchanged
            } else {
                SourceState::Changed
            };
            let status_changed: bool = sqlx::query_scalar(
                "WITH prior AS (SELECT stackid,sourcestate FROM hoststacklinks WHERE stackid=$1 FOR UPDATE)
                 UPDATE hoststacklinks l SET sourcestate=$2,lastsuccessfulcheck=now(),
                    mappingrevision=COALESCE($3,l.mappingrevision),sealedbaseline=COALESCE($4,l.sealedbaseline),
                    sourcesequence=sourcesequence+1,nextsourcecheck=now()+interval '5 minutes'
                 FROM prior WHERE prior.stackid=l.stackid RETURNING prior.sourcestate<>$2"
            ).bind(stack).bind(state.as_str()).bind(&source.verified_project_mapping).bind(remapped)
                .fetch_one(&mut *tx).await.map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            let bind_changes = source.bind_changes_since(&prior);
            Ok(Comparison {
                bind_sources_changed: bind_changes
                    .iter()
                    .any(|change| change.kind == BindChangeKind::Replaced),
                bind_changes,
                binds: source.binds,
                status_changed,
                selection: source.selection,
                changed: changed.into_iter().collect(),
            })
        })
    }

    fn unmanage(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        expected: i64,
        project: String,
    ) -> SourceResult<'_, ()> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let platform =
                sqlx::query_scalar("SELECT platformid FROM hoststacklinks WHERE stackid=$1")
                    .bind(stack)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?
                    .ok_or(StackError::NotFound)?;
            access(&mut tx, caller, platform, SourceAction::Unmanage(stack)).await?;
            let row=sqlx::query("SELECT s.name,s.description,s.driftpolicy FROM hoststacklinks l JOIN stacks s ON s.id=l.stackid
                WHERE s.stacksource='Host' AND s.id=$1 AND s.rowversion=$2 AND s.controlstate='Idle' AND l.platformid=$3 AND l.project=$4
                AND NOT EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=l.generation AND a.settledat IS NULL)
                FOR UPDATE OF l,s")
                .bind(stack).bind(expected).bind(platform).bind(&project).fetch_optional(&mut *tx).await.map_err(storage)?
                .ok_or_else(||StackError::Conflict("Check the project name, Stack version and outstanding operations.".into()))?;
            let name: String = row.try_get("name").map_err(storage)?;
            let snapshot = StackActivitySnapshot {
                id: stack,
                name: name.clone(),
                description: row.try_get("description").map_err(storage)?,
                stack_source: "Host".into(),
                drift_policy: row.try_get("driftpolicy").map_err(storage)?,
                stack_release: None,
            };
            insert_stack_activity(
                &mut tx,
                stack,
                &name,
                platform,
                caller.actor,
                ActivityEventInfo::StackUnmanaged { stack: snapshot },
                ActivityStatus::Success,
            )
            .await?;
            super::super::bindings::lifecycle::remove_workload(
                &mut tx,
                caller.actor,
                citadel_bindings::ResourceBindingScope::Stack,
                stack,
            )
            .await
            .map_err(storage)?;
            super::super::tags::links::remove_for_deleted_resource(
                &mut tx,
                citadel_tags::TaggableResourceType::Stack,
                stack,
            )
            .await
            .map_err(storage)?;
            sqlx::query("DELETE FROM stacks WHERE id=$1")
                .bind(stack)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            tx.commit().await.map_err(storage)
        })
    }
}
