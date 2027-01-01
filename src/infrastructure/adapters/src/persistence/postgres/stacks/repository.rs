use super::*;
use citadel_primitives::AuthorizedResource;

#[derive(Clone)]
pub struct PostgresStackRepository {
    pub(super) pool: PgPool,
    pub(super) protector: Option<std::sync::Arc<dyn citadel_identity::SecretProtector>>,
}

impl PostgresStackRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            protector: None,
        }
    }
    #[must_use]
    pub fn with_protector(
        mut self,
        protector: std::sync::Arc<dyn citadel_identity::SecretProtector>,
    ) -> Self {
        self.protector = Some(protector);
        self
    }
}
impl StackRepository for PostgresStackRepository {
    fn authorize_host_files(
        &self,
        actor: ActorId,
        administrator: bool,
        platform: Uuid,
        stack: Option<Uuid>,
    ) -> BoxFuture<'_, Result<(), StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            if administrator {
                ensure_host_administrator(&mut tx, actor).await?;
            } else {
                ensure_host_files(&mut tx, actor, platform, stack).await?;
            }
            tx.commit().await.map_err(storage)
        })
    }

    fn check_host_creation<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        input: &'a CreateStack,
        daemon: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            if self.protector.is_none() {
                return Err(StackError::Conflict(
                    "Protected Stack file storage is unavailable.".into(),
                ));
            }
            mutations::validate_creation(&mut tx, actor, administrator, input).await?;
            let project = input
                .spec
                .common()
                .project_name
                .as_deref()
                .ok_or(StackError::Forbidden)?;
            host::guard_project(
                &mut tx,
                Uuid::nil(),
                input.platform_id,
                project,
                Some(daemon),
            )
            .await?;
            tx.commit().await.map_err(storage)
        })
    }

    fn activity_files(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        query: citadel_stacks::files::ActivityFilesQuery,
    ) -> BoxFuture<'_, Result<Vec<citadel_stacks::files::FileComparison>, StackError>> {
        Box::pin(activity::activity_files(
            self,
            actor,
            administrator,
            id,
            query,
        ))
    }
    fn release_files(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        query: citadel_stacks::host::ReleaseFilesQuery,
    ) -> BoxFuture<'_, Result<Vec<citadel_stacks::files::FileComparison>, StackError>> {
        Box::pin(host::release_files(self, actor, administrator, id, query))
    }
    fn host_reference(
        &self,
        id: Uuid,
        applied_only: bool,
    ) -> BoxFuture<'_, Result<Option<citadel_stacks::host::HostSnapshot>, StackError>> {
        Box::pin(host::reference(self, id, applied_only))
    }
    fn host_candidates(
        &self,
        after: Option<Uuid>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<Uuid>, StackError>> {
        Box::pin(host::candidates(&self.pool, after, limit))
    }
    fn record_host_save<'a>(
        &'a self,
        actor: ActorId,
        stack: &'a citadel_stacks::Stack,
        disk: &'a citadel_stacks::host::HostSnapshot,
        changed: &'a [String],
        edits: &'a [citadel_stacks::host::HostEdit],
        settings: Option<&'a citadel_stacks::host::HostSettingsUpdate>,
    ) -> BoxFuture<'a, Result<(i64, Option<StackError>), StackError>> {
        Box::pin(host::record_save(
            self, actor, stack, disk, changed, edits, settings,
        ))
    }
    fn record_host_check(
        &self,
        id: Uuid,
        version: i64,
        problem: Option<String>,
        changed: Vec<String>,
    ) -> BoxFuture<'_, Result<bool, StackError>> {
        Box::pin(async move {
            host::record(&self.pool, id, version, problem.as_deref(), &changed).await
        })
    }
    fn detach(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        version: i64,
        confirmation: String,
    ) -> BoxFuture<'_, Result<(), StackError>> {
        Box::pin(delete::detach(
            self,
            actor,
            admin,
            id,
            version,
            confirmation,
        ))
    }
    fn refresh_host_members(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        version: i64,
        claim: StackImportClaim,
    ) -> BoxFuture<'_, Result<(), StackError>> {
        Box::pin(host::refresh(self, actor, admin, id, version, claim))
    }
    fn files(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        request: citadel_stacks::files::FileRequest,
    ) -> BoxFuture<'_, Result<Vec<citadel_stacks::files::StackFile>, StackError>> {
        Box::pin(self.read_files(actor, administrator, id, request))
    }
    fn can_read_platform(
        &self,
        actor: ActorId,
        platform: Uuid,
    ) -> BoxFuture<'_, Result<bool, StackError>> {
        Box::pin(authorization::can_read_platform(
            &self.pool, actor, platform,
        ))
    }

    fn update_check_candidates(
        &self,
        after: Uuid,
        images: bool,
        limit: i64,
        reference: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<StackCheckCandidate>, StackError>> {
        self.update_check_candidates_impl(after, images, limit, reference)
    }

    fn pending_git_action(
        &self,
        id: Uuid,
        row_version: i64,
        inputs: GitCheckInputs,
    ) -> BoxFuture<'_, Result<Option<citadel_stacks::StackUpdateAction>, StackError>> {
        Box::pin(update_checks::pending_git_action(
            &self.pool,
            id,
            row_version,
            inputs,
        ))
    }
    fn claim_git_apply_retry(
        &self,
        id: Uuid,
        row_version: i64,
        inputs: GitCheckInputs,
    ) -> BoxFuture<'_, Result<bool, StackError>> {
        Box::pin(update_checks::claim_git_apply_retry(
            &self.pool,
            id,
            row_version,
            inputs,
        ))
    }

    fn save_update_check<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        expected: &'a citadel_stacks::Stack,
        check: &'a citadel_stacks::StackUpdateCheck,
        git_inputs: Option<GitCheckInputs>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.save_update_check_impl(actor, administrator, expected, check, git_inputs)
    }

    fn enqueue_webhook<'a>(
        &'a self,
        expected: &'a citadel_stacks::Stack,
        commit: Option<&'a str>,
        compare_paths: bool,
    ) -> BoxFuture<'a, Result<citadel_stacks::StackWebhookOutcome, StackError>> {
        self.enqueue_webhook_impl(expected, commit, compare_paths)
    }

    fn record_webhook_revision<'a>(
        &'a self,
        job: Uuid,
        claim: &'a StackOperationClaim,
        commit: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(webhooks::record_revision(&self.pool, job, claim, commit))
    }

    fn ready_webhooks(
        &self,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<citadel_stacks::StackWebhookJob>, StackError>> {
        self.ready_webhooks_impl(limit)
    }

    fn reserve_webhook(&self, id: Uuid) -> BoxFuture<'_, Result<Option<i64>, StackError>> {
        Box::pin(webhooks::reserve(self.protector.as_deref(), &self.pool, id))
    }

    fn discard_webhook(&self, id: Uuid) -> BoxFuture<'_, Result<(), StackError>> {
        self.discard_webhook_impl(id)
    }

    fn defer_webhook<'a>(
        &'a self,
        job: Uuid,
        error: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(webhooks::defer(&self.pool, job, error))
    }

    fn settle_redundant_webhook<'a>(
        &'a self,
        job: Uuid,
        head: &'a str,
        expected_version: i64,
    ) -> BoxFuture<'a, Result<bool, StackError>> {
        Box::pin(webhooks::settle_redundant(
            self.protector.as_deref(),
            &self.pool,
            job,
            head,
            expected_version,
        ))
    }

    fn record_drift<'a>(
        &'a self,
        expected: &'a citadel_stacks::StackDriftContext,
        status: StackReleaseStatus,
        info: ActivityEventInfo,
    ) -> BoxFuture<'a, Result<bool, StackError>> {
        self.record_drift_impl(expected, status, info)
    }

    fn drift_monitor_candidates(
        &self,
        after: Option<Uuid>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<citadel_stacks::StackDriftContext>, StackError>> {
        self.drift_monitor_candidates_impl(after, limit)
    }

    fn list_authorized<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        filter: &'a StackFilter,
    ) -> BoxFuture<'a, Result<Vec<AuthorizedResource<citadel_stacks::Stack>>, StackError>> {
        self.list_authorized_impl(actor, administrator, filter)
    }

    fn get_authorized(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        self.get_authorized_impl(actor, administrator, id)
    }

    fn create<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        input: &'a CreateStack,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        self.create_impl(actor, administrator, input)
    }

    fn update<'a>(
        &'a self,
        caller: citadel_stacks::StackCaller,
        administrator: bool,
        id: Uuid,
        expected_row_version: i64,
        input: &'a UpdateStack,
        spec: &'a StackSpec,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        self.update_impl(caller, administrator, id, expected_row_version, input, spec)
    }

    fn update_metadata<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        description: Option<&'a str>,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        self.update_metadata_impl(actor, administrator, id, description)
    }

    fn rename<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        name: &'a str,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        self.rename_impl(actor, administrator, id, name)
    }

    fn releases(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<StackRelease>, StackError>> {
        self.releases_impl(actor, administrator, id)
    }

    fn claim_apply(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback_release_id: Option<Uuid>,
        webhook_job_id: Option<Uuid>,
    ) -> BoxFuture<'_, Result<StackOperationClaim, StackError>> {
        self.claim_apply_impl(
            actor,
            administrator,
            id,
            rollback_release_id,
            webhook_job_id,
        )
    }

    fn claim_apply_versioned(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        rollback_release_id: Option<Uuid>,
        webhook_job_id: Option<Uuid>,
        options: citadel_stacks::StackApplyOptions,
    ) -> BoxFuture<'_, Result<StackOperationClaim, StackError>> {
        self.claim_apply_versioned_impl(
            actor,
            administrator,
            id,
            rollback_release_id,
            webhook_job_id,
            options,
        )
    }

    fn record_apply_finding<'a>(
        &'a self,
        stack: Uuid,
        release: Uuid,
        version: i64,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            if reason.len() > 2048 {
                return Err(StackError::Validation(
                    "Stack policy finding exceeded its size limit.".into(),
                ));
            }
            sqlx::query("UPDATE stacks SET applyfindings=array_append(applyfindings,$4)
                WHERE id=$1 AND currentstackreleaseid=$2 AND rowversion=$3 AND controlstate='Processing'
                  AND cardinality(applyfindings)<64 AND NOT ($4=ANY(applyfindings))")
                .bind(stack).bind(release).bind(version).bind(reason).execute(&self.pool).await.map_err(storage)?;
            Ok(())
        })
    }

    fn record_apply_source<'a>(
        &'a self,
        claim: &'a mut StackOperationClaim,
        source: &'a StackReleaseSource,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.record_apply_source_impl(claim, source)
    }

    fn complete_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        result: &'a StackRuntimeResult,
        bindings: &'a [ResourceBindingSnapshot],
        source: Option<&'a StackReleaseSource>,
        container_ids: Option<&'a citadel_stacks::AppliedStackContainers>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.complete_apply_impl(actor, claim, result, bindings, source, container_ids)
    }

    fn reject_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        message: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.fail_apply_impl(
            actor,
            claim,
            message,
            StackReleaseStatus::Failed,
            Some("Stack webhook Apply failed."),
            false,
        )
    }

    fn fail_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        message: &'a str,
        unknown: bool,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.fail_apply_impl(
            actor,
            claim,
            message,
            if unknown {
                StackReleaseStatus::Applying
            } else {
                StackReleaseStatus::Failed
            },
            (!unknown).then_some("Stack webhook Apply failed."),
            true,
        )
    }

    fn expire_apply<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackOperationClaim,
        message: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        let status = if claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm {
            StackReleaseStatus::Unknown
        } else {
            StackReleaseStatus::Failed
        };
        self.fail_apply_impl(actor, claim, message, status, None, true)
    }

    fn stale_apply_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackOperationClaim)>, StackError>> {
        self.stale_apply_claims_impl(started_before, limit)
    }

    fn stale_delete_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackDeletionClaim)>, StackError>> {
        self.stale_delete_claims_impl(started_before, limit)
    }

    fn claim_delete<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        ids: &'a [Uuid],
    ) -> BoxFuture<'a, Result<Vec<StackDeletionClaim>, StackError>> {
        self.claim_delete_impl(actor, administrator, ids)
    }

    fn complete_delete<'a>(
        &'a self,
        actor: ActorId,
        claims: &'a [StackDeletionClaim],
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.complete_delete_impl(actor, claims)
    }

    fn release_delete<'a>(&'a self, ids: &'a [Uuid]) -> BoxFuture<'a, Result<(), StackError>> {
        self.release_delete_impl(ids)
    }

    fn claim_state<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        ids: &'a [Uuid],
        action: citadel_stacks::StackAction,
    ) -> BoxFuture<'a, Result<Vec<StackStateClaim>, StackError>> {
        self.claim_state_impl(actor, administrator, ids, action, None)
    }

    fn claim_workflow_state(
        &self,
        actor: ActorId,
        administrator: bool,
        id: Uuid,
        action: citadel_stacks::StackAction,
        version: i64,
        node: (Uuid, i32),
    ) -> BoxFuture<'_, Result<Vec<StackStateClaim>, StackError>> {
        Box::pin(async move {
            self.claim_state_impl(actor, administrator, &[id], action, Some((version, node)))
                .await
        })
    }
    fn complete_state<'a>(
        &'a self,
        actor: ActorId,
        claim: &'a StackStateClaim,
        status: StackReleaseStatus,
        container_ids: &'a [String],
        outcome: citadel_stacks::StackStateOutcome<'a>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.complete_state_impl(actor, claim, status, container_ids, outcome)
    }

    fn release_state<'a>(
        &'a self,
        claims: &'a [StackStateClaim],
        rejection: Option<citadel_stacks::StackStateRejection<'a>>,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        self.release_state_impl(claims, rejection)
    }

    fn settle_repair<'a>(
        &'a self,
        stack: Uuid,
        operation: Uuid,
        outcome: &'a str,
    ) -> BoxFuture<'a, Result<(), StackError>> {
        Box::pin(async move {
            let mut tx = self.pool.begin().await.map_err(storage)?;
            crate::persistence::postgres::activities::store::record_policy_outcome(
                &mut tx,
                &[stack],
                operation,
                outcome,
            )
            .await
            .map_err(storage)?;
            tx.commit().await.map_err(storage)
        })
    }

    fn stale_state_claims(
        &self,
        started_before: i64,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<(ActorId, StackStateClaim)>, StackError>> {
        self.stale_state_claims_impl(started_before, limit)
    }

    fn import<'a>(
        &'a self,
        actor: ActorId,
        administrator: bool,
        input: &'a ImportComposeProject,
        claim: &'a StackImportClaim,
    ) -> BoxFuture<'a, Result<AuthorizedResource<citadel_stacks::Stack>, StackError>> {
        self.import_impl(actor, administrator, input, claim)
    }

    fn find_import_owner(
        &self,
        platform_id: Uuid,
        project_name: &str,
    ) -> BoxFuture<'_, Result<Option<Uuid>, StackError>> {
        self.find_import_owner_impl(platform_id, project_name)
    }
}
