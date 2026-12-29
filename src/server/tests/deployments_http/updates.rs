//! Ports CheckDeploymentUpdates/DeploymentAutoUpdateJob tests with real HTTP
//! authorization and PostgreSQL leases, plus cancellation and late-result races.
use super::*;
use citadel_deployments::{DeploymentEntitlementPort, DeploymentRepository};
use std::sync::atomic::{AtomicU8, AtomicUsize};

pub(super) async fn verify_automatic_apply(
    service: &DeploymentService,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    id: Uuid,
    fail: &AtomicBool,
    applied: &AtomicBool,
    digests: &Digests,
) {
    let store = PostgresDeploymentRepository::new(pool.clone());
    // Simulate an existing adoption without an applied digest. Even with both
    // entitlements enabled an available update must never trigger first Apply.
    sqlx::query(
        "UPDATE deployments SET adoptedcontainerid='docker-adopted',adoptedname=name,
        lastappliedspec=jsonb_set(spec,'{Image}','{\"$type\":\"Local\",\"ImageId\":\"image-adopted\"}'::jsonb),
        spec=jsonb_set(spec #- '{Image,ResolvedDigest}','{UpdateBehavior}','\"AutoDeploy\"'::jsonb)
        WHERE id=$1",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO containers(id,deploymentid,dockercontainerid,dockerimageid,name,platformid,created,updated,state,ports)
        SELECT $2,id,adoptedcontainerid,'image-adopted',name,platformid,1,1,'Running','{}' FROM deployments WHERE id=$1")
        .bind(id).bind(Uuid::now_v7()).execute(pool).await.unwrap();
    applied.store(false, Ordering::Release);
    service
        .run_scheduled_update_checks(&CancellationToken::new(), |id| {
            panic!("adopted check failed for {id}")
        })
        .await
        .unwrap();
    let adopted = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    let state = adopted.auto_update_state.as_ref().unwrap();
    assert_eq!(state.image_details.len(), 1);
    assert_eq!(
        state.status,
        citadel_primitives::AutoUpdateStatus::UpdateAvailable
    );
    assert_eq!(
        state.current_digest,
        Some(format!("sha256:{}", "a".repeat(64)))
    );
    assert!(matches!(
        adopted.spec.image,
        DeploymentImageInfo::External {
            resolved_digest: None,
            ..
        }
    ));
    assert!(!applied.load(Ordering::Acquire));
    assert!(!adopted.has_pending_desired_changes);
    digests.mode.store(2, Ordering::Relaxed);
    assert!(
        service
            .check_updates(admin.actor_id, true, id, &CancellationToken::new())
            .await
            .is_err()
    );
    let after_outage = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    let failed = after_outage.auto_update_state.as_ref().unwrap();
    assert_eq!(failed.status, citadel_primitives::AutoUpdateStatus::Failed);
    assert_eq!(failed.current_digest, state.current_digest);
    assert!(!after_outage.has_pending_desired_changes);
    digests.mode.store(1, Ordering::Relaxed);
    let lease = store
        .begin_update_check(admin.actor_id, true, &after_outage)
        .await
        .unwrap();
    sqlx::query("DELETE FROM containers WHERE deploymentid=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert!(matches!(
        store.complete_update_check(&lease, Some(state)).await,
        Err(DeploymentError::Conflict(_))
    ));
    assert!(
        !store
            .scheduled_update_candidates(Uuid::nil(), 25)
            .await
            .unwrap()
            .contains(&id)
    );
    // Completing a manually requested Apply in recovery may have no digest.
    // The old image's check must not describe a replacement container.
    let claim = store.claim_apply(admin.actor_id, true, id).await.unwrap();
    let replacement = RuntimeDeploymentResult {
        docker_container_id: "docker-recovered".into(),
        docker_image_id: "image-recovered".into(),
        state: RuntimeContainerState::Running,
        start_error: None,
    };
    store
        .complete_apply(admin.actor_id, &claim, &replacement, None, &[])
        .await
        .unwrap();
    let recovered = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    assert!(recovered.adopted_container_id.is_none());
    let state = recovered.auto_update_state.as_ref().unwrap();
    assert_eq!(state.status, citadel_primitives::AutoUpdateStatus::Unknown);
    assert!(state.current_digest.is_none() && state.remote_digest.is_none());
    assert!(state.last_error.is_none());
    sqlx::query("DELETE FROM containers WHERE deploymentid=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE deployments SET spec=jsonb_set(jsonb_set(spec::jsonb,'{UpdateBehavior}','\"AutoDeploy\"'::jsonb),'{Image,ResolvedDigest}',to_jsonb($2::text))::json WHERE id=$1")
        .bind(id).bind(format!("sha256:{}", "a".repeat(64))).execute(pool).await.unwrap();
    applied.store(false, Ordering::Release);
    digests.same_content.store(true, Ordering::Relaxed);
    service
        .run_scheduled_update_checks(&CancellationToken::new(), |_| {})
        .await
        .unwrap();
    let current = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    let update = current.auto_update_state.as_ref().unwrap();
    assert_eq!(
        update.status,
        citadel_primitives::AutoUpdateStatus::UpToDate
    );
    assert_ne!(update.current_digest, update.remote_digest);
    assert_eq!(
        update.current_digest.as_deref(),
        Some(format!("sha256:{}", "a".repeat(64)).as_str())
    );
    assert!(
        !applied.load(Ordering::Acquire),
        "equivalent content must not trigger automatic Apply"
    );
    digests.same_content.store(false, Ordering::Relaxed);
    digests.content_unavailable.store(true, Ordering::Relaxed);
    let problems = std::sync::Mutex::new(Vec::new());
    service
        .run_scheduled_update_checks(&CancellationToken::new(), |id| {
            problems.lock().unwrap().push(id)
        })
        .await
        .unwrap();
    assert_eq!(*problems.lock().unwrap(), vec![id]);
    let failed = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    assert_eq!(
        failed.auto_update_state.as_ref().unwrap().status,
        citadel_primitives::AutoUpdateStatus::Failed
    );
    assert!(
        !applied.load(Ordering::Acquire),
        "missing metadata must not trigger automatic Apply"
    );
    digests.content_unavailable.store(false, Ordering::Relaxed);
    for (should_fail, expected) in [
        (true, citadel_primitives::AutoUpdateStatus::Failed),
        (false, citadel_primitives::AutoUpdateStatus::UpToDate),
    ] {
        sqlx::query("UPDATE deployments SET spec=jsonb_set(jsonb_set(spec::jsonb,'{UpdateBehavior}','\"AutoDeploy\"'::jsonb),'{Image,ResolvedDigest}',to_jsonb($2::text))::json WHERE id=$1")
            .bind(id).bind(format!("sha256:{}", "a".repeat(64))).execute(pool).await.unwrap();
        fail.store(should_fail, Ordering::Release);
        problems.lock().unwrap().clear();
        service
            .run_scheduled_update_checks(&CancellationToken::new(), |id| {
                problems.lock().unwrap().push(id)
            })
            .await
            .unwrap();
        assert_eq!(
            *problems.lock().unwrap(),
            if should_fail { vec![id] } else { vec![] }
        );
        let current = store
            .get_authorized(admin.actor_id, true, id)
            .await
            .unwrap();
        assert_eq!(
            current.control_state,
            citadel_primitives::ResourceControlState::Idle
        );
        let update = current.auto_update_state.as_ref().unwrap();
        assert_eq!(update.status, expected);
        assert_eq!(update.last_error.is_some(), should_fail);
        assert_eq!(
            current.status,
            if should_fail {
                citadel_deployments::DeploymentStatus::Failed
            } else {
                citadel_deployments::DeploymentStatus::Healthy
            }
        );
        if !should_fail {
            assert_eq!(update.current_digest, update.remote_digest);
        }
    }
    sqlx::query("DELETE FROM containers WHERE deploymentid=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
}

#[derive(Default)]
pub(super) struct Digests {
    pub(super) same_content: AtomicBool,
    pub(super) content_unavailable: AtomicBool,
    mode: AtomicU8,
    calls: AtomicUsize,
    started: tokio::sync::Notify,
}
impl Digests {
    pub(super) fn revision(&self) -> &'static str {
        if self.mode.load(Ordering::Relaxed) == 4 {
            "1:1"
        } else {
            "1:0"
        }
    }
    pub(super) fn checked_at(&self) -> chrono::DateTime<chrono::Utc> {
        if self.mode.load(Ordering::Relaxed) == 5 {
            chrono::Utc::now() - chrono::Duration::minutes(10)
        } else {
            chrono::Utc::now()
        }
    }

    pub(super) fn read<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<String, DeploymentError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::Relaxed);
            match self.mode.load(Ordering::Relaxed) {
                0 | 4 | 5 => Ok(format!("sha256:{}", "a".repeat(64))),
                1 => Ok(format!("sha256:{}", "b".repeat(64))),
                2 => Err(DeploymentError::Runtime(
                    "upstream-secret-must-not-leak".into(),
                )),
                _ => {
                    self.started.notify_one();
                    cancel.cancelled().await;
                    Err(DeploymentError::Cancelled)
                }
            }
        })
    }
}
pub(super) struct Entitlements(AtomicBool);
impl Entitlements {
    pub(super) fn new() -> Self {
        Self(AtomicBool::new(true))
    }
}
impl DeploymentEntitlementPort for Entitlements {
    fn enabled(
        &self,
        _: citadel_licensing::LicenseCapability,
    ) -> BoxFuture<'_, Result<bool, DeploymentError>> {
        Box::pin(async { Ok(self.0.load(Ordering::Relaxed)) })
    }
}

pub(super) async fn verify(
    app: &Router,
    service: &Arc<DeploymentService>,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    id: Uuid,
    digests: &Arc<Digests>,
    entitlement: &Entitlements,
) {
    let url = format!("/api/v1/deployments/{id}/check-updates");
    assert_eq!(
        request(app, Method::POST, &url, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let mut denied = admin.clone();
    denied.roles.clear();
    denied.actor_id = ActorId::new(Uuid::now_v7());
    assert_eq!(
        request(app, Method::POST, &url, Some(denied), None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(app, Method::POST, &url, Some(admin.clone()), None)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(digests.calls.load(Ordering::Relaxed), 0);
    sqlx::query("UPDATE deployments SET spec=jsonb_set(spec::jsonb,'{Image,ResolvedDigest}',to_jsonb($2::text))::json WHERE id=$1")
        .bind(id).bind(format!("sha256:{}", "a".repeat(64))).execute(pool).await.unwrap();
    // A new index with unchanged host content must preserve the applied
    // baseline and must not report a workload update.
    digests.mode.store(1, Ordering::Relaxed);
    digests.same_content.store(true, Ordering::Relaxed);
    let checked = service
        .check_updates(admin.actor_id, true, id, &CancellationToken::new())
        .await
        .unwrap();
    let state = checked.auto_update_state.as_ref().unwrap();
    assert_eq!(state.status, citadel_primitives::AutoUpdateStatus::UpToDate);
    assert_eq!(
        state.current_digest.as_deref(),
        Some(format!("sha256:{}", "a".repeat(64)).as_str())
    );
    assert_ne!(state.current_digest, state.remote_digest);
    // Matching digests skip the metadata comparison. The write must still
    // reject a different credential revision and an older cached observation.
    let store = PostgresDeploymentRepository::new(pool.clone());
    for mode in [4, 5] {
        digests.mode.store(mode, Ordering::Relaxed);
        assert!(matches!(
            service
                .check_updates(admin.actor_id, true, id, &CancellationToken::new())
                .await,
            Err(DeploymentError::Conflict(_))
        ));
        let after = store
            .get_authorized(admin.actor_id, true, id)
            .await
            .unwrap();
        assert_eq!(
            after.control_state,
            citadel_primitives::ResourceControlState::Idle
        );
        assert_eq!(after.auto_update_state, checked.auto_update_state);
    }
    let current = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    let version = citadel_primitives::auto_update::ApplyVersion {
        row_version: current.row_version,
        observation: Some(ImageDigestObservation {
            digest: state.remote_digest.clone().unwrap(),
            revision: "1:1".into(),
            checked_at: state.last_checked_at,
        }),
    };
    assert!(
        matches!(store.claim_apply_versioned(admin.actor_id, true, id, Some(version)).await, Err(DeploymentError::Conflict(reason)) if reason.contains("Registry observation"))
    );
    digests.same_content.store(false, Ordering::Relaxed);
    for (mode, expected) in [(0, "UpToDate"), (1, "UpdateAvailable"), (2, "Failed")] {
        digests.mode.store(mode, Ordering::Relaxed);
        let response = request(app, Method::POST, &url, Some(admin.clone()), None).await;
        assert_eq!(
            response.status(),
            if mode == 2 {
                StatusCode::BAD_GATEWAY
            } else {
                StatusCode::OK
            }
        );
        let body = response_json(response).await;
        assert!(!body.to_string().contains("upstream-secret"));
        if mode == 1 {
            assert_eq!(
                body["autoUpdateState"]["imageDetails"][0]["availableVersion"],
                "2.0.0"
            );
        } else {
            assert!(body["autoUpdateState"].get("imageDetails").is_none());
        }
        let stored: (String, String, Option<String>, Option<Uuid>) = sqlx::query_as("SELECT controlstate,autoupdatestate_status,autoupdatestate_lasterror,updatecheckid FROM deployments WHERE id=$1").bind(id).fetch_one(pool).await.unwrap();
        assert_eq!(stored.0, "Idle");
        assert_eq!(stored.1, expected);
        assert_eq!(stored.2.is_some(), mode == 2);
        assert_eq!(stored.3, None);
    }
    digests.mode.store(3, Ordering::Relaxed);
    let task = {
        let app = app.clone();
        let admin = admin.clone();
        let url = url.clone();
        tokio::spawn(async move { request(&app, Method::POST, &url, Some(admin), None).await })
    };
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        digests.started.notified(),
    )
    .await
    .unwrap();
    assert_eq!(
        request(app, Method::POST, &url, Some(admin.clone()), None)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    task.abort();
    let _ = task.await;
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if sqlx::query_scalar::<_, Option<Uuid>>(
                "SELECT updatecheckid FROM deployments WHERE id=$1",
            )
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
            .is_none()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let snapshot = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    let lease = store
        .begin_update_check(admin.actor_id, true, &snapshot)
        .await
        .unwrap();
    assert!(store.claim_apply(admin.actor_id, true, id).await.is_err());
    sqlx::query("UPDATE deployments SET controlstartedat=1 WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(service.recover_update_checks().await.unwrap(), 1);
    assert!(
        store.complete_update_check(&lease, None).await.is_err(),
        "late completion cannot take a recovered lease"
    );
    assert!(
        store
            .claim_apply_versioned(
                admin.actor_id,
                true,
                id,
                Some(citadel_primitives::auto_update::ApplyVersion {
                    row_version: snapshot.row_version,
                    observation: None
                })
            )
            .await
            .is_err(),
        "automatic Apply fences its checked configuration"
    );
    sqlx::query("UPDATE deployments SET spec=jsonb_set(spec::jsonb,'{UpdateBehavior}', '\"Notify\"'::jsonb)::json WHERE id=$1").bind(id).execute(pool).await.unwrap();
    digests.mode.store(1, Ordering::Relaxed);
    let calls = digests.calls.load(Ordering::Relaxed);
    entitlement.0.store(false, Ordering::Relaxed);
    service
        .run_scheduled_update_checks(&CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert_eq!(
        digests.calls.load(Ordering::Relaxed),
        calls + 1,
        "Community still detects updates"
    );
    entitlement.0.store(true, Ordering::Relaxed);
    service
        .run_scheduled_update_checks(&CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert_eq!(digests.calls.load(Ordering::Relaxed), calls + 2);
    let checked = store
        .get_authorized(admin.actor_id, true, id)
        .await
        .unwrap();
    assert_eq!(
        checked.auto_update_state.as_ref().unwrap().status,
        citadel_primitives::AutoUpdateStatus::UpdateAvailable
    );
    assert_eq!(
        checked.status,
        citadel_deployments::DeploymentStatus::Created,
        "Notify must not Apply"
    );
    assert!(
        store
            .scheduled_update_candidates(id, 25)
            .await
            .unwrap()
            .iter()
            .all(|next| *next > id)
    );
    sqlx::query("UPDATE deployments SET spec=jsonb_set(spec::jsonb,'{UpdateBehavior}', '\"Disabled\"'::jsonb)::json WHERE id=$1").bind(id).execute(pool).await.unwrap();
}
