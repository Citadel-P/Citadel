use super::*;
use citadel_stacks::host::{HostFile, HostRequest, HostSnapshot};

pub(super) fn read(sequence: u8, request: HostRequest) -> Result<HostSnapshot, StackError> {
    let new_input = sequence == 42
        && matches!(
            &request,
            HostRequest::Read {
                approved: Some(_),
                ..
            }
        );
    let (mut host, project, known) = match request {
        HostRequest::Hint { project } if project.is_empty() => {
            return Ok(HostSnapshot {
                discovery_configured: Some(true),
                ..Default::default()
            });
        }
        HostRequest::Read { host, project, .. } => (host, project, None),
        HostRequest::Check {
            host,
            project,
            known_revision,
            ..
        } => (host, project, Some(known_revision)),
        _ => return Err(StackError::Forbidden),
    };
    let target = "fixture:1:2".to_string();
    host.target = target.clone();
    let source = format!("services:\n  web:\n    image: nginx:v{sequence}\n# secret-marker");
    let revision = citadel_stacks::compose_digest(std::slice::from_ref(&source));
    if known.as_ref() == Some(&revision) {
        return Ok(HostSnapshot {
            target,
            revision,
            ..Default::default()
        });
    }
    Ok(HostSnapshot {
        selection: host,
        problem: new_input.then(|| "New input requires administrator review.".into()),
        project,
        services: vec!["web".into()],
        revision,
        target,
        files: vec![HostFile {
            path: "compose.yaml".into(),
            role: "compose".into(),
            revision: format!("file-{sequence}"),
            content: Some(source),
            required: true,
            writable: false,
        }],
        ..Default::default()
    })
}

pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    runtime: &CompletingStackRuntime,
    stacks: &StackService,
) {
    runtime.runtime_state.store(0, Ordering::Relaxed);
    let path = format!("/api/v1/platforms/{platform}/host-stack-files");
    let selection = json!({"directory":"/srv/project","composePaths":["compose.yaml"]});
    let preview = json!({"action":"Preview","host":selection,"project":"host-fixture"});
    let platform_reader =
        import_authorization::actor(pool, admin, false, Some(platform), false).await;
    for action in ["Hint", "Discover", "Read", "Preview", "Save"] {
        let response = request(
            app,
            Method::POST,
            &path,
            Some(platform_reader.clone()),
            Some(json!({"action":action,"host":selection})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    let post = async |url: &str, body: Value| {
        let response = request(app, Method::POST, url, Some(admin.clone()), Some(body)).await;
        let status = response.status();
        let value = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{url} {value}");
        value
    };
    let hints = post(&path, json!({"action":"Hint"})).await;
    assert_eq!(hints["discoveryConfigured"], true);
    assert_eq!(hints["projects"], json!([]));
    let review = post(&path, preview).await;
    assert!(review.get("discoveryConfigured").is_none());
    assert!(!review.to_string().contains("secret-marker"));
    let create = json!({"name":"host-fixture","platformId":platform,"stackSource":"Host","spec":{"$type":"Host","host":selection,"revision":review["revision"],"projectName":"host-fixture","updateBehavior":"Disabled","destroyBeforeDeploy":false}});
    runtime.host_disk.store(1, Ordering::Relaxed);
    let stale = request(
        app,
        Method::POST,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(create.clone()),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    runtime.host_disk.store(0, Ordering::Relaxed);
    let created = post("/api/v1/stacks", create.clone()).await;
    assert!(!created.to_string().contains("secret-marker"));
    let id = created["id"].as_str().unwrap();
    assert_eq!(created["spec"]["needsContainerReview"], false);
    let replacement = Uuid::now_v7();
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,updated,controlstate)
        VALUES($1,1,'replacement','image','web',$2,'[]','host-fixture','Running',1,'Idle')")
        .bind(replacement).bind(platform).execute(pool).await.unwrap();
    let review = response_json(
        request(
            app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(review["spec"]["needsContainerReview"], true);
    assert!(review["spec"]["sourceProblem"].is_null());
    runtime.host_disk.store(42, Ordering::Relaxed);
    let members = json!({"stackId":id,"action":"Members","rowVersion":review["rowVersion"]});
    let blocked = post(&path, members.clone()).await;
    assert_eq!(
        blocked["problem"],
        "New input requires administrator review."
    );
    let mut preview_members = members;
    preview_members["action"] = json!("PreviewMembers");
    let denied = request(
        app,
        Method::POST,
        &path,
        Some(platform_reader.clone()),
        Some(preview_members.clone()),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let preview = post(&path, preview_members.clone()).await;
    assert_eq!(preview["containers"], json!(["web"]));
    assert_eq!(preview["files"][0]["path"], "compose.yaml");
    assert!(!preview.to_string().contains("secret-marker"));
    preview_members["revision"] = preview["revision"].clone();
    runtime.host_disk.store(43, Ordering::Relaxed);
    let stale = request(
        app,
        Method::POST,
        &path,
        Some(admin.clone()),
        Some(preview_members.clone()),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    runtime.host_disk.store(42, Ordering::Relaxed);
    post(&path, preview_members).await;
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>("SELECT stackid FROM containers WHERE id=$1")
            .bind(replacement)
            .fetch_one(pool)
            .await
            .unwrap()
            .to_string(),
        id
    );
    runtime.host_disk.store(0, Ordering::Relaxed);
    sqlx::query("DELETE FROM containers WHERE id=$1")
        .bind(replacement)
        .execute(pool)
        .await
        .unwrap();
    let deletes = runtime.delete_calls.load(Ordering::Relaxed);
    let blocked = request(
        app,
        Method::DELETE,
        "/api/v1/stacks",
        Some(platform_reader.clone()),
        Some(json!([id])),
    )
    .await;
    assert_eq!(blocked.status(), StatusCode::FORBIDDEN);
    let read = json!({"stackId":id,"action":"Read","path":"compose.yaml"});
    let response = request(
        app,
        Method::POST,
        &path,
        Some(admin.clone()),
        Some(read.clone()),
    )
    .await;
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let disk = response_json(response).await;
    assert!(disk.to_string().contains("secret-marker"));
    for version in [0, 1] {
        runtime.host_disk.store(version, Ordering::Relaxed);
        assert_eq!(stacks.monitor_host_sources(None, 1).await.unwrap(), None);
        let data = post(&path, read.clone()).await;
        assert_eq!(
            data["changedFiles"].as_array().unwrap().is_empty(),
            version == 0
        );
        let result = post(
            "/api/v1/stacks/apply",
            json!({"id":id,"hostRevision":data["revision"]}),
        )
        .await;
        assert_eq!(
            result.as_array().unwrap().last().unwrap()["stackStatus"],
            "Healthy",
            "{result}"
        );
    }
    let history = response_json(
        request(
            app,
            Method::GET,
            &format!("/api/v1/stacks/{id}/releases"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    assert!(!history.to_string().contains("secret-marker"));
    assert_eq!(history["releases"].as_array().unwrap().len(), 2);
    assert_eq!(history["releases"][0]["version"], "2");
    let release = history["releases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["version"] == "1")
        .unwrap();
    let compare = format!("/api/v1/stacks/{id}/releases/host-files");
    let selection = json!({"platformId":platform, "releaseId":history["releases"][0]["id"], "baseReleaseId":release["id"]});
    runtime.host_disk.store(42, Ordering::Relaxed);
    let response = request(
        app,
        Method::POST,
        &compare,
        Some(admin.clone()),
        Some(selection.clone()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let files = response_json(response).await;
    assert_eq!(files[0]["path"], "compose.yaml");
    assert_eq!(files[0]["changed"], true);
    assert!(files[0]["original"].as_str().unwrap().contains("nginx:v0"));
    assert!(files[0]["content"].as_str().unwrap().contains("nginx:v1"));
    let first = post(
        &compare,
        json!({"platformId":platform,"releaseId":release["id"],"path":"compose.yaml"}),
    )
    .await;
    assert_eq!(first[0]["content"], files[0]["original"]);
    assert!(first[0]["original"].is_null());
    assert_eq!(first[0]["changed"], false);
    use citadel_primitives::{ResourceType, SpecificPermission};
    let reviewer = import_authorization::actor(pool, admin, false, Some(platform), false).await;
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,2,$3,$4,$5)")
        .bind(Uuid::now_v7()).bind(reviewer.actor_id.value()).bind(Uuid::parse_str(id).unwrap())
        .bind(ResourceType::Stack as i32)
        .bind(SpecificPermission::Releases as i32 | SpecificPermission::ResourceBindings as i32)
        .execute(pool).await.unwrap();
    let allowed = request(
        app,
        Method::GET,
        &format!("/api/v1/stacks/{id}/releases"),
        Some(reviewer.clone()),
        None,
    )
    .await;
    assert_eq!(allowed.status(), StatusCode::OK);
    let denied = request(
        app,
        Method::POST,
        &compare,
        Some(reviewer),
        Some(selection.clone()),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let reveals: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM stackfileaudit WHERE stackid=$1 AND action='Reveal' AND paths=ARRAY['compose.yaml']")
        .bind(Uuid::parse_str(id).unwrap()).fetch_one(pool).await.unwrap();
    assert_eq!(reveals, 2);
    for (field, value) in [
        ("releaseId", json!(Uuid::now_v7())),
        ("baseReleaseId", json!(Uuid::now_v7())),
        ("platformId", json!(Uuid::now_v7())),
        ("path", json!("../other")),
    ] {
        let mut invalid = selection.clone();
        invalid[field] = value;
        let response = request(
            app,
            Method::POST,
            &compare,
            Some(admin.clone()),
            Some(invalid),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{field}");
    }
    runtime.host_disk.store(1, Ordering::Relaxed);
    let rolled = post(
        "/api/v1/stacks/rollback",
        json!({"stackId":id,"releaseId":release["id"]}),
    )
    .await;
    assert_eq!(
        rolled.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy",
        "{rolled}"
    );
    assert!(
        runtime
            .apply_calls
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .compose
            .contains("nginx:v0")
    );
    let after = post(&path, read).await;
    assert_eq!(after["changedFiles"], json!(["compose.yaml"]));
    let stack = Uuid::parse_str(id).unwrap();
    let policy = citadel_stacks::StackDriftPolicy {
        mode: citadel_stacks::StackDriftMode::AutoFix,
        auto_start_stopped_containers: true,
        ..Default::default()
    };
    stacks
        .update_drift_policy(admin.actor_id, true, stack, policy)
        .await
        .unwrap();
    let repairs = runtime.reconcile_calls.load(Ordering::Relaxed);
    runtime.runtime_state.store(1, Ordering::Relaxed);
    // Disk B is pending after rollback, but drift is still evaluated against A.
    assert!(
        stacks
            .drift(admin.actor_id, true, stack)
            .await
            .unwrap()
            .has_drift
    );
    stacks.monitor_container_event(stack).await.unwrap();
    assert_eq!(runtime.reconcile_calls.load(Ordering::Relaxed), repairs);
    runtime.host_disk.store(0, Ordering::Relaxed);
    stacks.monitor_host_sources(None, 12).await.unwrap();
    stacks.monitor_container_event(stack).await.unwrap();
    assert_eq!(runtime.reconcile_calls.load(Ordering::Relaxed), repairs + 1);
    runtime.runtime_state.store(0, Ordering::Relaxed);
    Box::pin(automatic_images(pool, stack)).await;
    let detail = response_json(
        request(
            app,
            Method::GET,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    let detach = async |actor: &ActorPrincipal, confirmation: &str| {
        request(
            app,
            Method::POST,
            &format!("/api/v1/stacks/{id}/detach"),
            Some(actor.clone()),
            Some(json!({"confirmation":confirmation,"rowVersion":detail["rowVersion"]})),
        )
        .await
        .status()
    };
    assert_eq!(
        detach(&platform_reader, "host-fixture").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(detach(admin, "wrong").await, StatusCode::CONFLICT);
    assert_eq!(detach(admin, "host-fixture").await, StatusCode::NO_CONTENT);
    assert_eq!(runtime.delete_calls.load(Ordering::Relaxed), deletes);
    let relinked = post("/api/v1/stacks", create).await;
    let relinked_id = Uuid::parse_str(relinked["id"].as_str().unwrap()).unwrap();
    let docker_hub = "00000000-0000-0000-0000-000000000100";
    let updated = request(
        app,
        Method::PATCH,
        &format!("/api/v1/stacks/{relinked_id}"),
        Some(admin.clone()),
        Some(json!({"spec":{"registryId":docker_hub, "updateBehavior":"Notify"}})),
    )
    .await;
    assert_eq!(updated.status(), StatusCode::OK);
    let activity: Value = sqlx::query_scalar(
        "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated'",
    )
    .bind(relinked_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let old = &activity["OldStack"]["StackRelease"]["Spec"];
    let new = &activity["NewStack"]["StackRelease"]["Spec"];
    assert_eq!(
        old,
        &json!({
            "$type":"Host", "RegistryId":null, "UpdateBehavior":"Disabled",
            "DestroyBeforeDeploy":false, "BuildImageBindings":[]
        })
    );
    let mut expected = old.clone();
    expected["RegistryId"] = json!(docker_hub);
    expected["UpdateBehavior"] = json!("Notify");
    assert_eq!(new, &expected);
    let deleted = request(
        app,
        Method::DELETE,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(json!([relinked["id"]])),
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    assert_eq!(runtime.delete_calls.load(Ordering::Relaxed), deletes + 1);
}

async fn automatic_images(pool: &sqlx::PgPool, id: Uuid) {
    #[derive(Default)]
    struct FileChanges(Mutex<Vec<Uuid>>);
    impl StackChangeNotifier for FileChanges {
        fn changed(&self, id: Uuid, event: &'static str) {
            if event == "hostFiles" {
                self.0.lock().unwrap().push(id);
            }
        }
    }
    let changes = Arc::new(FileChanges::default());
    let runtime = Arc::new(CompletingStackRuntime::default());
    let alerts = Arc::new(alert_sink::RecordedAlerts::default());
    let service = StackService::new(
        Arc::new(citadel_server::tasks::stacks::TrackedStackTasks::new(
            citadel_runtime::DynamicTasks::new(CancellationToken::new()),
        )),
        Arc::new(
            PostgresStackRepository::new(pool.clone()).with_protector(Arc::new(
                citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
                    .unwrap(),
            )),
        ),
        runtime.clone(),
        Arc::new(FixtureBindings),
        changes.clone(),
        CancellationToken::new(),
    )
    .with_source_materializer(Arc::new(import_authorization::Source::default()))
    .with_update_scanner(Arc::new(updates::Scanner::new(pool.clone())))
    .with_entitlements(Arc::new(updates::Entitlements::enabled()))
    .with_alerts(alerts.clone());
    sqlx::query("UPDATE stackreleases SET spec=spec::jsonb || jsonb_build_object('RegistryId',$2::text,'UpdateBehavior','StackAutoDeploy')
        WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)")
        .bind(id).bind("00000000-0000-0000-0000-000000000100").execute(pool).await.unwrap();
    // Two different edits to the same file should both reach the open editor.
    runtime.host_disk.store(2, Ordering::Relaxed);
    let mut pending = std::collections::BTreeMap::new();
    service
        .check_host_sources(&[id], &mut pending)
        .await
        .unwrap();
    for (version, event) in [(1, "StackImageUpdateAvailable"), (0, "StackAutoUpdated")] {
        changes.0.lock().unwrap().clear();
        runtime.host_disk.store(version, Ordering::Relaxed);
        for _ in 0..2 {
            service
                .check_host_sources(&[id], &mut pending)
                .await
                .unwrap();
        }
        assert_eq!(*changes.0.lock().unwrap(), [id]);
        alerts.0.lock().unwrap().clear();
        service
            .run_update_check_pass(true, &CancellationToken::new())
            .await
            .unwrap();
        let observations = alerts.0.lock().unwrap();
        assert!(
            observations
                .iter()
                .any(|a| a.resource_id == id && a.alert_type == event),
            "expected {event}, got {:?}",
            observations
                .iter()
                .filter(|a| a.resource_id == id)
                .map(|a| &a.alert_type)
                .collect::<Vec<_>>()
        );
        let calls = runtime.apply_calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.compose.contains("nginx:v0"))
                .count(),
            usize::from(version == 0)
        );
    }
}
