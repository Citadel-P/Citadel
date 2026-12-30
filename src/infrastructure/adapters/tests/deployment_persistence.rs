use citadel_adapters::persistence::postgres::deployments::PostgresDeploymentRepository;
use citadel_database::MigrationRunner;
use citadel_deployments::{
    CreateDeployment, DeploymentError, DeploymentFilter, DeploymentImageInfo, DeploymentRepository,
    DeploymentSpec, DuplicateSource, PatchField, UpdateBehavior, UpdateDeploymentMetadata,
};
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_primitives::ActorId;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn deployment_sops_file_requires_binding_access_and_blocks_unbound_claims() {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let editor = ActorId::new(Uuid::now_v7());
    let platform = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',1,0,1048576,$2,0,'{"$type":"Docker"}','Online',0)"#)
        .bind(platform).bind(format!("sops-{platform}")).execute(&pool).await.unwrap();
    let created = store
        .create(
            ActorId::new(SYSTEM_ACTOR_ID),
            true,
            &CreateDeployment {
                name: format!("sops-{platform}"),
                platform_id: platform,
                description: None,
                spec: local_spec(None),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(editor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(gen_random_uuid(),$1,1,$2,0,0),(gen_random_uuid(),$1,2,$3,1,0)")
        .bind(editor.value()).bind(platform).bind(created.id).execute(&pool).await.unwrap();
    let mut spec = created.spec.clone();
    spec.sops = Some(citadel_deployments::DeploymentSops {
        path: "demo.enc.env".into(),
        revision: "v1".into(),
        credential_id: None,
        material_revision: None,
        content: None,
        sealed: "sealed-fixture".into(),
    });
    for administrator in [false, true] {
        assert!(matches!(
            store
                .update_config(
                    editor,
                    administrator,
                    created.id,
                    created.row_version,
                    &spec
                )
                .await,
            Err(DeploymentError::Forbidden)
        ));
    }
    sqlx::query(
        "UPDATE resourceaccesses SET specificpermissions=$3 WHERE actorid=$1 AND resourceid=$2",
    )
    .bind(editor.value())
    .bind(created.id)
    .bind(citadel_primitives::SpecificPermission::ResourceBindings as i32)
    .execute(&pool)
    .await
    .unwrap();
    let saved = store
        .update_config(editor, false, created.id, created.row_version, &spec)
        .await
        .unwrap();
    assert_eq!(saved.spec.sops, spec.sops);
    for limit in [None, Some(1)] {
        let filter = DeploymentFilter {
            platform_id: Some(platform),
            limit,
            ..Default::default()
        };
        let items = store.list_authorized(editor, false, &filter).await.unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].spec.needs_sops_credential());
        assert!(items[0].spec.sops.as_ref().unwrap().sealed.is_empty());
    }
    let system = ActorId::new(SYSTEM_ACTOR_ID);
    assert!(
        matches!(store.claim_apply(system, true, created.id).await, Err(DeploymentError::Validation(message)) if message.contains("Bindings"))
    );
    assert!(
        store
            .duplicate_draft(system, true, created.id)
            .await
            .unwrap()
            .draft
            .spec
            .sops
            .is_none()
    );
    store
        .update_config(editor, false, created.id, saved.row_version, &created.spec)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn deployment_crud_duplicate_acl_and_delete_are_transactional() {
    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let store = PostgresDeploymentRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let suffix = Uuid::now_v7().simple().to_string();
    let platform_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,'unix:///var/run/docker-swarm.sock','Local',1,0,1048576,$2,0,
                  '{"$type":"Docker"}'::json,'Online',0)"#,
    )
    .bind(platform_id)
    .bind(format!("workload-{suffix}"))
    .execute(&pool)
    .await
    .unwrap();
    let other_platform_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,'unix:///var/run/other-docker.sock','Local',1,0,1048576,$2,0,
                  '{"$type":"Docker"}'::json,'Online',0)"#,
    )
    .bind(other_platform_id)
    .bind(format!("workload-other-{suffix}"))
    .execute(&pool)
    .await
    .unwrap();
    let swarm_platform_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,'unix:///var/run/docker.sock','Local',1,0,1048576,$2,0,
                  '{"$type":"DockerSwarm"}'::json,'Online',0)"#,
    )
    .bind(swarm_platform_id)
    .bind(format!("workload-swarm-{suffix}"))
    .execute(&pool)
    .await
    .unwrap();
    let unsupported_name = format!("unsupported-{suffix}");
    let unsupported = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: unsupported_name.clone(),
                platform_id: swarm_platform_id,
                description: None,
                spec: local_spec(None),
                tag_ids: Vec::new(),
                duplicate_source: None,
            },
        )
        .await;
    assert!(matches!(unsupported, Err(DeploymentError::NotFound)));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deployments WHERE name=$1")
            .bind(&unsupported_name)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    let tag_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tags(id,name,normalizedname,color,createdbyactorid,createdat,updatedat) VALUES($1,$2,lower($2),'#112233',$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
    )
    .bind(tag_id)
    .bind(format!("workload-tag-{suffix}"))
    .bind(SYSTEM_ACTOR_ID)
    .execute(&pool)
    .await
    .unwrap();

    let mut command = CreateDeployment {
        name: format!("deployment-{suffix}"),
        platform_id,
        description: Some("created".to_owned()),
        spec: local_spec(Some("/srv/data:/data")),
        tag_ids: vec![tag_id, Uuid::now_v7()],
        duplicate_source: None,
    };
    assert!(matches!(
        store.create(actor, true, &command).await,
        Err(DeploymentError::Validation(_))
    ));
    command.tag_ids = vec![tag_id, tag_id];
    let created = store.create(actor, true, &command).await.unwrap();
    assert_eq!(
        created.status,
        citadel_deployments::DeploymentStatus::Created
    );
    assert_eq!(created.tags.len(), 1);
    for (tag_filter, matches) in [
        (created.tags[0].name.clone(), true),
        (tag_id.to_string(), false),
    ] {
        let tagged = store
            .list_authorized(
                actor,
                true,
                &DeploymentFilter {
                    tags: vec![tag_filter],
                    platform_id: None,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            tagged.into_iter().map(|row| row.id).collect::<Vec<_>>(),
            matches
                .then_some(created.id)
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
    assert!(
        store
            .list_authorized(
                actor,
                true,
                &DeploymentFilter {
                    tags: vec!["missing-tag".to_owned()],
                    platform_id: None,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        created
            .auto_update_state
            .as_ref()
            .unwrap()
            .last_checked_at
            .to_rfc3339(),
        "0001-01-01T00:00:00+00:00"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT autoupdatestate_lastcheckedat::text FROM deployments WHERE id=$1"
        )
        .bind(created.id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        "-infinity"
    );

    let image_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO images(id,containers,createdat,dockerimageid,name,platformid,size,tags) VALUES($1,0,CURRENT_TIMESTAMP,$2,$3,$4,1024,'[\"nginx:latest\"]'::json)",
    )
    .bind(image_id)
    .bind(format!("sha256:{suffix}"))
    .bind(format!("nginx-{suffix}"))
    .bind(platform_id)
    .execute(&pool)
    .await
    .unwrap();
    let expected_image_name = format!("nginx-{suffix}");
    let configured_local = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: format!("configured-local-{suffix}"),
                platform_id,
                description: None,
                spec: DeploymentSpec {
                    image: DeploymentImageInfo::Local {
                        image_id: image_id.to_string(),
                    },
                    ..local_spec(None)
                },
                tag_ids: Vec::new(),
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(configured_local.image_id, Some(image_id));
    assert_eq!(
        configured_local.image_name.as_deref(),
        Some(expected_image_name.as_str())
    );
    let unresolved_local = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: format!("unresolved-local-{suffix}"),
                platform_id,
                description: None,
                spec: local_spec(None),
                tag_ids: Vec::new(),
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(unresolved_local.image_id, None);
    assert_eq!(unresolved_local.image_name, None);
    let on_other_platform = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: format!("other-platform-{suffix}"),
                platform_id: other_platform_id,
                description: None,
                spec: local_spec(None),
                tag_ids: Vec::new(),
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let platform_filtered = store
        .list_authorized(
            actor,
            true,
            &DeploymentFilter {
                tags: Vec::new(),
                platform_id: Some(other_platform_id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(platform_filtered.len(), 1);
    assert_eq!(platform_filtered[0].id, on_other_platform.id);

    sqlx::query(
        "INSERT INTO resourcebindings(id,kind,name,resourceid,scope,value) VALUES($1,'Variable','TOKEN',$2,'Deployment','secret-reference')",
    )
    .bind(Uuid::now_v7())
    .bind(created.id)
    .execute(&pool)
    .await
    .unwrap();

    let draft = store
        .duplicate_draft(actor, true, created.id)
        .await
        .unwrap();
    assert_eq!(draft.warnings[0].code, "HOST_BIND_MOUNT");
    let duplicate = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: draft.draft.name,
                platform_id,
                description: draft.draft.description,
                spec: draft.draft.spec,
                tag_ids: draft.draft.tag_ids,
                duplicate_source: Some(DuplicateSource {
                    resource_type: "Deployment".to_owned(),
                    resource_id: created.id,
                    resource_name: "untrusted-name".to_owned(),
                }),
            },
        )
        .await
        .unwrap();
    let copied_bindings: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM resourcebindings WHERE scope='Deployment' AND resourceid=$1",
    )
    .bind(duplicate.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(copied_bindings, 1);
    assert!(
        store
            .duplicate_draft(actor, true, created.id)
            .await
            .unwrap()
            .draft
            .name
            .ends_with("-copy-2")
    );

    let next_spec = DeploymentSpec {
        ports: Some(vec!["8080:80".to_owned()]),
        ..duplicate.spec.clone()
    };
    let config_updated = store
        .update_config(actor, true, duplicate.id, duplicate.row_version, &next_spec)
        .await
        .unwrap();
    assert_eq!(config_updated.spec.ports, next_spec.ports);
    assert!(matches!(
        store
            .update_config(
                actor,
                true,
                duplicate.id,
                duplicate.row_version,
                &duplicate.spec,
            )
            .await,
        Err(DeploymentError::Conflict(_))
    ));

    let renamed = store
        .rename(actor, true, duplicate.id, &format!("renamed-{suffix}"))
        .await
        .unwrap();
    assert!(renamed.name.starts_with("renamed-"));
    let updated = store
        .update_metadata(
            actor,
            true,
            duplicate.id,
            &UpdateDeploymentMetadata {
                description: PatchField::Null,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.description, None);

    let reader = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    let inaccessible_name = format!("inaccessible-{suffix}");
    let inaccessible = store
        .create(
            ActorId::new(reader),
            false,
            &CreateDeployment {
                name: inaccessible_name.clone(),
                platform_id,
                description: None,
                spec: local_spec(None),
                tag_ids: Vec::new(),
                duplicate_source: None,
            },
        )
        .await;
    assert!(matches!(inaccessible, Err(DeploymentError::NotFound)));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deployments WHERE name=$1")
            .bind(&inaccessible_name)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    sqlx::query(
        "INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,1,0)",
    )
    .bind(Uuid::now_v7())
    .bind(reader)
    .bind(created.id)
    .execute(&pool)
    .await
    .unwrap();
    let authorized = store
        .list_authorized(ActorId::new(reader), false, &DeploymentFilter::default())
        .await
        .unwrap();
    let bounded = store
        .list_authorized(
            ActorId::new(reader),
            false,
            &DeploymentFilter {
                limit: Some(1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(bounded.len(), 1);
    assert_eq!(bounded[0].id, created.id);
    assert_eq!(authorized.len(), 1);
    assert_eq!(authorized[0].id, created.id);
    assert!(!authorized[0].effective_permission.allows(<citadel_deployments::permissions::WriteDeployment as citadel_primitives::PermissionPolicy>::REQUIREMENT));

    let team_member = Uuid::now_v7();
    let team_actor = Uuid::now_v7();
    let team_id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User'),($2,TRUE,'Team')")
        .bind(team_member)
        .bind(team_actor)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO teams(id,actorid,name) VALUES($1,$2,$3)")
        .bind(team_id)
        .bind(team_actor)
        .bind(format!("workload-team-{suffix}"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorteammemberships(memberactorid,teamid) VALUES($1,$2)")
        .bind(team_member)
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,1,0)",
    )
    .bind(Uuid::now_v7())
    .bind(team_actor)
    .bind(unresolved_local.id)
    .execute(&pool)
    .await
    .unwrap();
    let team_authorized = store
        .list_authorized(
            ActorId::new(team_member),
            false,
            &DeploymentFilter::default(),
        )
        .await
        .unwrap();
    assert_eq!(team_authorized.len(), 1);
    assert_eq!(team_authorized[0].id, unresolved_local.id);

    let processing_claims = store
        .claim_delete(actor, true, &[duplicate.id])
        .await
        .unwrap();
    assert!(matches!(
        store
            .rename(actor, true, duplicate.id, "blocked-rename")
            .await,
        Err(DeploymentError::Conflict(_))
    ));
    assert!(matches!(
        store
            .update_metadata(
                actor,
                true,
                duplicate.id,
                &UpdateDeploymentMetadata {
                    description: PatchField::Value("blocked".to_owned()),
                },
            )
            .await,
        Err(DeploymentError::Conflict(_))
    ));
    assert!(matches!(
        store
            .update_config(
                actor,
                true,
                duplicate.id,
                config_updated.row_version,
                &config_updated.spec,
            )
            .await,
        Err(DeploymentError::Conflict(_))
    ));
    store.release_delete(&processing_claims).await.unwrap();

    let claim_ids = [unresolved_local.id];
    let (first_claim, second_claim) = tokio::join!(
        store.claim_delete(actor, true, &claim_ids),
        store.claim_delete(actor, true, &claim_ids)
    );
    let concurrent_claims = match (first_claim, second_claim) {
        (Ok(claims), Err(DeploymentError::Conflict(_)))
        | (Err(DeploymentError::Conflict(_)), Ok(claims)) => claims,
        result => panic!("expected one deletion claim and one conflict, got {result:?}"),
    };
    store.release_delete(&concurrent_claims).await.unwrap();

    let concurrent_name = format!("concurrent-{suffix}");
    let first_input = CreateDeployment {
        name: concurrent_name.clone(),
        platform_id,
        description: None,
        spec: local_spec(None),
        tag_ids: Vec::new(),
        duplicate_source: None,
    };
    let second_input = first_input.clone();
    let (first_create, second_create) = tokio::join!(
        store.create(actor, true, &first_input),
        store.create(actor, true, &second_input)
    );
    let concurrently_created = match (first_create, second_create) {
        (Ok(created), Err(DeploymentError::Conflict(_)))
        | (Err(DeploymentError::Conflict(_)), Ok(created)) => created,
        result => panic!("expected one create and one name conflict, got {result:?}"),
    };

    let ids = vec![
        created.id,
        duplicate.id,
        configured_local.id,
        unresolved_local.id,
        on_other_platform.id,
        concurrently_created.id,
    ];
    sqlx::query("UPDATE resourceaccesses SET permissionlevel=4 WHERE actorid=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    let unauthorized_batch = store.claim_delete(ActorId::new(reader), false, &ids).await;
    assert!(matches!(
        unauthorized_batch,
        Err(DeploymentError::Forbidden)
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM deployments WHERE id=ANY($1::uuid[]) AND controlstate='Processing'"
        )
        .bind(&ids)
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    let claims = store.claim_delete(actor, true, &ids).await.unwrap();
    assert_eq!(claims.len(), ids.len());
    store.release_delete(&claims).await.unwrap();
    let claims = store.claim_delete(actor, true, &ids).await.unwrap();
    store.complete_delete(actor, &claims).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deployments WHERE id=ANY($1::uuid[])")
            .bind(&ids)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM resourcebindings WHERE resourceid=ANY($1::uuid[])"
        )
        .bind(&ids)
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM activityevents WHERE resourceid=ANY($1::uuid[]) AND eventtype='DeploymentDeleted'")
            .bind(&ids)
            .fetch_one(&pool)
            .await
            .unwrap(),
        ids.len() as i64
    );

    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(other_platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(swarm_platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tags WHERE id=$1")
        .bind(tag_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actorteammemberships WHERE teamid=$1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM teams WHERE id=$1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM actors WHERE id=ANY($1::uuid[])")
        .bind(vec![team_member, team_actor])
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

fn local_spec(volume: Option<&str>) -> DeploymentSpec {
    DeploymentSpec {
        image: DeploymentImageInfo::Local {
            image_id: "sha256:test".to_owned(),
        },
        update_behavior: UpdateBehavior::Disabled,
        life_cycle_spec: None,
        resource_spec: None,
        security_spec: None,
        labels: None,
        ports: None,
        volumes: volume.map(|value| vec![value.to_owned()]),
        networks: None,
        command: None,
        config_files: None,
        sops: None,
        environment_import: Vec::new(),
        environment_variables: None,
    }
}

mod workload_health_fixture;
#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn deployment_health_uses_current_owned_observations_and_authorized_reads() {
    use citadel_primitives::health::WorkloadHealthStatus as Health;
    let pool = workload_health_fixture::pool().await;
    let platform = workload_health_fixture::platform(&pool, false).await;
    let store = PostgresDeploymentRepository::new(pool.clone());
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let deployment = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: format!("health-{}", Uuid::now_v7()),
                platform_id: platform,
                description: None,
                spec: local_spec(None),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(deployment.probe_health.status, Health::NotRunning);
    sqlx::query("UPDATE deployments SET status='Healthy' WHERE id=$1")
        .bind(deployment.id)
        .execute(&pool)
        .await
        .unwrap();
    let id = workload_health_fixture::container(
        &pool,
        workload_health_fixture::Container {
            platform,
            docker_id: "current",
            node: None,
            owner: Some(deployment.id),
            stack: None,
            service: None,
            result: "Healthy",
        },
    )
    .await;
    sqlx::query(r#"UPDATE containers SET ports='{"80/tcp":[{"hostPort":"8080"}],"443/tcp":[]}' WHERE id=$1"#)
        .bind(id).execute(&pool).await.unwrap();
    let read = store
        .get_authorized(actor, true, deployment.id)
        .await
        .unwrap();
    assert_eq!(read.published_ports.bindings.len(), 1);
    assert_eq!(read.published_ports.bindings[0].host_port, 8080);
    assert_eq!(read.probe_health.status, Health::Healthy);
    assert_eq!(read.probe_health.members[0].container_id, Some(id));
    let other = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: format!("other-{}", Uuid::now_v7()),
                platform_id: platform,
                description: None,
                spec: local_spec(None),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let by_container = DeploymentFilter {
        platform_id: Some(platform),
        container_ids: Some(vec!["current".into()]),
        ..Default::default()
    };
    let by_resource = DeploymentFilter {
        resource_ids: Some(vec![deployment.id]),
        ..Default::default()
    };
    for filter in [by_container, by_resource] {
        let rows = store.list_authorized(actor, true, &filter).await.unwrap();
        assert_eq!(
            rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            [deployment.id]
        );
        assert!(
            store
                .list_authorized(ActorId::new(Uuid::nil()), false, &filter)
                .await
                .unwrap()
                .is_empty()
        );
    }
    // A container can disappear between a notification and its authorized read.
    let recovery = store
        .list_authorized(
            actor,
            true,
            &DeploymentFilter {
                platform_id: Some(platform),
                container_ids: Some(vec!["disappeared".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(recovery.iter().any(|r| r.id == other.id));

    assert!(
        store
            .get_authorized(ActorId::new(Uuid::nil()), false, deployment.id)
            .await
            .is_err()
    );
    sqlx::query(
        "UPDATE containers SET health=jsonb_set(health,'{result}','\"Unhealthy\"') WHERE id=$1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store
            .get_authorized(actor, true, deployment.id)
            .await
            .unwrap()
            .probe_health
            .status,
        Health::Unhealthy
    );
    use citadel_adapters::persistence::postgres::platforms::containers::repository::PostgresContainerRepository;
    use citadel_platforms::containers::{
        ContainerAction, ContainerRepository, ContainerSelectionKind,
    };
    use citadel_primitives::health::HealthAttention;
    let containers = PostgresContainerRepository::new(pool.clone());
    // An actual crash reconciles to Stopped without any stop intent.
    sqlx::query("UPDATE deployments SET status='Stopped' WHERE id=$1")
        .bind(deployment.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE containers SET state='Exited', health=health || '{\"exitCode\":1,\"startedAt\":\"2020-01-01T00:00:00Z\"}'::jsonb WHERE id=$1")
        .bind(id).execute(&pool).await.unwrap();
    assert!(
        store
            .get_authorized(actor, true, deployment.id)
            .await
            .unwrap()
            .probe_health
            .attention
            .contains(&HealthAttention::UnexpectedExit)
    );
    let stop = containers
        .claim_selection(
            actor,
            true,
            &[id],
            ContainerAction::Stop,
            ContainerSelectionKind::Containers,
        )
        .await
        .unwrap();
    containers
        .finish_committed(stop.operation_id)
        .await
        .unwrap();
    assert!(
        !store
            .get_authorized(actor, true, deployment.id)
            .await
            .unwrap()
            .probe_health
            .attention
            .contains(&HealthAttention::UnexpectedExit)
    );
    let start = containers
        .claim_selection(
            actor,
            true,
            &[id],
            ContainerAction::Start,
            ContainerSelectionKind::Containers,
        )
        .await
        .unwrap();
    containers
        .finish_committed(start.operation_id)
        .await
        .unwrap();
    assert!(
        store
            .get_authorized(actor, true, deployment.id)
            .await
            .unwrap()
            .probe_health
            .attention
            .contains(&HealthAttention::UnexpectedExit)
    );
    sqlx::query("DELETE FROM containers WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let read = store
        .get_authorized(actor, true, deployment.id)
        .await
        .unwrap();
    assert_eq!(read.probe_health.missing, Some(1));
    assert_ne!(read.probe_health.status, Health::Healthy);
}

#[tokio::test]
#[ignore = "requires CITADEL_WORKLOAD_DATABASE_URL"]
async fn deployment_file_import_is_atomic() {
    use citadel_adapters::persistence::postgres::deployments::bindings::PostgresDeploymentBindingResolver;
    use citadel_deployments::DeploymentBindingResolverPort;

    let database_url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL")
        .expect("CITADEL_WORKLOAD_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let protector = std::sync::Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    );
    let store = PostgresDeploymentRepository::new(pool.clone()).with_protector(protector.clone());
    let resolver = PostgresDeploymentBindingResolver::new(pool.clone(), protector).unwrap();
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let suffix = Uuid::now_v7().simple().to_string();
    let platform_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,'unix:///var/run/docker-swarm.sock','Local',1,0,1048576,$2,0,
                  '{"$type":"Docker"}'::json,'Online',0)"#,
    )
    .bind(platform_id)
    .bind(format!("workload-{suffix}"))
    .execute(&pool)
    .await
    .unwrap();

    let entry = |name: &str, secret| citadel_primitives::environment::EnvironmentImport {
        name: name.into(),
        value: if secret { "secret-sentinel" } else { "demo" }.into(),
        secret,
        inherited_revision: None,
    };
    let mut spec = local_spec(None);
    spec.environment_variables = Some(vec!["SITE".into(), "TOKEN".into()]);
    let binding_id = Uuid::now_v7();
    sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,value) VALUES($1,'Variable','CONFIG_GREETING','Global','hi')")
        .bind(binding_id).execute(&pool).await.unwrap();
    let inherited_revision = {
        use citadel_bindings::{BindingRepository, ResourceBindingScope};
        citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository::new(
            pool.clone(),
        )
        .get_bindings(ResourceBindingScope::Global, None)
        .await
        .unwrap()
        .entries
        .into_iter()
        .find(|r| r.name == "CONFIG_GREETING")
        .unwrap()
        .revision
    };
    let link = citadel_primitives::file_binding::FileBinding {
        name: "CONFIG_GREETING".into(),
        binding_id,
        scope: "Global".into(),
        kind: "Variable".into(),
        secret_ref: None,
        destinations: vec![],
    };
    spec.config_files = Some(vec![citadel_primitives::config_file::ConfigFile {
        bindings: Some(vec![link.clone()]),
        path: "app.conf".into(),
        target: "/etc/app.conf".into(),
        revision: None,
        content: Some("config-sentinel ${CONFIG_GREETING}".into()),
    }]);
    spec.environment_import = vec![entry("SITE", false), entry("TOKEN", true)];
    let mut shadow = spec.clone();
    shadow
        .environment_variables
        .as_mut()
        .unwrap()
        .push(link.name.clone());
    let mut imported = entry(&link.name, false);
    imported.inherited_revision = Some(inherited_revision);
    shadow.environment_import = vec![imported];
    let create = |spec| CreateDeployment {
        name: format!("import-{suffix}"),
        platform_id,
        description: None,
        spec,
        tag_ids: vec![],
        duplicate_source: None,
    };
    assert!(matches!(
        store.create(actor, true, &create(shadow.clone())).await,
        Err(citadel_deployments::DeploymentError::Conflict(_))
    ));
    for volume in [
        "/etc/app.conf/cache",
        "cache:/etc/app.conf:ro",
        "/host:/etc",
    ] {
        let mut overlap = spec.clone();
        overlap.volumes = Some(vec![volume.into()]);
        assert!(matches!(
            store.create(actor, true, &create(overlap)).await,
            Err(citadel_deployments::DeploymentError::Validation(_))
        ));
    }
    spec.volumes = Some(vec!["/etc/app.conf-cache".into()]);
    let created = store
        .create(
            actor,
            true,
            &CreateDeployment {
                name: format!("import-{suffix}"),
                platform_id,
                description: None,
                spec: spec.clone(),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let encrypted: String=sqlx::query_scalar("SELECT encryptedvalue FROM internalsecretvalues s JOIN resourcebindings b ON s.secretid=b.secretid WHERE b.resourceid=$1 AND b.name='TOKEN'").bind(created.id).fetch_one(&pool).await.unwrap();
    assert!(!encrypted.contains("secret-sentinel"));
    let persisted: String =
        sqlx::query_scalar("SELECT row_to_json(d)::text FROM deployments d WHERE id=$1")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!persisted.contains("secret-sentinel"));
    assert!(!persisted.contains("config-sentinel"));
    assert!(created.files_pending);
    let file = &created.spec.config_files.as_ref().unwrap()[0];
    assert!(file.revision.is_some());
    assert_eq!(
        file.content.as_deref(),
        Some("config-sentinel ${CONFIG_GREETING}")
    );
    assert_eq!(file.bindings.as_deref(), Some(std::slice::from_ref(&link)));
    shadow.config_files = None;
    assert!(matches!(
        store
            .update_config(actor, true, created.id, created.row_version, &shadow)
            .await,
        Err(citadel_deployments::DeploymentError::Conflict(_))
    ));
    spec.config_files = Some(vec![file.clone()]);
    spec.environment_variables
        .as_mut()
        .unwrap()
        .push("EXTRA".into());
    spec.environment_import = vec![entry("EXTRA", false), entry("TOKEN", true)];
    assert!(
        store
            .update_config(actor, true, created.id, created.row_version, &spec)
            .await
            .is_err()
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM resourcebindings WHERE resourceid=$1")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 2);

    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workloadconfigfiles WHERE deploymentid=$1")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    spec.environment_import.clear();
    spec.config_files = None;
    let saved = store
        .update_config(actor, true, created.id, created.row_version, &spec)
        .await
        .unwrap();
    assert_eq!(saved.spec.config_files.as_ref().unwrap()[0], *file);
    assert!(saved.files_pending);
    let claim = store.claim_apply(actor, true, created.id).await.unwrap();
    store
        .complete_apply(
            actor,
            &claim,
            &citadel_deployments::RuntimeDeploymentResult {
                docker_container_id: format!("container-{suffix}"),
                docker_image_id: "fixture".into(),
                state: citadel_deployments::RuntimeContainerState::Running,
                start_error: None,
            },
            None,
            &[],
        )
        .await
        .unwrap();
    let applied = store.get_authorized(actor, true, created.id).await.unwrap();
    assert!(!applied.files_pending);
    spec.config_files = Some(vec![]);
    let cleared = store
        .update_config(actor, true, created.id, applied.row_version, &spec)
        .await
        .unwrap();
    assert!(cleared.spec.config_files.is_none());
    assert!(cleared.files_pending);
    let mut version = cleared.row_version;
    for n in 0..3 {
        spec.config_files = Some(vec![citadel_primitives::config_file::ConfigFile {
            content: Some(format!("draft {n}")),
            revision: None,
            bindings: None,
            ..file.clone()
        }]);
        version = store
            .update_config(actor, true, created.id, version, &spec)
            .await
            .unwrap()
            .row_version;
    }
    let count: (i64,i64) = sqlx::query_as("SELECT count(*),count(*) FILTER(WHERE claimed) FROM workloadconfigfiles WHERE deploymentid=$1")
        .bind(created.id).fetch_one(&pool).await.unwrap();
    assert_eq!(count, (2, 1));

    // Re-import after deleting the workload bindings. A saved file must keep
    // its original source until the user explicitly confirms the replacement.
    let site_id = || {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM resourcebindings WHERE resourceid=$1 AND name='SITE'",
        )
        .bind(created.id)
        .fetch_one(&pool)
    };
    let mut site = citadel_primitives::file_binding::FileBinding {
        name: "SITE".into(),
        scope: "Deployment".into(),
        binding_id: site_id().await.unwrap(),
        ..link
    };
    spec.config_files = Some(vec![citadel_primitives::config_file::ConfigFile {
        content: Some("site=${SITE}".into()),
        bindings: Some(vec![site.clone()]),
        revision: None,
        ..file.clone()
    }]);
    let linked = store
        .update_config(actor, true, created.id, version, &spec)
        .await
        .unwrap();
    sqlx::query("DELETE FROM resourcebindings WHERE resourceid=$1")
        .bind(created.id)
        .execute(&pool)
        .await
        .unwrap();
    spec.config_files = None;
    spec.environment_import = vec![entry("SITE", false), entry("TOKEN", true)];
    let imported = store
        .update_config(actor, true, created.id, linked.row_version, &spec)
        .await
        .unwrap();
    assert_eq!(imported.spec.config_files, linked.spec.config_files);
    let replacement = site_id().await.unwrap();
    assert_ne!(replacement, site.binding_id);
    assert!(matches!(
        resolver
            .resolve(created.id, &[], std::slice::from_ref(&site), None)
            .await,
        Err(DeploymentError::Validation(_))
    ));

    site.binding_id = replacement;
    spec.environment_import.clear();
    spec.config_files = imported.spec.config_files.clone();
    spec.config_files.as_mut().unwrap()[0].bindings = Some(vec![site]);
    let confirmed = store
        .update_config(actor, true, created.id, imported.row_version, &spec)
        .await
        .unwrap();
    let file = &confirmed.spec.config_files.as_ref().unwrap()[0];
    assert_ne!(
        file.revision,
        linked.spec.config_files.as_ref().unwrap()[0].revision
    );
    resolver
        .resolve(created.id, &[], file.bindings.as_ref().unwrap(), None)
        .await
        .unwrap();

    let mut import = local_spec(None);
    import.environment_variables = Some(vec![link.name.clone()]);
    import.environment_import = vec![entry(&link.name, true)];
    let mut candidate = create(import);
    candidate.name = format!("second-{suffix}");
    assert!(matches!(
        store.create(actor, true, &candidate).await,
        Err(DeploymentError::Conflict(_))
    ));
    candidate.spec.environment_import[0].inherited_revision =
        shadow.environment_import[0].inherited_revision.clone();
    sqlx::query("UPDATE resourcebindings SET value='changed' WHERE id=$1")
        .bind(binding_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store.create(actor, true, &candidate).await,
        Err(DeploymentError::Conflict(_))
    ));
    use citadel_bindings::{BindingRepository, ResourceBindingScope};
    let bindings =
        citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository::new(
            pool.clone(),
        );
    candidate.spec.environment_import[0].inherited_revision = Some(
        bindings
            .get_bindings(ResourceBindingScope::Global, None)
            .await
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.id == binding_id)
            .unwrap()
            .revision,
    );
    let second = store.create(actor, true, &candidate).await.unwrap();
    let secret = bindings
        .get_bindings(ResourceBindingScope::Deployment, Some(second.id))
        .await
        .unwrap()
        .entries[0]
        .secret_id
        .unwrap();
    let claims = store.claim_delete(actor, true, &[second.id]).await.unwrap();
    store.complete_delete(actor, &claims).await.unwrap();
    let retained:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM secretdefinitions WHERE id=$1) OR EXISTS(SELECT FROM secretusegrants WHERE resourceid=$2)").bind(secret).bind(second.id).fetch_one(&pool).await.unwrap();
    assert!(!retained);
}
