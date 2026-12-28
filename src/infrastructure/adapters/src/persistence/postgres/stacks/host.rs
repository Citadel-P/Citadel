use super::super::{
    authorization::{EFFECTIVE_RESOURCE_PERMISSION, ENABLED_HUMAN_ADMINISTRATOR},
    protected_fields::{open, seal},
};
use super::*;
use citadel_primitives::ResourceType;
use citadel_stacks::host::*;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

mod authority;
mod control;
mod deployment;
mod directories;
mod editor;
mod images;
mod members;
mod reviews;

enum AccessPurpose {
    Operation,
    Receipt,
}

async fn access(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    platform: Uuid,
    action: SourceAction,
) -> Result<Target, StackError> {
    authorize(tx, caller, platform, action, AccessPurpose::Operation).await
}

// Resolve the current platform with the same Stack read scope as get_authorized.
// The action-specific check then locks the matching link before its selection
// or approved inputs are read. No health, port or activity projection is needed.
async fn linked_target(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    action: SourceAction,
) -> Result<(Uuid, Target), StackError> {
    let stack = match action {
        SourceAction::Review(id)
        | SourceAction::Change(id)
        | SourceAction::Reveal(id)
        | SourceAction::Save(id)
        | SourceAction::Control(id)
        | SourceAction::Deploy(id, _) => id,
        _ => return Err(StackError::Forbidden),
    };
    let sql = format!(
        "{AUTHORIZED_CTES} SELECT r.platformid FROM stacks s
         JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.stackid=s.id
         LEFT JOIN global_permission g ON TRUE
         LEFT JOIN resource_permissions rp ON rp.resourceid=s.id
         WHERE s.id=$3 AND s.stacksource='Host'
           AND ($2 OR GREATEST(COALESCE(g.level_mask,0),COALESCE(rp.level_mask,0)) >= {READ})"
    );
    let platform = sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(caller.actor.value())
        .bind(caller.administrator)
        .bind(stack)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?
        .ok_or(StackError::NotFound)?;
    Ok((stack, access(tx, caller, platform, action).await?))
}

/// A lost connection must not hide a committed outcome. Check the same
/// actor, session, permissions, link and daemon, but return no execution target.
async fn receipt_access(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    action: SourceAction,
) -> Result<(), StackError> {
    let stack = match action {
        SourceAction::Save(id) | SourceAction::Deploy(id, _) => id,
        _ => return Err(StackError::Forbidden),
    };
    let platform = sqlx::query_scalar("SELECT platformid FROM hoststacklinks WHERE stackid=$1")
        .bind(stack)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?
        .ok_or(StackError::NotFound)?;
    authorize(tx, caller, platform, action, AccessPurpose::Receipt).await?;
    Ok(())
}

async fn authorize(
    tx: &mut Transaction<'_, Postgres>,
    caller: SourceCaller,
    platform: Uuid,
    action: SourceAction,
    purpose: AccessPurpose,
) -> Result<Target, StackError> {
    if caller.credential.is_nil()
        || (matches!(action, SourceAction::Revoke(_) | SourceAction::Project(_))
            && !caller.administrator)
    {
        return Err(StackError::Forbidden);
    }
    crate::persistence::postgres::identity::users::repository::lock_identity_mutations(tx)
        .await
        .map_err(storage)?;
    // Hold the browser session only for the short authority transaction.
    // Logout and expiration fence both one-use permits and settlement.
    let human=sqlx::query_scalar::<_,Uuid>("SELECT r.id FROM actors a JOIN users u ON u.actorid=a.id
        JOIN refreshtokens r ON r.userid=u.id WHERE a.id=$1 AND a.type='User' AND a.isenabled
        AND r.id=$2 AND r.expiresat>clock_timestamp() AND $3>extract(epoch FROM clock_timestamp())::bigint
        FOR SHARE OF r")
        .bind(caller.actor.value()).bind(caller.session.id).bind(caller.session.expires).fetch_optional(&mut **tx).await.map_err(storage)?;
    if human.is_none() {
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
        let access = HostSourceAccess::from_platform(decode_permission(false, level, bits)?);
        let permission = match action {
            SourceAction::Discover | SourceAction::Link => {
                let level:i32=sqlx::query_scalar(concat!(include_str!("../enabled_actor_scope.sql"),
                    " SELECT COALESCE(max(p.permissionlevel),0)::integer FROM actor_scope a JOIN actorroles ar ON ar.actorid=a.actorid JOIN permissions p ON p.roleid=ar.roleid WHERE p.resourcetype=$2"))
                    .bind(caller.actor.value()).bind(ResourceType::Stack as i32).fetch_one(&mut **tx).await.map_err(storage)?;
                decode_permission(false, level, 0)?
            }
            SourceAction::Revoke(_) | SourceAction::Project(_) => {
                return Err(StackError::Forbidden);
            }
            SourceAction::Review(id)
            | SourceAction::Change(id)
            | SourceAction::Reveal(id)
            | SourceAction::Save(id)
            | SourceAction::Control(id)
            | SourceAction::History(id)
            | SourceAction::Deploy(id, _)
            | SourceAction::Unmanage(id) => stack_permission(tx, caller.actor, id).await?,
        };
        if !access.allows(permission, action) {
            return Err(StackError::Forbidden);
        }
    }
    let row=sqlx::query("SELECT platformdescriptor->>'$type' AS kind, COALESCE(platformdescriptor->>'daemonId',platformdescriptor->>'DaemonId','') AS daemon,connectortype,policyrevision,status FROM platforms WHERE id=$1 FOR SHARE")
        .bind(platform).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or(StackError::NotFound)?;
    let daemon: String = row.try_get("daemon").map_err(storage)?;
    if !matches!(
        action,
        SourceAction::Unmanage(_) | SourceAction::Revoke(_) | SourceAction::History(_)
    ) && (daemon.is_empty()
        || !matches!(
            row.try_get::<&str, _>("kind").map_err(storage)?,
            "Docker" | "DockerStandalone"
        )
        || !matches!(
            row.try_get::<&str, _>("connectortype").map_err(storage)?,
            "Local" | "Agent" | "EdgeAgent"
        )
        || (row.try_get::<&str, _>("connectortype").map_err(storage)? != "Local"
            && !HOST_INTEGRATION)
        || (matches!(purpose, AccessPurpose::Operation)
            && row.try_get::<&str, _>("status").map_err(storage)? != "Online"))
    {
        return Err(StackError::Conflict(
            "Host sources require an eligible online Standalone Docker Platform.".into(),
        ));
    }
    let mut target = Target {
        directories: vec![],
        platform,
        daemon,
        policy_revision: row.try_get("policyrevision").map_err(storage)?,
        link: None,
    };
    // A worker lease changes sourcesequence twice even on a no-op scan.
    // For an interactive read pin only the monotonic semantic revisions.
    // The worker still uses its own exact scan fence at commit.
    if let SourceAction::Review(id)
    | SourceAction::Change(id)
    | SourceAction::Reveal(id)
    | SourceAction::Save(id)
    | SourceAction::Control(id)
    | SourceAction::Deploy(id, _) = action
    {
        let row = sqlx::query(
            "SELECT generation,(selectionrevision+membershiprevision+grantrevision+deploymentrevision+evidencerevision+policyrevision) AS sourcesequence,mappingrevision,treeidentity FROM hoststacklinks
             WHERE stackid=$1 AND platformid=$2 AND daemonid=$3
               AND EXISTS (SELECT FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid
                   WHERE s.id=$1 AND s.stacksource='Host' AND r.stackid=s.id AND r.platformid=$2)
             FOR SHARE",
        )
        .bind(id)
        .bind(platform)
        .bind(&target.daemon)
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage)?
        .ok_or(StackError::ProjectIdentityChanged)?;
        target.link = Some(link_identity(&row)?);
        target.directories = directories::list(&mut **tx, platform, &target.daemon, id).await?;
    } else if let SourceAction::Project(approval) = action {
        target.directories = vec![directories::pending(tx, caller, &target, approval).await?];
    }
    Ok(target)
}

fn link_identity(row: &PgRow) -> Result<LinkIdentity, StackError> {
    Ok(LinkIdentity {
        private_inputs: Default::default(),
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
    let mut fresh = access(tx, caller, target.platform, action).await?;
    // The opening restrictions come from the sealed graph after authorization.
    // Generation and semantic revisions fence that graph. A claim never uses
    // this recheck to return filesystem authority to a caller.
    if let (Some(a), Some(b)) = (&mut fresh.link, &target.link) {
        a.private_inputs.clone_from(&b.private_inputs);
    }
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
    automatic: bool,
) -> Result<Zeroizing<String>, StackError> {
    if automatic {
        if !caller.administrator || source.project.is_none() {
            return Err(StackError::Forbidden);
        }
        source.verify_scope(HostDecision::Automatic)?;
    }
    // A project token names one exact set of displayed mount permissions.
    // A changed file must not carry unused or broader grants into the link.
    if let SourceAction::Project(approval) = source.selection.selection_action(SourceAction::Link) {
        let [directory] = target.directories.as_slice() else {
            return Err(StackError::Forbidden);
        };
        let grants = &directory.project;
        source.selection.verify_preview_revision(
            directory.preview_revision.ok_or(StackError::Forbidden)?,
            source.inputs.iter().map(|input| input.identity.as_str()),
        )?;
        if !caller.administrator
            || directory.approval != approval
            || directory.id != source.selection.root_id
            || directory.identity.as_ref() != Some(&source.tree)
            || source.binds.iter().any(|b| {
                !grants.iter().any(|g| {
                    g.path == b.source
                        && g.directory == b.directory
                        && (b.read_only || !g.read_only)
                })
            })
            || grants.iter().any(|g| {
                !source.binds.iter().any(|b| {
                    g.path == b.source && g.directory == b.directory && b.read_only == g.read_only
                })
            })
        {
            return Err(StackError::ProjectIdentityChanged);
        }
    }
    // The preview needs equality evidence only. Keep source bytes in the
    // protected link baseline, never in an expired or abandoned preview.
    let manifest = Zeroizing::new(
        serde_json::to_vec(&(
            "HostLinkV2",
            automatic,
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
        OR (NOT $4 AND EXISTS(SELECT FROM containers WHERE platformid IN (SELECT id FROM targets) AND stack=$2))
        OR EXISTS(SELECT FROM hoststacklinks WHERE daemonid=$1 AND (project=$2 OR treeidentity=$3))
        OR EXISTS(SELECT FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE r.platformid IN (SELECT id FROM targets)
            AND COALESCE(r.spec->>'ProjectName',r.spec->>'projectName',
                NULLIF(trim(both '-' FROM lower(regexp_replace(s.name COLLATE \"C\",'[^a-zA-Z0-9_-]','-','g'))),''),
                'stack-' || replace(s.id::text,'-',''))=$2)")
        .bind(&target.daemon).bind(project).bind(&source.tree).bind(source.project.is_some()).fetch_one(&mut **tx).await.map_err(storage)?;
    if occupied {
        return Err(StackError::ProjectInUse);
    }
    if source.project.is_some() {
        members::inventory(tx, target, source).await?;
    }
    Ok(())
}

fn seal_baseline(
    key: Protector<'_>,
    stack: Uuid,
    generation: Uuid,
    target: &Target,
    source: &Capture,
) -> Result<String, StackError> {
    let bytes = Zeroizing::new(
        serde_json::to_string(&(stack, generation, &target.daemon, source)).map_err(storage)?,
    );
    seal(key, &bytes).map_err(storage)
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

// Opening restrictions and the editor's approved files must come from the
// same sealed graph. Include roles from 0005 baselines without rewriting them.
fn approved_graph(
    key: Protector<'_>,
    stack: Uuid,
    target: &mut Target,
    sealed: &str,
) -> Result<Capture, StackError> {
    let generation = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?
        .generation;
    let mut graph = open_baseline(key, stack, generation, target, sealed)?;
    graph.private_inputs.remember(&graph.inputs, &graph.binds)?;
    target.link.as_mut().expect("checked above").private_inputs =
        std::mem::take(&mut graph.private_inputs);
    Ok(graph)
}

impl HostRepository for PostgresStackRepository {
    fn stage_project(
        &self,
        caller: SourceCaller,
        target: Target,
        directory: HostDirectory,
    ) -> SourceResult<'_, ()> {
        Box::pin(directories::stage(self, caller, target, directory))
    }
    fn claim_control(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        target: Target,
        action: citadel_stacks::StackAction,
        boot: Uuid,
    ) -> SourceResult<'_, ControlClaim> {
        Box::pin(control::claim(self, caller, stack, target, action, boot))
    }
    fn permit_control<'a>(
        &'a self,
        claim: &'a ControlClaim,
        index: usize,
    ) -> SourceResult<'a, ControlPermit> {
        Box::pin(control::permit(self, claim, index))
    }
    fn finish_control<'a>(
        &'a self,
        claim: &'a ControlClaim,
        completed: usize,
        uncertain: bool,
    ) -> SourceResult<'a, ()> {
        Box::pin(control::finish(self, claim, completed, uncertain))
    }
    fn authorized_selection(
        &self,
        caller: SourceCaller,
        action: SourceAction,
    ) -> SourceResult<'_, (Target, HostSpec)> {
        Box::pin(async move {
            if self.protector.is_none() {
                return Err(StackError::Conflict(
                    "Host sources require protected storage.".into(),
                ));
            }
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let (stack, mut target) = linked_target(&mut tx, caller, action).await?;
            let link = target
                .link
                .as_ref()
                .ok_or(StackError::ProjectIdentityChanged)?;
            let (selection, sealed): (Value, String) = sqlx::query_as(
                "SELECT desiredselection, COALESCE(sealedgraph,sealedapplied,sealedbaseline)
                 FROM hoststacklinks WHERE stackid=$1 AND generation=$2",
            )
            .bind(stack)
            .bind(link.generation)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            let StackSpec::Host(selection) = StackSpec::from_storage_value(selection)? else {
                return Err(StackError::ProjectIdentityChanged);
            };
            approved_graph(self.protector.as_deref(), stack, &mut target, &sealed)?;
            Ok((target, selection))
        })
    }
    fn editor_context(
        &self,
        caller: SourceCaller,
        action: SourceAction,
    ) -> SourceResult<'_, EditorContext> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let (context, _) = editor::context(&mut tx, self, caller, action).await?;
            tx.commit().await.map_err(storage)?;
            Ok(context)
        })
    }

    fn finish_input(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        target: Target,
        viewed: Option<ProjectInput>,
    ) -> SourceResult<'_, ()> {
        Box::pin(editor::finish_input(self, caller, stack, target, viewed))
    }
    fn receipts(&self, generation: Uuid) -> SourceResult<'_, Vec<DisplacedReceipt>> {
        Box::pin(async move {
            let rows=sqlx::query_as::<_,(Uuid,String)>("SELECT id,sealedevidence FROM hoststackattempts
               WHERE generation=$1 AND purpose='Save' AND savestate='Saved' AND settledat IS NOT NULL AND recovery IS NULL
               ORDER BY claimedat DESC LIMIT 129")
                .bind(generation).fetch_all(&self.pool).await.map_err(storage)?;
            if rows.len() > 128 {
                return Err(StackError::ProjectIdentityChanged);
            }
            rows.into_iter()
                .map(|(claim, bytes)| {
                    let proof =
                        Zeroizing::new(open(self.protector.as_deref(), &bytes).map_err(storage)?);
                    let (_, receipt): (String, DisplacedReceipt) =
                        serde_json::from_str(&proof).map_err(storage)?;
                    if claim != receipt.claim || generation != receipt.generation {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    Ok(receipt)
                })
                .collect()
        })
    }

    fn changed_receipt(&self, generation: Uuid, claim: Uuid) -> SourceResult<'_, ()> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            // Restore rotates fences only for attempts already open at the
            // checkpoint. A late check cannot reopen a settled one before
            // the link is revalidated and monitoring resumes.
            sqlx::query("SELECT generation FROM hoststacklinks WHERE generation=$1 AND NOT requiresreview FOR UPDATE")
                .bind(generation)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?
                .ok_or(StackError::ProjectIdentityChanged)?;
            let changed=sqlx::query("UPDATE hoststackattempts SET savestate='Conflict',recovery='Blocked',settledat=NULL
                WHERE generation=$1 AND id=$2 AND purpose='Save' AND savestate='Saved' AND recovery IS NULL AND settledat IS NOT NULL
                  AND NOT EXISTS(SELECT FROM hoststackattempts WHERE generation=$1 AND settledat IS NULL)")
                .bind(generation).bind(claim).execute(&mut *tx).await.map_err(storage)?.rows_affected();
            if changed != 1 {
                return Err(StackError::ProjectIdentityChanged);
            }
            sqlx::query("UPDATE hoststacklinks SET sourcesequence=sourcesequence+1,evidencerevision=evidencerevision+1 WHERE generation=$1")
                .bind(generation).execute(&mut *tx).await.map_err(storage)?;
            sqlx::query("DELETE FROM hoststackreviews WHERE generation=$1")
                .bind(generation)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)
        })
    }

    fn recover_attempt(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        attempt: Uuid,
        project: HostProject,
        review: Option<Uuid>,
    ) -> SourceResult<'_, Option<Uuid>> {
        Box::pin(deployment::recover(
            self, caller, target, stack, attempt, project, review,
        ))
    }
    fn attempts(&self, caller: SourceCaller, stack: Uuid) -> SourceResult<'_, Vec<HostAttempt>> {
        Box::pin(deployment::attempts(self, caller, stack))
    }
    fn approved_snapshot(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        release: Uuid,
    ) -> SourceResult<'_, Capture> {
        Box::pin(deployment::snapshot(
            self, caller, target, stack, release, true,
        ))
    }
    fn deployment_status(
        &self,
        caller: SourceCaller,
        request: DeployRequest,
    ) -> SourceResult<'_, Option<DeployReview>> {
        Box::pin(deployment::lookup(self, caller, request))
    }
    fn snapshot(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        release: Uuid,
    ) -> SourceResult<'_, Capture> {
        Box::pin(deployment::snapshot(
            self, caller, target, stack, release, false,
        ))
    }
    fn deploy(
        &self,
        caller: SourceCaller,
        target: Target,
        request: DeployRequest,
        source: Capture,
    ) -> SourceResult<'_, Deployment> {
        Box::pin(deployment::claim(self, caller, target, request, source))
    }
    fn check_deployment_claim<'a>(&'a self, claim: &'a DeploymentClaim) -> SourceResult<'a, ()> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            deployment::check_claim(&mut tx, self, claim).await?;
            tx.commit().await.map_err(storage)
        })
    }
    fn deploy_permit<'a>(&'a self, claim: &'a DeploymentClaim) -> SourceResult<'a, DeployPermit> {
        Box::pin(deployment::permit(self, claim))
    }
    fn settle_deployment<'a>(
        &'a self,
        claim: &'a DeploymentClaim,
        result: DeploymentResult,
    ) -> SourceResult<'a, DeployReview> {
        Box::pin(deployment::settle(self, claim, result))
    }

    fn recovery_request(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        operation: Uuid,
    ) -> SourceResult<'_, RecoveryRequest> {
        Box::pin(editor::recovery_request(
            self, caller, target, stack, operation,
        ))
    }
    fn resolve_save(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        operation: Uuid,
        review: Option<Uuid>,
        observation: RecoveryObservation,
    ) -> SourceResult<'_, SaveReview> {
        Box::pin(editor::resolve(
            self,
            caller,
            target,
            stack,
            operation,
            review,
            observation,
        ))
    }
    fn open_file(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        file: Uuid,
        original: HostFile,
    ) -> SourceResult<'_, FileView> {
        Box::pin(editor::reveal(self, caller, target, stack, file, original))
    }
    fn save_status<'a>(
        &'a self,
        caller: SourceCaller,
        stack: Uuid,
        op: Uuid,
        payload: Option<&'a SaveFile>,
    ) -> SourceResult<'a, Option<SaveReview>> {
        Box::pin(editor::lookup(self, caller, stack, op, payload))
    }
    fn save_file(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        payload: SaveFile,
        edit: EditedFile,
    ) -> SourceResult<'_, SaveResult> {
        Box::pin(editor::save(self, caller, target, stack, payload, edit))
    }
    fn save_permit<'a>(&'a self, claim: &'a SaveClaim) -> SourceResult<'a, SavePermit> {
        Box::pin(editor::permit(self, claim))
    }
    fn settle_save<'a>(&'a self, claim: &'a SaveClaim, status: SaveStatus) -> SourceResult<'a, ()> {
        Box::pin(editor::settle(self, claim, status))
    }
    fn policy(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        source: Capture,
        action: HostDecision,
        review: Option<Uuid>,
    ) -> SourceResult<'_, DecisionReview> {
        Box::pin(reviews::policy(
            self, caller, target, stack, source, action, review,
        ))
    }
    fn activate_import(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        source: Capture,
    ) -> SourceResult<'_, ()> {
        Box::pin(members::activate(self, caller, target, stack, source))
    }
    fn next_observation(&self) -> SourceResult<'_, Option<Observation>> {
        Box::pin(async move {
            // Reserve a due check in one short statement. Neither offline
            // targets nor a restart can strand a check in Processing.
            let row = sqlx::query(
                "WITH due AS (
                    SELECT stackid FROM hoststacklinks WHERE nextsourcecheck<=now() AND NOT requiresreview AND NOT EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=hoststacklinks.generation AND a.settledat IS NULL)
                    ORDER BY nextsourcecheck,stackid LIMIT 1 FOR UPDATE SKIP LOCKED
                )
                UPDATE hoststacklinks l SET sourcesequence=sourcesequence+1,
                    nextsourcecheck=now()+interval '5 minutes'
                FROM due d, platforms p WHERE l.stackid=d.stackid AND l.platformid=p.id
                RETURNING l.stackid,l.generation,l.platformid,l.daemonid,l.mappingrevision,
                    l.treeidentity,l.sourcesequence,p.policyrevision,l.project,
                    ($1 OR l.confirmedreleaseid IS NOT NULL OR EXISTS(SELECT FROM hoststackmembers m WHERE m.generation=l.generation)) AS reconcile,
                    CASE WHEN l.sealedgraph IS NOT NULL THEN COALESCE(l.sealedapplied,l.sealedbaseline) END AS comparison,
                    CASE WHEN p.status='Online' AND (p.connectortype='Local' OR ($1 AND p.connectortype IN ('Agent','EdgeAgent')))
                         AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone')
                         AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid
                         THEN COALESCE(l.sealedgraph,l.sealedapplied,l.sealedbaseline) END AS baseline"
            ).bind(HOST_INTEGRATION).fetch_optional(&self.pool).await.map_err(storage)?;
            let Some(row) = row else { return Ok(None) };
            let stack = row.try_get("stackid").map_err(storage)?;
            let generation = row.try_get("generation").map_err(storage)?;
            let platform = row.try_get("platformid").map_err(storage)?;
            let daemon: String = row.try_get("daemonid").map_err(storage)?;
            let target = Target {
                directories: directories::list(&self.pool, platform, &daemon, stack).await?,
                platform,
                daemon,
                policy_revision: row.try_get("policyrevision").map_err(storage)?,
                link: Some(link_identity(&row)?),
            };
            let project: String = row.try_get("project").map_err(storage)?;
            let mut baseline = row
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
            let mut comparison = None;
            if baseline.is_some()
                && let Some(bytes) = row
                    .try_get::<Option<&str>, _>("comparison")
                    .map_err(storage)?
            {
                comparison =
                    open_baseline(self.protector.as_deref(), stack, generation, &target, bytes)
                        .ok();
                if let Some(prior) = &comparison {
                    if baseline.as_ref().is_some_and(|source| {
                        prior.selection == source.selection
                            && authority::changed_files(prior, source).is_empty()
                    }) {
                        comparison = None;
                    }
                } else {
                    baseline = None;
                }
            }
            let mut target = target;
            if let (Some(graph), Some(link)) = (&mut baseline, &mut target.link) {
                link.private_inputs.clone_from(&graph.private_inputs);
                link.private_inputs.remember(&graph.inputs, &graph.binds)?;
            }
            Ok(Some(Observation {
                comparison,
                reconcile: row.try_get("reconcile").map_err(storage)?,
                scanned: None,
                stack,
                target,
                baseline,
            }))
        })
    }

    fn activate_members(
        &self,
        admission: MembershipAdmission,
        fresh: Capture,
    ) -> SourceResult<'_, ()> {
        Box::pin(members::activate_members(self, admission, fresh))
    }

    fn finish_observation(
        &self,
        mut check: Observation,
        state: SourceState,
    ) -> SourceResult<'_, ObservationResult> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let Some(link) = check.target.link.as_ref() else {
                return Err(StackError::ProjectIdentityChanged);
            };
            // A revalidated mount can change identity without a single byte
            // of source drift. Compare the sampled inputs with the release.
            // If recapture failed, a Changed response may still carry the old
            // graph. Never turn that response into a clean comparison.
            let mut state = state;
            if let Some(prior) = &check.comparison {
                if state == SourceState::Unchanged {
                    state = SourceState::Changed;
                } else if state == SourceState::Changed
                    && check.scanned.as_ref().is_some_and(|source| {
                        source.model.is_some()
                            && prior.selection == source.selection
                            && authority::changed_files(prior, source).is_empty()
                    })
                {
                    state = SourceState::Unchanged;
                }
            }
            // Consume this sequence once. A manual review fences a slow scan.
            // A CLI recreation can interrupt the first inventory. Schedule
            // one prompt fresh observation, then back off a continued outage.
            // Preserve a newer inventory hint received during the scan.
            let changed = sqlx::query_scalar::<_,bool>(
                "WITH current AS (
                    SELECT l.stackid,l.sourcestate FROM hoststacklinks l JOIN platforms p ON p.id=l.platformid
                    WHERE l.stackid=$1 AND l.generation=$2 AND l.sourcesequence=$3 AND l.platformid=$4 AND NOT EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=l.generation AND a.settledat IS NULL)
                      AND l.daemonid=$5 AND l.mappingrevision=$6 AND l.treeidentity=$7 AND p.policyrevision=$8
                      AND ($9='Unavailable' OR (p.status='Online' AND (p.connectortype='Local' OR ($10 AND p.connectortype IN ('Agent','EdgeAgent')))
                        AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone')
                        AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid))
                    FOR UPDATE OF l
                )
                UPDATE hoststacklinks l SET evidencerevision=evidencerevision+CASE WHEN c.sourcestate<>$9 THEN 1 ELSE 0 END,
                 sourcestate=$9,sourcesequence=sourcesequence+1,
                    lastsuccessfulcheck=CASE WHEN $9 IN ('Changed','Unchanged') THEN now() ELSE lastsuccessfulcheck END,
                    nextsourcecheck=CASE
                        WHEN $9<>'Unavailable' OR nextsourcecheck<=now()+interval '3 seconds' THEN nextsourcecheck
                        WHEN $11 AND c.sourcestate<>'Unavailable' THEN now()+interval '3 seconds'
                        ELSE now()+interval '15 minutes' END
                FROM current c WHERE c.stackid=l.stackid RETURNING c.sourcestate<>l.sourcestate"
            ).bind(check.stack).bind(link.generation).bind(link.sequence)
                .bind(check.target.platform).bind(&check.target.daemon).bind(&link.mapping).bind(&link.tree)
                .bind(check.target.policy_revision).bind(state.as_str()).bind(HOST_INTEGRATION).bind(check.reconcile)
                .fetch_optional(&mut *tx).await.map_err(storage)?;
            let mut result = ObservationResult {
                changed: changed.unwrap_or(false),
                ..Default::default()
            };
            if changed.is_some() && check.reconcile {
                let (changed, reservation) =
                    members::reconcile(&mut tx, self.protector.as_deref(), &check).await?;
                result.changed |= changed;
                if let Some(admission) = reservation {
                    result.admission = Some((
                        admission,
                        check
                            .scanned
                            .take()
                            .ok_or(StackError::ProjectIdentityChanged)?,
                    ));
                }
            }
            tx.commit().await.map_err(storage)?;
            Ok(result)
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
            let mut target = access(&mut tx, caller, platform, action).await?;
            let protected = if let Some(link) = &target.link {
                Some(
                    sqlx::query_as::<_, (Uuid, String)>(
                        "SELECT stackid,COALESCE(sealedgraph,sealedapplied,sealedbaseline)
                     FROM hoststacklinks WHERE generation=$1",
                    )
                    .bind(link.generation)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(storage)?,
                )
            } else {
                None
            };
            tx.commit().await.map_err(storage)?;
            if let Some((stack, sealed)) = protected {
                approved_graph(self.protector.as_deref(), stack, &mut target, &sealed)?;
            }
            Ok(target)
        })
    }

    fn preview_link(
        &self,
        caller: SourceCaller,
        target: Target,
        source: Capture,
        automatic: bool,
    ) -> SourceResult<'_, Uuid> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let sealed = seal(
                self.protector.as_deref(),
                &evidence(id, caller, &target, &source, automatic)?,
            )
            .map_err(storage)?;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let (purpose, action) = if source.project.is_some() {
                ("Import", SourceAction::Link)
            } else {
                ("Link", SourceAction::Discover)
            };
            recheck(
                &mut tx,
                caller,
                &target,
                source.selection.selection_action(action),
            )
            .await?;
            images::guard(&mut tx, caller, &source).await?;
            vacant(&mut tx, &target, &source).await?;
            sqlx::query("DELETE FROM hoststackreviews WHERE expiresat<=clock_timestamp()")
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            sqlx::query(
                "INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,expiresat,sealedevidence)
                 SELECT $1,$2,$3,$4,$5,least(expiresat,to_timestamp($7::bigint)),$8
                 FROM refreshtokens WHERE id=$6 RETURNING id",
            )
            .bind(id)
            .bind(caller.actor.value())
            .bind(caller.credential)
            .bind(target.platform)
            .bind(purpose)
            .bind(caller.session.id)
            .bind(caller.session.expires)
            .bind(sealed)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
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
        automatic: bool,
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
            let expected = evidence(review, caller, &target, &source, automatic)?;
            let sealed = seal_baseline(key, id, generation, &target, &source)?;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            recheck(
                &mut tx,
                caller,
                &target,
                source.selection.selection_action(SourceAction::Link),
            )
            .await?;
            images::guard(&mut tx, caller, &source).await?;
            vacant(&mut tx, &target, &source).await?;
            let saved:String=sqlx::query_scalar("DELETE FROM hoststackreviews WHERE id=$1 AND actorid=$2 AND credentialid=$3 AND platformid=$4 AND purpose=$5 AND expiresat>clock_timestamp() RETURNING sealedevidence")
                .bind(review).bind(caller.actor.value()).bind(caller.credential).bind(target.platform).bind(if source.project.is_some(){"Import"}else{"Link"}).fetch_optional(&mut *tx).await.map_err(storage)?
                .ok_or_else(||StackError::Conflict("Refresh the Host link review.".into()))?;
            if Zeroizing::new(open(key, &saved).map_err(storage)?) != expected {
                return Err(StackError::ProjectIdentityChanged);
            }
            insert_stack(key, &mut tx, caller.actor, caller.administrator, id, &input).await?;
            sqlx::query("INSERT INTO hoststacklinks(stackid,generation,platformid,daemonid,project,treeidentity,mappingrevision,sealedbaseline,importmapping,desiredselection) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$7,$9)")
                .bind(id).bind(generation).bind(target.platform).bind(&target.daemon).bind(source.selection.project_name()).bind(&source.tree).bind(&source.mapping).bind(sealed).bind(input.spec.to_storage_value()?)
                .execute(&mut *tx).await.map_err(database_error)?;
            if let SourceAction::Project(approval) =
                source.selection.selection_action(SourceAction::Link)
            {
                directories::attach(&mut tx, caller, &target, approval, id).await?;
            }
            sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace) VALUES($1,$2,$3)")
                .bind(id).bind(target.platform).bind(source.selection.project_name()).execute(&mut *tx).await.map_err(database_error)?;
            if let Some(project) = &source.project {
                members::reserve(&mut tx, key, generation, &target, project, &source.binds).await?;
                if automatic {
                    reviews::enable_automatic(
                        &mut tx,
                        key,
                        caller,
                        &target,
                        generation,
                        &source,
                        HostDecision::Automatic,
                    )
                    .await?;
                    authority::record(
                        &mut tx,
                        caller,
                        id,
                        target.platform,
                        generation,
                        "AutomaticImportPending",
                    )
                    .await?;
                }
            }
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
            let (generation,sealed,desired,requires_review,distinct_graph,saving):(Uuid,String,Value,bool,bool,bool)=sqlx::query_as(
                "SELECT generation,COALESCE(sealedapplied,sealedbaseline),desiredselection,requiresreview,
                    sealedgraph IS NOT NULL, EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=l.generation
                        AND a.purpose='Save' AND a.settledat IS NULL)
                 FROM hoststacklinks l WHERE stackid=$1 AND platformid=$2 AND daemonid=$3 AND treeidentity=$4 AND mappingrevision=$5 FOR SHARE")
                .bind(stack).bind(target.platform).bind(&target.daemon).bind(&source.tree).bind(&source.mapping)
                .fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(StackError::ProjectIdentityChanged)?;
            let mut prior = open_baseline(
                self.protector.as_deref(),
                stack,
                generation,
                &target,
                &sealed,
            )?;
            if desired != StackSpec::Host(source.selection.clone()).to_storage_value()? {
                return Err(StackError::ProjectIdentityChanged);
            }
            // The reader can narrow an exact, verified whole-root fingerprint
            // to this project. Preserve the originally linked inputs and bind
            // identities, even if the current review found edits.
            let (remapped, graph) = if let Some(mapping) = source.verified_project_mapping.as_ref()
            {
                let key = self.protector.as_deref();
                prior.mapping.clone_from(mapping);
                // The approved read set can differ from the last release.
                // Rewrap each separately, never using the new disk capture.
                let graph: Option<String> = sqlx::query_scalar(
                    "SELECT sealedgraph FROM hoststacklinks WHERE generation=$1
                     AND NOT EXISTS(SELECT FROM hoststackattempts WHERE generation=$1 AND settledat IS NULL)",
                )
                .bind(generation)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?
                .ok_or(StackError::ProjectIdentityChanged)?;
                let graph = graph
                    .map(|bytes| {
                        let mut graph = open_baseline(key, stack, generation, &target, &bytes)?;
                        graph.mapping.clone_from(mapping);
                        seal_baseline(key, stack, generation, &target, &graph)
                    })
                    .transpose()?;
                (
                    Some(seal_baseline(key, stack, generation, &target, &prior)?),
                    graph,
                )
            } else {
                (None, None)
            };
            let changed = authority::changed_files(&prior, &source);
            let selection_changed = prior.selection != source.selection;
            let state = if requires_review {
                SourceState::Unavailable
            } else if changed.is_empty() && !selection_changed {
                SourceState::Unchanged
            } else {
                SourceState::Changed
            };
            // Comparing files fences the existing scan, including any membership
            // result due after Apply or rollback. Replace that reservation promptly.
            let status_changed: bool = sqlx::query_scalar(
                "WITH prior AS (SELECT stackid,sourcestate FROM hoststacklinks WHERE stackid=$1 FOR UPDATE)
                 UPDATE hoststacklinks l SET evidencerevision=evidencerevision+CASE WHEN prior.sourcestate<>$2 THEN 1 ELSE 0 END,
                 sourcestate=$2,lastsuccessfulcheck=now(),
                    mappingrevision=COALESCE($3,l.mappingrevision),sealedgraph=COALESCE($5,l.sealedgraph),
                    sealedbaseline=CASE WHEN l.sealedapplied IS NULL THEN COALESCE($4,l.sealedbaseline) ELSE l.sealedbaseline END,
                    sealedapplied=CASE WHEN l.sealedapplied IS NOT NULL THEN COALESCE($4,l.sealedapplied) END,
                    sourcesequence=sourcesequence+1,nextsourcecheck=LEAST(nextsourcecheck,now()+interval '3 seconds')
                 FROM prior WHERE prior.stackid=l.stackid RETURNING prior.sourcestate<>$2"
            ).bind(stack).bind(state.as_str()).bind(&source.verified_project_mapping).bind(remapped).bind(graph)
                .fetch_one(&mut *tx).await.map_err(storage)?;
            let (automatic,deployment):(bool,bool)=sqlx::query_as("SELECT
               EXISTS(SELECT FROM hoststackdecisions WHERE generation=$1 AND kind='Automatic' AND revokedat IS NULL),
               EXISTS(SELECT FROM hoststackdecisions WHERE generation=$1 AND kind='Deployment' AND revokedat IS NULL)")
               .bind(generation).fetch_one(&mut *tx).await.map_err(storage)?;
            let inputs = if !requires_review
                && !saving
                && let Ok(reveal) = access(
                    &mut tx,
                    caller,
                    target.platform,
                    SourceAction::Reveal(stack),
                )
                .await
            {
                if distinct_graph {
                    editor::authorized_context(&mut tx, self, caller, stack, reveal)
                        .await?
                        .0
                        .inputs
                } else {
                    prior.project_files(false)
                }
            } else {
                vec![]
            };
            tx.commit().await.map_err(storage)?;
            let bind_changes = source.bind_changes_since(&prior);
            let link = target
                .link
                .as_ref()
                .ok_or(StackError::ProjectIdentityChanged)?;
            let bind_sources_changed = bind_changes
                .iter()
                .any(|change| change.kind == BindChangeKind::Replaced);
            Ok(Comparison {
                inputs,
                summary: source.summary_since(&prior),
                files: if saving || requires_review {
                    Vec::new()
                } else {
                    source
                        .selection
                        .compose_paths
                        .iter()
                        .map(|p| link.file_id(p))
                        .collect()
                },
                automatic,
                deployment,
                bind_sources_changed,
                cli: source
                    .model
                    .as_ref()
                    .filter(|_| !bind_sources_changed && !requires_review)
                    .map(|m| m.cli.clone()),
                compose_version: source.model.map(|m| m.version),
                bind_changes,
                binds: source.binds,
                status_changed,
                selection_changed,
                requires_review,
                selection: source.selection,
                changed,
            })
        })
    }

    fn decisions(&self, caller: SourceCaller, stack: Uuid) -> SourceResult<'_, HostDecisions> {
        Box::pin(authority::decisions(self, caller, stack))
    }

    fn revoke(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        decision: Uuid,
        kind: HostDecision,
    ) -> SourceResult<'_, ()> {
        Box::pin(authority::revoke(self, caller, stack, decision, kind))
    }

    fn change_selection(
        &self,
        caller: SourceCaller,
        target: Target,
        stack: Uuid,
        source: Capture,
        review: Option<Uuid>,
    ) -> SourceResult<'_, SelectionReview> {
        Box::pin(authority::change_selection(
            self, caller, target, stack, source, review,
        ))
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
            sqlx::query("UPDATE containers SET stackid=NULL WHERE stackid=$1")
                .bind(stack)
                .execute(&mut *tx)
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
