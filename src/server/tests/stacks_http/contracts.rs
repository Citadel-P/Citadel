use super::*;
use citadel_stacks::StackRepository;

pub(super) async fn verify(app: &Router, admin: &ActorPrincipal, id: Uuid) {
    let metadata = format!("/api/v1/stacks/{id}/_metadata");
    // Deferred extraction must preserve authorization before validation errors.
    let response = request(
        app,
        Method::PATCH,
        &metadata,
        None,
        Some(json!({"description": 42})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = request(
        app,
        Method::PATCH,
        &metadata,
        Some(admin.clone()),
        Some(json!({"description": 42})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    for (patch, expected) in [
        (json!({"description": "metadata"}), json!("metadata")),
        (json!({}), json!("metadata")),
        (json!({"description": null}), Value::Null),
    ] {
        let response = request(
            app,
            Method::PATCH,
            &metadata,
            Some(admin.clone()),
            Some(patch),
        )
        .await;
        let status = response.status();
        let body = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["description"], expected);
    }
    let response = request(
        app,
        Method::GET,
        &format!("/api/v1/stacks/{id}/duplicate-draft"),
        Some(admin.clone()),
        None,
    )
    .await;
    let status = response.status();
    let body = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut draft = body["draft"].clone();
    assert_eq!(draft["duplicateSource"]["resourceType"], "Stack");
    assert_eq!(draft["duplicateSource"]["resourceId"], id.to_string());
    assert_eq!(draft["spec"]["updateBehavior"], "Disabled");
    let mut forged = draft.clone();
    forged["spec"]["updateBehavior"] = json!("StackAutoDeploy");
    assert_eq!(
        request(
            app,
            Method::POST,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(forged)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(draft["driftPolicy"]["mode"], "DetectOnly");
    assert_eq!(draft["driftPolicy"]["autoStartStoppedContainers"], false);
    assert_eq!(draft["driftPolicy"]["autoResumePausedContainers"], false);
    assert_eq!(draft["driftPolicy"]["removeExtraContainers"], false);
    let mut forged = draft.clone();
    forged["spec"]["postDeploy"] = json!({"commands": ["touch /production"]});
    assert_eq!(
        request(
            app,
            Method::POST,
            "/api/v1/stacks",
            Some(admin.clone()),
            Some(forged)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let typed: citadel_server::api::resources::stacks::requests::CreateStackInput =
        serde_json::from_value(draft.clone()).unwrap();
    assert!(citadel_stacks::CreateStack::try_from(typed).is_ok());
    draft["duplicateSource"]["resourceType"] = json!("Deployment");
    let response = request(
        app,
        Method::POST,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(draft),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

pub(super) async fn host_commands(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    id: Uuid,
) {
    let writer = super::import_authorization::actor(pool, admin, true, Some(platform), false).await;
    let path = format!("/api/v1/stacks/{id}");
    let hook = json!({"spec":{"preDeploy":{"path":".","commands":["true"]}}});
    for (actor, status) in [(&writer, StatusCode::FORBIDDEN), (admin, StatusCode::OK)] {
        let response = request(
            app,
            Method::PATCH,
            &path,
            Some(actor.clone()),
            Some(hook.clone()),
        )
        .await;
        assert_eq!(response.status(), status);
    }
    let store = PostgresStackRepository::new(pool.clone());
    assert!(matches!(
        store
            .claim_apply(ActorId::new(SYSTEM_ACTOR_ID), true, id, None, None)
            .await,
        Err(StackError::Forbidden)
    ));
    let automation = super::import_authorization::actor(pool, admin, false, None, true).await;
    sqlx::query("INSERT INTO actorroles(actorid,roleid) VALUES($1,$2)")
        .bind(automation.actor_id.value())
        .bind(ADMIN_ROLE_ID)
        .execute(pool)
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_apply(automation.actor_id, true, id, None, None)
            .await,
        Err(StackError::Forbidden)
    ));
    let response = request(
        app,
        Method::PATCH,
        &path,
        Some(writer),
        Some(json!({"spec":{"preDeploy":null}})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

pub(super) async fn private_files(app: &Router, admin: &ActorPrincipal, platform: Uuid) -> Uuid {
    let text = "SITE_NAME=private-sentinel\r\n";
    let created = request(
        app,
        Method::POST,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(json!({
            "name": format!("files-{}", Uuid::now_v7()),
            "platformId": platform,
            "stackSource": "WebEditor",
            "spec": {
                "$type": "WebEditor",
                "composeFile": "services:\n  web: { image: nginx, env_file: .env }",
                "updateBehavior": "Disabled",
                "files": [{"path": ".env", "kind": "Environment", "content": text, "project": true}]
            }
        })),
    )
    .await;
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    assert!(!created.to_string().contains("private-sentinel"));
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let path = format!("/api/v1/stacks/{id}/files");
    let list = request(app, Method::GET, &path, Some(admin.clone()), None).await;
    assert_eq!(list.status(), StatusCode::OK);
    let files = response_json(list).await;
    assert_eq!(files[0]["path"], ".env");
    assert!(files[0].get("content").is_none());
    let revision = files[0]["revision"].as_str().unwrap();
    let path = format!("{path}?revision={revision}");
    assert_eq!(
        request(app, Method::GET, &path, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    for path in [format!("{path}&download=true"), path] {
        let revealed = request(app, Method::GET, &path, Some(admin.clone()), None).await;
        assert_eq!(revealed.status(), StatusCode::OK);
        assert!(
            revealed.headers()["cache-control"]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        assert_eq!(response_json(revealed).await[0]["content"], text);
    }
    id
}

// test-sops.sh provides a throwaway identity, approved tool and real ciphertext.
pub(super) async fn sops_upload(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    protector: Arc<dyn citadel_credentials::CredentialProtector>,
    runtime: &CompletingStackRuntime,
    git: &import_authorization::Source,
) {
    use citadel_credentials::{CreateCredential, CredentialService, Material, Scope};
    use citadel_instance::{
        InstanceError,
        tools::{CoreTools, SopsChange},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    let Some(root) = std::env::var_os("CITADEL_TEST_SOPS_FIXTURE").map(std::path::PathBuf::from)
    else {
        return;
    };
    assert_eq!(
        std::path::PathBuf::from(std::env::var_os("CITADEL_DATA_ROOT").unwrap()),
        root.join("data")
    );
    let changes = Arc::new(AtomicUsize::new(0));
    let notifications = changes.clone();
    let tools = citadel_adapters::persistence::postgres::instance::PostgresInstanceRepository::new(
        pool.clone(),
    )
    .with_tool_change_notifier(Arc::new(move || {
        notifications.fetch_add(1, Ordering::SeqCst);
    }));
    let credentials = CredentialService::new(
        Arc::new(
            citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository::new(
                pool.clone(),
            ),
        ),
        protector,
    );
    let credential = credentials
        .create(
            admin.actor_id,
            true,
            CreateCredential {
                name: format!("age-{platform}"),
                description: None,
                tag_ids: vec![],
                scope: Scope {
                    project: None,
                    environment: None,
                    config: None,
                    mount_path: None,
                    method: citadel_credentials::Method::SopsAge,
                    destination: String::new(),
                },
                material: Material {
                    username: None,
                    secret: std::fs::read_to_string(root.join("sample.key")).unwrap(),
                },
            },
        )
        .await
        .unwrap();
    let spec = json!({
        "$type":"WebEditor",
        "composeFile":"services:\n  web:\n    image: nginx:alpine\n    environment:\n      PASSWORD: ${DB_PASSWORD:?required}\n",
        "updateBehavior":"Disabled",
        "files":[{"path":".env","kind":"Environment","content":std::fs::read_to_string(root.join("A.env")).unwrap(),"project":true}],
        "sops":{"credentialId":credential.id,"files":[{"path":".env"}]}
    });
    let writer = import_authorization::actor(pool, admin, true, Some(platform), false).await;
    assert!(matches!(
        tools.change(&writer, SopsChange::Remove).await,
        Err(InstanceError::Forbidden)
    ));
    assert_eq!(changes.load(Ordering::SeqCst), 0);
    assert_eq!(
        request(
            app,
            Method::POST,
            "/api/v1/stacks/sops",
            Some(writer.clone()),
            Some(json!({"platformId":platform,"spec":spec}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let post = |path: &'static str, body: Value| async move {
        let test = body["test"] == true;
        let response = request(app, Method::POST, path, Some(admin.clone()), Some(body)).await;
        let status = response.status();
        let data = response_json(response).await;
        let text = data.to_string();
        assert!(!text.contains("synthetic-A") && !text.contains("AGE-SECRET-KEY-"));
        assert_eq!(
            status,
            StatusCode::OK,
            "{path} test={test} {:?} {:?}",
            data["title"],
            data["detail"]
        );
        data
    };
    let assert_blocked = async |id: Uuid| {
        let refused = request(
            app,
            Method::POST,
            "/api/v1/stacks/apply",
            Some(admin.clone()),
            Some(json!({"id":id})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert!(
            response_json(refused)
                .await
                .to_string()
                .contains("SOPS credential")
        );
    };
    let delete = async |id: Uuid| {
        assert_eq!(
            request(
                app,
                Method::DELETE,
                "/api/v1/stacks",
                Some(admin.clone()),
                Some(json!([id]))
            )
            .await
            .status(),
            StatusCode::NO_CONTENT
        );
    };
    let review = post(
        "/api/v1/stacks/sops",
        json!({"platformId":platform,"spec":spec}),
    )
    .await;
    assert_eq!(review["files"][0]["names"], json!([]));
    let mut changed = spec.clone();
    changed["files"][0]["content"] = std::fs::read_to_string(root.join("B.env")).unwrap().into();
    assert_eq!(
        request(
            app,
            Method::POST,
            "/api/v1/stacks/sops",
            Some(admin.clone()),
            Some(json!({"platformId":platform,"spec":changed,"revision":review["revision"],"test":true})),
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let tested = post(
        "/api/v1/stacks/sops",
        json!({"platformId":platform,"spec":spec,"revision":review["revision"],"test":true}),
    )
    .await;
    assert_eq!(tested["files"][0]["names"], json!(["DB_PASSWORD"]));
    let mut pending = spec.clone();
    pending["sops"]
        .as_object_mut()
        .unwrap()
        .remove("credentialId");
    let created = post(
        "/api/v1/stacks",
        json!({"name":"sops-web","platformId":platform,"stackSource":"WebEditor","spec":pending}),
    )
    .await;
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    assert_eq!(created["needsSopsCredential"], true);
    assert!(created["spec"]["sops"]["approval"].is_null());
    let catalog = response_json(
        request(
            app,
            Method::GET,
            "/api/v1/stacks?catalog=true",
            Some(admin.clone()),
            None,
        )
        .await,
    )
    .await;
    let row = catalog["stacks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == created["id"])
        .unwrap();
    assert!(row["spec"].is_null());
    assert_eq!(row["needsSopsCredential"], true);
    assert_blocked(id).await;

    // Review saved attachments without resubmitting their contents.
    let mut saved = created["spec"].clone();
    saved["sops"]["credentialId"] = json!(credential.id);
    let mut review_input =
        json!({"platformId":platform,"stackId":id,"rowVersion":created["rowVersion"],"spec":saved});
    let snapshot = post("/api/v1/stacks/sops", review_input.clone()).await;
    review_input["test"] = true.into();
    review_input["revision"] = snapshot["revision"].clone();
    let verified = post("/api/v1/stacks/sops", review_input).await;
    assert_eq!(verified["files"][0]["names"], json!(["DB_PASSWORD"]));
    saved["sops"]["approval"] = verified["approval"].clone();
    saved["sops"]["materialRevision"] = json!(1);
    let response = request(
        app,
        Method::PATCH,
        &format!("/api/v1/stacks/{id}"),
        Some(admin.clone()),
        Some(json!({
            "rowVersion": created["rowVersion"],"spec":{"$type":"WebEditor","sops":saved["sops"]}
        })),
    )
    .await;
    let status = response.status();
    let bound = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{:?}", bound["detail"]);
    assert_eq!(bound["needsSopsCredential"], false);
    assert_eq!(bound["spec"]["sops"]["credentialId"], json!(credential.id));
    let preview = post(
        "/api/v1/stacks/sops",
        json!({"platformId":platform,"stackId":id,"rowVersion":bound["rowVersion"],"spec":bound["spec"]}),
    )
    .await;
    assert_eq!(
        preview["files"][0]["referencedNames"],
        json!(["DB_PASSWORD"])
    );
    assert_eq!(preview["files"][0]["names"], json!([]));
    assert!(preview["approval"].is_null());
    assert!(
        credentials
            .delete(admin.actor_id, &[credential.id])
            .await
            .is_err()
    );
    assert!(matches!(
        tools.change(admin, SopsChange::Remove).await,
        Err(InstanceError::Conflict(_))
    ));
    assert_eq!(changes.load(Ordering::SeqCst), 1);
    let result = post("/api/v1/stacks/apply", json!({"id":id})).await;
    let progress = result.as_array().unwrap();
    assert!(
        progress
            .iter()
            .any(|item| item["progressMessage"] == "Decrypted 1 SOPS file containing 1 entry.")
    );
    assert!(
        progress.iter().any(|item| item["progressMessage"]
            == "Included 1 project env file for Compose interpolation.")
    );
    assert!(!result.to_string().contains("DB_PASSWORD"));
    assert_eq!(
        result.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy"
    );
    let clean:bool=sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM activityevents WHERE resourceid=$1 AND info::text LIKE '%synthetic-A%')
            AND NOT EXISTS(SELECT 1 FROM stackreleases WHERE stackid=$1 AND spec::text LIKE '%synthetic-A%')",
    ).bind(id).fetch_one(pool).await.unwrap();
    assert!(clean);
    delete(id).await;
    // The Git fixture supplies exactly one snapshot. All subsequent reads fail.
    let repo = Uuid::now_v7();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/sops.git','Idle')")
        .bind(repo).bind(admin.actor_id.value()).bind(repo.to_string()).execute(pool).await.unwrap();
    *git.snapshot.lock().unwrap() = Some(citadel_stacks::GitStackSnapshot {
        resolved_commit_sha: "a".repeat(40),
        files: vec![
            citadel_stacks::StackSourceFile {
                relative_path: "compose.yml".into(),
                content: spec["composeFile"].as_str().unwrap().as_bytes().to_vec(),
            },
            citadel_stacks::StackSourceFile {
                relative_path: ".env".into(),
                content: std::fs::read(root.join("A.env")).unwrap(),
            },
        ],
    });
    let created = post(
        "/api/v1/stacks",
        json!({
            "name":"sops-git","platformId":platform,"stackSource":"Git",
            "spec":{"$type":"Git","gitRepoId":repo,"branch":"main","composePaths":["compose.yml"],
                "composeEnvFilesFromRepo":[".env"],"sops":spec["sops"]}
        }),
    )
    .await;
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let path = format!("/api/v1/stacks/{id}");
    let pending = json!({"credentialId":null,"files":[{"path":".env"}],"approval":null,"materialRevision":null});
    let disconnect =
        json!({"rowVersion":created["rowVersion"],"spec":{"$type":"Git","sops":pending}});
    let patch = async |actor: &ActorPrincipal, body: Value| {
        request(app, Method::PATCH, &path, Some(actor.clone()), Some(body)).await
    };
    assert_eq!(
        patch(&writer, disconnect.clone()).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        patch(admin, json!({"spec":disconnect["spec"]}))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let mut stale = disconnect.clone();
    stale["rowVersion"] = json!(created["rowVersion"].as_i64().unwrap() + 1);
    assert_eq!(patch(admin, stale).await.status(), StatusCode::CONFLICT);
    let mut remapped = disconnect.clone();
    remapped["spec"]["sops"]["files"][0]["useAs"] = json!("other.env");
    let mut moved = disconnect.clone();
    moved["spec"]["branch"] = json!("other");
    for changed in [remapped, moved] {
        assert_eq!(patch(admin, changed).await.status(), StatusCode::NOT_FOUND);
    }
    let response = patch(admin, disconnect).await;
    assert_eq!(response.status(), StatusCode::OK);
    let unbound = response_json(response).await;
    assert_eq!(unbound["needsSopsCredential"], true);
    assert_eq!(unbound["spec"]["sops"]["files"], pending["files"]);
    for field in ["credentialId", "approval", "materialRevision"] {
        assert!(unbound["spec"]["sops"][field].is_null());
    }
    assert_blocked(id).await;
    delete(id).await;
    sqlx::query("DELETE FROM gitrepositories WHERE id=$1")
        .bind(repo)
        .execute(pool)
        .await
        .unwrap();

    // The initial capture only sees YAML. Binding later must not change its
    // revision or let disabled services appear in the applied release.
    let revision = citadel_stacks::compose_digest(&["fixture:1:2".into(), "protected".into()]);
    let created = post("/api/v1/stacks", json!({
        "name":"sops-host","platformId":platform,"stackSource":"Host",
        "spec":{"$type":"Host","projectName":"sops-host","revision":revision,
            "host":{"directory":"/srv/sops-host","composePaths":["compose.yaml","override.yaml"]},
            "sops":{"files":[{"path":".env"}]}}
    })).await;
    let host = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let bind = async |spec: Value| {
        let version: i64 = sqlx::query_scalar("SELECT rowversion FROM stacks WHERE id=$1")
            .bind(host)
            .fetch_one(pool)
            .await
            .unwrap();
        let response = request(
            app,
            Method::PATCH,
            &format!("/api/v1/stacks/{host}"),
            Some(admin.clone()),
            Some(json!({"rowVersion":version,"spec":spec})),
        )
        .await;
        let status = response.status();
        let data = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{:?}", data["detail"]);
        data
    };
    let bound = bind(json!({"$type":"Host","revision":revision,"sops":spec["sops"]})).await;
    assert_eq!(bound["needsSopsCredential"], false);
    let deploy = async || {
        let result = post(
            "/api/v1/stacks/apply",
            json!({"id":host,"hostRevision":revision}),
        )
        .await;
        assert_eq!(
            result.as_array().unwrap().last().unwrap()["stackStatus"],
            "Healthy"
        );
        let (id, services): (Uuid, Value) = sqlx::query_as(
            "SELECT currentstackreleaseid,lastappliedspec->'Services' FROM stacks WHERE id=$1",
        )
        .bind(host)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(services, json!(["web"]));
        id
    };
    let first = deploy().await;
    assert_ne!(deploy().await, first);
    runtime.host_disk.store(u8::MAX, Ordering::Relaxed);
    let unbound = bind(json!({"$type":"Host","sops":pending})).await;
    runtime.host_disk.store(0, Ordering::Relaxed);
    assert_eq!(unbound["needsSopsCredential"], true);
    let rolled = post(
        "/api/v1/stacks/rollback",
        json!({"stackId":host,"releaseId":first}),
    )
    .await;
    assert_eq!(
        rolled.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy"
    );
    let (live, applied): (Option<String>, String) = sqlx::query_as(
        "SELECT r.spec #>> '{Sops,CredentialId}',s.lastappliedspec #>> '{Sops,CredentialId}'
         FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1",
    )
    .bind(host)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(live, None);
    assert_eq!(applied, credential.id.to_string());
    delete(host).await;
    credentials
        .delete(admin.actor_id, &[credential.id])
        .await
        .unwrap();

    let binary = std::fs::read(root.join("data/tools/sops")).unwrap();
    // Fail at COMMIT after unlink. Retrying must reconcile the original audit
    // event even though the removal has become a no-op.
    let trigger = format!("reject_tool_completion_{}", id.simple());
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION {trigger}() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN RAISE EXCEPTION 'test final audit commit failure'; END $$;
         CREATE CONSTRAINT TRIGGER {trigger} AFTER UPDATE ON activityevents
         DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
         WHEN (NEW.eventtype='InstanceToolChanged' AND NEW.status='Success')
         EXECUTE FUNCTION {trigger}()"
    )))
    .execute(pool)
    .await
    .unwrap();
    let failed = tools.change(admin, SopsChange::Remove).await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP TRIGGER {trigger} ON activityevents; DROP FUNCTION {trigger}()"
    )))
    .execute(pool)
    .await
    .unwrap();
    assert!(matches!(failed, Err(InstanceError::Storage(_))));
    assert_eq!(changes.load(Ordering::SeqCst), 2);
    assert!(!root.join("data/tools/sops").exists());
    let latest = || {
        sqlx::query_as::<_, (Uuid, String, String)>(
            "SELECT id, status, info::jsonb->>'Outcome' FROM activityevents
         WHERE eventtype='InstanceToolChanged' AND createdbyactorid=$1
         ORDER BY createdat DESC, id DESC LIMIT 1",
        )
        .bind(admin.actor_id.value())
        .fetch_one(pool)
    };
    let (audit_id, status, message) = latest().await.unwrap();
    assert_eq!(status, "Warning");
    assert!(message.contains("unconfirmed"));
    assert_eq!(
        tools.change(admin, SopsChange::Remove).await.unwrap().state,
        "Not installed"
    );
    let (recovered_id, _, message) = latest().await.unwrap();
    assert_eq!(recovered_id, audit_id);
    assert!(message.contains("Not installed"));
    assert_eq!(changes.load(Ordering::SeqCst), 3);
    assert_eq!(
        tools
            .change(admin, SopsChange::Offline(binary))
            .await
            .unwrap()
            .state,
        "Installed"
    );
    assert_eq!(latest().await.unwrap().1, "Success");
    assert_eq!(changes.load(Ordering::SeqCst), 4);
    if std::env::var("CITADEL_TEST_SOPS_DOWNLOAD").as_deref() == Ok("true") {
        tools.change(admin, SopsChange::Remove).await.unwrap();
        assert_eq!(
            tools
                .change(admin, SopsChange::Install)
                .await
                .unwrap()
                .state,
            "Installed"
        );
    }
}
