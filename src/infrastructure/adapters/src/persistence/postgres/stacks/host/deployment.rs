use super::*;
use crate::persistence::postgres::bindings::files;
use citadel_primitives::{environment::BindingEvidence, file_binding::FileBinding};

// Protected tuple sealed when the administrator approves deployment.
type DeploymentScope = (
    HostDecision,
    Uuid,
    Uuid,
    i64,
    Uuid,
    Uuid,
    String,
    i64,
    Capture,
    (Vec<FileBinding>, Option<(Uuid, i64, bool)>),
);

/// Resolve references only. The existing Stack resolver opens the provider
/// later and verifies these exact winning rows again after the claim.
pub(super) async fn references(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    stack: Uuid,
    source: &Capture,
) -> Result<(Vec<FileBinding>, BindingEvidence, Option<Value>), StackError> {
    let model = source.model.as_ref().ok_or_else(stale)?;
    if !model.excluded_bindings.is_empty()
        && !files::winning_rows(
            &mut **tx,
            "Stack",
            Some(stack),
            Some(&model.excluded_bindings),
            false,
        )
        .await
        .map_err(storage)?
        .is_empty()
    {
        return Err(StackError::Conflict(
            "A binding is referenced outside an active, reviewed environment destination.".into(),
        ));
    }
    if model.services.values().any(|s| s.pull_policy != "never") {
        ensure_access(
            tx,
            caller.actor,
            caller.administrator,
            stack,
            policy::PullStack::REQUIREMENT,
        )
        .await?;
    }
    let names = model.consumers.keys().cloned().collect::<Vec<_>>();
    if names.is_empty() {
        if model.requires_bindings {
            return Err(stale());
        }
        return Ok(Default::default());
    }
    let rows = files::effective(&mut **tx, "Stack", stack, &names, &[], false)
        .await
        .map_err(storage)?
        .ok_or_else(stale)?;
    if model.requires_bindings
        && (model.required_bindings.is_empty()
            || model.required_bindings.iter().any(|name| {
                !rows
                    .iter()
                    .any(|row| row.try_get::<&str, _>("name").ok() == Some(name.as_str()))
            }))
    {
        return Err(StackError::Conflict(
            "Provide a reviewed binding for every required service environment destination.".into(),
        ));
    }
    let mut links = vec![];
    for row in &rows {
        ensure_access(
            tx,
            caller.actor,
            caller.administrator,
            stack,
            policy::ReadStackBindings::REQUIREMENT,
        )
        .await?;
        let mut link = files::source(row)
            .map_err(storage)?
            .ok_or(StackError::Forbidden)?;
        let consumers = model.consumers.get(&link.name).ok_or_else(stale)?;
        for (service, key) in consumers {
            let spec = model.services.get(service).ok_or_else(stale)?;
            if link.secret_ref.is_some() {
                ensure_access(
                    tx,
                    caller.actor,
                    caller.administrator,
                    stack,
                    policy::WriteStackBindings::REQUIREMENT,
                )
                .await?;
                if !spec
                    .image
                    .rsplit_once("@sha256:")
                    .is_some_and(|(repo, id)| {
                        !repo.is_empty()
                            && id.len() == 64
                            && id.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                {
                    return Err(StackError::Conflict(
                        "Pin the private environment consumer by immutable repository digest."
                            .into(),
                    ));
                }
            }
            link.destinations.push(format!("{service}/{key}"));
        }
        links.push(link);
    }
    let evidence = files::evidence(&names, &[], &rows);
    let baseline = files::source_baseline(&names, &links, &rows).map_err(storage)?;
    Ok((links, evidence, Some(baseline)))
}

fn stale() -> StackError {
    StackError::ProjectIdentityChanged
}
fn action(request: DeployRequest) -> SourceAction {
    SourceAction::Deploy(request.stack, request.rollback.is_some())
}

pub(super) async fn lookup(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    request: DeployRequest,
) -> Result<Option<DeployReview>, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let stack = request.stack;
    receipt_access(&mut tx, caller, action(request)).await?;
    let row=sqlx::query("SELECT a.sealedevidence,a.decision,a.actorid,a.credentialid,a.purpose FROM hoststackattempts a JOIN hoststacklinks l ON l.generation=a.generation
        WHERE l.stackid=$1 AND a.operationkey=$2")
        .bind(stack).bind(request.operation).fetch_optional(&mut *tx).await.map_err(storage)?;
    if let Some(row) = row {
        if row.try_get::<Uuid, _>("actorid").map_err(storage)? != caller.actor.value()
            || row.try_get::<Uuid, _>("credentialid").map_err(storage)? != caller.credential
            || row.try_get::<&str, _>("purpose").map_err(storage)? != request.purpose()
            || open(
                store.protector.as_deref(),
                row.try_get("sealedevidence").map_err(storage)?,
            )
            .map_err(storage)?
                != serde_json::to_string(&request).map_err(storage)?
        {
            return Err(stale());
        }
        let outcome = row
            .try_get::<Option<String>, _>("decision")
            .map_err(storage)?
            .unwrap_or_else(|| "In progress".into());
        return Ok(Some(DeployReview {
            expires_at: None,
            operation: request.operation,
            review: None,
            changes: vec![],
            outcome: Some(outcome),
        }));
    }
    tx.commit().await.map_err(storage)?;
    Ok(None)
}
pub(super) async fn attempts(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    stack: Uuid,
) -> Result<Vec<HostAttempt>, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let platform = sqlx::query_scalar("SELECT platformid FROM hoststacklinks WHERE stackid=$1")
        .bind(stack)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?
        .ok_or(StackError::NotFound)?;
    access(&mut tx, caller, platform, SourceAction::History(stack)).await?;
    let rows=sqlx::query("SELECT a.id,a.actorid,floor(extract(epoch from a.claimedat))::bigint started,
         CASE WHEN $3 THEN a.observedids END observedids,
         a.executor,a.purpose,a.commandoutcome,a.verification,a.decision,h.releaseid,
         COALESCE(h.releaseid=l.confirmedreleaseid,false) AS current_release,a.settledat IS NULL AS blocked
        FROM hoststacklinks l JOIN hoststackattempts a ON a.generation=l.generation
        LEFT JOIN hoststacksnapshots h ON h.attemptid=a.id AND h.generation=l.generation
        WHERE l.stackid=$1 AND l.platformid=$2 AND a.purpose IN ('Apply','Rollback','State') ORDER BY a.claimedat DESC,a.id DESC LIMIT 100")
        .bind(stack).bind(platform).bind(caller.administrator).fetch_all(&mut *tx).await.map_err(storage)?;
    tx.commit().await.map_err(storage)?;
    rows.into_iter()
        .map(|row| {
            Ok(HostAttempt {
                observed_ids: row.try_get("observedids").map_err(storage)?,
                id: row.try_get("id").map_err(storage)?,
                requested_by: row.try_get("actorid").map_err(storage)?,
                executor: row.try_get("executor").map_err(storage)?,
                claimed_at: row.try_get("started").map_err(storage)?,
                action: row.try_get("purpose").map_err(storage)?,
                command: row.try_get("commandoutcome").map_err(storage)?,
                verification: row.try_get("verification").map_err(storage)?,
                decision: row.try_get("decision").map_err(storage)?,
                release: row.try_get("releaseid").map_err(storage)?,
                current: row.try_get("current_release").map_err(storage)?,
                blocked: row.try_get("blocked").map_err(storage)?,
            })
        })
        .collect()
}

pub(super) async fn snapshot(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    stack: Uuid,
    release: Uuid,
    membership: bool,
) -> Result<Capture, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    if membership {
        recheck(&mut tx, caller, &target, SourceAction::Change(stack)).await?;
        ensure_access(
            &mut tx,
            caller.actor,
            caller.administrator,
            stack,
            policy::ViewStackReleases::REQUIREMENT,
        )
        .await?;
        if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM hoststacklinks WHERE stackid=$1 AND confirmedreleaseid=$2)",
        )
        .bind(stack)
        .bind(release)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?
        {
            return Err(stale());
        }
    } else {
        recheck(&mut tx, caller, &target, SourceAction::Deploy(stack, true)).await?;
    }
    let source = protected_release(&mut tx, store, &target, stack, release).await?;
    tx.commit().await.map_err(storage)?;
    Ok(source)
}

// The source in a release is pre-launch. Only the authenticated completion
// records the effective running contract after bindings and Compose defaults.
type CompletedJournal = (Uuid, Uuid, Uuid, Uuid, Capture, String, String, HostProject);

pub(super) async fn confirmed_project(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    generation: Uuid,
    release: Uuid,
) -> Result<HostProject, StackError> {
    let (attempt, fence, permit, sealed): (Uuid, Uuid, Uuid, String) = sqlx::query_as(
        "SELECT a.id,a.claimfence,a.permitid,a.sealedjournal FROM hoststacksnapshots h
         JOIN hoststackattempts a ON a.id=h.attemptid AND h.generation=a.generation
         WHERE h.generation=$1 AND h.releaseid=$2 AND a.decision='Confirmed' AND a.commandoutcome='Succeeded'
          AND a.verification='Verified' AND a.settledat IS NOT NULL AND a.permitusedat IS NOT NULL FOR SHARE OF h,a")
        .bind(generation).bind(release).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or_else(stale)?;
    let bytes = Zeroizing::new(open(key, &sealed).map_err(|_| stale())?);
    let (id, owner, claim, issued, _, command, verification, project): CompletedJournal =
        serde_json::from_str(&bytes).map_err(|_| stale())?;
    if (attempt, generation, fence, permit) != (id, owner, claim, issued)
        || command != "Succeeded"
        || verification != "Verified"
        || !project.storage_breaks.is_empty()
    {
        return Err(stale());
    }
    Ok(project)
}

async fn protected_release(
    tx: &mut Transaction<'_, Postgres>,
    store: &PostgresStackRepository,
    target: &Target,
    stack: Uuid,
    release: Uuid,
) -> Result<Capture, StackError> {
    let generation = target.link.as_ref().ok_or_else(stale)?.generation;
    let (sealed,spec):(String,Value)=sqlx::query_as("SELECT h.sealedinputs,r.spec FROM hoststacksnapshots h
        JOIN stackreleases r ON h.releaseid=r.id AND r.stackid=h.stackid
        JOIN hoststackattempts a ON a.id=h.attemptid AND h.generation=a.generation
        WHERE h.generation=$1 AND h.stackid=$2 AND h.releaseid=$3 AND r.platformid=$4
          AND r.source IS NULL AND r.status<>'Created' AND a.decision='Confirmed'
          AND a.purpose IN ('Apply','Rollback') AND a.settledat IS NOT NULL AND a.permitusedat IS NOT NULL
        FOR SHARE OF h,r,a")
        .bind(generation).bind(stack).bind(release).bind(target.platform).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or_else(stale)?;
    let bytes = Zeroizing::new(open(store.protector.as_deref(), &sealed).map_err(|_| stale())?);
    let (id, owner, link, platform, daemon, mut source): (Uuid, Uuid, Uuid, Uuid, String, Capture) =
        serde_json::from_str(&bytes).map_err(|_| stale())?;
    if id != release
        || owner != stack
        || link != generation
        || platform != target.platform
        || daemon != target.daemon
    {
        return Err(stale());
    }
    let current = target.link.as_ref().ok_or_else(stale)?;
    if source.tree != current.tree
        || spec != StackSpec::Host(source.selection.clone()).to_storage_value()?
    {
        return Err(stale());
    }
    // Frozen will independently prove every original storage identity
    // through the current administrator-reviewed mapping.
    source.mapping.clone_from(&current.mapping);
    Ok(source)
}

// The executor replaces the historical inventory with a fresh observation.
// Only that inventory may vary. Image identities and every frozen input must
// still match the selected release at claim, permit and settlement.
async fn check_rollback(
    tx: &mut Transaction<'_, Postgres>,
    store: &PostgresStackRepository,
    target: &Target,
    request: DeployRequest,
    source: &Capture,
) -> Result<(), StackError> {
    let Some(release) = request.rollback else {
        return Ok(());
    };
    let saved = protected_release(tx, store, target, request.stack, release).await?;
    if saved.selection != source.selection
        || saved.tree != source.tree
        || saved.mapping != source.mapping
        || saved.inputs != source.inputs
        || saved.model != source.model
        || saved.binds != source.binds
        || saved.private_inputs != source.private_inputs
        || saved.project.as_ref().ok_or_else(stale)?.images
            != source.project.as_ref().ok_or_else(stale)?.images
    {
        return Err(stale());
    }
    Ok(())
}

pub(super) async fn claim(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    mut target: Target,
    request: DeployRequest,
    source: Capture,
) -> Result<Deployment, StackError> {
    let key = store.protector.as_deref();
    let stack = request.stack;
    let link = target.link.as_ref().ok_or_else(stale)?;
    if source.tree != link.tree
        || source.mapping != link.mapping
        || source.verified_project_mapping.is_some()
        || source.project.is_none()
        || !caller.administrator && source.binds.iter().any(|b| b.effective)
    {
        return Err(StackError::Forbidden);
    }
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, action(request)).await?;
    let desired: Value =
        sqlx::query_scalar("SELECT desiredselection FROM hoststacklinks WHERE generation=$1")
            .bind(link.generation)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
    let StackSpec::Host(selection) = StackSpec::from_storage_value(desired)? else {
        return Err(stale());
    };
    if request.rollback.is_none() && selection != source.selection
        || source.selection.project_name() != selection.project_name()
    {
        return Err(stale());
    }
    let versions = reviews::lock(&mut tx, &target, stack, &selection).await?;
    check_rollback(&mut tx, store, &target, request, &source).await?;
    let version = versions[0].as_i64().ok_or_else(stale)?;
    let row=sqlx::query("SELECT d.decisionid,d.sealedscope,d.revision,d.administratorid FROM hoststackdecisions d JOIN hoststacklinks l ON l.generation=d.generation
        WHERE d.generation=$1 AND d.kind='Deployment' AND d.revokedat IS NULL AND l.deploymentrevision=d.revision
        AND NOT EXISTS(SELECT FROM hoststackholds WHERE generation=$1)
        AND NOT EXISTS(SELECT FROM hoststackmembers WHERE generation=$1 AND suspended AND retiredat IS NULL)
        AND NOT EXISTS(SELECT FROM hoststackattempts WHERE generation=$1 AND operationkey=$2) FOR SHARE OF d")
        .bind(link.generation).bind(request.operation).fetch_optional(&mut *tx).await.map_err(storage)?
        .ok_or_else(||StackError::Conflict("Check deployment approval, active holds and the operation key.".into()))?;
    let bytes =
        Zeroizing::new(open(key, row.try_get("sealedscope").map_err(storage)?).map_err(storage)?);
    let (
        kind,
        id,
        generation,
        revision,
        actor,
        platform,
        daemon,
        policy,
        scope,
        (approved_links, approved_registry),
    ): DeploymentScope = serde_json::from_str(&bytes).map_err(storage)?;
    let model = source.model.as_ref().ok_or_else(stale)?;
    let approved = scope.model.as_ref().ok_or_else(stale)?;
    if kind != HostDecision::Deployment
        || !model.services.values().any(|s| s.replicas > 0)
        || id != row.try_get::<Uuid, _>("decisionid").map_err(storage)?
        || generation != link.generation
        || revision != row.try_get::<i64, _>("revision").map_err(storage)?
        || actor != row.try_get::<Uuid, _>("administratorid").map_err(storage)?
        || platform != target.platform
        || daemon != target.daemon
        || policy != target.policy_revision
        || scope.selection != source.selection
        || scope.binds != source.binds
        || scope.mapping != source.mapping
        || scope.tree != source.tree
        || approved.executable != model.executable
        || approved.version != model.version
        || scope.project.as_ref().ok_or_else(stale)?.images
            != source.project.as_ref().ok_or_else(stale)?.images
        || approved.scope != model.scope
        || approved.consumers != model.consumers
        || ((!approved_links.is_empty() || approved.scope == [0; 32])
            && approved.digest != model.digest)
    {
        return Err(StackError::Conflict(
            "The reviewed service effects exceed this deployment approval.".into(),
        ));
    }
    let (links, binding_evidence, _) = references(&mut tx, caller, stack, &source).await?;
    let registry = images::guard(&mut tx, caller, &source).await?;
    if links != approved_links || registry != approved_registry {
        return Err(StackError::Conflict(
            "Review the current binding sources and their destinations.".into(),
        ));
    }
    let project = source.project.as_ref().ok_or_else(stale)?;
    let members=sqlx::query_scalar::<_,String>("SELECT containerid FROM hoststackmembers WHERE generation=$1 AND retiredat IS NULL AND NOT suspended ORDER BY containerid FOR UPDATE")
        .bind(generation).fetch_all(&mut *tx).await.map_err(storage)?;
    if members.iter().ne(project.instances.keys()) || project.instances.values().any(|i| i.one_off)
    {
        return Err(stale());
    }
    if members.is_empty() {
        let occupied:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM containers c JOIN platforms p ON c.platformid=p.id WHERE
            COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=$1 AND c.stack=$2)")
            .bind(&target.daemon).bind(&project.name).fetch_one(&mut *tx).await.map_err(storage)?;
        if occupied || project.resources != <[u8; 32]>::from(Sha256::digest(b"{}")) {
            return Err(stale());
        }
    } else {
        members::inventory(&mut tx, &target, &source).await?;
    }
    let review = reviews::Review {
        key,
        caller,
        target: &target,
        stack,
        revisions: versions,
        purpose: request.purpose(),
    };
    let pending = review
        .check(
            &mut tx,
            request.review,
            (
                id,
                request.operation,
                request.rollback,
                &source,
                &members,
                &links,
                &binding_evidence.revisions,
                registry,
            ),
        )
        .await?;
    if pending.is_some() {
        let mut changes = vec![];
        if let Some((id, _, true)) = registry {
            changes.push(format!(
                "Registry {id} · credentials restricted to the approved host and namespace"
            ));
        }
        if let Some(images) = &source.selection.images {
            for binding in &images.prebuilt {
                changes.push(format!(
                    "{} · published build {} · Citadel-only image override",
                    binding.service, binding.run_id
                ));
            }
        }
        for bind in source.binds.iter().filter(|b| b.effective) {
            changes.push(format!(
                "{} · {} · {}{}",
                bind.service,
                bind.target,
                if bind.read_only {
                    "read-only"
                } else {
                    "read/write"
                },
                if bind.creates_host_path() {
                    " · directory creation possible"
                } else {
                    ""
                }
            ));
        }
        for (id, instance) in &project.instances {
            changes.push(format!(
                "{} #{} · {} · {}",
                instance.service, instance.replica, instance.state, id
            ));
        }
        for link in &links {
            for destination in &link.destinations {
                changes.push(format!(
                    "{} → {destination} · {} binding",
                    link.name, link.scope
                ));
            }
        }
        for (service, plan) in &model.services {
            changes.push(format!(
                "{service} · {} · pull policy {}{}",
                plan.image,
                plan.pull_policy,
                if pinned(&plan.image) {
                    ""
                } else {
                    " · mutable tag, coordinate external image changes"
                }
            ));
            let current = project
                .instances
                .values()
                .filter(|m| &m.service == service)
                .count();
            if current > plan.replicas as usize {
                changes.push(format!(
                    "{service} · reducing {current} replicas to {} can remove containers",
                    plan.replicas
                ));
            }
            if project
                .instances
                .values()
                .any(|m| &m.service == service && m.state != "running")
            {
                changes.push(format!(
                    "{service} · stopped containers may start or be replaced"
                ));
            }
            let matches = project
                .instances
                .values()
                .filter(|m| {
                    &m.service == service
                        && m.config_hash == plan.config_hash
                        && m.state == "running"
                })
                .count();
            changes.push(format!(
                "{service} · {} replicas · {matches} already match",
                plan.replicas
            ));
        }
        let expires_at = sqlx::query_scalar(
            "SELECT floor(extract(epoch FROM expiresat))::bigint FROM hoststackreviews WHERE id=$1",
        )
        .bind(pending)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        return Ok(Deployment::Review(DeployReview {
            expires_at: Some(expires_at),
            review: pending,
            operation: request.operation,
            changes,
            outcome: None,
        }));
    }
    let id = Uuid::now_v7();
    let fence = Uuid::now_v7();
    let bytes = Zeroizing::new(
        serde_json::to_string(&(id, generation, fence, &review.revisions, &source))
            .map_err(storage)?,
    );
    sqlx::query("INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,grantrevision,deploymentrevision,membershiprevision,sealedevidence,sealedjournal)
        SELECT $1,generation,$3,$4,$5,$6,$7,grantrevision,deploymentrevision,membershiprevision,$8,$9 FROM hoststacklinks WHERE generation=$2")
        .bind(id).bind(generation).bind(request.operation).bind(caller.actor.value()).bind(caller.credential).bind(request.purpose()).bind(fence)
        .bind(seal(key,&serde_json::to_string(&request).map_err(storage)?).map_err(storage)?).bind(seal(key,&bytes).map_err(storage)?)
        .execute(&mut *tx).await.map_err(database_error)?;
    authority::retain_private_inputs(&mut tx, key, stack, &mut target, &source).await?;
    tx.commit().await.map_err(storage)?;
    Ok(Deployment::Claimed(Box::new(DeploymentClaim {
        registry,
        links,
        binding_evidence,
        caller,
        request,
        id,
        fence,
        version,
        target,
        source,
    })))
}

fn verify_pending(
    key: Option<&dyn citadel_identity::SecretProtector>,
    claim: &DeploymentClaim,
    generation: Uuid,
    journal: &str,
    evidence: &str,
) -> Result<(), StackError> {
    let request = claim.request;
    let (id, original, fence, versions, source): (Uuid, Uuid, Uuid, Value, Capture) =
        serde_json::from_str(journal).map_err(storage)?;
    if id != claim.id
        || original != generation
        || fence != claim.fence
        || versions[0] != claim.version
        || source != claim.source
        || open(key, evidence).map_err(storage)?
            != serde_json::to_string(&request).map_err(storage)?
    {
        return Err(stale());
    }
    Ok(())
}

pub(super) async fn check_claim(
    tx: &mut Transaction<'_, Postgres>,
    store: &PostgresStackRepository,
    claim: &DeploymentClaim,
) -> Result<(), StackError> {
    let request = claim.request;
    let generation = claim.target.link.as_ref().ok_or_else(stale)?.generation;
    recheck(tx, claim.caller, &claim.target, action(request)).await?;
    let proof = sqlx::query("SELECT a.sealedjournal,a.sealedevidence
        FROM hoststackattempts a JOIN hoststacklinks l USING(generation) JOIN stacks s ON s.id=l.stackid
        WHERE a.id=$1 AND a.claimfence=$2 AND l.generation=$3 AND s.id=$4 AND s.rowversion=$5
          AND a.actorid=$6 AND a.credentialid=$7 AND a.operationkey=$8 AND a.purpose=$9
          AND a.permitusedat IS NULL AND a.settledat IS NULL AND a.decision IS NULL AND NOT l.requiresreview
          AND (a.grantrevision,a.membershiprevision,a.deploymentrevision)=(l.grantrevision,l.membershiprevision,l.deploymentrevision)
          AND EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=l.generation AND d.kind='Deployment' AND d.revision=l.deploymentrevision AND d.revokedat IS NULL)
          AND NOT EXISTS(SELECT FROM hoststackholds h WHERE h.generation=l.generation)
        FOR SHARE OF a,l,s")
        .bind(claim.id).bind(claim.fence).bind(generation).bind(request.stack).bind(claim.version)
        .bind(claim.caller.actor.value()).bind(claim.caller.credential).bind(request.operation).bind(request.purpose())
        .fetch_optional(&mut **tx).await.map_err(storage)?.ok_or_else(stale)?;
    let key = store.protector.as_deref();
    let journal = Zeroizing::new(
        open(key, proof.try_get("sealedjournal").map_err(storage)?).map_err(storage)?,
    );
    verify_pending(
        key,
        claim,
        generation,
        &journal,
        proof.try_get("sealedevidence").map_err(storage)?,
    )?;
    check_rollback(tx, store, &claim.target, request, &claim.source).await?;
    let (links, evidence, _) = references(tx, claim.caller, request.stack, &claim.source).await?;
    if links != claim.links
        || evidence != claim.binding_evidence
        || images::guard(tx, claim.caller, &claim.source).await? != claim.registry
    {
        return Err(stale());
    }
    Ok(())
}

pub(super) async fn permit(
    store: &PostgresStackRepository,
    claim: &DeploymentClaim,
) -> Result<DeployPermit, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    check_claim(&mut tx, store, claim).await?;
    let id = Uuid::now_v7();
    let expires:i64=sqlx::query_scalar("UPDATE hoststackattempts a SET permitid=$3,permitexpiresat=clock_timestamp()+interval '45 seconds',permitusedat=clock_timestamp(),
        dispatchedat=clock_timestamp(),executorboot=$7,executor=p.connectortype,recovery='Pending' FROM hoststacklinks l JOIN stacks s ON s.id=l.stackid JOIN platforms p ON p.id=l.platformid
        WHERE a.id=$1 AND a.claimfence=$2 AND a.generation=l.generation AND s.id=$4 AND s.rowversion=$5 AND a.purpose=$6 AND a.permitid IS NULL
          AND a.settledat IS NULL AND NOT l.requiresreview AND (a.grantrevision,a.membershiprevision,a.deploymentrevision)=(l.grantrevision,l.membershiprevision,l.deploymentrevision)
          AND EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=l.generation AND d.kind='Deployment' AND d.revision=l.deploymentrevision AND d.revokedat IS NULL)
        RETURNING floor(extract(epoch from a.permitexpiresat))::bigint")
        .bind(claim.id).bind(claim.fence).bind(id).bind(claim.request.stack).bind(claim.version).bind(claim.request.purpose()).bind(claim.source.project.as_ref().ok_or_else(stale)?.boot)
        .fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(stale)?;
    sqlx::query("INSERT INTO hoststackwatches(attemptid,daemonid,project) VALUES($1,$2,$3)")
        .bind(claim.id)
        .bind(&claim.target.daemon)
        .bind(claim.source.selection.project_name())
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    tx.commit().await.map_err(storage)?;
    Ok(DeployPermit {
        id,
        expires,
        values: Default::default(),
    })
}

/// A completion can settle only the exact persisted plan. Failure to contact
/// the executor leaves the fence in place, including after process restart.
pub(super) async fn settle(
    store: &PostgresStackRepository,
    claim: &DeploymentClaim,
    result: DeploymentResult,
) -> Result<DeployReview, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let target = &claim.target;
    let request = claim.request;
    let stack = request.stack;
    let key = store.protector.as_deref();
    let generation = target.link.as_ref().ok_or_else(stale)?.generation;
    // Lock just this receipt first. Holding a Platform or Stack lock
    // while waiting for the decision write can block the very inventory
    // transactions that must be able to report a second turnover.
    let row=sqlx::query("SELECT a.sealedjournal,a.sealedevidence,a.permitusedat IS NOT NULL dispatched,
        a.decision,a.permitid FROM hoststackattempts a JOIN hoststacklinks l ON a.generation=l.generation
        WHERE a.id=$1 AND a.claimfence=$2 AND a.generation=$3 AND l.stackid=$4
          AND a.actorid=$5 AND a.credentialid=$6 AND a.operationkey=$7 AND a.purpose=$8
        FOR UPDATE OF a")
        .bind(claim.id).bind(claim.fence).bind(generation).bind(stack).bind(claim.caller.actor.value())
        .bind(claim.caller.credential).bind(request.operation).bind(request.purpose())
        .fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(stale)?;
    let dispatched: bool = row.try_get("dispatched").map_err(storage)?;
    let (command, verification, observed, decision, blocked) = match &result {
        DeploymentResult::ExecutorRejected if dispatched => (None, None, None, "Rejected", false),
        DeploymentResult::Rejected if !dispatched => (None, None, None, "Rejected", false),
        DeploymentResult::Unknown if dispatched => {
            (Some("Unknown"), Some("Unknown"), None, "Unconfirmed", true)
        }
        DeploymentResult::Finished {
            success,
            verified,
            observed,
        } if dispatched => {
            let decision = if !*verified || !observed.storage_breaks.is_empty() {
                "Unconfirmed"
            } else if *success {
                "Confirmed"
            } else {
                "Failed"
            };
            (
                Some(if *success { "Succeeded" } else { "Failed" }),
                Some(if *verified && observed.storage_breaks.is_empty() {
                    "Verified"
                } else {
                    "Conflict"
                }),
                Some(observed.as_ref()),
                decision,
                false,
            )
        }
        _ => return Err(stale()),
    };
    let reply = |decision: &str| DeployReview {
        expires_at: None,
        operation: request.operation,
        review: None,
        changes: vec![],
        outcome: Some(decision.into()),
    };
    let journal =
        Zeroizing::new(open(key, row.try_get("sealedjournal").map_err(storage)?).map_err(storage)?);
    let permit: Option<Uuid> = row.try_get("permitid").map_err(storage)?;
    let evidence = Zeroizing::new(
        serde_json::to_string(&(
            claim.id,
            generation,
            claim.fence,
            permit,
            &claim.source,
            command,
            verification,
            observed,
        ))
        .map_err(storage)?,
    );
    if let Some(prior) = row
        .try_get::<Option<&str>, _>("decision")
        .map_err(storage)?
    {
        if *journal != *evidence {
            return Err(stale());
        }
        return Ok(reply(prior));
    }
    verify_pending(
        key,
        claim,
        generation,
        &journal,
        row.try_get("sealedevidence").map_err(storage)?,
    )?;
    let id = claim.id;
    let fence = claim.fence;
    let source = &claim.source;
    // Keep permitusedat as the irreversible delivery record even when the
    // executor authenticates a terminal rejection before command dispatch.
    let updated=sqlx::query("UPDATE hoststackattempts SET commandoutcome=$3,verification=$4,decision=$5,
        dispatchedat=CASE WHEN $5<>'Rejected' THEN dispatchedat END,
        recovery=CASE WHEN $6 THEN 'Blocked' ELSE 'Reconciled' END,settledat=CASE WHEN NOT $6 THEN clock_timestamp() END,sealedjournal=$7,observedids=$8
        WHERE id=$1 AND claimfence=$2 AND decision IS NULL AND settledat IS NULL")
        .bind(id).bind(fence).bind(command).bind(verification).bind(decision).bind(blocked).bind(seal(key,&evidence).map_err(storage)?)
        .bind(observed.map(|project| project.instances.keys().cloned().collect::<Vec<_>>()))
        .execute(&mut *tx).await.map_err(storage)?;
    if updated.rows_affected() != 1 {
        return Err(stale());
    }
    // The tentative result is private to this transaction. Recheck all
    // authority and inputs under lock before it can become a release.
    let authorized = match recheck(&mut tx, claim.caller, target, action(request)).await {
        Ok(()) => true,
        Err(
            StackError::Forbidden
            | StackError::ProjectIdentityChanged
            | StackError::NotFound
            | StackError::Conflict(_),
        ) => false,
        Err(e) => return Err(e),
    };
    let row=sqlx::query("SELECT l.sealedgraph,l.sealedapplied,l.sealedbaseline,
        (s.rowversion=$5 AND NOT l.requiresreview AND
         (a.membershiprevision,a.grantrevision,a.deploymentrevision)=(l.membershiprevision,l.grantrevision,l.deploymentrevision)
         AND EXISTS(SELECT FROM hoststackdecisions d WHERE d.generation=l.generation AND d.kind='Deployment' AND d.revision=l.deploymentrevision AND d.revokedat IS NULL)
         AND NOT EXISTS(SELECT FROM hoststackholds WHERE generation=l.generation)) eligible
        FROM hoststackattempts a JOIN hoststacklinks l ON a.generation=l.generation JOIN stacks s ON s.id=l.stackid
        WHERE a.id=$1 AND a.claimfence=$2 AND a.generation=$3 AND s.id=$4 AND a.actorid=$6 AND a.credentialid=$7 AND a.operationkey=$8 AND a.purpose=$9
        FOR UPDATE OF s,l")
        .bind(claim.id).bind(claim.fence).bind(generation).bind(stack).bind(claim.version).bind(claim.caller.actor.value())
        .bind(claim.caller.credential).bind(request.operation).bind(request.purpose()).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(stale)?;
    let eligible: bool = row.try_get("eligible").map_err(storage)?;
    let mut applied_bindings = None;
    let eligible = eligible
        && authorized
        && match check_rollback(&mut tx, store, target, request, &claim.source).await {
            Ok(()) => true,
            Err(StackError::ProjectIdentityChanged | StackError::Conflict(_)) => false,
            Err(error) => return Err(error),
        }
        && {
            match references(&mut tx, claim.caller, stack, &claim.source).await {
                Ok((links, evidence, baseline)) => {
                    applied_bindings = baseline;
                    links == claim.links
                        && evidence == claim.binding_evidence
                        && match images::guard(&mut tx, claim.caller, &claim.source).await {
                            Ok(current) => current == claim.registry,
                            Err(
                                StackError::Forbidden
                                | StackError::ProjectIdentityChanged
                                | StackError::Conflict(_),
                            ) => false,
                            Err(error) => return Err(error),
                        }
                }
                Err(
                    StackError::Forbidden
                    | StackError::ProjectIdentityChanged
                    | StackError::Conflict(_),
                ) => false,
                Err(e) => return Err(e),
            }
        };
    // Consume this watch *after* obtaining the attempt write lock. A
    // transaction blocked on settlement must still see later inventory.
    // The final DELETE serializes with writers and rolls back on retry.
    let mut decision = decision;
    if dispatched {
        let before = source.project.as_ref().ok_or_else(stale)?;
        let mut allowed = before.instances.keys().cloned().collect::<Vec<_>>();
        let mut retired = Vec::new();
        if let Some(after) = observed {
            retired.extend(
                before
                    .instances
                    .keys()
                    .filter(|id| !after.instances.contains_key(*id))
                    .cloned(),
            );
            allowed.extend(after.instances.keys().cloned());
        }
        let consistent = sqlx::query_scalar::<_, bool>(
            "DELETE FROM hoststackwatches WHERE attemptid=$1 AND daemonid=$2 AND project=$3
                RETURNING NOT lost AND seen <@ $4 AND removed <@ $5",
        )
        .bind(id)
        .bind(&target.daemon)
        .bind(&before.name)
        .bind(&allowed)
        .bind(&retired)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?
        .unwrap_or(false);
        if matches!(decision, "Confirmed" | "Failed") && (!eligible || !consistent) {
            decision = "Unconfirmed";
            sqlx::query("UPDATE hoststackattempts SET decision='Unconfirmed',verification=CASE WHEN $2 THEN verification ELSE 'Conflict' END WHERE id=$1")
                .bind(id).bind(consistent).execute(&mut *tx).await.map_err(storage)?;
        }
    }
    if blocked {
        // A lost completion leaves the job fenced. Remove even cached owner
        // associations atomically with the uncertain outcome. No reconnect
        // or status hint may turn the old proof back into membership.
        sqlx::query("UPDATE hoststackmembers SET suspended=true,interrupted=false WHERE generation=$1 AND retiredat IS NULL")
            .bind(generation).execute(&mut *tx).await.map_err(storage)?;
        sqlx::query("UPDATE hoststacklinks SET continuitylost=true,lastempty=NULL,membershiprevision=membershiprevision+1 WHERE generation=$1")
            .bind(generation).execute(&mut *tx).await.map_err(storage)?;
    }
    if let Some(after) = observed
        && !after.storage_breaks.is_empty()
    {
        let before = source.project.as_ref().ok_or_else(stale)?;
        // Persist the affected slots with the attempt, even if an old ID
        // has already vanished or no member has ever been admitted.
        for (container, member) in before.instances.iter().chain(&after.instances) {
            if member.one_off || !after.storage_breaks.contains(&member.service) {
                continue;
            }
            let held = Zeroizing::new(
                serde_json::to_string(&(generation, &target.daemon, container, member))
                    .map_err(storage)?,
            );
            sqlx::query("INSERT INTO hoststackholds(id,generation,service,replica,containerid,reason,scansequence,sealedevidence)
                SELECT uuidv7(),generation,$2,$3,$4,'Storage',scansequence,$5 FROM hoststacklinks WHERE generation=$1 ON CONFLICT DO NOTHING")
                .bind(generation).bind(&member.service).bind(member.replica).bind(container).bind(seal(key,&held).map_err(storage)?)
                .execute(&mut *tx).await.map_err(storage)?;
        }
        let affected = after.storage_breaks.iter().cloned().collect::<Vec<_>>();
        sqlx::query("UPDATE hoststackmembers SET suspended=true,interrupted=false WHERE generation=$1 AND service=ANY($2) AND retiredat IS NULL")
            .bind(generation).bind(&affected).execute(&mut *tx).await.map_err(storage)?;
        sqlx::query(
            "UPDATE hoststacklinks SET membershiprevision=membershiprevision+1 WHERE generation=$1",
        )
        .bind(generation)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    }
    if decision == "Confirmed" {
        let release = Uuid::now_v7();
        let spec = StackSpec::Host(source.selection.clone()).to_storage_value()?;
        let inputs = Zeroizing::new(
            serde_json::to_string(&(
                release,
                stack,
                generation,
                target.platform,
                &target.daemon,
                &source,
            ))
            .map_err(storage)?,
        );
        sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid)
              SELECT $1,$2,$3,'Pending', (MAX(version::bigint)+1)::text,$4,clock_timestamp(),$5 FROM stackreleases WHERE stackid=$2")
            .bind(release).bind(stack).bind(target.platform).bind(&spec).bind(claim.caller.actor.value()).execute(&mut *tx).await.map_err(database_error)?;
        sqlx::query("INSERT INTO hoststacksnapshots(releaseid,stackid,generation,attemptid,rollbackof,sealedinputs) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(release).bind(stack).bind(generation).bind(id).bind(request.rollback).bind(seal(key,&inputs).map_err(storage)?)
            .execute(&mut *tx).await.map_err(database_error)?;
        let prior = row
            .try_get::<Option<&str>, _>("sealedgraph")
            .map_err(storage)?
            .or(row.try_get("sealedapplied").map_err(storage)?)
            .unwrap_or(row.try_get("sealedbaseline").map_err(storage)?);
        let approved = open_baseline(key, stack, generation, target, prior)?;
        let same = approved.selection == source.selection
            && approved
                .inputs
                .iter()
                .map(|i| (&i.path, &i.role, i.optional))
                .eq(source.inputs.iter().map(|i| (&i.path, &i.role, i.optional)));
        // A historical snapshot predates any privacy restrictions learned
        // later. Keep the approved monitor graph if replacing it would lose
        // those restrictions. Graph retention alone does not imply drift.
        let retain_graph = !same
            || (request.rollback.is_some() && approved.private_inputs != source.private_inputs);
        // Rollback runs from the snapshot without reading today's YAML.
        // Only a subsequent live comparison can declare that disk is clean.
        sqlx::query(
            "UPDATE hoststacklinks SET confirmedreleaseid=$2,sealedapplied=$3,sealedgraph=$4,
             sourcestate=CASE WHEN $5 AND sourcestate='Unchanged' THEN 'Unavailable'
                              WHEN $5 THEN sourcestate WHEN $6 THEN 'Unchanged' ELSE 'Changed' END
             WHERE generation=$1",
        )
        .bind(generation)
        .bind(release)
        .bind(seal_baseline(key, stack, generation, target, source)?)
        .bind(retain_graph.then_some(prior))
        .bind(request.rollback.is_some())
        .bind(same)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
        sqlx::query("UPDATE stacks SET currentstackreleaseid=$2,lastappliedspec=$3,lastappliedbindings=$4 WHERE id=$1")
            .bind(stack)
            .bind(release)
            .bind(spec)
            .bind(applied_bindings)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
    }
    sqlx::query("UPDATE hoststacklinks SET sourcesequence=sourcesequence+1,nextsourcecheck=now() WHERE generation=$1")
        .bind(generation).execute(&mut *tx).await.map_err(storage)?;
    authority::record(
        &mut tx,
        claim.caller,
        stack,
        target.platform,
        generation,
        &format!("{} {decision}", request.purpose()),
    )
    .await?;
    tx.commit().await.map_err(storage)?;
    Ok(reply(decision))
}

/// A lost RPC is not proof that its process has stopped. A different boot
/// on the same verified installation fences the old process. A never-issued
/// permit can be retired under the row lock without a reboot.
pub(super) async fn recover(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    stack: Uuid,
    attempt: Uuid,
    project: HostProject,
    review: Option<Uuid>,
) -> Result<Option<Uuid>, StackError> {
    if !caller.administrator || project.boot.is_nil() {
        return Err(StackError::Forbidden);
    }
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Change(stack)).await?;
    let generation = target.link.as_ref().ok_or_else(stale)?.generation;
    let row=sqlx::query("SELECT a.claimfence,a.permitid,a.executorboot,
        jsonb_build_array(s.rowversion,l.selectionrevision,l.membershiprevision,l.grantrevision,l.deploymentrevision,l.evidencerevision) revisions
        FROM hoststacklinks l JOIN stacks s ON s.id=l.stackid JOIN hoststackattempts a ON a.generation=l.generation
        WHERE l.stackid=$1 AND l.generation=$2 AND a.id=$3 AND a.purpose IN ('Apply','Rollback','State')
        AND l.project=$4 AND a.settledat IS NULL AND (a.permitexpiresat<now() OR (a.permitid IS NULL AND a.claimedat<now()-interval '2 minutes'))
        FOR UPDATE OF l,s,a").bind(stack).bind(generation).bind(attempt).bind(&project.name)
        .fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(stale)?;
    let fence: Uuid = row.try_get("claimfence").map_err(storage)?;
    let permit: Option<Uuid> = row.try_get("permitid").map_err(storage)?;
    let original: Option<Uuid> = row.try_get("executorboot").map_err(storage)?;
    if permit.is_some() && original.is_none_or(|boot| boot.is_nil() || boot == project.boot) {
        return Err(StackError::Conflict("Cannot prove the previous command has stopped. Verify the original executor after a coordinated host reboot.".into()));
    }
    let intent = reviews::Review {
        key: store.protector.as_deref(),
        caller,
        target: &target,
        stack,
        revisions: row.try_get("revisions").map_err(storage)?,
        purpose: "ResolveAttempt",
    };
    let pending = intent
        .check(
            &mut tx,
            review,
            (attempt, fence, permit, original, &project),
        )
        .await?;
    if pending.is_none() {
        let changed=sqlx::query("UPDATE hoststackattempts SET claimfence=uuidv7(),recovery='Reconciled',settledat=clock_timestamp(),
            commandoutcome=CASE WHEN permitid IS NOT NULL THEN 'Unknown' END,verification='Unknown',
            decision=CASE WHEN permitid IS NOT NULL THEN 'Unconfirmed' ELSE 'Rejected' END,reason='Administrator recovery'
            WHERE id=$1 AND generation=$2 AND claimfence=$3 AND settledat IS NULL")
            .bind(attempt).bind(generation).bind(fence).execute(&mut *tx).await.map_err(storage)?;
        if changed.rows_affected() != 1 {
            return Err(stale());
        }
        sqlx::query("DELETE FROM hoststackwatches WHERE attemptid=$1")
            .bind(attempt)
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        if permit.is_some() {
            sqlx::query("UPDATE hoststackmembers SET suspended=true,interrupted=false WHERE generation=$1 AND retiredat IS NULL")
                .bind(generation).execute(&mut *tx).await.map_err(storage)?;
            sqlx::query("UPDATE hoststackdecisions SET revokedat=clock_timestamp() WHERE generation=$1 AND revokedat IS NULL")
                .bind(generation).execute(&mut *tx).await.map_err(storage)?;
            sqlx::query("UPDATE hoststacklinks SET lastempty=NULL,continuitylost=true,grantrevision=grantrevision+1,deploymentrevision=deploymentrevision+1,
                membershiprevision=membershiprevision+1,sourcesequence=sourcesequence+1,nextsourcecheck=now() WHERE generation=$1")
                .bind(generation).execute(&mut *tx).await.map_err(storage)?;
        }
        authority::record(
            &mut tx,
            caller,
            stack,
            target.platform,
            generation,
            "ExecutionRecovery",
        )
        .await?;
    }
    tx.commit().await.map_err(storage)?;
    Ok(pending)
}
