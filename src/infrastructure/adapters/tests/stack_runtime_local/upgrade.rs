use super::*;
use sqlx::PgPool;

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster with CREATEDB and a Docker daemon"]
async fn compose_orphan_imported_before_0017_can_apply_and_delete_after_upgrade() {
    check_upgraded_import(false).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster with CREATEDB and a Docker daemon"]
async fn compose_orphan_replaced_after_upgrade_is_rejected() {
    check_upgraded_import(true).await;
}

async fn check_upgraded_import(replace_container: bool) {
    let mut url =
        url::Url::parse(&std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap()).unwrap();
    let admin = PgPool::connect(url.as_str()).await.unwrap();
    let database = format!("stack_upgrade_{}", Uuid::now_v7().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {database}")))
        .execute(&admin)
        .await
        .unwrap();
    url.set_path(&database);
    let pool = PgPool::connect(url.as_str()).await.unwrap();
    sqlx::raw_sql("CREATE TABLE citadel_schema_migrations (id text PRIMARY KEY, name text NOT NULL, checksum text NOT NULL, started_at timestamptz NOT NULL, completed_at timestamptz, failure text)")
        .execute(&pool).await.unwrap();
    let catalog: serde_json::Value =
        serde_json::from_str(citadel_database::MIGRATION_MANIFEST_JSON).unwrap();
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../database/generated");
    for migration in catalog["migrations"]
        .as_array()
        .unwrap()
        .iter()
        .take_while(|m| m["id"].as_str().unwrap() <= "0016")
    {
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
    MigrationRunner::migrate(url.as_str()).await.unwrap();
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
            Err(citadel_stacks::StackError::Conflict(_))
        ));
        assert!(matches!(
            f.runtime.delete(&deleting, &f.cancellation).await,
            Err(citadel_stacks::StackError::Conflict(_))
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
