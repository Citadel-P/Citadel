use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use citadel_adapters::{
    persistence::postgres::credentials::PostgresCredentialRepository,
    security::identity::crypto::AesGcmSecretProtector,
};
use citadel_credentials::{
    CreateCredential, CredentialError, CredentialProtector, CredentialService, Material, Method,
    Scope,
};
use citadel_database::MigrationRunner;
use citadel_primitives::ActorId;
use sqlx::PgPool;
use uuid::Uuid;
use zeroize::Zeroizing;

struct CountingProtector {
    inner: AesGcmSecretProtector,
    reads: AtomicUsize,
}

impl CredentialProtector for CountingProtector {
    fn protect(&self, value: &[u8]) -> Result<String, CredentialError> {
        CredentialProtector::protect(&self.inner, value)
    }
    fn unprotect(&self, value: &str) -> Result<Zeroizing<Vec<u8>>, CredentialError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        CredentialProtector::unprotect(&self.inner, value)
    }
}

impl citadel_bindings::SecretProtector for CountingProtector {
    fn protect(&self, value: &[u8]) -> Result<String, citadel_bindings::BindingError> {
        CredentialProtector::protect(self, value)
            .map_err(|_| citadel_bindings::BindingError::Credential)
    }
    fn unprotect(&self, value: &str) -> Result<Zeroizing<Vec<u8>>, citadel_bindings::BindingError> {
        CredentialProtector::unprotect(self, value)
            .map_err(|_| citadel_bindings::BindingError::Credential)
    }
}

async fn actor(pool: &PgPool, role: &str) -> ActorId {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO actorroles(actorid,roleid) SELECT $1,id FROM roles WHERE name=$2")
        .bind(id)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
    ActorId::new(id)
}

fn token(secret: &str) -> Material {
    Material {
        username: None,
        secret: secret.to_owned(),
    }
}

// Use real Git against a private, loopback-only dumb HTTP remote. The first
// provider request revokes the initiating actor while ls-remote is in flight.
struct PrivateRemote {
    origin: String,
    expected: Arc<std::sync::Mutex<String>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for PrivateRemote {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl PrivateRemote {
    async fn start(pool: PgPool, actor: ActorId) -> Self {
        use axum::{
            Router,
            http::{HeaderMap, StatusCode},
            routing::get,
        };
        use base64::{Engine, engine::general_purpose::STANDARD};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let expected = Arc::new(std::sync::Mutex::new(String::from("first-sentinel")));
        let secret = expected.clone();
        let requests = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route(
                "/team/{project}/info/refs",
                get(move |headers: HeaderMap| {
                    let auth = format!(
                        "Basic {}",
                        STANDARD.encode(format!("git:{}", secret.lock().unwrap()))
                    );
                    let pool = pool.clone();
                    let requests = requests.clone();
                    async move {
                        if headers.get("authorization").and_then(|v| v.to_str().ok())
                            != Some(auth.as_str())
                        {
                            return (StatusCode::UNAUTHORIZED, "");
                        }
                        if requests.fetch_add(1, Ordering::Relaxed) == 0 {
                            sqlx::query("DELETE FROM actorroles WHERE actorid=$1")
                                .bind(actor.value())
                                .execute(&pool)
                                .await
                                .unwrap();
                        }
                        (
                            StatusCode::OK,
                            "0123456789abcdef0123456789abcdef01234567\trefs/heads/main\n",
                        )
                    }
                }),
            )
            .route(
                "/team/{project}/HEAD",
                get(|| async { "ref: refs/heads/main\n" }),
            );
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            origin,
            expected,
            task,
        }
    }
}

#[tokio::test]
#[ignore = "requires a fresh disposable CITADEL_CREDENTIALS_DATABASE_URL"]
async fn shared_login_rotation_respects_grants_and_visible_usage() {
    let url = std::env::var("CITADEL_CREDENTIALS_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_credentials_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, "Admin").await;
    let operator = actor(&pool, "Operator").await;
    let viewer = actor(&pool, "Viewer").await;
    let restricted = actor(&pool, "").await;
    let remote = PrivateRemote::start(pool.clone(), operator).await;
    let protector = Arc::new(CountingProtector {
        inner: AesGcmSecretProtector::new(&[8; 32]).unwrap(),
        reads: AtomicUsize::new(0),
    });
    let service = Arc::new(CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        protector.clone(),
    ));
    use citadel_adapters::{
        filesystem::git_workspace::LocalGitWorkspace,
        persistence::postgres::git::repositories::PostgresGitRepositoryExecutionPersistence,
    };
    use citadel_git::{GitCli, GitRepositoryExecutionService};
    use std::time::Duration;
    let cache = tempfile::tempdir().unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    let execution = GitRepositoryExecutionService::new(
        Arc::new(PostgresGitRepositoryExecutionPersistence::new(pool.clone())),
        service.clone(),
        Arc::new(GitCli::new(
            Arc::new(citadel_processes::SystemProcess),
            Arc::new(LocalGitWorkspace::new(citadel_runtime::DynamicTasks::new(
                cancel.clone(),
            ))),
            Duration::from_secs(10),
        )),
        cache.path().to_owned(),
        Duration::from_secs(60),
    );
    let credential = service
        .create(
            operator,
            false,
            CreateCredential {
                name: "shared-login".into(),
                description: None,
                tag_ids: vec![],
                scope: Scope {
                    project: None,
                    environment: None,
                    config: None,
                    mount_path: None,
                    method: Method::Token,
                    destination: remote.origin.clone(),
                },
                material: token("first-sentinel"),
            },
        )
        .await
        .unwrap();
    let id = credential.id;
    let repos = [Uuid::now_v7(), Uuid::now_v7()];
    for repo in repos {
        sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,credentialid) VALUES($1,$2,'main',$1::uuid::text,'Unknown','Manual',$3,$4)")
            .bind(repo).bind(operator.value()).bind(format!("team/{repo}")).bind(id).execute(&pool).await.unwrap();
    }
    assert!(service.list(restricted, false).await.unwrap().is_empty());
    assert_eq!(
        service.get(viewer, false, id).await.unwrap().visible_uses,
        2
    );
    for (resource, kind, level) in [(id, 5, 4), (repos[0], 4, 1)] {
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,$3,$4,0)")
            .bind(restricted.value()).bind(resource).bind(kind).bind(level).execute(&pool).await.unwrap();
    }
    let visible = service.usage(restricted, false, id).await.unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, repos[0]);
    assert!(!visible[0].can_write);
    assert!(visible[0].supports_read_check);
    assert_eq!(
        service
            .get(restricted, false, id)
            .await
            .unwrap()
            .visible_uses,
        1
    );
    assert!(matches!(
        service.delete(restricted, &[id]).await,
        Err(CredentialError::Conflict(_))
    ));
    for caller in [operator, viewer, restricted] {
        assert!(matches!(
            service
                .replace(caller, false, id, 1, token("rejected-sentinel"))
                .await,
            Err(CredentialError::Denied)
        ));
    }
    assert!(
        service
            .resolve_git(id, "https://other.example.test/a")
            .await
            .is_err()
    );
    assert_eq!(protector.reads.load(Ordering::Relaxed), 0);
    for repo in repos {
        let (_, _, login) = service
            .resolve_git(id, &format!("team/{repo}"))
            .await
            .unwrap();
        assert!(login.secret == "first-sentinel");
    }
    let test = service
        .begin_test(admin, &credential, repos[0])
        .await
        .unwrap();
    service.record_test(test, true).await.unwrap();
    let pending = service
        .begin_test(operator, &credential, repos[0])
        .await
        .unwrap();
    sqlx::query("UPDATE gitrepositories SET credentialid=NULL WHERE id=$1")
        .bind(repos[0])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE gitrepositories SET credentialid=$2 WHERE id=$1")
        .bind(repos[0])
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        service.record_test(pending, true).await,
        Err(CredentialError::Conflict(_))
    ));
    let pending = service
        .begin_test(operator, &credential, repos[0])
        .await
        .unwrap();
    execution
        .check_credential(repos[0], id, &cancel)
        .await
        .unwrap();
    assert!(matches!(
        service.record_test(pending, true).await,
        Err(CredentialError::Denied)
    ));
    let rotated = service
        .begin_test(admin, &credential, repos[1])
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        service.replace(admin, false, id, 1, token("second-sentinel")),
        service.replace(admin, false, id, 1, token("third-sentinel"))
    );
    assert!(matches!(
        service.record_test(rotated, true).await,
        Err(CredentialError::Conflict(_))
    ));
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM activityevents WHERE resourceid=$1 AND info::text LIKE '%Read succeeded%'")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(
        recorded, 1,
        "stale checks must not leave a successful audit event"
    );
    let winner = match (a, b) {
        (Ok(_), Err(CredentialError::Conflict(_))) => "second-sentinel",
        (Err(CredentialError::Conflict(_)), Ok(_)) => "third-sentinel",
        _ => panic!("expected exactly one rotation to commit"),
    };
    assert_eq!(
        service
            .get(admin, false, id)
            .await
            .unwrap()
            .material_revision,
        2
    );
    for repo in repos {
        let (_, _, login) = service
            .resolve_git(id, &format!("team/{repo}"))
            .await
            .unwrap();
        assert!(login.secret == winner);
        *remote.expected.lock().unwrap() = winner.into();
        execution.check_credential(repo, id, &cancel).await.unwrap();
    }
    let leaked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM credentials c WHERE c::text LIKE '%sentinel%') OR EXISTS(SELECT FROM activityevents a WHERE a::text LIKE '%sentinel%') OR EXISTS(SELECT FROM gitrepositories r WHERE r::text LIKE '%sentinel%')").fetch_one(&pool).await.unwrap();
    assert!(!leaked);
    sqlx::query("UPDATE gitrepositories SET credentialid=NULL WHERE credentialid=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    service.delete(admin, &[id]).await.unwrap();
    assert!(matches!(
        service.get(admin, false, id).await,
        Err(CredentialError::NotFound)
    ));
    cancel.cancel();
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_CREDENTIALS_DATABASE_URL"]
async fn disabled_and_hidden_registries_still_protect_their_shared_login() {
    let url = std::env::var("CITADEL_CREDENTIALS_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_credentials_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, "Admin").await;
    let restricted = actor(&pool, "").await;
    let service = CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        Arc::new(AesGcmSecretProtector::new(&[8; 32]).unwrap()),
    );
    let login = service
        .create(
            admin,
            false,
            CreateCredential {
                name: "shared-publisher".into(),
                description: None,
                tag_ids: vec![],
                scope: Scope {
                    project: None,
                    environment: None,
                    config: None,
                    mount_path: None,
                    method: Method::GitHub,
                    destination: "ghcr.io".into(),
                },
                material: Material {
                    username: Some("release-bot".into()),
                    secret: "fixture-material".into(),
                },
            },
        )
        .await
        .unwrap();
    let active = Uuid::now_v7();
    let disabled = Uuid::now_v7();
    for (id, status) in [(active, "Active"), (disabled, "Disabled")] {
        sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status,credentialid)
            VALUES($1,json_build_object('$type','GitHub','nameSpace','example-org','ownerKind','Organization'),$2,$1::uuid::text,'ghcr.io',$3,$4)")
            .bind(id).bind(admin.value()).bind(status).bind(login.id).execute(&pool).await.unwrap();
    }
    let uses = service.usage(admin, false, login.id).await.unwrap();
    assert_eq!(uses.len(), 2);
    for usage in uses {
        assert!(usage.can_write);
        assert_eq!(usage.supports_read_check, usage.id == active);
    }
    assert!(service.begin_test(admin, &login, disabled).await.is_err());
    check_credential_tag_edit(&pool, &service, login.id, admin, restricted).await;
    for (resource, kind) in [(login.id, 5), (active, 3)] {
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,$3,4,0)")
            .bind(restricted.value()).bind(resource).bind(kind).execute(&pool).await.unwrap();
    }
    let visible = service.usage(restricted, false, login.id).await.unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, active);
    sqlx::query("UPDATE registries SET credentialid=NULL WHERE id=$1")
        .bind(active)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        service
            .get(restricted, false, login.id)
            .await
            .unwrap()
            .visible_uses,
        0
    );
    assert!(matches!(
        service.delete(restricted, &[login.id]).await,
        Err(CredentialError::Conflict(_))
    ));
    check_delete_after_attachment(&pool, admin, active, login.id).await;
}

async fn check_credential_tag_edit(
    pool: &PgPool,
    service: &CredentialService,
    login: Uuid,
    admin: ActorId,
    restricted: ActorId,
) {
    use citadel_adapters::persistence::postgres::tags::PostgresTagRepository;
    use citadel_tags::{NewTag, TagError, TagRepository, TaggableResourceType};

    let tags = PostgresTagRepository::new(pool.clone());
    let tag = tags
        .create_tag(
            admin,
            &NewTag {
                name: "shared-login-label".into(),
                color: "#112233".into(),
            },
        )
        .await
        .unwrap();
    let kind = TaggableResourceType::Credential;
    assert!(matches!(
        tags.replace_resource_tags(restricted, kind, login, &[tag.id])
            .await,
        Err(TagError::NotFound)
    ));
    assert!(matches!(
        tags.replace_resource_tags(admin, kind, login, &[Uuid::now_v7()])
            .await,
        Err(TagError::Validation(_))
    ));
    tags.replace_resource_tags(admin, kind, login, &[tag.id])
        .await
        .unwrap();
    let updated = service.get(admin, false, login).await.unwrap();
    assert_eq!(updated.tags[0].id, tag.id);
    assert_eq!((updated.row_version, updated.material_revision), (2, 1));
    let edits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND info::text LIKE '%Updated%'",
    )
    .bind(login)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(edits, 1);
}

// Hold an attachment uncommitted until deletion reaches the same Registry.
// The deletion activity must describe the association it actually removes.
async fn check_delete_after_attachment(pool: &PgPool, actor: ActorId, registry: Uuid, login: Uuid) {
    use citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository;
    use citadel_registries::RegistryRepository;
    use std::time::Duration;

    let repository = PostgresRegistryRepository::new(pool.clone());
    let mut tx = pool.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar(
        "UPDATE registries SET credentialid=$2 WHERE id=$1 RETURNING pg_backend_pid()",
    )
    .bind(registry)
    .bind(login)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let ids = [registry];
    let (deleted, ()) = tokio::join!(repository.delete_registries(actor, &ids), async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(pool)
            .await
            .unwrap() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("deletion must wait for the pending attachment");
        tx.commit().await.unwrap();
    });
    deleted.unwrap();
    let detached: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activityevents WHERE resourceid=$1 AND info::text LIKE '%Detached%'",
    )
    .bind(login)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(detached, 1);
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_CREDENTIALS_DATABASE_URL"]
async fn concurrent_attachment_and_deletion_cannot_both_commit() {
    use citadel_adapters::persistence::postgres::git::repositories::PostgresGitRepositoryPersistence;
    use citadel_git::{
        CreateGitRepository, GitRepositoryError, GitRepositoryPersistence, GitRepositorySyncMode,
    };

    let url = std::env::var("CITADEL_CREDENTIALS_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_credentials_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, "Admin").await;
    let service = CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        Arc::new(AesGcmSecretProtector::new(&[8; 32]).unwrap()),
    );
    let catalog = PostgresGitRepositoryPersistence::new(pool.clone());
    for iteration in 0..12 {
        let login = service
            .create(
                admin,
                false,
                CreateCredential {
                    name: format!("concurrent-login-{iteration}"),
                    description: None,
                    tag_ids: vec![],
                    scope: Scope {
                        project: None,
                        environment: None,
                        config: None,
                        mount_path: None,
                        method: Method::Token,
                        destination: "https://git.example.test".into(),
                    },
                    material: token("concurrent-sentinel"),
                },
            )
            .await
            .unwrap();
        let request = CreateGitRepository {
            name: format!("concurrent-project-{iteration}"),
            description: None,
            url: "team/project".into(),
            default_branch: "main".into(),
            credential_id: Some(login.id),
            sync_mode: GitRepositorySyncMode::Manual,
            sync_interval_minutes: None,
            webhook: None,
            on_clone: None,
            on_pull: None,
            tag_ids: vec![],
        };
        let ids = [login.id];
        let (attached, deleted) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(
                catalog.create_git_repository(admin, &request),
                service.delete(admin, &ids)
            )
        })
        .await
        .expect("credential attachment deadlocked with deletion");
        match (attached, deleted) {
            (Ok(repo), Err(CredentialError::Conflict(_))) => {
                let usage = service.usage(admin, false, login.id).await.unwrap();
                assert_eq!(usage.len(), 1);
                assert_eq!(usage[0].id, repo.id);
                sqlx::query("UPDATE gitrepositories SET credentialid=NULL WHERE id=$1")
                    .bind(repo.id)
                    .execute(&pool)
                    .await
                    .unwrap();
                service.delete(admin, &ids).await.unwrap();
            }
            (Err(GitRepositoryError::NotFound), Ok(())) => {
                let exists: bool =
                    sqlx::query_scalar("SELECT EXISTS(SELECT FROM gitrepositories WHERE name=$1)")
                        .bind(&request.name)
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                assert!(!exists);
            }
            _ => panic!("expected exactly one successful credential mutation"),
        }
    }
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_CREDENTIALS_DATABASE_URL"]
async fn material_rotation_wakes_only_affected_images_after_commit() {
    use citadel_adapters::persistence::postgres::platforms::image_updates::PostgresImageUpdateStore;
    use citadel_platforms::{
        image_update_store::ImageUpdateStore,
        image_updates::{ImageTagUpdate, ImageUpdateRegistry, ImageUpdateStatus},
    };
    use tokio::time::{Duration, timeout};
    let url = std::env::var("CITADEL_CREDENTIALS_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_credentials_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, "Admin").await.value();
    let [
        login,
        unused,
        first,
        second,
        platform,
        direct,
        observed,
        other,
    ] = std::array::from_fn(|_| Uuid::now_v7());
    for id in [login, unused] {
        sqlx::query("INSERT INTO credentials(id,name,usage,method,destination,protectedconfiguration,createdbyactorid) VALUES($1,$1::uuid::text,'Registry','Custom','registry.test','fixture',$2)")
            .bind(id).bind(admin).execute(&pool).await.unwrap();
    }
    for id in [first, second] {
        sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status,credentialid) VALUES($1,json_build_object('$type','Custom'),$2,$1::uuid::text,'registry.test','Active',$3)")
            .bind(id).bind(admin).bind(login).execute(&pool).await.unwrap();
    }
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'','Local',0,0,0,$1::uuid::text,0,'{"$type":"DockerStandalone"}','Online',0)"#)
        .bind(platform).execute(&pool).await.unwrap();
    let store = PostgresImageUpdateStore(pool.clone());
    let future = chrono::Utc::now() + chrono::Duration::hours(8);
    let generation: i64 =
        sqlx::query_scalar("SELECT generation FROM imageupdateregistrygeneration")
            .fetch_one(&pool)
            .await
            .unwrap();
    for id in [direct, observed, other] {
        sqlx::query(r#"INSERT INTO images(id,createdat,dockerimageid,name,platformid,registryid,tags) VALUES($1,now(),$1::uuid::text,'app',$2,$3,'["registry.test/app:latest"]')"#)
            .bind(id).bind(platform).bind((id==direct).then_some(first)).execute(&pool).await.unwrap();
    }
    let old = ImageUpdateRegistry {
        id: second,
        host: "registry.test".into(),
        namespace: None,
        revision: "1:1".into(),
    };
    let result = ImageTagUpdate {
        reference: "registry.test/app:latest".into(),
        registry_id: Some(second),
        status: ImageUpdateStatus::UpdateAvailable,
        reason: None,
        last_attempt_at: Some(chrono::Utc::now()),
        last_success_at: Some(chrono::Utc::now()),
        local_config_digest: None,
        remote_config_digest: None,
        remote_manifest_digest: None,
        is_stale: false,
    };
    assert!(
        store
            .save(platform, &observed.to_string(), &old, &result, false)
            .await
            .unwrap()
    );
    let before = store.candidates(Uuid::nil()).await.unwrap();
    for row in before.iter().filter(|row| row.platform == platform) {
        store
            .schedule(row.id, generation, row.check_revision, future)
            .await
            .unwrap();
    }
    assert!(
        store
            .candidates(Uuid::nil())
            .await
            .unwrap()
            .iter()
            .all(|row| row.platform != platform)
    );
    let mut listener = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .unwrap();
    listener.listen("citadel_schedules").await.unwrap();
    const ROTATE: &str = "UPDATE credentials SET materialrevision=materialrevision+1 WHERE id=$1";
    sqlx::query("UPDATE credentials SET description='edited' WHERE id=$1")
        .bind(login)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(ROTATE)
        .bind(unused)
        .execute(&pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(ROTATE)
        .bind(login)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(ROTATE)
        .bind(login)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        timeout(Duration::from_millis(100), listener.recv())
            .await
            .is_err()
    );
    tx.commit().await.unwrap();
    assert_eq!(
        timeout(Duration::from_secs(2), listener.recv())
            .await
            .unwrap()
            .unwrap()
            .payload(),
        "Image"
    );
    assert!(
        timeout(Duration::from_millis(100), listener.recv())
            .await
            .is_err()
    );
    for row in before
        .iter()
        .filter(|row| row.platform == platform && row.id != other)
    {
        store
            .schedule(row.id, generation, row.check_revision, future)
            .await
            .unwrap();
    }
    let due = store.candidates(Uuid::nil()).await.unwrap();
    let ids: std::collections::BTreeSet<_> = due
        .iter()
        .filter(|row| row.platform == platform)
        .map(|row| {
            assert_eq!(row.registry_generation, generation);
            row.id
        })
        .collect();
    assert_eq!(ids, [direct, observed].into());
    let current = ImageUpdateRegistry {
        revision: "1:2".into(),
        ..old.clone()
    };
    let updated = ImageTagUpdate {
        status: ImageUpdateStatus::UpToDate,
        last_attempt_at: Some(chrono::Utc::now()),
        ..result.clone()
    };
    assert!(
        store
            .save(platform, &observed.to_string(), &current, &updated, false)
            .await
            .unwrap()
    );
    let late = ImageTagUpdate {
        last_attempt_at: Some(chrono::Utc::now()),
        ..result
    };
    assert!(
        store
            .save(platform, &observed.to_string(), &old, &late, false)
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT registryrevision FROM imageupdateobservations WHERE imageid=$1"
        )
        .bind(observed)
        .fetch_one(&pool)
        .await
        .unwrap(),
        "1:2"
    );
}

#[tokio::test]
#[ignore = "requires a fresh disposable CITADEL_CREDENTIALS_DATABASE_URL"]
async fn provider_usage_groups_visible_consumers_and_never_treats_a_grant_as_a_workload() {
    use citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository;
    use citadel_bindings::BindingRepository;
    use citadel_credentials::CredentialRepository;

    let url = std::env::var("CITADEL_CREDENTIALS_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_credentials_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, "Admin").await;
    let reader = actor(&pool, "").await;
    let store = PostgresCredentialRepository::new(pool.clone());
    let [login, db, token, stack, other, inherited] = std::array::from_fn(|_| Uuid::now_v7());
    sqlx::query("INSERT INTO credentials(id,name,usage,method,destination,providerproject,providerconfig,protectedconfiguration,createdbyactorid)
        VALUES($1,'doppler-test','SecretProvider','Doppler','https://api.doppler.com','example','dev','fixture',$2)")
        .bind(login).bind(admin.value()).execute(&pool).await.unwrap();
    for (id, name) in [(stack, "shop"), (other, "private"), (inherited, "worker")] {
        sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,$2,$3,'WebEditor','{}','{}')")
            .bind(id).bind(name).bind(admin.value()).execute(&pool).await.unwrap();
    }
    for (id, name) in [(db, "DB_PASSWORD"), (token, "API_TOKEN")] {
        sqlx::query("INSERT INTO secretdefinitions(id,name,providertype,credentialid,externalkey) VALUES($1,$2,'Doppler',$3,'provider-key')")
            .bind(id).bind(name).bind(login).execute(&pool).await.unwrap();
    }
    for (target, secret, name) in [
        (stack, db, "DB_PASSWORD"),
        (stack, token, "API_TOKEN"),
        (other, db, "DB_PASSWORD"),
    ] {
        sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Stack',$2)")
            .bind(secret)
            .bind(target)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,resourceid,secretid,secretdeliverymode) VALUES(gen_random_uuid(),'Secret',$1,'Stack',$2,$3,'EnvironmentVariable')")
            .bind(name).bind(target).bind(secret).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global',$2)")
        .bind(token)
        .bind(Uuid::nil())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE stacks SET lastappliedbindings=$1 WHERE id=$2")
        .bind(serde_json::json!({"API_TOKEN":{"source":{"secret":token}}}))
        .bind(inherited)
        .execute(&pool)
        .await
        .unwrap();

    let usage = store.usage(admin, true, login).await.unwrap();
    assert_eq!(usage.len(), 4);
    let bindings = PostgresBindingRepository::new(pool.clone());
    let scoped = bindings.global_usage(admin, Some(inherited)).await.unwrap();
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].secret_id, Some(token));
    assert_eq!(scoped[0].resource_id, inherited);
    assert!(
        usage
            .iter()
            .any(|u| u.resource_type == "Global" && u.secret_names == ["API_TOKEN"])
    );
    assert!(
        usage
            .iter()
            .any(|u| u.id == inherited && u.secret_names == ["API_TOKEN"])
    );
    for (id, kind, permissions) in [
        (login, 5, 0),
        (stack, 2, 32),
        (other, 2, 0),
        (inherited, 2, 32),
    ] {
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,$3,1,$4)")
            .bind(reader.value()).bind(id).bind(kind).bind(permissions).execute(&pool).await.unwrap();
    }
    let visible = store.usage(reader, false, login).await.unwrap();
    assert_eq!(visible.len(), 1);
    assert!(
        bindings
            .global_usage(reader, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(visible[0].id, stack);
    assert_eq!(visible[0].name, "shop");
    assert_eq!(visible[0].secret_names, ["API_TOKEN", "DB_PASSWORD"]);
    assert!(!visible[0].supports_read_check);
    let before = store
        .list(reader, false, None)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(before.visible_uses, 1);
    assert!(before.usage_revision.is_some());
    for (id, changed) in [(other, false), (stack, true)] {
        sqlx::query("UPDATE stacks SET name=name||'-renamed' WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let after = store.list(reader, false, Some(login)).await.unwrap();
        assert_eq!(after[0].visible_uses, 1);
        assert_eq!(after[0].usage_revision != before.usage_revision, changed);
    }
    sqlx::query("DELETE FROM resourcebindings WHERE resourceid=$1")
        .bind(stack)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.usage(reader, false, login).await.unwrap().is_empty());
    assert_eq!(
        store.list(reader, false, Some(login)).await.unwrap()[0].visible_uses,
        0
    );

    // Build and backup secrets require target Write. Archived resources are
    // retained for recovery but have no active configuration page.
    let [build, backup, platform, repo] = std::array::from_fn(|_| Uuid::now_v7());
    sqlx::query(r#"INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,'','Local',0,0,0,'local',0,'{"$type":"DockerStandalone"}','Online',0)"#)
        .bind(platform).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO gitrepositories(id,name,createdbyactorid,defaultbranch,url,status) VALUES($1,'repo',$2,'main','https://fixture.invalid/git','Healthy')")
        .bind(repo).bind(admin.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO buildprojects(id,name,normalizedname,createdbyactorid,gitrepositoryid,branch,imagerepository,platformid,buildsecrets)
        VALUES($1,'build','BUILD',$2,$3,'main','fixture/image',$4,$5)")
        .bind(build).bind(admin.value()).bind(repo).bind(platform)
        .bind(serde_json::json!([{"secretId":db}])).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO backuprepositories(id,name,normalizedname,createdbyactorid,passwordsecretid,spec,status,type)
        VALUES($1,'backup','BACKUP',$2,$3,'{}','Ready','Local')")
        .bind(backup).bind(admin.value()).bind(db).execute(&pool).await.unwrap();
    for (id, scope, kind) in [(build, "Build", 18), (backup, "BackupRepository", 15)] {
        sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,$2,$3)")
            .bind(db)
            .bind(scope)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,$3,1,0)")
            .bind(reader.value()).bind(id).bind(kind).execute(&pool).await.unwrap();
    }
    assert!(store.usage(reader, false, login).await.unwrap().is_empty());
    sqlx::query("UPDATE resourceaccesses SET permissionlevel=2 WHERE actorid=$1 AND resourcetype IN (15,18)")
        .bind(reader.value()).execute(&pool).await.unwrap();
    let uses = store.usage(reader, false, login).await.unwrap();
    assert_eq!(uses.len(), 2);
    assert_eq!((uses[0].id, uses[1].id), (backup, build));
    sqlx::raw_sql(
        "UPDATE backuprepositories SET archivedat=now(); UPDATE buildprojects SET archivedat=now()",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(store.usage(reader, false, login).await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires a disposable CITADEL_CREDENTIALS_DATABASE_URL"]
async fn scoped_age_credential_tracks_active_stack_and_rechecks_rotation_and_access() {
    use citadel_adapters::persistence::postgres::bindings::secret_resolver::PostgresSecretValueResolver;
    use citadel_bindings::secret_providers::{FileDecryptionError, FileDecryptor};
    use citadel_bindings::sops::{SopsResolver, SopsSource};
    use citadel_primitives::SpecificPermission;
    use futures_util::future::BoxFuture;
    use tokio_util::sync::CancellationToken;

    let url = std::env::var("CITADEL_CREDENTIALS_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_credentials_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let admin = actor(&pool, "Admin").await;
    let restricted = actor(&pool, "").await;
    let protector = Arc::new(CountingProtector {
        inner: AesGcmSecretProtector::new(&[8; 32]).unwrap(),
        reads: AtomicUsize::new(0),
    });
    let service = CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        protector.clone(),
    );
    let mut providers = citadel_adapters::connectors::secret_readers().unwrap();
    providers.sops = Arc::new(Fixture);
    let resolver =
        PostgresSecretValueResolver::with_readers(pool.clone(), protector.clone(), providers);
    fn identity(seed: u8) -> String {
        bech32::encode::<bech32::Bech32>(
            bech32::Hrp::parse("AGE-SECRET-KEY-").unwrap(),
            &[seed; 32],
        )
        .unwrap()
        .to_ascii_uppercase()
    }
    // Exercise the same interface as production without returning the private key to the caller.
    struct Fixture;
    impl FileDecryptor for Fixture {
        fn decrypt<'a>(
            &'a self,
            key: &'a str,
            documents: Vec<&'a [u8]>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<Vec<Vec<u8>>, FileDecryptionError>> {
            Box::pin(async move {
                assert_eq!(documents.len(), 1);
                assert!(key == identity(documents[0][0]));
                Ok(vec![b"RESULT=ok".to_vec()])
            })
        }
    }
    let platform = Uuid::now_v7();
    let destination = SopsSource::WebEditor(platform);
    let request = || CreateCredential {
        name: "age-scope".into(),
        description: None,
        tag_ids: vec![],
        scope: Scope {
            project: None,
            environment: None,
            config: None,
            mount_path: None,
            method: Method::SopsAge,
            destination: String::new(),
        },
        material: token(&identity(7)),
    };
    let cred = service.create(admin, true, request()).await.unwrap();
    let id = cred.id;
    let cancel = CancellationToken::new();
    let open = async |actor, source: &SopsSource, seed: u8| {
        resolver
            .open(actor, id, source, vec![&[seed]], &cancel)
            .await
    };
    assert!(cred.scope.destination.is_empty());
    assert!(open(Some(admin), &destination, 7).await.is_err());
    sqlx::query(r#"INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,volumecount,platformdescriptor,status) VALUES($1,'sops-credential','age-test','Local',1,0,1024,0,0,'{"$type":"Docker"}','Online')"#).bind(platform).execute(&pool).await.unwrap();
    assert!(service.begin_test(admin, &cred, platform).await.is_err());
    assert!(service.resolve_git(id, "team/repo").await.is_err());
    assert!(
        open(Some(admin), &SopsSource::Git(platform), 7)
            .await
            .is_err()
    );
    let caller = Some(restricted);
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,5,2,$3)")
        .bind(restricted.value()).bind(id).bind(SpecificPermission::Use as i32).execute(&pool).await.unwrap();
    assert!(open(caller, &destination, 7).await.is_err());
    assert_eq!(protector.reads.load(Ordering::Relaxed), 0);
    sqlx::query("UPDATE resourceaccesses SET permissionlevel=4 WHERE actorid=$1 AND resourceid=$2")
        .bind(restricted.value())
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    // Credential Execute + Use alone does not grant access to the Stack source.
    assert!(open(caller, &destination, 7).await.is_err());
    assert_eq!(protector.reads.load(Ordering::Relaxed), 0);
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,0,1,0)")
        .bind(restricted.value()).bind(platform).execute(&pool).await.unwrap();
    assert_eq!(
        open(caller, &SopsSource::SwarmService(platform), 7)
            .await
            .unwrap()
            .0,
        [b"RESULT=ok".to_vec()]
    );
    let (files, revision) = open(caller, &destination, 7).await.unwrap();
    assert_eq!(files, [b"RESULT=ok".to_vec()]);
    let second = Uuid::now_v7();
    sqlx::query(r#"INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,volumecount,platformdescriptor,status) VALUES($1,'sops-second','second-host','Local',1,0,1024,0,0,'{"$type":"Docker"}','Online')"#).bind(second).execute(&pool).await.unwrap();
    let other = SopsSource::WebEditor(second);
    assert!(open(caller, &other, 7).await.is_err());
    assert_eq!(open(Some(admin), &other, 7).await.unwrap().1, revision);
    resolver
        .verify(caller, id, &destination, revision)
        .await
        .unwrap();
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'age-test',$2,'WebEditor','{}','{}')")
        .bind(stack).bind(admin.value()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,$4,$5,'Healthy','1')")
        .bind(release).bind(admin.value()).bind(platform).bind(serde_json::json!({"Sops":{"CredentialId":id}})).bind(stack).execute(&pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$2 WHERE id=$1")
        .bind(stack)
        .bind(release)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        service
            .usage(restricted, false, id)
            .await
            .unwrap()
            .is_empty()
    );
    let usage = service.usage(admin, true, id).await.unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].id, stack);
    assert!(!usage[0].supports_read_check);
    assert!(matches!(
        service.delete(restricted, &[id]).await,
        Err(CredentialError::Conflict(_))
    ));
    service
        .replace(admin, true, id, cred.row_version, token(&identity(8)))
        .await
        .unwrap();
    assert!(
        resolver
            .verify(caller, id, &destination, revision)
            .await
            .is_err()
    );
    let (_, new_revision) = open(None, &destination, 8).await.unwrap();
    assert!(new_revision > revision);
    resolver
        .verify(caller, id, &destination, new_revision)
        .await
        .unwrap();
    sqlx::query("DELETE FROM resourceaccesses WHERE actorid=$1 AND resourceid=$2")
        .bind(restricted.value())
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        resolver
            .verify(caller, id, &destination, new_revision)
            .await
            .is_err()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,0,1,0)")
        .bind(restricted.value()).bind(platform).execute(&pool).await.unwrap();
    sqlx::query(
        "UPDATE resourceaccesses SET specificpermissions=0 WHERE actorid=$1 AND resourceid=$2",
    )
    .bind(restricted.value())
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        resolver
            .verify(caller, id, &destination, new_revision)
            .await
            .is_err()
    );
    sqlx::query("UPDATE stacks SET currentstackreleaseid=NULL WHERE id=$1")
        .bind(stack)
        .execute(&pool)
        .await
        .unwrap();

    // A Deployment's saved binding also protects the identity from deletion.
    // Visibility requires permission to read the workload's bindings.
    let deployment = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO deployments(id,name,platformid,status,createdat,createdbyactorid,spec,autoupdatestate_lastcheckedat,autoupdatestate_status,controlstate,rowversion)
         VALUES($1,'sops-deployment',$2,'Created',now(),$3,$4,'-infinity','Unknown','Idle',0)",
    )
    .bind(deployment)
    .bind(platform)
    .bind(admin.value())
    .bind(serde_json::json!({"Sops":{"CredentialId":id}}))
    .execute(&pool)
    .await
    .unwrap();
    let usage = service.usage(admin, true, id).await.unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].id, deployment);
    assert!(!usage[0].supports_read_check);
    assert!(matches!(
        service.delete(admin, &[id]).await,
        Err(CredentialError::Conflict(_))
    ));
    assert!(
        service
            .usage(restricted, false, id)
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,1,1,$3)")
        .bind(restricted.value()).bind(deployment).bind(SpecificPermission::ResourceBindings as i32)
        .execute(&pool).await.unwrap();
    assert_eq!(
        service.usage(restricted, false, id).await.unwrap()[0].id,
        deployment
    );
    sqlx::query("UPDATE deployments SET lastappliedspec=spec,spec='{}' WHERE id=$1")
        .bind(deployment)
        .execute(&pool)
        .await
        .unwrap();
    let swarm = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,spec,desiredspechash,health,synchronizationstate,updatedat)
         VALUES($1,'sops-service','sops-service',$2,$3,$4,'fixture','Created','NeverApplied',now())",
    )
    .bind(swarm)
    .bind(platform)
    .bind(admin.value())
    .bind(serde_json::json!({"Sops":{"CredentialId":id}}))
    .execute(&pool)
    .await
    .unwrap();
    let usage = service.usage(admin, true, id).await.unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].id, swarm);
    assert!(!usage[0].supports_read_check);
    assert!(
        service
            .usage(restricted, false, id)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        service.delete(admin, &[id]).await,
        Err(CredentialError::Conflict(_))
    ));
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions) VALUES(gen_random_uuid(),$1,$2,20,1,$3)")
        .bind(restricted.value()).bind(swarm).bind(SpecificPermission::ResourceBindings as i32)
        .execute(&pool).await.unwrap();
    assert_eq!(
        service.usage(restricted, false, id).await.unwrap()[0].id,
        swarm
    );
    sqlx::query("UPDATE swarmservices SET lastappliedspec=spec,spec='{}' WHERE id=$1")
        .bind(swarm)
        .execute(&pool)
        .await
        .unwrap();
    service.delete(admin, &[id]).await.unwrap();
    assert!(open(None, &destination, 8).await.is_err());
}
