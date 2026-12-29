use super::*;

pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform_id: Uuid,
    runtime: &CompletingStackRuntime,
) {
    Box::pin(verify_update_activity(app, pool, admin, platform_id)).await;
    let created = json_request(app, admin, Method::POST, "/api/v1/stacks", Some(json!({
        "name":format!("release-history-{}", Uuid::now_v7()),
        "platformId":platform_id, "stackSource":"WebEditor",
        "spec":{"$type":"WebEditor","composeFile":compose("initial"),"updateBehavior":"Disabled"}
    }))).await;
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    let initial_id = created["currentStackReleaseId"].clone();
    edit(app, admin, id, "deployed").await;
    assert_eq!(
        count(pool, id).await,
        1,
        "saving an initial draft reuses it"
    );
    assert_eq!(history(app, admin, id).await, json!([]));
    apply(app, admin, id).await;
    let first = detail(app, admin, id).await;
    assert_eq!(first["version"], "1");
    assert_eq!(first["currentStackReleaseId"], initial_id);
    let deployed = history(app, admin, id).await;
    assert_eq!(deployed.as_array().unwrap().len(), 1);
    assert_eq!(deployed[0]["id"], initial_id);
    assert_eq!(deployed[0]["spec"]["composeFile"], compose("deployed"));

    edit(app, admin, id, "intermediate").await;
    assert_eq!(
        count(pool, id).await,
        2,
        "preserve the deployed snapshot once"
    );
    assert_eq!(
        history(app, admin, id).await,
        deployed,
        "a save must not change the visible deployed release"
    );
    edit(app, admin, id, "final").await;
    assert_eq!(
        count(pool, id).await,
        2,
        "repeated saves must not duplicate snapshots"
    );
    assert_eq!(detail(app, admin, id).await["version"], "1");
    assert_eq!(history(app, admin, id).await, deployed);

    // Older Rust versions copied every save as Healthy. Keep those rows but
    // show only the first preserved snapshot of each historical version.
    sqlx::query("INSERT INTO stackreleases(id,stackid,platformid,status,version,spec,createdat,createdbyactorid) SELECT $1,r.stackid,r.platformid,r.status,r.version,r.spec,r.createdat,r.createdbyactorid FROM stackreleases r JOIN stacks s ON s.currentstackreleaseid=r.id WHERE s.id=$2")
        .bind(Uuid::now_v7()).bind(id).execute(pool).await.unwrap();
    apply(app, admin, id).await;
    let second = detail(app, admin, id).await;
    assert_eq!(second["version"], "2");
    assert_ne!(second["currentStackReleaseId"], initial_id);
    let previous = history(app, admin, id).await;
    assert_eq!(previous.as_array().unwrap().len(), 2);
    assert_eq!(previous[0]["id"], second["currentStackReleaseId"]);
    assert_eq!(previous[0]["spec"]["composeFile"], compose("final"));
    assert_eq!(previous[1]["version"], "1");
    assert_eq!(
        previous[1]["spec"]["composeFile"],
        compose("deployed"),
        "history must retain the deployed configuration, not an intermediate save"
    );
    assert_eq!(previous[1]["status"], "Healthy");
    let before = count(pool, id).await;
    apply(app, admin, id).await;
    assert_eq!(
        detail(app, admin, id).await["currentStackReleaseId"],
        second["currentStackReleaseId"]
    );
    assert_eq!(
        count(pool, id).await,
        before,
        "unchanged redeploy reuses the current version"
    );

    edit(app, admin, id, "fails").await;
    runtime.apply_failure.store(1, Ordering::Relaxed);
    let _ = json_request(
        app,
        admin,
        Method::POST,
        "/api/v1/stacks/apply",
        Some(json!({"id":id})),
    )
    .await;
    runtime.apply_failure.store(0, Ordering::Relaxed);
    let failed = detail(app, admin, id).await;
    assert_eq!(failed["status"], "Failed");
    assert_eq!(failed["version"], "3");
    let previous = history(app, admin, id).await;
    assert_eq!(previous.as_array().unwrap().len(), 2);
    assert!(
        previous
            .as_array()
            .unwrap()
            .iter()
            .all(|release| release["status"] == "Healthy" && release["version"] != "3")
    );
    edit(app, admin, id, "retry").await;
    let before = count(pool, id).await;
    apply(app, admin, id).await;
    let retried = detail(app, admin, id).await;
    assert_eq!(
        retried["currentStackReleaseId"],
        failed["currentStackReleaseId"]
    );
    assert_eq!(retried["version"], "3");
    assert_eq!(
        count(pool, id).await,
        before,
        "retry a failed version without creating another release"
    );

    let first_release = previous
        .as_array()
        .unwrap()
        .iter()
        .find(|release| release["version"] == "1")
        .unwrap();
    let rolled_back = json_request(
        app,
        admin,
        Method::POST,
        "/api/v1/stacks/rollback",
        Some(json!({"stackId":id,"releaseId":first_release["id"]})),
    )
    .await;
    assert_eq!(
        rolled_back.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy"
    );
    let current = detail(app, admin, id).await;
    assert_eq!(current["version"], "4");
    assert_eq!(current["spec"]["composeFile"], compose("deployed"));

    // Reading a failed attempt after a retry and rollback must not follow
    // the mutable release row, even when both attempts shared a version.
    let events: Vec<(Uuid,String,String,Value)> = sqlx::query_as(
        "SELECT id,eventtype,status,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype IN ('StackApplied','StackRollback') ORDER BY createdat,id",
    ).bind(id).fetch_all(pool).await.unwrap();
    let expected = [
        (None, "deployed"),
        (Some("deployed"), "final"),
        (Some("final"), "final"),
        (None, "fails"),
        (Some("final"), "retry"),
        (Some("retry"), "deployed"),
    ];
    assert_eq!(events.len(), expected.len());
    for ((event, kind, status, info), (original, current)) in events.into_iter().zip(expected) {
        assert_eq!(status == "Failure", current == "fails");
        assert!(!info.to_string().contains("ComposeFile"));
        let stack = if kind == "StackRollback" {
            "NewStack"
        } else {
            "Stack"
        };
        assert_eq!(
            info[stack]["StackRelease"]["PreviousSpec"].is_object(),
            original.is_some()
        );
        let files = json_request(
            app,
            admin,
            Method::POST,
            &format!("/api/v1/stacks/{id}/activities/files"),
            Some(json!({"platformId":platform_id,"stackSource":"WebEditor","activityId":event})),
        )
        .await;
        assert_eq!(files[0]["path"], "compose.yml");
        assert_eq!(files[0]["original"], json!(original.map(compose)));
        assert_eq!(files[0]["content"], compose(current));
        assert_eq!(
            files[0]["changed"],
            original.is_some_and(|prior| prior != current)
        );
    }

    let response = request(
        app,
        Method::DELETE,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(json!([id])),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

async fn verify_update_activity(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
) {
    let repo = Uuid::now_v7();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/activity.git','Idle')")
        .bind(repo).bind(admin.actor_id.value()).bind(repo.to_string()).execute(pool).await.unwrap();
    let docker_hub = "00000000-0000-0000-0000-000000000100";
    let mut ids = Vec::new();
    for spec in [
        json!({"$type":"WebEditor","composeFile":compose("initial"),"updateBehavior":"Disabled","files":[{"path":".env","kind":"Environment","content":"MODE=private-original"}]}),
        json!({"$type":"Git","gitRepoId":repo,"branch":"main","composePaths":["compose.yml"],"updateBehavior":"Disabled","files":[{"path":".env","kind":"Environment","content":"MODE=private-original"}]}),
    ] {
        let created = json_request(app,admin,Method::POST,"/api/v1/stacks",Some(json!({
            "name":format!("activity-{}",Uuid::now_v7()),"platformId":platform,"stackSource":spec["$type"],"spec":spec
        }))).await;
        let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
        ids.push(id);
        json_request(
            app,
            admin,
            Method::PATCH,
            &format!("/api/v1/stacks/{id}"),
            Some(json!({"spec":{"registryId":docker_hub,"updateBehavior":"Notify"}})),
        )
        .await;
        let event: Value = sqlx::query_scalar(
            "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated'",
        ).bind(id).fetch_one(pool).await.unwrap();
        let mut expected = event["OldStack"]["StackRelease"]["Spec"].clone();
        assert_eq!(expected["$type"], spec["$type"]);
        assert_eq!(expected["UpdateBehavior"], "Disabled");
        assert!(expected["RegistryId"].is_null());
        expected["RegistryId"] = json!(docker_hub);
        expected["UpdateBehavior"] = json!("Notify");
        assert_eq!(event["NewStack"]["StackRelease"]["Spec"], expected);
        Box::pin(verify_saved_files(
            app,
            pool,
            admin,
            platform,
            id,
            spec["$type"].as_str().unwrap(),
        ))
        .await;
    }
    let deleted = request(
        app,
        Method::DELETE,
        "/api/v1/stacks",
        Some(admin.clone()),
        Some(json!(ids)),
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    sqlx::query("DELETE FROM gitrepositories WHERE id=$1")
        .bind(repo)
        .execute(pool)
        .await
        .unwrap();
}

async fn verify_saved_files(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    platform: Uuid,
    id: Uuid,
    source: &str,
) {
    let path = format!("/api/v1/stacks/{id}");
    let save = async |version: Value, name: &str| {
        let mut files = vec![
            json!({"path":".env","kind":"Environment","content":format!("MODE=private-{name}\n")}),
        ];
        if source == "WebEditor" {
            files.push(
                json!({"path":"app.json","kind":"Config","content":format!("config-{name}")}),
            );
        }
        let mut spec = json!({"files":files,"updateBehavior": if name == "first" {"Notify"} else {"Disabled"}});
        if source == "WebEditor" {
            spec["composeFile"] = json!(format!("# {name}\n{}", compose("initial")));
        }
        json_request(
            app,
            admin,
            Method::PATCH,
            &path,
            Some(json!({"rowVersion":version,"description":name,"spec":spec})),
        )
        .await
    };
    let first = save(detail(app, admin, id).await["rowVersion"].clone(), "first").await;
    let second = save(first["rowVersion"].clone(), "second").await;
    let (activity, info): (Uuid,Value) = sqlx::query_as(
        "SELECT id,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated' ORDER BY createdat DESC,id DESC LIMIT 1")
        .bind(id).fetch_one(pool).await.unwrap();
    let updates: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated'",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        updates, 3,
        "one settings update and two mixed saves for {source}"
    );
    assert_eq!(
        info["OldStack"]["StackRelease"]["Spec"]["UpdateBehavior"],
        "Notify"
    );
    assert_eq!(
        info["NewStack"]["StackRelease"]["Spec"]["UpdateBehavior"],
        "Disabled"
    );
    assert_eq!(info["NewStack"]["StackRelease"]["HasFileChanges"], true);
    for marker in [
        "private-first",
        "private-second",
        "config-first",
        "config-second",
        "ComposeFile",
        ".env",
    ] {
        assert!(!info.to_string().contains(marker));
    }

    let mut files = vec![json!({
        "path":".env","kind":"Environment","content":"MODE=private-second\n","project":true
    })];
    if source == "WebEditor" {
        files.push(json!({"path":"app.json","kind":"Config","content":"config-second"}));
    }
    let metadata = json_request(
        app,
        admin,
        Method::PATCH,
        &path,
        Some(json!({
            "rowVersion":second["rowVersion"], "spec":{"files":files}
        })),
    )
    .await;
    let settings: Value = sqlx::query_scalar(
        "SELECT info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated' ORDER BY createdat DESC,id DESC LIMIT 1",
    ).bind(id).fetch_one(pool).await.unwrap();
    let release = &settings["NewStack"]["StackRelease"];
    assert_eq!(release["AttachmentSettingsChanged"], true);
    assert!(release["HasFileChanges"].is_null());
    assert!(!settings.to_string().contains(".env"));
    assert!(!settings.to_string().contains("private-second"));

    // Discard the draft before opening its activity. History must not depend
    // on either a live file set or a successful deployment.
    json_request(
        app,
        admin,
        Method::PATCH,
        &path,
        Some(json!({
            "rowVersion":metadata["rowVersion"],"spec":{"files":[]}
        })),
    )
    .await;
    let removed: Uuid = sqlx::query_scalar("SELECT id FROM activityevents WHERE resourceid=$1 AND eventtype='StackUpdated' ORDER BY createdat DESC,id DESC LIMIT 1")
        .bind(id).fetch_one(pool).await.unwrap();
    let url = format!("{path}/activities/files");
    let (creation, info): (Uuid,Value) = sqlx::query_as("SELECT id,info::jsonb FROM activityevents WHERE resourceid=$1 AND eventtype='StackCreated'")
        .bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(info["Stack"]["StackRelease"]["FileSnapshot"], "Snapshot");
    assert!(!info.to_string().contains("private-original"));
    assert!(info["Stack"]["StackRelease"]["Spec"]["ComposeFile"].is_null());
    let original =
        json!({"platformId":platform,"stackSource":source,"activityId":creation,"path":".env"});
    let initial = json_request(app, admin, Method::POST, &url, Some(original.clone())).await;
    let initial = initial
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == ".env")
        .unwrap();
    assert_eq!(initial["content"], "MODE=private-original");
    assert_eq!(initial["changed"], false);
    let input =
        json!({"platformId":platform, "stackSource":source, "activityId":activity,"path":".env"});
    let response = request(
        app,
        Method::POST,
        &url,
        Some(admin.clone()),
        Some(input.clone()),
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
    let files = files.as_array().unwrap();
    let env = files.iter().find(|f| f["path"] == ".env").unwrap();
    assert_eq!(env["original"], "MODE=private-first\n");
    assert_eq!(env["content"], "MODE=private-second\n");
    assert!(
        files
            .iter()
            .filter(|f| f["path"] != ".env")
            .all(|f| f["content"].is_null() && f["original"].is_null())
    );
    let mut deletion = input.clone();
    deletion["activityId"] = json!(removed);
    let deleted = json_request(app, admin, Method::POST, &url, Some(deletion)).await;
    let deleted = deleted
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == ".env")
        .unwrap();
    assert_eq!(deleted["original"], "MODE=private-second\n");
    assert!(deleted["content"].is_null());

    let reader = import_authorization::actor(pool, admin, true, Some(platform), false).await;
    assert_eq!(
        request(
            app,
            Method::POST,
            &url,
            Some(reader.clone()),
            Some(input.clone())
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            app,
            Method::POST,
            &url,
            Some(reader.clone()),
            Some(original)
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    // A private attachment that cannot be opened must not break browsing
    // the public snapshot for a reader without permission to reveal it.
    let damaged = sqlx::query(
        "UPDATE stackfilerevisions SET encryptedcontent='unavailable'
         WHERE stackid=$1 AND id IN (
           SELECT (item->>'revision')::uuid FROM stackfilesets, jsonb_array_elements(files) item
           WHERE stackid=$1 AND item->>'path'='.env'
         )",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    assert!(damaged.rows_affected() > 0);
    let snapshot = json_request(
        app,
        &reader,
        Method::POST,
        &url,
        Some(json!({
            "platformId":platform, "stackSource":source, "activityId":creation
        })),
    )
    .await;
    assert!(!snapshot.to_string().contains(".env"));
    if source == "WebEditor" {
        assert_eq!(snapshot[0]["content"], compose("initial"));
    } else {
        assert_eq!(snapshot, json!([]));
    }
    let mut public = input;
    public["path"] = Value::Null;
    let visible = json_request(app, &reader, Method::POST, &url, Some(public.clone())).await;
    assert!(!visible.to_string().contains(".env"));
    if source == "WebEditor" {
        assert_eq!(visible[0]["path"], "compose.yml");
        assert_eq!(
            visible[0]["original"],
            format!("# first\n{}", compose("initial"))
        );
        assert_eq!(
            visible[0]["content"],
            format!("# second\n{}", compose("initial"))
        );
        public["path"] = json!("app.json");
        let config = json_request(app, &reader, Method::POST, &url, Some(public)).await;
        assert_eq!(config[1]["original"], "config-first");
        assert_eq!(config[1]["content"], "config-second");
    } else {
        assert_eq!(visible, json!([]));
    }
}

fn compose(tag: &str) -> String {
    format!("services:\n  app:\n    image: nginx:{tag}\n")
}

async fn count(pool: &sqlx::PgPool, id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM stackreleases WHERE stackid=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn edit(app: &Router, admin: &ActorPrincipal, id: Uuid, tag: &str) {
    json_request(
        app,
        admin,
        Method::PATCH,
        &format!("/api/v1/stacks/{id}"),
        Some(json!({"spec":{"composeFile":compose(tag)}})),
    )
    .await;
}

async fn apply(app: &Router, admin: &ActorPrincipal, id: Uuid) {
    let result = json_request(
        app,
        admin,
        Method::POST,
        "/api/v1/stacks/apply",
        Some(json!({"id":id})),
    )
    .await;
    assert_eq!(
        result.as_array().unwrap().last().unwrap()["stackStatus"],
        "Healthy"
    );
}

async fn detail(app: &Router, admin: &ActorPrincipal, id: Uuid) -> Value {
    json_request(
        app,
        admin,
        Method::GET,
        &format!("/api/v1/stacks/{id}"),
        None,
    )
    .await
}

async fn history(app: &Router, admin: &ActorPrincipal, id: Uuid) -> Value {
    json_request(
        app,
        admin,
        Method::GET,
        &format!("/api/v1/stacks/{id}/releases"),
        None,
    )
    .await["releases"]
        .clone()
}

async fn json_request(
    app: &Router,
    admin: &ActorPrincipal,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Value {
    let response = request(app, method, path, Some(admin.clone()), body).await;
    let status = response.status();
    let body = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}
