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
    let save_originals = match &request {
        HostRequest::Save { edits, .. } => edits
            .iter()
            .map(|edit| HostFile {
                path: edit.path.clone(),
                role: edit.editor_role().unwrap_or("compose").into(),
                revision: edit.revision.clone(),
                content: edit
                    .kind
                    .is_none()
                    .then(|| "# previous-secret-marker".into()),
                required: true,
                writable: true,
            })
            .collect(),
        _ => vec![],
    };
    let mut saved: Vec<_> = match &request {
        HostRequest::Save { edits, .. } => edits.iter().map(|edit| edit.path.clone()).collect(),
        _ => vec![],
    };
    let uncertain = if sequence == 43 {
        saved.pop().into_iter().collect()
    } else {
        vec![]
    };
    let extras = match &request {
        HostRequest::Read {
            approved: Some(approved),
            ..
        } => approved
            .iter()
            .filter(|(_, r)| matches!(r.as_str(), "extra_env" | "extra_config"))
            .map(|(path, role)| HostFile {
                path: path.clone(),
                role: role.clone(),
                required: false,
                writable: true,
                revision: "saved".into(),
                content: Some("private extra".into()),
            })
            .collect::<Vec<_>>(),
        _ => vec![],
    };
    let (mut host, project, known) = match request {
        HostRequest::ValidateSops {
            host,
            project,
            revision,
            inputs,
            ..
        } if project == "sops-host" => {
            assert_eq!(revision, "protected");
            assert_eq!(inputs.len(), 1);
            assert_eq!(inputs[0].0, ".env");
            assert!(inputs[0].1.starts_with("DB_PASSWORD=synthetic-A"));
            // Compose excludes the worker after merging the profile override.
            return Ok(HostSnapshot {
                target: host.target,
                revision,
                services: vec!["web".into()],
                ..Default::default()
            });
        }
        HostRequest::Hint { project, .. } if project.is_empty() => {
            return Ok(HostSnapshot {
                discovery_configured: Some(true),
                ..Default::default()
            });
        }
        HostRequest::Inspect {
            directory,
            restricted: true,
        } if directory == "/srv/apps/new" => {
            return Ok(HostSnapshot {
                new_project: true,
                target: "fixture:missing:1:2".into(),
                ..Default::default()
            });
        }
        HostRequest::Create {
            host,
            project,
            edits,
            target,
        } => {
            assert_eq!(target, "fixture:missing:1:2");
            assert_eq!(edits.len(), 1);
            assert_eq!(edits[0].path, "compose.yaml");
            assert!(edits[0].content.contains("secret-marker"));
            (host, project, None)
        }
        HostRequest::Save {
            host,
            project,
            restricted: true,
            approved,
            ..
        } => {
            assert_eq!(
                approved,
                vec![("compose.yaml".to_owned(), "compose".to_owned())]
            );
            (host, project, None)
        }
        HostRequest::Read {
            host,
            project,
            restricted,
            approved,
            ..
        } => {
            if host.directory.starts_with("/srv/apps/") && approved.is_none() {
                assert!(restricted);
            }
            let project = match host.directory.as_str() {
                "/srv/apps/new" if project.is_empty() => "host-new".into(),
                "/srv/apps/sibling" if project.is_empty() => "host-import".into(),
                "/srv/apps/link" if project.is_empty() => "batch-link".into(),
                "/srv/apps/stale" if project.is_empty() => "batch-stale".into(),
                _ => project,
            };
            (host, project, None)
        }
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
    if project == "sops-host" {
        if sequence == u8::MAX {
            return Err(StackError::Runtime("fixture platform offline".into()));
        }
        let root = std::path::PathBuf::from(std::env::var_os("CITADEL_TEST_SOPS_FIXTURE").unwrap());
        let file = |path: &str, role: &str, text: String| HostFile {
            path: path.into(),
            role: role.into(),
            revision: path.into(),
            content: Some(text),
            required: true,
            writable: false,
        };
        return Ok(HostSnapshot {
            selection: host, project, target, revision: "protected".into(),
            encrypted_paths: vec![".env".into()],
            services: vec!["web".into(),"worker".into()],
            files: vec![
                file("compose.yaml", "compose", "services:\n  web: { image: nginx, environment: ['PASSWORD=${DB_PASSWORD}'] }\n  worker: { image: busybox }".into()),
                file("override.yaml", "compose", "services:\n  worker: { profiles: [maintenance] }".into()),
                file(".env", "project", std::fs::read_to_string(root.join("A.env")).unwrap()),
            ],
            ..Default::default()
        });
    }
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
        can_add_files: true,
        saved,
        uncertain,
        save_originals,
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
        }]
        .into_iter()
        .chain(extras)
        .collect(),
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
    // A queued batch may still hold an old administrator flag after demotion.
    let review_as = async |actor| {
        stacks
            .review_host_import(
                actor,
                true,
                platform,
                citadel_stacks::host::HostSelection {
                    directory: "/srv/apps/stale".into(),
                    compose_paths: vec!["compose.yaml".into()],
                    ..Default::default()
                },
            )
            .await
    };
    assert!(matches!(
        review_as(platform_reader.actor_id).await,
        Err(StackError::Forbidden)
    ));
    assert!(review_as(admin.actor_id).await.is_ok());
    for action in ["Hint", "Discover", "Inspect", "Read", "Preview", "Save"] {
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
    // Connecting a credential on an existing link must check the same snapshot
    // as Test access, even if the directory and all file paths are unchanged.
    runtime.host_disk.store(1, Ordering::Relaxed);
    let stale = request(
        app,
        Method::PATCH,
        &format!("/api/v1/stacks/{id}"),
        Some(admin.clone()),
        Some(json!({
            "rowVersion": created["rowVersion"],
            "spec": {
                "$type": "Host", "revision": review["revision"],
                "sops": {"credentialId": Uuid::now_v7(), "files": [{"path": ".env"}]}
            }
        })),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    runtime.host_disk.store(0, Ordering::Relaxed);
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
    let linked = stacks
        .get(admin.actor_id, true, id.parse().unwrap())
        .await
        .unwrap();
    assert_eq!(linked.status, StackReleaseStatus::Healthy);
    assert!(!linked.has_applied && !linked.has_pending_desired_changes);
    assert_eq!(linked.import_reference.as_ref().unwrap().services, ["web"]);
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
    // The disk now differs from the restored version. Each activity must
    // resolve its own protected inputs, including the direction of rollback.
    let events: Vec<(Uuid,String,Value)> = sqlx::query_as(
        "SELECT id,eventtype,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype IN ('StackCreated','StackApplied','StackRollback') ORDER BY createdat,id",
    ).bind(stack).fetch_all(pool).await.unwrap();
    assert_eq!(events.len(), 4);
    let activity_path = format!("/api/v1/stacks/{id}/activities/files");
    for ((event, kind, info), (original, current)) in
        events
            .into_iter()
            .zip([(None, 0), (None, 0), (Some(0), 1), (Some(1), 0)])
    {
        let release = &info[if kind == "StackRollback" {
            "NewStack"
        } else {
            "Stack"
        }]["StackRelease"];
        assert_eq!(
            release["FileSnapshot"],
            if original.is_some() {
                "Compare"
            } else {
                "Snapshot"
            }
        );
        assert_eq!(release["PreviousSpec"].is_object(), original.is_some());
        assert!(!info.to_string().contains("secret-marker"));
        let input = json!({"platformId":platform, "stackSource":"Host", "activityId":event});
        let files = post(&activity_path, input).await;
        assert_eq!(files[0]["path"], "compose.yaml");
        assert_eq!(files[0]["changed"], original.is_some());
        assert!(
            files[0]["content"]
                .as_str()
                .unwrap()
                .contains(&format!("nginx:v{current}"))
        );
        if let Some(old) = original {
            assert!(
                files[0]["original"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("nginx:v{old}"))
            );
        } else {
            assert!(files[0]["original"].is_null());
        }
    }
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
    Box::pin(automatic_images(pool, stack, None)).await;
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
    Box::pin(delegated_creation(app, pool, admin, platform, runtime)).await;
}

async fn delegated_creation(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    runtime: &CompletingStackRuntime,
) {
    use citadel_primitives::{ResourceType, SpecificPermission as Flag};
    let path = format!("/api/v1/platforms/{platform}/host-stack-files");
    let actor = import_authorization::actor(pool, admin, true, Some(platform), false).await;
    let grant = async |actor: &ActorPrincipal| {
        sqlx::query(
            "UPDATE resourceaccesses SET specificpermissions=$1 WHERE actorid=$2 AND resourceid=$3",
        )
        .bind(Flag::ManageHostStackFiles as i32)
        .bind(actor.actor_id.value())
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
    };
    let private = Flag::ResourceBindings as i32 | Flag::RevealPrivateEnvFiles as i32;
    let inspect = json!({"action":"Inspect","path":"/srv/apps/new"});
    let call = async |principal: &ActorPrincipal, url: &str, input: Value, status: StatusCode| {
        let response = request(app, Method::POST, url, Some(principal.clone()), Some(input)).await;
        let actual = response.status();
        let body = response_json(response).await;
        assert_eq!(actual, status, "{url} {body}");
        body
    };
    let create = json!({"name":"host-new","platformId":platform, "stackSource":"Host",
        "spec":{"$type":"Host","host":{"directory":"/srv/apps/new","composePaths":["compose.yaml"]},"projectName":"host-new","revision":""},
        "newHostFiles":[{"path":"compose.yaml","content":"services: {web: {image: nginx}} # secret-marker"}]});
    let applies = runtime.apply_calls.lock().unwrap().len();
    grant(&actor).await;
    // A Platform grant cannot read new private selections without the Stack grants.
    call(
        &actor,
        "/api/v1/stacks",
        create.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    // Apply the grant through the role repository so the cached denial is invalidated.
    use citadel_identity::{RolePermissionDetails, RoleRepository};
    let role: Uuid = sqlx::query_scalar("SELECT roleid FROM actorroles WHERE actorid=$1")
        .bind(actor.actor_id.value())
        .fetch_one(pool)
        .await
        .unwrap();
    citadel_adapters::persistence::postgres::identity::roles::repository::PostgresRoleRepository::new(pool.clone())
        .patch_permissions(role, Some(&[RolePermissionDetails {
            resource_type: ResourceType::Stack, permission_level: citadel_primitives::PermissionLevel::Write,
            specific_permissions: vec![Flag::ResourceBindings, Flag::RevealPrivateEnvFiles],
        }]), admin.actor_id, chrono::Utc::now(), true).await.unwrap();
    let review = call(&actor, &path, inspect.clone(), StatusCode::OK).await;
    assert_eq!(review["newProject"], true);
    runtime.runtime_state.store(1, Ordering::Relaxed);
    call(
        &actor,
        "/api/v1/stacks",
        create.clone(),
        StatusCode::BAD_REQUEST,
    )
    .await;
    runtime.runtime_state.store(0, Ordering::Relaxed);
    let created = call(&actor, "/api/v1/stacks", create, StatusCode::OK).await;
    assert!(!created.to_string().contains("secret-marker"));
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let status: String = sqlx::query_scalar("SELECT r.status FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1")
        .bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(status, "Created");
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), applies);
    assert_eq!(created["capabilities"]["canApply"], false);
    let linked_editor = async || {
        let editor = import_authorization::actor(pool, admin, false, Some(platform), false).await;
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES(gen_random_uuid(),$1,2,$2,$3,$4)")
        .bind(editor.actor_id.value()).bind(id).bind(ResourceType::Stack as i32).bind(private).execute(pool).await.unwrap();
        editor
    };
    let editor = linked_editor().await;
    let save = json!({"action":"Save","stackId":id,"rowVersion":created["rowVersion"],"edits":[{"path":"compose.yaml","revision":"file-0","content":"services: {web: {image: nginx}}"}]});
    call(&editor, &path, save.clone(), StatusCode::FORBIDDEN).await;
    let mut add = json!({"action":"Save","stackId":id,"rowVersion":created["rowVersion"],"edits":[
        {"path":"dev.env","kind":"Environment","revision":"","content":"MODE=private"},
        {"path":"app.json","kind":"Config","revision":"","content":"{}"}
    ]});
    call(&editor, &path, add.clone(), StatusCode::FORBIDDEN).await;
    let editor = linked_editor().await;
    grant(&editor).await;
    call(&editor, &path, inspect, StatusCode::FORBIDDEN).await;
    // A successful host save must be visible even when the pending list
    // stays the same. Neither denied writes nor editor reads create events.
    let result = call(&editor, &path, save.clone(), StatusCode::OK).await;
    assert!(!result.to_string().contains("previous-secret-marker"));
    let mut second = save.clone();
    second["edits"][0]["content"] = json!("# second save");
    call(&editor, &path, second.clone(), StatusCode::OK).await;
    call(
        &editor,
        &path,
        json!({"stackId":id,"action":"Read","path":"compose.yaml"}),
        StatusCode::OK,
    )
    .await;
    let events: Vec<(Uuid,Uuid,String,Value)> = sqlx::query_as(
        "SELECT id,createdbyactorid,status,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated' ORDER BY createdat,id",
    ).bind(id).fetch_all(pool).await.unwrap();
    assert_eq!(events.len(), 2);
    let url = format!("/api/v1/stacks/{id}/activities/files");
    // A Stack writer with no permission to reveal private files sees only counts.
    let reader = import_authorization::actor(pool, admin, true, Some(platform), false).await;
    let initial: Uuid = sqlx::query_scalar(
        "SELECT id FROM activityevents WHERE resourceid=$1 AND eventtype='StackCreated'",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let input = json!({"platformId":platform, "stackSource":"Host","activityId":initial});
    call(&reader, &url, input.clone(), StatusCode::FORBIDDEN).await;
    call(
        &editor,
        &url,
        json!({"platformId":platform, "stackSource":"WebEditor","activityId":initial}),
        StatusCode::NOT_FOUND,
    )
    .await;
    let snapshot = call(&editor, &url, input, StatusCode::OK).await;
    assert!(
        snapshot[0]["content"]
            .as_str()
            .unwrap()
            .contains("secret-marker")
    );
    for ((event, author, status, info), expected) in events.into_iter().zip([save, second]) {
        let input = json!({"platformId":platform, "stackSource":"Host","activityId":event});
        call(&reader, &url, input.clone(), StatusCode::FORBIDDEN).await;
        let diff = call(&editor, &url, input, StatusCode::OK).await;
        assert_eq!(diff[0]["path"], "compose.yaml");
        assert_eq!(diff[0]["original"], "# previous-secret-marker");
        assert_eq!(diff[0]["content"], expected["edits"][0]["content"]);
        call(
            &editor,
            &url,
            json!({"platformId":platform,"stackSource":"Host","activityId":event,"path":"other.env"}),
            StatusCode::NOT_FOUND,
        )
        .await;
        let encrypted: String = sqlx::query_scalar(
            "SELECT encryptedcontent FROM stackfilerevisions WHERE stackid=$1 AND id=$2",
        )
        .bind(id)
        .bind(event)
        .fetch_one(pool)
        .await
        .unwrap();
        assert!(!encrypted.contains("previous-secret-marker"));
        assert_eq!(author, editor.actor_id.value());
        assert_eq!(status, "Success");
        assert_eq!(
            info["NewStack"]["StackRelease"]["HostFileSave"],
            json!({"HasDiff":true,"Saved":1,"Uncertain":0,"Unsaved":0})
        );
        for private in ["compose.yaml", "/srv/apps", "secret-marker", "nginx"] {
            assert!(!info.to_string().contains(private));
        }
    }
    // One click, one event with both the settings and the encrypted file diff.
    let mut combined = json!({
        "action":"Save", "stackId":id, "rowVersion":created["rowVersion"],
        "edits":[{"path":"compose.yaml","revision":"file-0","content":"# combined"}],
        "settings":{"description":"combined settings","spec":{
            "registryId":"00000000-0000-0000-0000-000000000100","updateBehavior":"Notify"
        }}
    });
    let mut moved = combined.clone();
    moved["settings"]["spec"]["projectName"] = json!("different-project");
    call(&editor, &path, moved, StatusCode::CONFLICT).await;
    let outcome = call(&editor, &path, combined.clone(), StatusCode::OK).await;
    assert!(outcome["settingsError"].is_null(), "{outcome}");
    call(&editor, &path, combined.clone(), StatusCode::CONFLICT).await;
    let updates = async || {
        sqlx::query_as::<_, (Uuid,String,Value)>(
        "SELECT id,status,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated' ORDER BY createdat,id",
    ).bind(id).fetch_all(pool).await.unwrap()
    };
    let events = updates().await;
    assert_eq!(events.len(), 3);
    let (event, status, info) = &events[2];
    assert_eq!(status, "Success");
    let release = &info["NewStack"]["StackRelease"];
    assert_eq!(release["Spec"]["UpdateBehavior"], "Notify");
    assert_eq!(release["HostFileSave"]["HasDiff"], true);
    assert!(!info.to_string().contains("# combined"));
    let diff = call(
        &editor,
        &url,
        json!({"platformId":platform, "stackSource":"Host","activityId":event}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(diff[0]["original"], "# previous-secret-marker");
    assert_eq!(diff[0]["content"], "# combined");

    // A reference can disappear before the settings transaction commits.
    let version = created["rowVersion"].as_i64().unwrap() + 1;
    combined["rowVersion"] = json!(version);
    combined["settings"] = json!({"description":"not saved","spec":{"registryId":Uuid::now_v7()}});
    let outcome = call(&editor, &path, combined.clone(), StatusCode::OK).await;
    assert!(outcome["settingsError"].is_string());
    assert_eq!(outcome["saved"], json!(["compose.yaml"]));
    let events = updates().await;
    assert_eq!(events.len(), 4);
    let (_, status, info) = &events[3];
    assert_eq!(status, "Warning");
    assert_eq!(
        info["NewStack"]["StackRelease"]["HostFileSave"]["SettingsFailed"],
        true
    );
    // A valid settings change must wait for confirmation of every file.
    combined["settings"] = json!({"description":"not confirmed"});
    runtime.host_disk.store(43, Ordering::Relaxed);
    let outcome = call(&editor, &path, combined, StatusCode::OK).await;
    runtime.host_disk.store(0, Ordering::Relaxed);
    assert_eq!(outcome["uncertain"], json!(["compose.yaml"]));
    assert!(outcome["settingsError"].is_string());
    let events = updates().await;
    assert_eq!(events.len(), 5);
    assert_eq!(events[4].1, "Warning");
    assert_eq!(
        events[4].2["NewStack"]["StackRelease"]["HostFileSave"]["HasDiff"],
        false
    );
    let persisted: (i64, String) =
        sqlx::query_as("SELECT rowversion,description FROM stacks WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(persisted, (version, "combined settings".into()));
    add["rowVersion"] = json!(version);
    let mut invalid = add.clone();
    invalid["edits"][0]["path"] = json!("../outside.env");
    call(&editor, &path, invalid, StatusCode::BAD_REQUEST).await;
    let outcome = call(&editor, &path, add, StatusCode::OK).await;
    assert_eq!(outcome["saved"], json!(["dev.env", "app.json"]));
    let events = updates().await;
    assert_eq!(events.len(), 6);
    let (event, status, info) = &events[5];
    assert_eq!(status, "Success");
    assert!(!info.to_string().contains("MODE=private"));
    assert!(!info.to_string().contains("dev.env"));
    let diff = call(
        &editor,
        &url,
        json!({"platformId":platform, "stackSource":"Host","activityId":event,"path":"app.json"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(diff[0]["role"], "environment");
    assert!(diff[0]["content"].is_null());
    assert_eq!(diff[1]["role"], "config");
    assert_eq!(diff[1]["content"], "{}");
    assert!(diff[1]["original"].is_null());
    let reload = call(
        &editor,
        &path,
        json!({"action":"Read","stackId":id,"path":"dev.env"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(reload["canAddFiles"], true);
    assert_eq!(reload["files"][1]["path"], "app.json");
    assert!(reload["files"][1]["content"].is_null());
    assert_eq!(reload["files"][2]["path"], "dev.env");
    assert_eq!(reload["files"][2]["content"], "private extra");
    assert_eq!(reload["changedFiles"], json!([]));
    call(
        &editor,
        &path,
        json!({"action":"Members","stackId":id}),
        StatusCode::FORBIDDEN,
    )
    .await;
    let detach = async |id: Uuid, project: &str| {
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
        let response = request(
            app,
            Method::POST,
            &format!("/api/v1/stacks/{id}/detach"),
            Some(admin.clone()),
            Some(json!({"confirmation":project,"rowVersion":detail["rowVersion"]})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    };
    detach(id, "host-new").await;

    // Reuse the project through the ordinary unmanaged-container import flow.
    let mut claim = runtime
        .host_members(platform, id, "host-new", &CancellationToken::new())
        .await
        .unwrap();
    claim.container_ids = vec!["delegated-web".into()];
    let previous = runtime.import_claim.lock().unwrap().replace(claim);
    sqlx::query("INSERT INTO containers(id,created,dockercontainerid,dockerimageid,name,platformid,ports,stack,state,updated,controlstate)
        VALUES($1,1,'delegated-web','image','web',$2,'[]','host-new','Running',1,'Idle')")
        .bind(Uuid::now_v7()).bind(platform).execute(pool).await.unwrap();
    let host = json!({"directory":"/srv/apps/new","composePaths":["compose.yaml"]});
    let preview = call(
        &actor,
        &path,
        json!({"action":"Preview","host":host,"project":"host-new"}),
        StatusCode::OK,
    )
    .await;
    let url = format!("/api/v1/platforms/{platform}/unmanaged-compose-projects/host-new");
    let mut input = json!({"name":"host-import","stackSource":"Host","importKind":"ComposeProject",
        "spec":{"$type":"Host","projectName":"host-new","host":host,"revision":preview["revision"]}});
    let draft = call(
        &actor,
        &format!("{url}/import-draft"),
        input.clone(),
        StatusCode::OK,
    )
    .await;
    input["previewFingerprint"] = draft["previewFingerprint"].clone();
    call(
        &editor,
        &format!("{url}/import"),
        input.clone(),
        StatusCode::FORBIDDEN,
    )
    .await;
    let imported = call(&actor, &format!("{url}/import"), input, StatusCode::OK).await;
    assert!(!imported.to_string().contains("secret-marker"));
    let owner: Uuid = sqlx::query_scalar(
        "SELECT stackid FROM containers WHERE platformid=$1 AND dockercontainerid='delegated-web'",
    )
    .bind(platform)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(imported["id"], json!(owner));
    assert_eq!(imported["imported"], true);
    assert_eq!(imported["hasApplied"], false);
    assert_eq!(imported["hasPendingDesiredChanges"], false);
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), applies);
    // The existing Stack named host-import owns project host-new. Its name
    // conflicts with the sibling project, which is still unmanaged.
    let sibling = call(
        &actor,
        &format!("/api/v1/platforms/{platform}/host-stack-imports/review"),
        json!({"directory":"/srv/apps/sibling","composePaths":["compose.yaml"]}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(sibling["project"], "host-import");
    assert_eq!(sibling["status"], "Conflict");
    assert!(sibling["revision"].is_null());
    detach(owner, "host-new").await;
    let (linked, imported) =
        Box::pin(batch_import(app, pool, &actor, &editor, platform, runtime)).await;
    assert_eq!(runtime.apply_calls.lock().unwrap().len(), applies);
    // A files-only link remains a draft. The running project can be
    // monitored immediately, even when automatic deployment is configured.
    Box::pin(automatic_images(pool, imported, Some((linked, admin)))).await;
    detach(linked, "batch-link").await;
    detach(imported, "host-new").await;
    sqlx::query("DELETE FROM containers WHERE platformid=$1 AND dockercontainerid='delegated-web' AND stackid IS NULL")
        .bind(platform).execute(pool).await.unwrap();
    *runtime.import_claim.lock().unwrap() = previous;
}

async fn batch_import(
    app: &Router,
    pool: &sqlx::PgPool,
    actor: &ActorPrincipal,
    editor: &ActorPrincipal,
    platform: Uuid,
    runtime: &CompletingStackRuntime,
) -> (Uuid, Uuid) {
    let review = format!("/api/v1/platforms/{platform}/host-stack-imports/review");
    let import = "/api/v1/stacks/import-host";
    let selection = |folder: &str| json!({"directory":format!("/srv/apps/{folder}"),"composePaths":["compose.yaml"]});
    let post = async |caller: &ActorPrincipal, url: &str, body: Value, expected: StatusCode| {
        let response = request(app, Method::POST, url, Some(caller.clone()), Some(body)).await;
        let status = response.status();
        let value = response_json(response).await;
        assert_eq!(status, expected, "{url} {value}");
        assert!(!value.to_string().contains("secret-marker"));
        value
    };
    let preview = async |folder: &str, expected: &str| {
        let mut input = selection(folder);
        let row = post(actor, &review, input.clone(), StatusCode::OK).await;
        assert_eq!(row["status"], expected, "{row}");
        assert_eq!(row["services"], 1);
        assert!(row["revision"].is_string());
        input["project"] = row["project"].clone();
        input["revision"] = row["revision"].clone();
        if expected == "Ready" {
            assert!(row["previewFingerprint"].is_string());
            input["previewFingerprint"] = row["previewFingerprint"].clone();
        }
        input
    };
    // A linked Stack override cannot authorize a new import on the Platform.
    post(editor, &review, selection("new"), StatusCode::FORBIDDEN).await;
    let stale = preview("stale", "Files only").await;
    runtime.host_disk.store(1, Ordering::Relaxed);
    let link = preview("link", "Files only").await;
    post(
        actor,
        import,
        json!({"platformId":platform, "projects":[link, link]}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let batch = json!({"platformId":platform, "projects":[stale, link]});
    post(editor, import, batch.clone(), StatusCode::FORBIDDEN).await;
    let items = post(actor, import, batch, StatusCode::OK).await;
    assert_eq!(items[0]["status"], "Importing");
    assert_eq!(items[1]["index"], 0);
    assert_eq!(items[1]["status"], "Failed", "{items}");
    assert!(items[1]["detail"].is_string());
    assert_eq!(items[1]["retryable"], false);
    assert_eq!(items[2]["status"], "Importing");
    assert_eq!(items[3]["index"], 1);
    assert_eq!(items[3]["status"], "Imported", "{items}");
    let linked = Uuid::parse_str(items[3]["stackId"].as_str().unwrap()).unwrap();
    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM stacks WHERE name IN ('batch-link','batch-stale')")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(names, ["batch-link"]);
    let linked_row = post(actor, &review, selection("link"), StatusCode::OK).await;
    assert_eq!(linked_row["status"], "Already managed", "{linked_row}");

    // Reuse the detached container. Dropping the stream must not cancel an
    // accepted import, and replaying the request cannot claim it a second time.
    runtime.runtime_state.store(2, Ordering::Relaxed);
    let ready = preview("new", "Ready").await;
    // Neither a stale runtime fingerprint nor omitting it may allow the
    // existing containers to be linked without successful ownership checks.
    let mut invalid = ready.clone();
    for fingerprint in [json!("0".repeat(64)), Value::Null] {
        invalid["previewFingerprint"] = fingerprint;
        let failed = post(
            actor,
            import,
            json!({"platformId":platform,"projects":[invalid]}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(failed[1]["status"], "Failed", "{failed}");
    }
    // If the containers disappear after review, neither the original request
    // nor a request missing its fingerprint may fall back to a files-only link.
    runtime.runtime_state.store(0, Ordering::Relaxed);
    for project in [&ready, &invalid] {
        let failed = post(
            actor,
            import,
            json!({"platformId":platform,"projects":[project]}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(failed[1]["status"], "Failed", "{failed}");
        assert_eq!(failed[1]["retryable"], false);
    }
    runtime.runtime_state.store(2, Ordering::Relaxed);
    let body = json!({"platformId":platform,"projects":[ready]});
    let response = request(
        app,
        Method::POST,
        import,
        Some(actor.clone()),
        Some(body.clone()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    let owner = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(id) = sqlx::query_scalar::<_, Uuid>(
                "SELECT stackid FROM containers WHERE platformid=$1 AND dockercontainerid='delegated-web' AND stackid IS NOT NULL",
            )
            .bind(platform)
            .fetch_optional(pool)
            .await
            .unwrap() {
                break id;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }).await.expect("import should finish even after disconnect");
    let managed = post(actor, &review, selection("new"), StatusCode::OK).await;
    assert_eq!(managed["status"], "Already managed");
    let replay = post(actor, import, body, StatusCode::OK).await;
    assert_eq!(replay[1]["status"], "Failed", "{replay}");
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM activityevents WHERE resourceid=$1 AND eventtype='StackImported' AND createdbyactorid=$2",
    )
    .bind(owner)
    .bind(actor.actor_id.value())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    runtime.runtime_state.store(0, Ordering::Relaxed);
    runtime.host_disk.store(0, Ordering::Relaxed);
    (linked, owner)
}

async fn automatic_images(
    pool: &sqlx::PgPool,
    id: Uuid,
    imported: Option<(Uuid, &ActorPrincipal)>,
) {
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
    if let Some((draft, admin)) = imported {
        let cancel = CancellationToken::new();
        assert!(matches!(
            service
                .check_updates(admin.actor_id, true, draft, &cancel)
                .await,
            Err(StackError::Conflict(_))
        ));
        let checked = service
            .check_updates(admin.actor_id, true, id, &cancel)
            .await
            .unwrap();
        assert!(checked.import_reference.is_some());
        assert!(!checked.has_applied);
        assert!(!checked.has_pending_desired_changes);
        service.run_update_check_pass(true, &cancel).await.unwrap();
        assert!(
            alerts
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|a| a.resource_id == id && a.alert_type == "StackImageUpdateAvailable")
        );
        assert!(runtime.apply_calls.lock().unwrap().is_empty());
        assert!(matches!(
            service.reconcile_drift(admin.actor_id, true, id).await,
            Err(StackError::Conflict(_))
        ));
        let drift = service.monitor_drift(None, 100).await.unwrap();
        assert!(
            !drift.failures.iter().any(|failure| failure.stack_id == id),
            "{drift:?}"
        );
        assert_eq!(runtime.reconcile_calls.load(Ordering::Relaxed), 0);
        return;
    }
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
