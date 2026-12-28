use super::*;

/// Any outstanding save blocks opening project files, but only the writer
/// and administrators may recover it. A restored link can expose a recovery
/// handle without a selection.
pub(super) async fn context(
    tx: &mut Transaction<'_, Postgres>,
    store: &PostgresStackRepository,
    caller: SourceCaller,
    action: SourceAction,
) -> Result<(EditorContext, String), StackError> {
    if !matches!(action, SourceAction::Reveal(_) | SourceAction::Save(_)) {
        return Err(StackError::Forbidden);
    }
    let key = store.protector.as_deref();
    if key.is_none() {
        return Err(StackError::Conflict(
            "Host sources require protected storage.".into(),
        ));
    }
    let (stack, target) = linked_target(tx, caller, action).await?;
    authorized_context(tx, store, caller, stack, target).await
}

pub(super) async fn authorized_context(
    tx: &mut Transaction<'_, Postgres>,
    store: &PostgresStackRepository,
    caller: SourceCaller,
    stack: Uuid,
    mut target: Target,
) -> Result<(EditorContext, String), StackError> {
    let key = store.protector.as_deref();
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let row = sqlx::query(
        "SELECT CASE WHEN NOT l.requiresreview AND a.id IS NULL
                    THEN COALESCE(l.sealedgraph,l.sealedapplied,l.sealedbaseline) END AS graph, s.name,
                CASE WHEN NOT l.requiresreview AND a.id IS NULL THEN l.desiredselection END AS selection,
                CASE WHEN a.actorid=$3 OR $4 THEN a.operationkey END AS pending
         FROM hoststacklinks l JOIN stacks s ON s.id=l.stackid
         LEFT JOIN hoststackattempts a ON a.generation=l.generation
            AND a.purpose='Save' AND a.settledat IS NULL
         WHERE l.stackid=$1 AND l.generation=$2",
    )
    .bind(stack)
    .bind(link.generation)
    .bind(caller.actor.value())
    .bind(caller.administrator)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    let selection = match row
        .try_get::<Option<Value>, _>("selection")
        .map_err(storage)?
        .map(StackSpec::from_storage_value)
        .transpose()?
    {
        Some(StackSpec::Host(selection)) => Some(selection),
        Some(_) => return Err(StackError::ProjectIdentityChanged),
        None => None,
    };
    let inputs = if selection.is_some() {
        approved_graph(
            key,
            stack,
            &mut target,
            row.try_get("graph").map_err(storage)?,
        )?
        .project_files(false)
    } else {
        Vec::new()
    };
    Ok((
        EditorContext {
            target,
            selection,
            inputs,
            pending_save: row.try_get("pending").map_err(storage)?,
        },
        row.try_get("name").map_err(storage)?,
    ))
}

pub(super) async fn finish_input(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    stack: Uuid,
    target: Target,
    viewed: Option<ProjectInput>,
) -> Result<(), StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let (fresh, name) = context(&mut tx, store, caller, SourceAction::Reveal(stack)).await?;
    if fresh.target != target || fresh.selection.is_none() || fresh.pending_save.is_some() {
        return Err(StackError::ProjectIdentityChanged);
    }
    if let Some(input) = viewed {
        if !input.matches(&fresh.inputs) {
            return Err(StackError::Forbidden);
        }
        insert_stack_activity(
            &mut tx,
            stack,
            &name,
            target.platform,
            caller.actor,
            ActivityEventInfo::StackHostAuthorityChanged {
                action: "ProjectInputViewed".into(),
            },
            ActivityStatus::Success,
        )
        .await?;
    }
    tx.commit().await.map_err(storage)
}

fn digest(value: impl serde::Serialize) -> Result<String, StackError> {
    let bytes = Zeroizing::new(serde_json::to_vec(&value).map_err(storage)?);
    serde_json::to_string(&<[u8; 32]>::from(Sha256::digest(&*bytes))).map_err(storage)
}
fn guard(
    target: &Target,
    version: &Value,
    file: Uuid,
    original: &HostFile,
) -> Result<String, StackError> {
    digest((
        "HostFileV1",
        target.platform,
        &target.daemon,
        target.policy_revision,
        version,
        file,
        original,
    ))
}
pub(super) async fn reveal(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    stack: Uuid,
    file: Uuid,
    mut original: HostFile,
) -> Result<FileView, StackError> {
    let key = store.protector.as_deref();
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Reveal(stack)).await?;
    let historical = ensure_access(
        &mut tx,
        caller.actor,
        caller.administrator,
        stack,
        policy::ViewStackReleases::REQUIREMENT,
    )
    .await
    .is_ok();
    let (selected,sealed,name):(Value,Option<String>,String)=sqlx::query_as(
        "SELECT l.desiredselection, CASE WHEN $3 THEN COALESCE(l.sealedapplied,l.sealedbaseline) END, s.name
         FROM hoststacklinks l JOIN stacks s ON s.id=l.stackid WHERE l.generation=$1 AND s.id=$2")
        .bind(link.generation).bind(stack).bind(historical).fetch_one(&mut *tx).await.map_err(storage)?;
    let StackSpec::Host(selection) = StackSpec::from_storage_value(selected)? else {
        return Err(StackError::Forbidden);
    };
    let versions = reviews::lock(&mut tx, &target, stack, &selection).await?;
    let version = versions[0]
        .as_i64()
        .ok_or(StackError::ProjectIdentityChanged)?;
    if original.input.role != "compose"
        || !selection.compose_paths.contains(&original.input.path)
        || link.file_id(&original.input.path) != file
    {
        return Err(StackError::Forbidden);
    }
    if original.input.contents.is_none() {
        return Err(StackError::ProjectIdentityChanged);
    }
    // Keep the bytes in Input until the audited read commits. Its Drop
    // implementation clears both files on any error or cancellation.
    let previous = if let Some(sealed) = sealed {
        open_baseline(key, stack, link.generation, &target, &sealed)?
            .inputs
            .into_iter()
            .find(|i| i.role == "compose" && i.path == original.input.path)
    } else {
        None
    };
    let id = Uuid::now_v7();
    let proof = guard(&target, &versions, file, &original)?;
    reviews::Review {
        key,
        caller,
        target: &target,
        stack,
        revisions: versions,
        purpose: "Open",
    }
    .issue(&mut tx, id, &proof)
    .await?;
    insert_stack_activity(
        &mut tx,
        stack,
        &name,
        target.platform,
        caller.actor,
        ActivityEventInfo::StackHostAuthorityChanged {
            action: "ComposeFileViewed".into(),
        },
        ActivityStatus::Success,
    )
    .await?;
    let writable = original.writable
        && access(&mut tx, caller, target.platform, SourceAction::Save(stack))
            .await
            .is_ok();
    tx.commit().await.map_err(storage)?;
    Ok(FileView {
        contents: original
            .input
            .contents
            .take()
            .ok_or(StackError::ProjectIdentityChanged)?,
        original: previous.and_then(|mut input| input.contents.take()),
        guard: id,
        version,
        writable,
    })
}

fn status(operation: Uuid, status: SaveStatus) -> SaveReview {
    SaveReview {
        operation,
        status,
        review: None,
        changed: Vec::new(),
    }
}
pub(super) async fn lookup(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    stack: Uuid,
    operation: Uuid,
    payload: Option<&SaveFile>,
) -> Result<Option<SaveReview>, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    receipt_access(&mut tx, caller, SourceAction::Save(stack)).await?;
    let row=sqlx::query("SELECT a.sealedevidence,a.savestate,a.decision,a.recovery FROM hoststackattempts a JOIN hoststacklinks l ON a.generation=l.generation
        WHERE l.stackid=$1 AND a.operationkey=$2 AND a.purpose='Save' AND a.actorid=$3 AND a.credentialid=$4")
        .bind(stack).bind(operation).bind(caller.actor.value()).bind(caller.credential).fetch_optional(&mut *tx).await.map_err(storage)?;
    let Some(row) = row else {
        return Ok(None);
    };
    if let Some(payload) = payload {
        let bytes = Zeroizing::new(
            open(
                store.protector.as_deref(),
                row.try_get("sealedevidence").map_err(storage)?,
            )
            .map_err(storage)?,
        );
        let (expected, _): (String, DisplacedReceipt) =
            serde_json::from_str(&bytes).map_err(storage)?;
        if expected != digest(payload)? {
            return Err(StackError::ProjectIdentityChanged);
        }
    }
    let state = if row
        .try_get::<Option<&str>, _>("decision")
        .map_err(storage)?
        == Some("Rejected")
    {
        SaveStatus::Rejected
    } else if row
        .try_get::<Option<&str>, _>("recovery")
        .map_err(storage)?
        == Some("Reconciled")
    {
        SaveStatus::Resolved
    } else {
        match row
            .try_get::<Option<&str>, _>("savestate")
            .map_err(storage)?
        {
            Some("Prepared") => SaveStatus::Prepared,
            Some("Replacing") => SaveStatus::Replacing,
            Some("Saved") => SaveStatus::Saved,
            Some("Conflict") => SaveStatus::Conflict,
            _ => SaveStatus::Unknown,
        }
    };
    tx.commit().await.map_err(storage)?;
    Ok(Some(status(operation, state)))
}

pub(super) async fn save(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    mut target: Target,
    stack: Uuid,
    payload: SaveFile,
    edit: EditedFile,
) -> Result<SaveResult, StackError> {
    let key = store.protector.as_deref();
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let source = edit
        .proposed
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    if !edit.original.writable
        || source.tree != link.tree
        || source.mapping != link.mapping
        || source.model.is_none()
        || link.file_id(&edit.original.input.path) != payload.file
        || !source
            .selection
            .compose_paths
            .contains(&edit.original.input.path)
        || !source.inputs.iter().any(|i| {
            i.role == "compose"
                && i.path == edit.original.input.path
                && i.contents.as_ref() == Some(&payload.contents)
        })
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Save(stack)).await?;
    let revisions = reviews::lock(&mut tx, &target, stack, &source.selection).await?;
    if revisions[0].as_i64() != Some(payload.version) {
        return Err(StackError::ProjectIdentityChanged);
    }
    let proof:String=sqlx::query_scalar("SELECT sealedevidence FROM hoststackreviews WHERE id=$1 AND actorid=$2 AND credentialid=$3 AND platformid=$4 AND generation=$5 AND purpose='Open' AND expiresat>clock_timestamp() FOR UPDATE")
        .bind(payload.guard).bind(caller.actor.value()).bind(caller.credential).bind(target.platform).bind(link.generation)
        .fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::ProjectIdentityChanged)?;
    if open(key, &proof).map_err(storage)?
        != guard(&target, &revisions, payload.file, &edit.original)?
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    let review = reviews::Review {
        key,
        caller,
        target: &target,
        stack,
        revisions,
        purpose: "Save",
    };
    if let Some(id) = review
        .check(
            &mut tx,
            payload.review,
            (payload.operation, payload.guard, payload.file, &edit),
        )
        .await?
    {
        let sealed:String=sqlx::query_scalar("SELECT COALESCE(sealedgraph,sealedapplied,sealedbaseline) FROM hoststacklinks WHERE generation=$1")
            .bind(link.generation).fetch_one(&mut *tx).await.map_err(storage)?;
        let prior = open_baseline(key, stack, link.generation, &target, &sealed)?;
        let changed = authority::changed_files(&prior, source);
        tx.commit().await.map_err(storage)?;
        return Ok(SaveResult::Status(SaveReview {
            operation: payload.operation,
            review: Some(id),
            status: SaveStatus::Review,
            changed,
        }));
    }
    sqlx::query("DELETE FROM hoststackreviews WHERE id=$1")
        .bind(payload.guard)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    let id = Uuid::now_v7();
    let fence = Uuid::now_v7();
    let receipt = DisplacedReceipt {
        claim: id,
        generation: link.generation,
        root: source.selection.root_id.clone(),
        original: DisplacedReceipt::fingerprint(&edit.original.input)?,
    };
    let evidence =
        Zeroizing::new(serde_json::to_string(&(digest(&payload)?, receipt)).map_err(storage)?);
    let journal = Zeroizing::new(
        serde_json::to_string(&(
            id,
            fence,
            stack,
            link.generation,
            target.policy_revision,
            &review.revisions,
            &edit,
        ))
        .map_err(storage)?,
    );
    sqlx::query("INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,grantrevision,deploymentrevision,membershiprevision,sealedevidence,savestate,sealedjournal)
        SELECT $1,generation,$3,$4,$5,'Save',$6,grantrevision,deploymentrevision,membershiprevision,$7,'Prepared',$8 FROM hoststacklinks WHERE generation=$2")
        .bind(id).bind(link.generation).bind(payload.operation).bind(caller.actor.value()).bind(caller.credential).bind(fence)
        .bind(seal(key,&evidence).map_err(storage)?).bind(seal(key,&journal).map_err(storage)?).execute(&mut *tx).await.map_err(database_error)?;
    authority::retain_private_inputs(&mut tx, key, stack, &mut target, source).await?;
    tx.commit().await.map_err(storage)?;
    Ok(SaveResult::Claim(Box::new(SaveClaim {
        id,
        operation: payload.operation,
        fence,
        stack,
        caller,
        target,
        edit,
    })))
}

pub(super) async fn permit(
    store: &PostgresStackRepository,
    claim: &SaveClaim,
) -> Result<SavePermit, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(
        &mut tx,
        claim.caller,
        &claim.target,
        SourceAction::Save(claim.stack),
    )
    .await?;
    let link = claim
        .target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let permit = Uuid::now_v7();
    let expires:i64=sqlx::query_scalar("UPDATE hoststackattempts a SET permitid=$4,permitexpiresat=clock_timestamp()+interval '25 seconds',
        permitusedat=clock_timestamp(),dispatchedat=clock_timestamp(),savestate='Replacing',recovery='Pending'
        FROM hoststacklinks l WHERE a.id=$1 AND a.claimfence=$2 AND a.generation=$3 AND l.generation=a.generation AND a.purpose='Save'
        AND a.permitid IS NULL AND a.savestate='Prepared' AND a.settledat IS NULL AND NOT l.requiresreview AND
        (a.membershiprevision,a.grantrevision,a.deploymentrevision)=(l.membershiprevision,l.grantrevision,l.deploymentrevision)
        RETURNING floor(extract(epoch from a.permitexpiresat))::bigint")
        .bind(claim.id).bind(claim.fence).bind(link.generation).bind(permit).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::ProjectIdentityChanged)?;
    tx.commit().await.map_err(storage)?;
    Ok(SavePermit {
        claim: claim.id,
        generation: link.generation,
        permit,
        fence: claim.fence,
        daemon: claim.target.daemon.clone(),
        platform: claim.target.platform,
        expires,
    })
}

pub(super) async fn settle(
    store: &PostgresStackRepository,
    claim: &SaveClaim,
    status: SaveStatus,
) -> Result<(), StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let link = claim
        .target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let mut status = status;
    if status == SaveStatus::Saved
        && recheck(
            &mut tx,
            claim.caller,
            &claim.target,
            SourceAction::Save(claim.stack),
        )
        .await
        .is_err()
    {
        status = SaveStatus::Unknown;
    }
    let (state, decision, recovery, finished) = match status {
        SaveStatus::Rejected => (None, Some("Rejected"), None, true),
        SaveStatus::Saved => (Some("Saved"), None, None, true),
        SaveStatus::Conflict => (Some("Conflict"), None, Some("Blocked"), false),
        _ => (Some("Unknown"), None, Some("Blocked"), false),
    };
    let result=sqlx::query("UPDATE hoststackattempts SET savestate=$4,decision=$5,recovery=$6,settledat=CASE WHEN $7 THEN now() END
        WHERE id=$1 AND claimfence=$2 AND generation=$3 AND purpose='Save' AND settledat IS NULL
          AND (($5 IS NULL AND permitusedat IS NOT NULL AND savestate='Replacing' AND recovery='Pending')
            OR ($5 IS NOT NULL AND permitusedat IS NULL AND savestate='Prepared' AND recovery IS NULL))")
        .bind(claim.id).bind(claim.fence).bind(link.generation).bind(state).bind(decision).bind(recovery).bind(finished)
        .execute(&mut *tx).await.map_err(storage)?;
    if result.rows_affected() != 1 {
        return Err(StackError::ProjectIdentityChanged);
    }
    if status != SaveStatus::Rejected {
        sqlx::query("UPDATE hoststacklinks SET nextsourcecheck=now(),sourcesequence=sourcesequence+1,evidencerevision=evidencerevision+1,sourcestate='Changed' WHERE generation=$1")
            .bind(link.generation).execute(&mut *tx).await.map_err(storage)?;
    }
    authority::record(
        &mut tx,
        claim.caller,
        claim.stack,
        claim.target.platform,
        link.generation,
        status.name(),
    )
    .await?;
    tx.commit().await.map_err(storage)
}

async fn pending(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    caller: SourceCaller,
    target: &Target,
    stack: Uuid,
    operation: Uuid,
) -> Result<(RecoveryRequest, Value, Uuid), StackError> {
    recheck(tx, caller, target, SourceAction::Save(stack)).await?;
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let row=sqlx::query("SELECT a.id,a.claimfence,a.sealedjournal,l.desiredselection,
        (a.savestate='Conflict' AND a.recovery='Blocked' AND a.permitusedat IS NOT NULL) AS conflict,
        CASE WHEN l.requiresreview AND a.recovery='Blocked' THEN a.planid ELSE a.claimfence END journalfence,
        jsonb_build_array(s.rowversion,l.selectionrevision,l.policyrevision,l.grantrevision,l.deploymentrevision,l.membershiprevision,
        l.evidencerevision,a.savestate,a.permitid,a.recovery) versions FROM hoststackattempts a JOIN hoststacklinks l ON a.generation=l.generation
        JOIN stacks s ON s.id=l.stackid WHERE a.operationkey=$1 AND a.generation=$2 AND l.stackid=$3 AND a.purpose='Save'
        AND a.settledat IS NULL AND (a.permitid IS NULL OR a.permitexpiresat<clock_timestamp())
        AND ((a.actorid=$4 AND NOT l.requiresreview) OR $5) FOR UPDATE OF l,a,s")
        .bind(operation).bind(link.generation).bind(stack).bind(caller.actor.value()).bind(caller.administrator)
        .fetch_optional(&mut **tx).await.map_err(storage)?.ok_or_else(||StackError::Conflict("No unresolved save is ready for recovery.".into()))?;
    let bytes =
        Zeroizing::new(open(key, row.try_get("sealedjournal").map_err(storage)?).map_err(storage)?);
    let (id, journal_fence, owner, generation, policy, _, edit): (
        Uuid,
        Uuid,
        Uuid,
        Uuid,
        i64,
        Value,
        EditedFile,
    ) = serde_json::from_str(&bytes).map_err(storage)?;
    let proposed = edit.proposed.ok_or(StackError::ProjectIdentityChanged)?;
    let StackSpec::Host(selection) =
        StackSpec::from_storage_value(row.try_get("desiredselection").map_err(storage)?)?
    else {
        return Err(StackError::ProjectIdentityChanged);
    };
    // A normal unresolved save blocks a selection change. A late write can
    // reopen an already completed save after an administrator changed the
    // selection. Bind its acknowledgement to the currently approved graph.
    let changed = proposed.selection != selection || proposed.mapping != link.mapping;
    if id != row.try_get::<Uuid, _>("id").map_err(storage)?
        || journal_fence != row.try_get::<Uuid, _>("journalfence").map_err(storage)?
        || owner != stack
        || generation != link.generation
        || (policy != target.policy_revision && !caller.administrator)
        || proposed.tree != link.tree
        || proposed.selection.root_id != selection.root_id
        || proposed.selection.project_directory != selection.project_directory
        || proposed.selection.project_name() != selection.project_name()
        || !proposed
            .selection
            .compose_paths
            .contains(&edit.original.input.path)
        || (changed
            && (!caller.administrator || !row.try_get::<bool, _>("conflict").map_err(storage)?))
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    let document = selection
        .compose_paths
        .iter()
        .position(|p| p == &edit.original.input.path)
        .map_or(RecoveryDocument::Retired, RecoveryDocument::Selected);
    Ok((
        RecoveryRequest {
            claim: id,
            link: link.clone(),
            selection,
            document,
        },
        row.try_get("versions").map_err(storage)?,
        // Authenticate the journal with its original fence but bind the
        // new review and the resolution transaction to the active fence.
        row.try_get("claimfence").map_err(storage)?,
    ))
}

pub(super) async fn recovery_request(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    stack: Uuid,
    operation: Uuid,
) -> Result<RecoveryRequest, StackError> {
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let (request, _, _) = pending(
        &mut tx,
        store.protector.as_deref(),
        caller,
        &target,
        stack,
        operation,
    )
    .await?;
    tx.commit().await.map_err(storage)?;
    Ok(request)
}

/// Accepting the existing disk state never promotes the stored candidate,
/// rewrites a file or enlarges the monitor's approved graph.
pub(super) async fn resolve(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    target: Target,
    stack: Uuid,
    operation: Uuid,
    review: Option<Uuid>,
    observation: RecoveryObservation,
) -> Result<SaveReview, StackError> {
    let key = store.protector.as_deref();
    let mut tx = store.pool.begin().await.map_err(storage)?;
    let (request, revisions, fence) =
        pending(&mut tx, key, caller, &target, stack, operation).await?;
    if observation.claim != request.claim {
        return Err(StackError::ProjectIdentityChanged);
    }
    let changed = match (request.document, &observation.current) {
        (RecoveryDocument::Retired, None) => Vec::new(),
        (RecoveryDocument::Selected(index), Some(file))
            if file.input.path == request.selection.compose_paths[index]
                && file.input.role == "compose"
                && file.input.contents.is_none() == file.input.identity.is_empty() =>
        {
            if file.input.contents.is_none() {
                if !caller.administrator {
                    return Err(StackError::Forbidden);
                }
                Vec::new()
            } else {
                vec![file.input.path.clone()]
            }
        }
        _ => return Err(StackError::ProjectIdentityChanged),
    };
    let intent = reviews::Review {
        key,
        caller,
        target: &target,
        stack,
        revisions,
        purpose: "ResolveSave",
    };
    let approval = intent
        .check(&mut tx, review, (operation, fence, &request, &observation))
        .await?;
    if let Some(id) = approval {
        tx.commit().await.map_err(storage)?;
        return Ok(SaveReview {
            operation,
            status: SaveStatus::Review,
            review: Some(id),
            changed,
        });
    }
    let generation = request.link.generation;
    let count=sqlx::query("UPDATE hoststackattempts SET recovery='Reconciled',savestate='Conflict',settledat=clock_timestamp()
        WHERE id=$1 AND claimfence=$2 AND generation=$3 AND purpose='Save' AND settledat IS NULL")
        .bind(request.claim).bind(fence).bind(generation).execute(&mut *tx).await.map_err(storage)?;
    if count.rows_affected() != 1 {
        return Err(StackError::ProjectIdentityChanged);
    }
    sqlx::query("UPDATE hoststacklinks SET nextsourcecheck=now(),sourcesequence=sourcesequence+1,evidencerevision=evidencerevision+1,
        sourcestate=CASE WHEN requiresreview THEN 'Unavailable' ELSE 'Changed' END WHERE generation=$1")
        .bind(generation).execute(&mut *tx).await.map_err(storage)?;
    authority::record(
        &mut tx,
        caller,
        stack,
        target.platform,
        generation,
        "SaveConflictAcknowledged",
    )
    .await?;
    tx.commit().await.map_err(storage)?;
    Ok(status(operation, SaveStatus::Resolved))
}
