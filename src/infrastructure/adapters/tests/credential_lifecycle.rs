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
