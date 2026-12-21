use super::*;
use sqlx::PgPool;

// The released catalog ends at 0002. The recovery key is part of 0003.
const PRE_UPGRADE_MIGRATIONS: usize = 2;

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster with CREATEDB and a Docker daemon"]
async fn compose_imported_orphan_can_apply_and_delete_after_upgrade() {
    check_upgraded_import(false).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster with CREATEDB and a Docker daemon"]
async fn compose_orphan_replaced_after_upgrade_is_rejected() {
    check_upgraded_import(true).await;
}

async fn database_before_recovery_key() -> (String, PgPool, String, PgPool) {
    let mut url =
        url::Url::parse(&std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap()).unwrap();
    let admin = PgPool::connect(url.as_str()).await.unwrap();
    let database = format!("stack_upgrade_{}", Uuid::now_v7().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {database}")))
        .execute(&admin)
        .await
        .unwrap();
    url.set_path(&database);
    // This fixture reuses the same pool across migrations that change query result types.
    let options = url
        .as_str()
        .parse::<sqlx::postgres::PgConnectOptions>()
        .unwrap()
        .statement_cache_capacity(0);
    let pool = PgPool::connect_with(options).await.unwrap();
    sqlx::raw_sql("CREATE TABLE citadel_schema_migrations (id text PRIMARY KEY, name text NOT NULL, checksum text NOT NULL, started_at timestamptz NOT NULL, completed_at timestamptz, failure text)")
        .execute(&pool).await.unwrap();
    let catalog: serde_json::Value =
        serde_json::from_str(citadel_database::MIGRATION_MANIFEST_JSON).unwrap();
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../database/generated");
    for migration in &catalog["migrations"].as_array().unwrap()[..PRE_UPGRADE_MIGRATIONS] {
        let sql =
            std::fs::read_to_string(directory.join(migration["file"].as_str().unwrap())).unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO citadel_schema_migrations VALUES($1,$2,$3,now(),now(),NULL)")
            .bind(migration["id"].as_str().unwrap())
            .bind(migration["name"].as_str().unwrap())
            .bind(migration["sha256"].as_str().unwrap())
            .execute(&pool)
            .await
            .unwrap();
    }

    (url.to_string(), pool, database, admin)
}

async fn upgrade(f: &Fixture, url: &str) {
    // A configured policy must survive the upgrade, even when it differs from the default.
    sqlx::query("UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{mode}',to_jsonb('Evaluate'::text)) WHERE id=$1")
        .bind(f.platform_id).execute(&f.pool).await.unwrap();
    let result = MigrationRunner::migrate(url).await.unwrap();
    assert_eq!(result.already_applied, PRE_UPGRADE_MIGRATIONS);
    assert!(result.applied > 0);
    let mode: String =
        sqlx::query_scalar("SELECT workloadpolicy->>'mode' FROM platforms WHERE id=$1")
            .bind(f.platform_id)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(mode, "Evaluate");
    // Run the same ownership checks under enforcement as a fresh installation.
    f.enforce_policy().await;
}

async fn check_upgraded_import(replace_container: bool) {
    let (url, pool, database, admin) = database_before_recovery_key().await;
    let f = Fixture::with_pool("Docker", pool).await;
    let former = Uuid::now_v7();
    let directory = tempfile::tempdir().unwrap();
    let compose = directory.path().join("compose.yml");
    std::fs::write(&compose, format!("services:\n  web:\n    image: {}\n    network_mode: none\n    labels:\n      com.citadel.managed: 'true'\n      com.citadel.stack-id: '{former}'\n", f.image)).unwrap();
    let compose_command = || {
        let mut command = tokio::process::Command::new("docker");
        command
            .env_remove("DOCKER_CONTEXT")
            .env("DOCKER_HOST", f.docker.endpoint().docker_host().unwrap())
            .args(["compose", "-p", &f.project_name, "-f"])
            .arg(&compose);
        command
    };
    let created = compose_command().arg("create").output().await.unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let docker_id = f
        .docker
        .list_containers(true)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.labels.get("com.docker.compose.project") == Some(&f.project_name))
        .unwrap()
        .id;
    sqlx::query("INSERT INTO containers(id,platformid,stackid,stack,dockercontainerid,dockerimageid,name,state,created,updated,ports) VALUES($1,$2,$3,$4,$5,'fixture-image','web','exited',0,0,'{}')")
        .bind(Uuid::now_v7()).bind(f.platform_id).bind(f.stack_id).bind(&f.project_name).bind(&docker_id)
        .execute(&f.pool).await.unwrap();
    // The current baseline already records the imported identity at import time.
    sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,importedcontainers) VALUES($1,$2,$3,ARRAY[$4]::text[])")
        .bind(f.stack_id).bind(f.platform_id).bind(&f.project_name).bind(&docker_id)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE stacks SET name=$2,healthappliedspec=r.spec,healthappliedplatformid=r.platformid FROM stackreleases r WHERE stacks.id=$1 AND r.id=stacks.currentstackreleaseid")
        .bind(f.stack_id)
        .bind(format!("Display {}", f.stack_id))
        .execute(&f.pool)
        .await
        .unwrap();
    upgrade(&f, &url).await;
    let (restored, applied): (serde_json::Value, serde_json::Value) = sqlx::query_as(
        "SELECT r.spec,s.healthappliedspec FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid WHERE s.id=$1",
    )
    .bind(f.stack_id)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(applied, restored);
    assert_eq!(
        StackSpec::from_storage_value(restored)
            .unwrap()
            .common()
            .project_name
            .as_deref(),
        Some(f.project_name.as_str())
    );
    let held: (Option<Uuid>,Vec<String>) = sqlx::query_as("SELECT importedownerid,importedcontainers FROM stackswarmnamespacereservations WHERE stackid=$1")
        .bind(f.stack_id).fetch_one(&f.pool).await.unwrap();
    assert_eq!(held, (None, vec![docker_id.clone()]));

    let mut claim = f.claim();
    claim.spec.common_mut().destroy_before_deploy = true;
    let mut source = f.source();
    source.files[0]
        .content
        .extend_from_slice(b"    security_opt: [no-new-privileges:true]\n    cgroup: private\n");
    let deleting = StackDeletionClaim {
        platform_id: f.platform_id,
        stack_id: f.stack_id,
        platform_type: citadel_platforms::PlatformKind::Docker,
        project_name: f.project_name.clone(),
        platform_offline: false,
    };
    if replace_container {
        let recreate = compose_command()
            .args(["create", "--force-recreate"])
            .output()
            .await
            .unwrap();
        assert!(
            recreate.status.success(),
            "{}",
            String::from_utf8_lossy(&recreate.stderr)
        );
        assert!(matches!(
            f.runtime
                .apply(&claim, &source, &[], &f.cancellation, None)
                .await,
            Err(citadel_stacks::StackError::ProjectOwnership { .. })
        ));
        assert!(matches!(
            f.runtime.delete(&deleting, &f.cancellation).await,
            Err(citadel_stacks::StackError::ProjectOwnership { .. })
        ));
        assert!(
            f.docker
                .list_containers(true)
                .await
                .unwrap()
                .iter()
                .any(|c| c.id != docker_id
                    && c.labels.get("com.docker.compose.project") == Some(&f.project_name))
        );
        let cleanup = compose_command().arg("down").output().await.unwrap();
        assert!(cleanup.status.success());
    } else {
        let result = f
            .runtime
            .apply(&claim, &source, &[], &f.cancellation, None)
            .await
            .unwrap();
        assert_eq!(
            result.status,
            citadel_stacks::StackReleaseStatus::Healthy,
            "{:?}",
            result.messages
        );
        let confirmed: Uuid = sqlx::query_scalar(
            "SELECT importedownerid FROM stackswarmnamespacereservations WHERE stackid=$1",
        )
        .bind(f.stack_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(confirmed, former);
        f.runtime.delete(&deleting, &f.cancellation).await.unwrap();
        assert!(
            f.docker
                .list_containers(true)
                .await
                .unwrap()
                .iter()
                .all(|c| c.id != docker_id
                    && c.labels.get("com.docker.compose.project") != Some(&f.project_name))
        );
    }
    f.dispose().await;
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP DATABASE {database}")))
        .execute(&admin)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL with CREATEDB and a Swarm manager"]
async fn local_swarm_stale_import_recovers_only_the_recorded_service_after_upgrade() {
    for replace in [false, true] {
        let (url, pool, database, admin) = database_before_recovery_key().await;
        let f = Fixture::with_pool("DockerSwarm", pool).await;
        let name = format!("{}_web", f.project_name);
        let namespace = format!("com.docker.stack.namespace={}", f.project_name);
        let create = || async {
            let result = tokio::process::Command::new("docker")
                .env_remove("DOCKER_CONTEXT")
                .env("DOCKER_HOST", f.docker.endpoint().docker_host().unwrap())
                .args([
                    "service",
                    "create",
                    "--detach",
                    "--replicas",
                    "0",
                    "--name",
                    &name,
                    "--label",
                    &namespace,
                    &f.image,
                ])
                .output()
                .await
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        };
        let remove = |id: String| {
            let host = f.docker.endpoint().docker_host().unwrap();
            async move {
                let result = tokio::process::Command::new("docker")
                    .env_remove("DOCKER_CONTEXT")
                    .env("DOCKER_HOST", host)
                    .args(["service", "rm", &id])
                    .output()
                    .await
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        };
        let original = create().await;
        sqlx::query("INSERT INTO stackswarmnamespacereservations(stackid,platformid,namespace,importedservices) VALUES($1,$2,$3,ARRAY[$4]::text[])")
            .bind(f.stack_id).bind(f.platform_id).bind(&f.project_name).bind(&original).execute(&f.pool).await.unwrap();
        // The last observation is stale. Only the reserved service ID can be trusted.
        sqlx::query(
            "INSERT INTO swarmserviceprojections(
                platformid,dockerserviceid,name,image,mode,desiredtaskcount,runningtaskcount,
                ports,networkids,secretids,configids,labels,updatestate,versionindex,observedat,
                stackid,dockerstacknamespace,ownership,isstale)
             VALUES($1,$2,$3,$4,'Replicated',0,0,'[]','[]','[]','[]','{}','',1,now(),
                    $5,$6,'CitadelStack',true)",
        )
        .bind(f.platform_id)
        .bind(&original)
        .bind(&name)
        .bind(&f.image)
        .bind(f.stack_id)
        .bind(&f.project_name)
        .execute(&f.pool)
        .await
        .unwrap();
        upgrade(&f, &url).await;
        let replacement = if replace {
            remove(original.clone()).await;
            Some(create().await)
        } else {
            None
        };
        f.refresh_manager().await;
        let frozen: Vec<String> = sqlx::query_scalar(
            "SELECT importedservices FROM stackswarmnamespacereservations WHERE stackid=$1",
        )
        .bind(f.stack_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(frozen.as_slice(), std::slice::from_ref(&original));
        let mut source = f.source();
        source.files[0]
            .content
            .extend_from_slice(b"    deploy: {replicas: 0}\n");
        let applied = f
            .runtime
            .apply(&f.claim(), &source, &[], &f.cancellation, None)
            .await;
        let deleted = f
            .runtime
            .delete(
                &StackDeletionClaim {
                    stack_id: f.stack_id,
                    platform_id: f.platform_id,
                    platform_offline: false,
                    project_name: f.project_name.clone(),
                    platform_type: citadel_platforms::PlatformKind::DockerSwarm,
                },
                &f.cancellation,
            )
            .await;
        let live = f.docker.list_swarm_services().await.unwrap();
        if let Some(id) = replacement {
            assert!(matches!(
                applied,
                Err(citadel_stacks::StackError::ProjectOwnership { .. })
            ));
            assert!(matches!(
                deleted,
                Err(citadel_stacks::StackError::ProjectOwnership { .. })
            ));
            assert!(live.iter().any(|s| s.id == id));
            remove(id).await;
        } else {
            let result = applied.unwrap();
            assert_eq!(
                result.status,
                citadel_stacks::StackReleaseStatus::Healthy,
                "{:?}",
                result.messages
            );
            deleted.unwrap();
            assert!(live.iter().all(|s| s.id != original));
        }
        f.dispose().await;
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP DATABASE {database}")))
            .execute(&admin)
            .await
            .unwrap();
    }
}
