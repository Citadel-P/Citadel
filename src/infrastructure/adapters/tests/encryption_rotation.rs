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
    let host = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',0,0,0,$2,0,'{}','Offline',0)")
        .bind(host).bind(host.to_string()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'Files',$2,'Host','{}','{}')")
        .bind(host).bind(SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    let host_sealed = current.protect(br#"["private-host-input"]"#).unwrap();
    sqlx::query("INSERT INTO hoststacklinks(stackid,generation,platformid,daemonid,project,treeidentity,mappingrevision,sealedbaseline,importmapping,desiredselection,sealedgraph)
        VALUES($1,uuidv7(),$1,'daemon','app','project','mapping',$2,'mapping','{}',$2)")
        .bind(host).bind(&host_sealed).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,expiresat,sealedevidence)
        VALUES($1,$2,uuidv7(),$1,'Link',now()+interval '1 minute',$3)")
        .bind(host).bind(SYSTEM_ACTOR_ID).bind(&host_sealed).execute(&pool).await.unwrap();

    for statement in [
        "INSERT INTO hoststackdecisions(generation,kind,revision,administratorid,sealedscope)
         SELECT generation,'Automatic',1,$1,$2 FROM hoststacklinks WHERE stackid=$1",
        "INSERT INTO hoststackmembers(generation,daemonid,containerid,service,replica,proof,sealedevidence)
         SELECT generation,daemonid,repeat('a',64),'web',1,'Import',$2 FROM hoststacklinks WHERE stackid=$1",
        "INSERT INTO hoststackholds(id,generation,service,replica,reason,scansequence,sealedevidence)
         SELECT $1,generation,'web',1,'Declined',1,$2 FROM hoststacklinks WHERE stackid=$1",
        "INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,grantrevision,deploymentrevision,membershiprevision,sealedevidence,sealedjournal,savestate)
         SELECT $1,generation,uuidv7(),$1,uuidv7(),'Save',uuidv7(),0,0,0,$2,$2,'Prepared' FROM hoststacklinks WHERE stackid=$1",
    ] {
        sqlx::query(statement).bind(host).bind(&host_sealed).execute(&pool).await.unwrap();
    }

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
    let envelopes: Vec<String> = sqlx::query_scalar(
        "SELECT sealedbaseline FROM hoststacklinks WHERE stackid=$1
         UNION ALL SELECT sealedevidence FROM hoststackreviews WHERE id=$1
         UNION ALL SELECT sealedgraph FROM hoststacklinks WHERE stackid=$1
         UNION ALL SELECT sealedscope FROM hoststackdecisions WHERE administratorid=$1
         UNION ALL SELECT sealedevidence FROM hoststackmembers JOIN hoststacklinks USING (generation,daemonid) WHERE stackid=$1
         UNION ALL SELECT sealedevidence FROM hoststackattempts WHERE id=$1
         UNION ALL SELECT sealedjournal FROM hoststackattempts WHERE id=$1
         UNION ALL SELECT sealedevidence FROM hoststackholds WHERE id=$1",
    )
    .bind(host)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(envelopes.len(), 8);
    for value in envelopes {
        assert!(current.unprotect(&value).is_err());
        assert_eq!(
            &*next.unprotect(&value).unwrap(),
            br#"["private-host-input"]"#
        );
    }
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
    failed_draft_after_rotation(&pool, &url, &new).await;
}

async fn failed_draft_after_rotation(pool: &PgPool, url: &str, old: &[u8; 32]) {
    use citadel_adapters::persistence::postgres::stacks::PostgresStackRepository;
    use citadel_primitives::ActorId;
    use citadel_stacks::*;
    use serde_json::json;
    let repository_for = |key: &[u8; 32]| {
        PostgresStackRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
            AesGcmSecretProtector::new(key).unwrap(),
        ))
    };
    let store = repository_for(old);
    let platform = Uuid::now_v7();
    let repository = Uuid::now_v7();
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount) VALUES($1,$2,'Local',0,0,0,$2,0,'{\"$type\":\"Docker\"}','Online',0)")
        .bind(platform).bind(platform.to_string()).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url,controlstate) VALUES($1,$2,'main',$3,'Healthy','Manual','https://example.test/repository.git','Idle')")
        .bind(repository).bind(actor.value()).bind(repository.to_string()).execute(pool).await.unwrap();
    let input = citadel_stacks::CreateStack {
        name: format!("webhook-{platform}"), platform_id: platform,
        stack_source: citadel_stacks::StackSource::Git,
        spec: serde_json::from_value(json!({
        "$type":"Git","gitRepoId":repository,"branch":"main","projectName":"fixed","composePaths":["compose.yml"],"updateBehavior":"StackAutoDeploy",
        "webhook":{"enabled":true,"provider":"Generic","authScheme":"BearerToken","secret":"disposable-stack-webhook-secret"}
    })).unwrap(),
        description: None, drift_policy: None, tag_ids: vec![], duplicate_source: None,
    };
    let stack = store.create(actor, true, &input).await.unwrap();
    let commit = "a".repeat(40);

    let id = stack.id;
    let edit = async |store: &PostgresStackRepository, branch: &str| {
        let current = store.get_authorized(actor, true, id).await.unwrap();
        let patch = UpdateStack {
            name: None,
            description: None,
            platform_id: None,
            stack_source: None,
            spec: None,
            drift_policy: None,
            row_version: Some(current.row_version),
        };
        let mut spec = serde_json::to_value(&input.spec).unwrap();
        spec["branch"] = json!(branch);
        store
            .update(
                actor.into(),
                true,
                id,
                current.row_version,
                &patch,
                &serde_json::from_value(spec).unwrap(),
            )
            .await
            .unwrap();
    };
    let inputs = || {
        sqlx::query_as::<_, (String, Option<Uuid>)>(
            "SELECT spec #>> '{Webhook,Secret}',gitcheckrevision FROM stackreleases
         WHERE id=(SELECT currentstackreleaseid FROM stacks WHERE id=$1)",
        )
        .bind(id)
        .fetch_one(pool)
    };
    let source = StackReleaseSource::from_storage_value(json!({
        "SourceType":"Git","GitRepositoryId":repository,"Branch":"main","ResolvedCommitSha":commit
    }))
    .unwrap();
    let bindings = vec![ResourceBindingSnapshot {
        name: "COLOR".into(),
        kind: "Variable".into(),
        scope: "Stack".into(),
        value: "blue".into(),
        secret_id: None,
        secret_delivery_mode: None,
        target_path: None,
    }];
    let claim = store
        .claim_apply(actor, true, id, None, None)
        .await
        .unwrap();
    store
        .complete_apply(
            actor,
            &claim,
            &StackRuntimeResult {
                status: StackReleaseStatus::Healthy,
                messages: vec![],
            },
            &bindings,
            Some(&source),
            None,
        )
        .await
        .unwrap();
    let original = inputs().await.unwrap();
    edit(&store, "main").await;
    assert_eq!(inputs().await.unwrap(), original);
    edit(&store, "broken").await;
    assert_ne!(inputs().await.unwrap().1, original.1);
    let failed = store
        .claim_apply(actor, true, id, None, None)
        .await
        .unwrap();
    store
        .fail_apply(actor, &failed, "Apply failed", false)
        .await
        .unwrap();
    edit(&store, "still-broken").await;
    assert_eq!(store.releases(actor, true, id).await.unwrap().len(), 1);
    let before = inputs().await.unwrap();
    let new = [10; 32];
    rotate_encryption_key(url, old, &new, &CancellationToken::new())
        .await
        .unwrap();
    let after = inputs().await.unwrap();
    assert_ne!(after.0, before.0);
    assert_eq!(after.1, before.1);
    let store = repository_for(&new);
    edit(&store, "next").await;
    let history = store.releases(actor, true, id).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].version, "1");
    assert_eq!(history[0].source.as_ref(), Some(&source));
    assert_eq!(history[0].resource_bindings.as_ref(), Some(&bindings));
    let healthy: Vec<String> = sqlx::query_scalar(
        "SELECT version FROM stackreleases WHERE stackid=$1 AND status='Healthy'",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(healthy, ["1"]);
}
