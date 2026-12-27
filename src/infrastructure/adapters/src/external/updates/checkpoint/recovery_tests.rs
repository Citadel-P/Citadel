use super::{tests::Fixture, *};
use crate::{
    external::backups::system_recovery::CitadelSystemRestoreOptions,
    persistence::postgres::{job_lease::CoreJobLease, updates::check_startup_updates},
    security::identity::crypto::AesGcmSecretProtector,
};
use citadel_updates::*;
use sqlx::postgres::PgPoolOptions;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires two fresh disposable CITADEL_CHECKPOINT_DATABASE_URL/CITADEL_CHECKPOINT_TARGET_DATABASE_URL and PostgreSQL 19 tools"]
async fn restores_checkpoint_and_releases_only_the_verified_fresh_database() {
    let source_url = std::env::var("CITADEL_CHECKPOINT_DATABASE_URL").unwrap();
    let target_url = std::env::var("CITADEL_CHECKPOINT_TARGET_DATABASE_URL").unwrap();
    for url in [&source_url, &target_url] {
        assert!(
            url::Url::parse(url)
                .unwrap()
                .path()
                .starts_with("/citadel_update_test_")
        );
    }
    assert_ne!(source_url, target_url);
    let source = PgPoolOptions::new()
        .max_connections(3)
        .connect(&source_url)
        .await
        .unwrap();
    let target = PgPoolOptions::new()
        .max_connections(3)
        .connect(&target_url)
        .await
        .unwrap();
    for pool in [&source, &target] {
        crate::persistence::postgres::updates::require_empty_restore_database(pool)
            .await
            .unwrap();
    }
    citadel_database::MigrationRunner::migrate(&source_url)
        .await
        .unwrap();
    let instance = Uuid::now_v7();
    let mut f = Fixture::new(instance);
    f.operation.plan.source.catalog_sha256 =
        citadel_database::MigrationRunner::catalog_sha256().unwrap();
    f.operation.plan.target.catalog_sha256 = f.operation.plan.source.catalog_sha256.clone();
    let mut journal = f.state.journal(f.operation.id).unwrap();
    for entry in &mut journal.history {
        entry.plan = f.operation.plan.clone();
    }
    journal.operation = f.operation.clone();
    f.state.save(&journal).unwrap();
    let draining = journal.history[1].clone();
    let actor = draining.actor_id.value();
    let user = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,TRUE,'User')")
        .bind(actor)
        .execute(&source)
        .await
        .unwrap();
    sqlx::query("INSERT INTO users(id,actorid,createdat,createdbyactorid,email,name,password) VALUES($1,$2,now(),$3,'restore@example.test','restore',NULL)")
        .bind(user).bind(actor).bind(citadel_identity::SYSTEM_ACTOR_ID).execute(&source).await.unwrap();
    sqlx::query("INSERT INTO citadelinstanceidentity(id,instanceid,createdat) VALUES(1,$1,now())")
        .bind(instance)
        .execute(&source)
        .await
        .unwrap();
    sqlx::query("UPDATE instancesetupstates SET initializedat=now(),initialadministratoractorid=$1 WHERE id=1").bind(actor).execute(&source).await.unwrap();
    sqlx::query("INSERT INTO instanceupdates(id,instanceid,actorid,idempotencykey,revision,operation) VALUES($1,$2,$3,$4,1,$5)")
        .bind(draining.id).bind(instance).bind(actor).bind(draining.idempotency_key).bind(sqlx::types::Json(&draining)).execute(&source).await.unwrap();
    crate::persistence::postgres::identity::mfa::store::PostgresMfaStore::new(source.clone())
        .recovery_codes(&AesGcmSecretProtector::new(&[7; 32]).unwrap())
        .await
        .unwrap();
    let envelope = AesGcmSecretProtector::new(&[7; 32])
        .unwrap()
        .protect(b"retained credential")
        .unwrap();
    sqlx::query("INSERT INTO mfasetupsessions(id,createdat,expiresat,protectedtotpsecret,userid) VALUES($1,now(),now()+interval '1 hour',$2,$3)")
        .bind(Uuid::now_v7()).bind(envelope).bind(user).execute(&source).await.unwrap();
    let login = seed_credentials(&source, actor).await;
    let host = seed_host_link(&source, actor).await;
    let token = CancellationToken::new();
    // Post-restore validation and the outcome write are atomic. Exercise the
    // same restored source rows without allowing these rejected attempts to
    // release ownership or create a misleading Activity.
    let lease = CoreJobLease::acquire(&source_url).await.unwrap();
    let finish = crate::persistence::postgres::updates::finish_checkpoint_restore;
    assert!(
        finish(&source, &f.operation, &[8; 32], &token)
            .await
            .is_err()
    );
    let original: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(login)
            .fetch_one(&source)
            .await
            .unwrap();
    sqlx::query("UPDATE credentials SET protectedconfiguration=(SELECT protectedconfiguration FROM credentials WHERE id<>$1 ORDER BY id LIMIT 1) WHERE id=$1")
        .bind(login).execute(&source).await.unwrap();
    assert!(
        finish(&source, &f.operation, &[7; 32], &token)
            .await
            .is_err()
    );
    sqlx::query("UPDATE credentials SET protectedconfiguration=$2 WHERE id=$1")
        .bind(login)
        .bind(original)
        .execute(&source)
        .await
        .unwrap();
    // A retained revision must be readable even when all other credentials are valid.
    let stack = Uuid::now_v7();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'restore-stack',$2,'WebEditor','{}','{}')")
        .bind(stack).bind(actor).execute(&source).await.unwrap();
    let content = AesGcmSecretProtector::new(&[7; 32])
        .unwrap()
        .protect(b"retained configuration")
        .unwrap();
    sqlx::query("INSERT INTO stackfilerevisions(stackid,id,kind,encryptedcontent,createdbyactorid,encryptedbindings)
                 VALUES($1,$2,'Config',$3,$4,'unreadable-bindings')")
        .bind(stack).bind(Uuid::now_v7()).bind(content).bind(actor)
        .execute(&source).await.unwrap();
    let error = finish(&source, &f.operation, &[7; 32], &token)
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("unreadable-bindings"));
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        finish(&source, &f.operation, &[7; 32], &cancelled).await,
        Err(UpdateError::Cancelled)
    ));
    let repaired = sqlx::query("UPDATE stackfilerevisions SET encryptedbindings=NULL WHERE stackid=$1 AND encryptedbindings='unreadable-bindings'")
        .bind(stack).execute(&source).await.unwrap();
    assert_eq!(repaired.rows_affected(), 1);
    assert!(matches!(
        finish(&source, &f.operation, &[7; 32], &cancelled).await,
        Err(UpdateError::Cancelled)
    ));
    // A readable baseline must never conceal a corrupt recovery journal.
    sqlx::query("UPDATE hoststackattempts SET sealedjournal='damaged-journal' WHERE id=$1")
        .bind(host)
        .execute(&source)
        .await
        .unwrap();
    let damaged = finish(&source, &f.operation, &[7; 32], &token)
        .await
        .unwrap_err();
    assert!(matches!(damaged, UpdateError::Unavailable(_)));
    assert!(!damaged.to_string().contains("damaged-journal"));
    sqlx::query("UPDATE hoststackattempts SET sealedjournal=sealedevidence WHERE id=$1")
        .bind(host)
        .execute(&source)
        .await
        .unwrap();
    sqlx::raw_sql("CREATE FUNCTION reject_recovery_outcome() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'fixture outcome failure'; END $$; CREATE TRIGGER reject_recovery_outcome BEFORE INSERT ON activityevents FOR EACH ROW EXECUTE FUNCTION reject_recovery_outcome();")
        .execute(&source).await.unwrap();
    assert!(
        finish(&source, &f.operation, &[7; 32], &token)
            .await
            .is_err()
    );
    sqlx::raw_sql("DROP TRIGGER reject_recovery_outcome ON activityevents; DROP FUNCTION reject_recovery_outcome();").execute(&source).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, sqlx::types::Json<UpdateOperation>>(
            "SELECT operation FROM instanceupdates WHERE ownsinstallation"
        )
        .fetch_one(&source)
        .await
        .unwrap()
        .0,
        draining
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM activityevents WHERE eventtype='InstanceUpdateFailed'"
        )
        .fetch_one(&source)
        .await
        .unwrap(),
        0
    );
    drop(lease);
    let builder = f.builder(
        source.clone(),
        &source_url,
        std::env::var_os("CITADEL_PG_DUMP").unwrap(),
    );
    let receipt = prepare_update_checkpoint(&f.state, &f.owner, &f.operation, &builder, &token)
        .await
        .unwrap();
    let options = CitadelSystemRestoreOptions {
        bundle: receipt.bundle.clone(),
        database_url: target_url.clone(),
        pg_restore: std::env::var_os("CITADEL_PG_RESTORE").unwrap(),
        maximum_output: 4096,
        secret_encryption_key: Some(zeroize::Zeroizing::new(vec![7; 32])),
    };
    // A live Core's advisory lease and a wrong source build both refuse before writes.
    let lease = CoreJobLease::acquire(&target_url).await.unwrap();
    assert!(
        restore_update_checkpoint(&f.stage(), &options, "0.1.1", &token)
            .await
            .is_err()
    );
    drop(lease);
    assert!(
        restore_update_checkpoint(&f.stage(), &options, "0.1.2", &token)
            .await
            .is_err()
    );
    crate::persistence::postgres::updates::require_empty_restore_database(&target)
        .await
        .unwrap();
    let mut wrong_key = options.clone();
    wrong_key.secret_encryption_key = Some(zeroize::Zeroizing::new(vec![8; 32]));
    assert!(
        restore_update_checkpoint(&f.stage(), &wrong_key, "0.1.1", &token)
            .await
            .is_err()
    );
    crate::persistence::postgres::updates::require_empty_restore_database(&target)
        .await
        .unwrap();
    let restored = restore_update_checkpoint(&f.stage(), &options, "0.1.1", &token)
        .await
        .unwrap();
    assert_eq!(restored.phase, UpdatePhase::Failed);
    // A restore can move the database behind Docker. Never reissue a
    // pending permit or grant access from the restored observations. The
    // earlier failed attempts must also have left the source untouched.
    for (pool, restored) in [(&source, false), (&target, true)] {
        let changes = sqlx::query_as::<_, (bool, bool, bool, bool, bool, bool, bool, bool)>(
            "SELECT l.requiresreview, m.suspended, d.revokedat IS NOT NULL,
                NOT EXISTS (SELECT FROM hoststackreviews WHERE platformid=$1),
                a.permitid IS NULL, a.claimfence<>$1 AND a.planid=$1, a.recovery IS NOT DISTINCT FROM 'Blocked',
                a.sealedjournal IS NOT NULL AND a.settledat IS NULL AND l.sealedgraph=l.sealedbaseline
             FROM hoststacklinks l JOIN hoststackattempts a USING(generation)
             JOIN hoststackmembers m USING(generation) JOIN hoststackdecisions d USING(generation)
             WHERE l.stackid=$1"
        ).bind(host).fetch_one(pool).await.unwrap();
        assert_eq!(
            changes,
            (
                restored, restored, restored, restored, restored, restored, restored, true
            )
        );
    }
    let credentials = credential_service(&target);
    let linked = credentials
        .usage(citadel_primitives::ActorId::new(actor), false, login)
        .await
        .unwrap();
    assert_eq!(linked.len(), 2);
    for repo in linked {
        let url: String =
            sqlx::query_scalar("SELECT url FROM gitrepositories WHERE id=$1 AND credentialid=$2")
                .bind(repo.id)
                .bind(login)
                .fetch_one(&target)
                .await
                .unwrap();
        let (_, _, material) = credentials.resolve_git(login, &url).await.unwrap();
        assert!(material.secret == "fixture-login-material");
    }
    use citadel_credentials::CredentialRepository;
    let vault_id = sqlx::query_scalar("SELECT id FROM credentials WHERE method='VaultKvV2'")
        .fetch_one(&target)
        .await
        .unwrap();
    let sealed = crate::persistence::postgres::credentials::PostgresCredentialRepository::new(
        target.clone(),
    )
    .material(vault_id)
    .await
    .unwrap();
    assert_eq!(sealed.scope.mount_path.as_deref(), Some("secret"));
    assert_eq!(sealed.scope.destination, "https://vault.example.test/Team");
    assert!(
        sealed
            .open(vault_id, &AesGcmSecretProtector::new(&[7; 32]).unwrap())
            .unwrap()
            .secret
            == "fixture-login-material"
    );
    for method in ["Infisical", "Doppler"] {
        let id = sqlx::query_scalar("SELECT id FROM credentials WHERE method=$1")
            .bind(method)
            .fetch_one(&target)
            .await
            .unwrap();
        let sealed = crate::persistence::postgres::credentials::PostgresCredentialRepository::new(
            target.clone(),
        )
        .material(id)
        .await
        .unwrap();
        assert_eq!(sealed.scope.project.as_deref(), Some("payments"));
        assert_eq!(
            sealed
                .scope
                .environment
                .as_deref()
                .or(sealed.scope.config.as_deref()),
            Some("prod")
        );
        assert!(
            sealed
                .open(id, &AesGcmSecretProtector::new(&[7; 32]).unwrap())
                .is_ok()
        );
    }
    let ssh_id = sqlx::query_scalar("SELECT id FROM credentials WHERE method='SshKey'")
        .fetch_one(&target)
        .await
        .unwrap();
    let (_, method, restored_key) = credentials
        .resolve_git(ssh_id, "ssh://git.example.test/team/project")
        .await
        .unwrap();
    assert_eq!(method, citadel_credentials::Method::SshKey);
    assert!(restored_key.secret == fixture_ssh_key());
    let id = sqlx::query_scalar("SELECT id FROM credentials WHERE method='Custom'")
        .fetch_one(&target)
        .await
        .unwrap();
    let (_, material) = credentials
        .resolve_registry(id, "Custom", "registry.example.test:5000")
        .await
        .unwrap();
    assert!(material.secret == "fixture-login-material");
    assert!(
        restored
            .message
            .unwrap()
            .contains("restored into a new database")
    );
    check_startup_updates(&target, Some(instance))
        .await
        .unwrap();
    assert!(
        check_startup_updates(&source, Some(instance))
            .await
            .is_err()
    );
    assert!(
        restore_update_checkpoint(&f.stage(), &options, "0.1.1", &token)
            .await
            .is_err(),
        "never overwrite the recovered database"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM activityevents WHERE eventtype='InstanceUpdateFailed'"
        )
        .fetch_one(&target)
        .await
        .unwrap(),
        1
    );
    assert_eq!(
        f.state.journal(f.operation.id).unwrap(),
        journal,
        "original host evidence is retained"
    );
    assert_eq!(
        sqlx::query_scalar::<_, sqlx::types::Json<UpdateOperation>>(
            "SELECT operation FROM instanceupdates WHERE id=$1"
        )
        .bind(draining.id)
        .fetch_one(&source)
        .await
        .unwrap()
        .0,
        draining
    );
    source.close().await;
    target.close().await;
}

fn credential_service(pool: &sqlx::PgPool) -> citadel_credentials::CredentialService {
    use crate::persistence::postgres::credentials::PostgresCredentialRepository;
    citadel_credentials::CredentialService::new(
        std::sync::Arc::new(PostgresCredentialRepository::new(pool.clone())),
        std::sync::Arc::new(AesGcmSecretProtector::new(&[7; 32]).unwrap()),
    )
}

fn fixture_ssh_key() -> String {
    use ed25519_dalek::{SigningKey, pkcs8::EncodePrivateKey};
    SigningKey::from_bytes(&[29; 32])
        .to_pkcs8_pem(Default::default())
        .unwrap()
        .to_string()
}

// Exercise the same encrypted records and grants as a live install. Leave
// unused logins before the shared reference to cross the verifier page size.
async fn seed_host_link(pool: &sqlx::PgPool, actor: Uuid) -> Uuid {
    let host = Uuid::now_v7();
    let sealed = AesGcmSecretProtector::new(&[7; 32])
        .unwrap()
        .protect(br#"["protected Host recovery material"]"#)
        .unwrap();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',0,0,0,$2,0,'{}','Offline',0)")
        .bind(host).bind(host.to_string()).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'Host recovery',$2,'Host','{}','{}')")
        .bind(host).bind(actor).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO hoststacklinks(stackid,generation,platformid,daemonid,project,treeidentity,mappingrevision,sealedbaseline,importmapping,desiredselection,sealedgraph)
        VALUES($1,uuidv7(),$1,'daemon','app','project','mapping',$2,'mapping','{}',$2)")
        .bind(host).bind(&sealed).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO hoststackmembers(generation,daemonid,containerid,service,replica,proof,sealedevidence,suspended)
        SELECT generation,daemonid,repeat('a',64),'web',1,'Import',$2,false FROM hoststacklinks WHERE stackid=$1")
        .bind(host).bind(&sealed).execute(pool).await.unwrap();
    for statement in [
        "INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,expiresat,sealedevidence)
            VALUES($1,$2,uuidv7(),$1,'Link',now()+interval '1 minute',$3)",
        "INSERT INTO hoststackdecisions(generation,kind,revision,administratorid,sealedscope)
            SELECT generation,'Automatic',1,$2,$3 FROM hoststacklinks WHERE stackid=$1",
        "INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,
            grantrevision,deploymentrevision,membershiprevision,sealedevidence,sealedjournal,savestate,permitid,permitexpiresat)
            SELECT $1,generation,uuidv7(),$2,uuidv7(),'Save',$1,0,0,0,$3,$3,'Prepared',uuidv7(),now()+interval '1 minute'
            FROM hoststacklinks WHERE stackid=$1",
    ] {
        sqlx::query(statement).bind(host).bind(actor).bind(&sealed).execute(pool).await.unwrap();
    }
    host
}

async fn seed_credentials(pool: &sqlx::PgPool, actor: Uuid) -> Uuid {
    use citadel_credentials::{CreateCredential, Material, Method, Scope};
    let service = credential_service(pool);
    sqlx::query(
        "INSERT INTO actorroles(actorid,roleid) SELECT $1,id FROM roles WHERE name='Operator'",
    )
    .bind(actor)
    .execute(pool)
    .await
    .unwrap();
    let mut shared = Uuid::nil();
    for index in 0..20 {
        let (method, destination) = match index {
            0 => (Method::DockerHub, "docker.io"),
            1 => (Method::GitHub, "ghcr.io"),
            2 => (Method::Custom, "registry.example.test:5000"),
            3 => (Method::Basic, "https://git.example.test"),
            4 => (Method::SshKey, "ssh://git.example.test"),
            5 => (Method::VaultKvV2, "https://vault.example.test/Team"),
            6 => (Method::Infisical, "https://identity.test/Team"),
            7 => (Method::Doppler, "https://api.doppler.com"),
            _ => (Method::Token, "https://git.example.test"),
        };
        let row = service
            .create(
                citadel_primitives::ActorId::new(actor),
                false,
                CreateCredential {
                    name: format!("restore-{index}"),
                    description: None,
                    tag_ids: vec![],
                    scope: Scope {
                        project: matches!(method, Method::Infisical | Method::Doppler)
                            .then(|| "payments".into()),
                        environment: (method == Method::Infisical).then(|| "prod".into()),
                        config: (method == Method::Doppler).then(|| "prod".into()),
                        mount_path: (method == Method::VaultKvV2).then(|| "secret".into()),
                        method,
                        destination: destination.into(),
                    },
                    material: Material {
                        username: (!matches!(
                            method,
                            Method::Token | Method::VaultKvV2 | Method::Doppler
                        ))
                        .then(|| "fixture".into()),
                        secret: if method == Method::Doppler {
                            "dp.st.prod.fixture".into()
                        } else if method == Method::SshKey {
                            fixture_ssh_key()
                        } else {
                            "fixture-login-material".into()
                        },
                    },
                },
            )
            .await
            .unwrap();
        shared = row.id;
    }
    for name in ["project-a", "project-b"] {
        sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,credentialid) VALUES(gen_random_uuid(),$1,'main',$2,'Unknown','Manual',$3,$4)")
            .bind(actor).bind(name).bind(format!("team/{name}")).bind(shared).execute(pool).await.unwrap();
    }
    shared
}
