use super::*;
use citadel_adapters::{
    connectors::routing::{
        containers::ContainerRuntimeRouter, deployments::DeploymentRuntimeRouter,
    },
    persistence::postgres::deployments::{PostgresContainerAdoption, PostgresDeploymentRepository},
    security::identity::crypto::AesGcmSecretProtector,
};
use citadel_deployments::{DeploymentRepository, DeploymentService};
use citadel_server::api::routes::deployments::{self, DeploymentsHttpState};
use tokio_util::sync::CancellationToken;

// Ports ContainerAdoptionDraftFactoryTests + adoption endpoint persistence,
// secret redaction, permission, stale-preview and concurrent ownership scenarios.
#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn adoption_is_authorized_non_mutating_and_atomically_links_secrets_and_activity() {
    exercise_adoption(false).await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn external_image_adoption_preserves_the_existing_ui_contract() {
    exercise_adoption(true).await;
}

async fn exercise_adoption(external: bool) {
    let mut f = fixture().await;
    let image = format!("sha256:{}", "a".repeat(64));
    let container = "b".repeat(64);
    let id = Uuid::now_v7();
    let image_id = Uuid::now_v7();
    let socket = std::env::temp_dir().join(format!("adopt-{}.sock", Uuid::now_v7()));
    let listener = UnixListener::bind(&socket).unwrap();
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = requests.clone();
    let document = Arc::new(tokio::sync::RwLock::new(
        json!({"Id":container,"Image": image, "Config":{"Image":"nginx:latest","Env":["API_KEY=keep-me-private","LOG_LEVEL=info"],"Labels":{},"Entrypoint":["/entrypoint"]},"HostConfig":{"RestartPolicy":{"Name":"always"},"PortBindings":{"80/tcp":[{"HostPort":"8080"}]}},"NetworkSettings":{"Networks":{"bridge":{}}},"Mounts":[]}),
    ));
    let current = document.clone();
    let docker_image = image.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 4096];
            while !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buffer).await.unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..n]);
            }
            let request = String::from_utf8(bytes).unwrap();
            let line = request.lines().next().unwrap().to_owned();
            recorded.lock().await.push(line.clone());
            assert!(
                line.starts_with("GET ")
                    || line.starts_with("POST ") && line.contains("/images/create?"),
                "Adoption must never mutate Docker: {line}"
            );
            let body = if line.contains("/version ") {
                json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})
            } else if line.contains("/images/create?") {
                json!({"status":"Downloaded"})
            } else if line.contains("/images/json") {
                json!([{"Id":docker_image,"RepoTags":["docker.io/acme/redis:8"],"RepoDigests":[format!("docker.io/acme/redis@sha256:{}", "c".repeat(64))]}])
            } else if line.contains("/containers/") {
                current.read().await.clone()
            } else {
                json!({"Id":docker_image,"Config":{"Entrypoint":["/entrypoint"]}})
            };
            let body = body.to_string();
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}',connectortype='Local' WHERE id=$1").bind(f.platform_id).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO images(id,dockerimageid,name,platformid,createdat,tags) VALUES($1,$2,'nginx',$3,now(),'[\"nginx:latest\"]')").bind(image_id).bind(&image).bind(f.platform_id).execute(&f.pool).await.unwrap();
    sqlx::query("INSERT INTO containers(id,dockercontainerid,dockerimageid,name,platformid,created,updated,state,ports,imageid) VALUES($1,$2,$3,'/nginx',$4,1,1,'Running','{}',$5)").bind(id).bind(&container).bind(&image).bind(f.platform_id).bind(image_id).execute(&f.pool).await.unwrap();
    let docker = DockerClient::new(&socket, StdDuration::from_secs(2)).unwrap();
    let protector = Arc::new(AesGcmSecretProtector::new(&[11; 32]).unwrap());
    let service = DeploymentService::new(
        Arc::new(
            citadel_server::tasks::deployments::TrackedDeploymentTasks::new(
                citadel_runtime::DynamicTasks::new(tokio_util::sync::CancellationToken::new()),
            ),
        ),
        Arc::new(PostgresDeploymentRepository::new(f.pool.clone())),
        Arc::new(DeploymentRuntimeRouter::new(
            f.pool.clone(),
            docker.clone(),
            None,
        )),
        Arc::new(StaticEntitlementService::new(true)),
        Arc::new(citadel_deployments::EmptyDeploymentBindingResolver),
        CancellationToken::new(),
    )
    .with_adoption(Arc::new(PostgresContainerAdoption::new(
        f.pool.clone(),
        ContainerRuntimeRouter::new(f.pool.clone(), docker, None, f.edge.clone()),
        protector.clone(),
        &[11; 32],
    )));
    f.app = f.app.merge(deployments::router(DeploymentsHttpState {
        copy_eligibility: None,
        backup_coverage: None,
        identity: f.lookup_state.platforms.identity.clone(),
        deployments: Arc::new(service),
    }));
    let draft_url = format!("/api/v1/containers/{id}/adoption-draft");
    let adopt_url = format!("/api/v1/containers/{id}/adopt");
    assert_eq!(
        send(&f, &draft_url, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&f, &draft_url, Some(super::lookup::subject(&f).await))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(requests.lock().await.is_empty());
    for (system, swarm_task, ownership, control, stack) in [
        (true, false, false, "Idle", None),
        (false, true, false, "Idle", None),
        (false, false, false, "Processing", None),
        (false, false, false, "Idle", Some("compose-project")),
    ] {
        sqlx::query("UPDATE containers SET issystem=$2,isswarmtask=$3,hascitadelownershiplabels=$4,controlstate=$5,stack=$6 WHERE id=$1")
            .bind(id).bind(system).bind(swarm_task).bind(ownership).bind(control).bind(stack).execute(&f.pool).await.unwrap();
        let response = send(&f, &draft_url, Some(f.administrator.clone())).await;
        assert_eq!(
            response.status(),
            if stack.is_some() {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::CONFLICT
            }
        );
        assert!(requests.lock().await.is_empty());
    }
    sqlx::query("UPDATE containers SET issystem=false,isswarmtask=false,hascitadelownershiplabels=true,controlstate='Idle',stack=NULL,projectionstalesince=1 WHERE id=$1")
        .bind(id).execute(&f.pool).await.unwrap();
    assert_eq!(
        send(&f, &draft_url, Some(f.administrator.clone()))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert!(requests.lock().await.is_empty());
    sqlx::query("UPDATE containers SET projectionstalesince=NULL WHERE id=$1")
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    document.write().await["Image"] = json!("different-image");
    assert_eq!(
        send(&f, &draft_url, Some(f.administrator.clone()))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    document.write().await["Image"] = json!(image);
    for labels in [
        json!({"com.citadel.managed":"true"}),
        json!({"com.citadel.managed":"true","com.citadel.deployment-id":"invalid"}),
        json!({"com.citadel.managed":"true","com.citadel.stack-id":Uuid::now_v7().to_string()}),
    ] {
        document.write().await["Config"]["Labels"] = labels;
        assert_eq!(
            send(&f, &draft_url, Some(f.administrator.clone()))
                .await
                .status(),
            StatusCode::CONFLICT
        );
    }
    // Labels from a previous installation do not create a current owner.
    document.write().await["Config"]["Labels"] = json!({
        "com.citadel.managed": "true",
        "com.citadel.deployment-id": Uuid::now_v7().to_string(),
        "example.label": "preserved"
    });
    let draft = json_body(send(&f, &draft_url, Some(f.administrator.clone())).await).await;
    assert!(
        draft["issues"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| issue["severity"] != "Blocker")
    );
    assert_eq!(
        draft["draft"]["spec"]["labels"],
        json!({"example.label":"preserved"})
    );
    assert!(!draft.to_string().contains("keep-me-private"));
    assert_eq!(draft["trackingImage"], "nginx:latest");
    assert_eq!(draft["canImportSensitiveEnvironmentValues"], true);
    assert_eq!(draft["draft"]["spec"]["ports"], json!(["8080:80/tcp"]));
    let mut input = draft["draft"].clone();
    if external {
        input["spec"]["image"] = json!({"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"nginx"});
    }
    input.as_object_mut().unwrap().remove("platformId");
    input["previewFingerprint"] = draft["previewFingerprint"].clone();
    input["importSensitiveEnvironmentAsSecrets"] = json!(true);
    for (field, entries) in [
        (
            "configFiles",
            json!([{"path":"app.conf","target":"/etc/app.conf","content":"test"}]),
        ),
        (
            "environmentImport",
            json!([{"name":"SITE","value":"demo","secret":false}]),
        ),
    ] {
        let mut invalid = input.clone();
        invalid["spec"][field] = entries;
        assert_eq!(
            send_json(
                &f,
                Method::POST,
                &adopt_url,
                f.administrator.clone(),
                invalid
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST,
            "{field}"
        );
    }
    let mut stale = input.clone();
    stale["previewFingerprint"] = json!("0".repeat(64));
    assert_eq!(
        send_json(&f, Method::POST, &adopt_url, f.administrator.clone(), stale)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let mut unrelated = input.clone();
    unrelated["spec"]["image"] = json!({"$type":"External","registryId":"00000000-0000-0000-0000-000000000100","imageTag":"redis"});
    assert_eq!(
        send_json(
            &f,
            Method::POST,
            &adopt_url,
            f.administrator.clone(),
            unrelated
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    if external {
        let registry = Uuid::from_u128(0x100);
        sqlx::query("UPDATE registries SET configuration=configuration::jsonb || jsonb_build_object('nameSpace','acme') WHERE id=$1")
            .bind(registry).execute(&f.pool).await.unwrap();

        for (original, valid) in [
            ("docker.io/library/redis:7", false),
            ("docker.io/acme/redis:7", true),
        ] {
            input["spec"]["image"]["imageTag"] = json!(if valid { "redis:8" } else { "redis:7" });
            document.write().await["Config"]["Image"] = json!(original);
            sqlx::query("UPDATE images SET tags=jsonb_build_array($2::text) WHERE id=$1")
                .bind(image_id)
                .bind(original)
                .execute(&f.pool)
                .await
                .unwrap();
            let fresh = json_body(send(&f, &draft_url, Some(f.administrator.clone())).await).await;
            input["previewFingerprint"] = fresh["previewFingerprint"].clone();
            if !valid {
                assert_eq!(
                    send_json(
                        &f,
                        Method::POST,
                        &adopt_url,
                        f.administrator.clone(),
                        input.clone()
                    )
                    .await
                    .status(),
                    StatusCode::BAD_REQUEST
                );
            }
        }
    }
    let mut invalid = input.clone();
    invalid["tagIds"] = json!([Uuid::now_v7()]);
    assert_eq!(
        send_json(
            &f,
            Method::POST,
            &adopt_url,
            f.administrator.clone(),
            invalid
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM deployments WHERE platformid=$1")
            .bind(f.platform_id)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        0
    );
    // A real runtime change invalidates the signed draft, not just a malformed signature.
    document.write().await["Config"]["Cmd"] = json!(["changed"]);
    assert_eq!(
        send_json(
            &f,
            Method::POST,
            &adopt_url,
            f.administrator.clone(),
            input.clone()
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    document.write().await["Config"]
        .as_object_mut()
        .unwrap()
        .remove("Cmd");
    let global_id = Uuid::now_v7();
    sqlx::query("INSERT INTO resourcebindings(id,scope,name,kind,value) VALUES($1,'Global','api_key','Variable','original')")
        .bind(global_id).execute(&f.pool).await.unwrap();
    for value in ["original", "changed"] {
        sqlx::query("UPDATE resourcebindings SET value=$2 WHERE id=$1")
            .bind(global_id)
            .bind(value)
            .execute(&f.pool)
            .await
            .unwrap();
        assert_eq!(
            send_json(
                &f,
                Method::POST,
                &adopt_url,
                f.administrator.clone(),
                input.clone()
            )
            .await
            .status(),
            StatusCode::CONFLICT
        );
        let fresh = json_body(send(&f, &draft_url, Some(f.administrator.clone())).await).await;
        assert!(fresh["inheritedRevisions"]["API_KEY"].is_string());
        input["inheritedRevisions"] = fresh["inheritedRevisions"].clone();
    }
    let (first, second) = tokio::join!(
        send_json(
            &f,
            Method::POST,
            &adopt_url,
            f.administrator.clone(),
            input.clone()
        ),
        send_json(&f, Method::POST, &adopt_url, f.administrator.clone(), input)
    );
    let response = if first.status() == StatusCode::OK {
        assert_eq!(second.status(), StatusCode::CONFLICT);
        first
    } else {
        assert_eq!(first.status(), StatusCode::CONFLICT);
        assert_eq!(second.status(), StatusCode::OK);
        second
    };
    let adopted = json_body(response).await;
    assert_eq!(adopted["status"], "Healthy");
    assert_eq!(adopted["adopted"], true);
    // The local draft is unchanged. The external fixture chose redis:8 over redis:7.
    assert_eq!(adopted["hasPendingDesiredChanges"], external);
    assert!(!adopted.to_string().contains("keep-me-private"));
    let deployment_id = Uuid::parse_str(adopted["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT deploymentid FROM containers WHERE id=$1")
            .bind(id)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        Some(deployment_id)
    );
    let encrypted:String=sqlx::query_scalar("SELECT v.encryptedvalue FROM internalsecretvalues v JOIN resourcebindings b ON b.secretid=v.secretid WHERE b.resourceid=$1").bind(deployment_id).fetch_one(&f.pool).await.unwrap();
    assert!(!encrypted.contains("keep-me-private"));
    assert_eq!(
        protector.unprotect(&encrypted).unwrap().as_slice(),
        b"keep-me-private"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT eventtype FROM activityevents WHERE resourceid=$1")
            .bind(deployment_id)
            .fetch_one(&f.pool)
            .await
            .unwrap(),
        "DeploymentAdopted"
    );
    let activity: serde_json::Value =
        sqlx::query_scalar("SELECT info::jsonb FROM activityevents WHERE resourceid=$1")
            .bind(deployment_id)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(activity["ContainerId"], container);
    assert_eq!(activity["ContainerName"], "/nginx");
    assert!(!activity.to_string().contains("keep-me-private"));
    // HTTP and realtime must expose the same enriched public representation,
    // including the version needed to safely edit the adopted Deployment.
    let http_read_started = Utc::now().timestamp_millis();
    let response = send(
        &f,
        &format!("/api/v1/deployments/{deployment_id}"),
        Some(f.administrator.clone()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let http = json_body(response).await;
    let http_evaluated_at = http["probeHealth"]["evaluatedAt"]
        .as_i64()
        .expect("HTTP health evaluation timestamp");
    assert!((http_read_started..=Utc::now().timestamp_millis()).contains(&http_evaluated_at));
    assert_eq!(adopted["rowVersion"], 0);
    assert_eq!(http["rowVersion"], adopted["rowVersion"]);
    assert!(http.get("effectivePermission").is_none());
    assert_eq!(http["capabilities"]["canWrite"], true);
    assert_eq!(http["latestActivityView"]["info"]["containerId"], container);
    let groups = super::realtime_groups::reader(&f);
    for name in [
        format!("deployment:{deployment_id}"),
        "deployments".to_owned(),
    ] {
        use citadel_server::realtime_groups::{Group, GroupReadPort};
        let realtime_read_started = Utc::now().timestamp_millis();
        let snapshot = groups
            .read(&f.administrator, &Group::parse(&name).unwrap(), None)
            .await
            .unwrap();
        let realtime = snapshot
            .rows
            .iter()
            .flat_map(|group| &group.rows)
            .find(|row| row["id"] == http["id"])
            .expect("Deployment realtime row");
        let realtime_evaluated_at = realtime["probeHealth"]["evaluatedAt"]
            .as_i64()
            .expect("Realtime health evaluation timestamp");
        assert!(
            (realtime_read_started..=Utc::now().timestamp_millis())
                .contains(&realtime_evaluated_at)
        );
        // Each read evaluates health at its own current time. Compare every
        // other field, including health evidence and authorization, exactly.
        let mut expected = http.clone();
        expected["probeHealth"]["evaluatedAt"] = json!(realtime_evaluated_at);
        assert_eq!(realtime, &expected);
    }
    assert_eq!(
        send(&f, &draft_url, Some(f.administrator.clone()))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let store = PostgresDeploymentRepository::new(f.pool.clone());
    let deployment = store
        .get_authorized(f.administrator.actor_id, true, deployment_id)
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_apply_versioned(
                f.administrator.actor_id,
                true,
                deployment_id,
                Some(citadel_primitives::auto_update::ApplyVersion {
                    row_version: deployment.row_version,
                    observation: None
                })
            )
            .await,
        Err(citadel_deployments::DeploymentError::Conflict(_))
    ));
    // Even if the inventory link is absent, a label naming a live owner must block recovery.
    sqlx::query("UPDATE containers SET deploymentid=NULL WHERE id=$1")
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    document.write().await["Config"]["Labels"] =
        json!({"com.citadel.managed":"true","com.citadel.deployment-id":deployment_id.to_string()});
    assert_eq!(
        send(&f, &draft_url, Some(f.administrator.clone()))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert!(requests.lock().await.iter().all(|r| r.starts_with("GET ")));
    if external {
        use citadel_deployments::{DeploymentImageInfo, DeploymentRuntime};
        let registry = Uuid::from_u128(0x100);
        let version: i64 =
            sqlx::query_scalar("SELECT associationversion FROM registries WHERE id=$1")
                .bind(registry)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        let runtime = DeploymentRuntimeRouter::new(
            f.pool.clone(),
            DockerClient::new(&socket, StdDuration::from_secs(2)).unwrap(),
            None,
        );
        let saved = adopted["spec"]["image"]["imageTag"].as_str().unwrap();
        assert_eq!(saved, "redis:8");
        let observation = citadel_primitives::auto_update::ImageDigestObservation {
            digest: format!("sha256:{}", "d".repeat(64)),
            revision: format!("{version}:0"),
            checked_at: Utc::now(),
        };
        let cancel = CancellationToken::new();
        assert!(
            runtime
                .adopted_image_digest(&deployment, &observation, &cancel)
                .await
                .is_err()
        );
        let mut original = deployment.resource.clone();
        original.platform_status = citadel_primitives::PlatformStatus::Offline;
        assert!(citadel_deployments::checkable_deployment_image(&original).is_err());
        original.platform_status = citadel_primitives::PlatformStatus::Online;
        if let DeploymentImageInfo::External { image_tag, .. } = &mut original.spec.image {
            *image_tag = "redis:7".into();
        }
        assert_eq!(
            runtime
                .adopted_image_digest(&original, &observation, &cancel)
                .await
                .unwrap(),
            format!("sha256:{}", "c".repeat(64))
        );
        let unlinked = store
            .get_authorized(f.administrator.actor_id, true, deployment_id)
            .await
            .unwrap();
        assert!(citadel_deployments::checkable_deployment_image(&unlinked).is_err());
        for name in ["other/redis:8", "ghcr.io/acme/redis:8", saved] {
            let selected = DeploymentImageInfo::External {
                registry_id: registry,
                image_tag: name.into(),
                resolved_digest: None,
            };
            let prepared = runtime
                .prepare_image(
                    f.platform_id,
                    &selected,
                    Some((registry, version)),
                    &CancellationToken::new(),
                )
                .await;
            if name == "redis:8" {
                assert_eq!(prepared.unwrap().docker_image_id, image);
            } else {
                assert!(matches!(
                    prepared,
                    Err(citadel_deployments::DeploymentError::Validation(_))
                ));
            }
        }
        let requests = requests.lock().await;
        let pulls: Vec<_> = requests.iter().filter(|r| r.starts_with("POST ")).collect();
        assert_eq!(pulls.len(), 1);
        assert!(
            pulls[0]
                .replace("%2F", "/")
                .replace("%3A", ":")
                .contains("fromImage=docker.io/acme/redis:8"),
            "{}",
            pulls[0]
        );
    }
    server.abort();
    f.docker_server.abort();
    std::fs::remove_file(socket).unwrap();
}
