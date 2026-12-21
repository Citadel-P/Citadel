//! Exercise the real offline lease, transaction and field-key cutover.
use citadel_adapters::{
    persistence::postgres::{
        identity::mfa::store::PostgresMfaStore, job_lease::CoreJobLease,
        updates::rotate_encryption_key,
    },
    security::identity::crypto::AesGcmSecretProtector,
};
use citadel_database::MigrationRunner;
use citadel_identity::{RecoveryCodeService, SYSTEM_ACTOR_ID};
use citadel_updates::UpdateError;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires a fresh disposable CITADEL_UPDATE_TEST_DATABASE_URL (citadel_update_test_*)"]
async fn rotation_is_atomic_resume_safe_and_preserves_recovery_codes() {
    let url = std::env::var("CITADEL_UPDATE_TEST_DATABASE_URL").unwrap();
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/citadel_update_test_")
    );
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let token = CancellationToken::new();
    let old = [7; 32];
    let new = [8; 32];
    let current = AesGcmSecretProtector::new(&old).unwrap();
    let next = AesGcmSecretProtector::new(&new).unwrap();
    let mfa = PostgresMfaStore::new(pool.clone());
    let codes = mfa.recovery_codes(&current).await.unwrap();
    let hash = codes.hash("RECOVERY-CODE");
    let id = Uuid::now_v7();
    let url_value = current
        .protect(b"generic://receiver.test/sentinel")
        .unwrap();
    sqlx::query("INSERT INTO alertchannels(id,alertdestination,name,url,isactive,createdbyactorid) VALUES($1,'Generic','Rotation',$2,true,$3)")
        .bind(id).bind(&url_value).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    // Cross both a full batch and a page boundary in the envelope scan.
    sqlx::query(
        "INSERT INTO alertchannels(id,alertdestination,name,url,isactive,createdbyactorid)
        SELECT uuidv7(),'Generic','Batch-' || n,$1,true,$2 FROM generate_series(1,32) n",
    )
    .bind(&url_value)
    .bind(SYSTEM_ACTOR_ID)
    .execute(&pool)
    .await
    .unwrap();
    let hook = current.protect(b"kept").unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,lastappliedspec) VALUES($1,'Retained',$2,'WebEditor','{}','{}',$3)")
        .bind(id).bind(SYSTEM_ACTOR_ID).bind(serde_json::json!({"Webhook":{"Secret":hook},"Other":"keep"})).execute(&pool).await.unwrap();
    let content = current.protect(b"PORT=8000").unwrap();
    let links = current.protect(b"[]").unwrap();
    sqlx::query("INSERT INTO stackfilerevisions(stackid,id,kind,encryptedcontent,encryptedbindings,createdbyactorid)
        SELECT $1, lpad(to_hex(n),32,'0')::uuid,'Environment',$2,$3,$4 FROM generate_series(0,16) n")
        .bind(id).bind(&content).bind(&links).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    let read = || {
        sqlx::query_as::<_,(String,String)>("SELECT protectedrecoveryseed,url FROM instancesetupstates CROSS JOIN alertchannels WHERE alertchannels.id=$1").bind(id).fetch_one(&pool)
    };
    let initial = read().await.unwrap();

    let lease = CoreJobLease::acquire(&url).await.unwrap();
    assert!(
        rotate_encryption_key(&url, &old, &new, &token)
            .await
            .is_err()
    );
    drop(lease);
    assert!(
        rotate_encryption_key(&url, &old, &old, &token)
            .await
            .is_err()
    );
    assert!(
        rotate_encryption_key(&url, &[9; 32], &new, &token)
            .await
            .is_err()
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        rotate_encryption_key(&url, &old, &new, &cancelled).await,
        Err(UpdateError::Cancelled)
    ));

    // A separate writer can hold a table lock without taking the Core lease.
    let mut writer = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE alertchannels IN ROW EXCLUSIVE MODE")
        .execute(&mut *writer)
        .await
        .unwrap();
    assert!(matches!(
        rotate_encryption_key(&url, &old, &new, &token).await,
        Err(UpdateError::Conflict(_))
    ));
    writer.rollback().await.unwrap();

    // A valid envelope with binary content cannot be read as an internal secret.
    sqlx::query("INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,'ROTATION_TEST','InternalEncrypted')")
        .bind(id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(id)
        .bind(current.protect(&[0xff]).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        rotate_encryption_key(&url, &old, &new, &token)
            .await
            .is_err()
    );
    assert_eq!(read().await.unwrap(), initial);
    sqlx::query("UPDATE internalsecretvalues SET encryptedvalue=$2 WHERE secretid=$1")
        .bind(id)
        .bind(current.protect(b"secret").unwrap())
        .execute(&pool)
        .await
        .unwrap();

    // Fail on the second revision page after the seed and channel were rewritten.
    let last = Uuid::from_u128(16);
    sqlx::query(
        "UPDATE stackfilerevisions SET encryptedbindings='broken' WHERE stackid=$1 AND id=$2",
    )
    .bind(id)
    .bind(last)
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        rotate_encryption_key(&url, &old, &new, &token)
            .await
            .is_err()
    );
    assert_eq!(read().await.unwrap(), initial);
    sqlx::query("UPDATE stackfilerevisions SET encryptedbindings=$3 WHERE stackid=$1 AND id=$2")
        .bind(id)
        .bind(last)
        .bind(links)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        rotate_encryption_key(&url, &old, &new, &token)
            .await
            .unwrap(),
        next.key_id()
    );
    let rotated = read().await.unwrap();
    assert_ne!(rotated.0, initial.0);
    assert!(current.unprotect(&rotated.1).is_err());
    assert_eq!(
        &*next.unprotect(&rotated.1).unwrap(),
        b"generic://receiver.test/sentinel"
    );
    let channels: Vec<String> =
        sqlx::query_scalar("SELECT url FROM alertchannels WHERE name LIKE 'Batch-%'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(channels.len(), 32);
    for value in channels {
        assert_eq!(
            &*next.unprotect(&value).unwrap(),
            b"generic://receiver.test/sentinel"
        );
    }
    assert!(mfa.recovery_codes(&current).await.is_err());
    assert!(
        mfa.recovery_codes(&next)
            .await
            .unwrap()
            .verify("RECOVERY-CODE", &hash)
    );
    let (spec,text,bindings): (serde_json::Value,String,String) = sqlx::query_as(
        "SELECT lastappliedspec,encryptedcontent,encryptedbindings FROM stacks s JOIN stackfilerevisions r ON r.stackid=s.id WHERE s.id=$1 AND r.id=$2"
    ).bind(id).bind(last).fetch_one(&pool).await.unwrap();
    assert_eq!(spec["Other"], "keep");
    assert_eq!(
        &*next
            .unprotect(spec["Webhook"]["Secret"].as_str().unwrap())
            .unwrap(),
        b"kept"
    );
    assert_eq!(&*next.unprotect(&text).unwrap(), b"PORT=8000");
    assert_eq!(&*next.unprotect(&bindings).unwrap(), b"[]");
    // Simulate retry after losing the commit response.
    rotate_encryption_key(&url, &old, &new, &token)
        .await
        .unwrap();
    assert_eq!(read().await.unwrap(), rotated);
}
