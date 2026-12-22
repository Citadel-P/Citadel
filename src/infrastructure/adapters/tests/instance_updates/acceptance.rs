use citadel_adapters::{
    persistence::postgres::updates::check_target_update_database,
    security::identity::crypto::AesGcmSecretProtector,
};
use citadel_updates::{UpdateError, UpdateJournal};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// This is current-schema acceptance coverage, not published-version qualification.
pub(super) async fn verify_target_acceptance(pool: &PgPool, journal: &UpdateJournal, user: Uuid) {
    let key = [7; 32];
    let cancellation = CancellationToken::new();
    let protector = AesGcmSecretProtector::new(&key).unwrap();
    citadel_adapters::persistence::postgres::identity::mfa::store::PostgresMfaStore::new(
        pool.clone(),
    )
    .recovery_codes(&protector)
    .await
    .unwrap();
    verify_stack_revisions(pool, journal, &key).await;
    let envelope = protector.protect(b"fixture-mfa-material").unwrap();
    // Multiple pages prove the last page is checked, not just the first row.
    let mut ids = Vec::new();
    for _ in 0..33 {
        let id = Uuid::now_v7();
        ids.push(id);
        sqlx::query("INSERT INTO mfasetupsessions(id,createdat,expiresat,protectedtotpsecret,userid) VALUES($1,now(),now()+interval '1 hour',$2,$3)")
            .bind(id).bind(&envelope).bind(user).execute(pool).await.unwrap();
    }
    // Exercise each credential store with the real schema and native SQL rows.
    let credential = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,'UPDATE_SECRET','InternalEncrypted')",
    )
    .bind(credential)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO internalsecretvalues(secretid,encryptedvalue) VALUES($1,$2)")
        .bind(credential)
        .bind(&envelope)
        .execute(pool)
        .await
        .unwrap();
    use citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository;
    use citadel_credentials::{CreateCredential, CredentialService, Material, Method, Scope};
    use ed25519_dalek::{SigningKey, pkcs8::EncodePrivateKey};
    use std::sync::Arc;
    let service = CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        Arc::new(AesGcmSecretProtector::new(&key).unwrap()),
    );
    let actor = citadel_primitives::ActorId::new(
        sqlx::query_scalar("SELECT actorid FROM users WHERE id=$1")
            .bind(user)
            .fetch_one(pool)
            .await
            .unwrap(),
    );
    let mut credentials = Vec::new();
    for index in 0..20 {
        let (method, destination) = match index {
            5 => (Method::VaultKvV2, "https://vault.example.test"),
            0 => (Method::DockerHub, "docker.io"),
            1 => (Method::GitHub, "ghcr.io"),
            2 => (Method::Custom, "registry.example.test:5000"),
            3 => (Method::Basic, "https://git.example.test"),
            4 => (Method::SshKey, "ssh://git.example.test"),
            _ => (Method::Token, "https://git.example.test"),
        };
        let row = service
            .create(
                actor,
                true,
                CreateCredential {
                    name: format!("update-login-{index}"),
                    description: None,
                    tag_ids: vec![],
                    scope: Scope {
                        project: None,
                        environment: None,
                        config: None,
                        mount_path: (method == Method::VaultKvV2).then(|| "secret".into()),
                        method,
                        destination: destination.into(),
                    },
                    material: Material {
                        username: (!matches!(method, Method::Token | Method::VaultKvV2))
                            .then(|| "fixture".into()),
                        secret: if method == Method::SshKey {
                            SigningKey::from_bytes(&[29; 32])
                                .to_pkcs8_pem(Default::default())
                                .unwrap()
                                .to_string()
                        } else {
                            "fixture-secret-material".into()
                        },
                    },
                },
            )
            .await
            .unwrap();
        credentials.push(row.id);
    }
    sqlx::query("INSERT INTO oidcproviders(id,name,displayname,issuer,clientid,scopes,createdbyactorid,clientsecretciphertext) VALUES($1,'update-oidc','Update OIDC','https://example.test','fixture','openid',$2,$3)")
        .bind(credential).bind(citadel_identity::SYSTEM_ACTOR_ID).bind(&envelope).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO usermfasettings(userid,createdat,enabledat,protectedtotpsecret) VALUES($1,now(),now(),$2)")
        .bind(user).bind(&envelope).execute(pool).await.unwrap();
    check_target_update_database(
        pool,
        journal,
        Some(citadel_database::MIGRATION_MANIFEST_JSON),
        &key,
        &cancellation,
    )
    .await
    .unwrap();
    check_target_update_database(pool, journal, None, &key, &cancellation)
        .await
        .unwrap();
    verify_delivery_credentials(pool, journal, &key).await;
    // A valid envelope from another row and a valid envelope with the wrong
    // revision must be rejected even beyond the first page.
    let last = *credentials.last().unwrap();
    let original: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(last)
            .fetch_one(pool)
            .await
            .unwrap();
    let swapped: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(credentials[15])
            .fetch_one(pool)
            .await
            .unwrap();
    let malformed = protector.protect(b"{}").unwrap();
    for (cipher, revision) in [(&swapped, 1_i64), (&malformed, 1), (&original, 2)] {
        sqlx::query(
            "UPDATE credentials SET protectedconfiguration=$2,materialrevision=$3 WHERE id=$1",
        )
        .bind(last)
        .bind(cipher)
        .bind(revision)
        .execute(pool)
        .await
        .unwrap();
        let err = check_target_update_database(pool, journal, None, &key, &cancellation)
            .await
            .unwrap_err();
        assert!(!err.to_string().contains(cipher));
        assert!(!err.to_string().contains("fixture-secret-material"));
    }
    sqlx::query("UPDATE credentials SET materialrevision=1 WHERE id=$1")
        .bind(last)
        .execute(pool)
        .await
        .unwrap();
    check_target_update_database(pool, journal, None, &key, &cancellation)
        .await
        .unwrap();
    let error = check_target_update_database(pool, journal, None, &[9; 32], &cancellation)
        .await
        .unwrap_err();
    assert!(!error.to_string().contains(&envelope));
    assert!(
        check_target_update_database(pool, journal, Some("{}"), &key, &cancellation)
            .await
            .is_err()
    );
    sqlx::query("UPDATE mfasetupsessions SET protectedtotpsecret='malformed' WHERE id=$1")
        .bind(ids.last().unwrap())
        .execute(pool)
        .await
        .unwrap();
    assert!(
        check_target_update_database(pool, journal, None, &key, &cancellation)
            .await
            .is_err()
    );
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT ownsinstallation FROM instanceupdates WHERE id=$1")
            .bind(journal.operation.id)
            .fetch_one(pool)
            .await
            .unwrap()
    );
    let stored: String =
        sqlx::query_scalar("SELECT protectedtotpsecret FROM mfasetupsessions WHERE id=$1")
            .bind(ids.last().unwrap())
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        stored, "malformed",
        "readiness must preserve failure evidence"
    );
    // Reset the malformed final page, then distinguish nullable OIDC credentials
    // from required provider tokens. Neither check changes persisted data.
    sqlx::query("UPDATE mfasetupsessions SET protectedtotpsecret=$1 WHERE id=ANY($2)")
        .bind(&envelope)
        .bind(&ids)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE oidcproviders SET clientsecretciphertext=NULL WHERE id=$1")
        .bind(credential)
        .execute(pool)
        .await
        .unwrap();
    check_target_update_database(pool, journal, None, &key, &cancellation)
        .await
        .unwrap();
    sqlx::query("UPDATE credentials SET mountpath='other' WHERE id=$1")
        .bind(credentials[5])
        .execute(pool)
        .await
        .unwrap();
    assert!(
        check_target_update_database(pool, journal, None, &key, &cancellation)
            .await
            .is_err()
    );
    service.delete(actor, &credentials).await.unwrap();
    for query in [
        "DELETE FROM internalsecretvalues WHERE secretid=$1",
        "DELETE FROM secretdefinitions WHERE id=$1",
        "DELETE FROM oidcproviders WHERE id=$1",
    ] {
        sqlx::query(query)
            .bind(credential)
            .execute(pool)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM usermfasettings WHERE userid=$1")
        .bind(user)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM mfasetupsessions WHERE id=ANY($1)")
        .bind(&ids)
        .execute(pool)
        .await
        .unwrap();
}

async fn verify_stack_revisions(pool: &PgPool, journal: &UpdateJournal, key: &[u8]) {
    let cancellation = CancellationToken::new();
    let protector = AesGcmSecretProtector::new(key).unwrap();
    let content = protector.protect(b"PORT=8000").unwrap();
    let links = protector
        .protect(br#"[{"name":"PORT","bindingId":"00000000-0000-0000-0000-000000000001","scope":"Stack","kind":"Variable"}]"#)
        .unwrap();
    // Both Stacks reuse the same revision IDs. These retained rows have no current file set.
    let stacks = [Uuid::nil(), Uuid::from_u128(1)];
    for (index, stack) in stacks.iter().enumerate() {
        sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,$2,$3,'WebEditor','{}','{}')")
            .bind(stack).bind(format!("recovery-{index}")).bind(citadel_identity::SYSTEM_ACTOR_ID)
            .execute(pool).await.unwrap();
        sqlx::query("INSERT INTO stackfilerevisions(stackid,id,kind,encryptedcontent,createdbyactorid)
                     SELECT $1, lpad(to_hex(n),32,'0')::uuid, 'Environment', $2, $3 FROM generate_series(0,16) n")
            .bind(stack).bind(&content).bind(citadel_identity::SYSTEM_ACTOR_ID)
            .execute(pool).await.unwrap();
    }
    let first = Uuid::nil();
    let last = Uuid::from_u128(16);
    let set_revision = async |stack: Uuid, revision: Uuid, text: &str, bindings: Option<&str>| {
        let changed = sqlx::query("UPDATE stackfilerevisions SET encryptedcontent=$2, encryptedbindings=$3 WHERE stackid=$1 AND id=$4")
            .bind(stack).bind(text).bind(bindings).bind(revision)
            .execute(pool).await.unwrap();
        assert_eq!(changed.rows_affected(), 1);
    };
    set_revision(stacks[1], last, &content, Some(&links)).await;
    cancel_during_revision_scan(pool, journal, key).await;
    check_target_update_database(pool, journal, None, key, &cancellation)
        .await
        .unwrap();
    let foreign = AesGcmSecretProtector::new(&[8; 32])
        .unwrap()
        .protect(b"[]")
        .unwrap();
    let invalid_text = protector.protect(&[0xff]).unwrap();
    let invalid_links = protector
        .protect(br#"[{"private":"fixture-only"}]"#)
        .unwrap();
    // The first Stack spans two pages and the second ends on a partial third page.
    for (stack, revision, text, bindings) in [
        (stacks[0], first, "bad-content", None),
        (stacks[0], last, "bad-content", None),
        (stacks[1], first, foreign.as_str(), None),
        (stacks[1], last, &invalid_text, None),
        (stacks[1], last, &content, Some("")),
        (stacks[1], last, &content, Some(foreign.as_str())),
        (stacks[1], last, &content, Some(invalid_links.as_str())),
    ] {
        set_revision(stack, revision, text, bindings).await;
        let error = check_target_update_database(pool, journal, None, key, &cancellation)
            .await
            .unwrap_err();
        let message = error.to_string();
        for sensitive in [
            text,
            bindings.unwrap_or_default(),
            "fixture-only",
            "PORT=8000",
        ] {
            assert!(sensitive.is_empty() || !message.contains(sensitive));
        }
        set_revision(stack, revision, &content, None).await;
    }
    check_target_update_database(pool, journal, None, key, &cancellation)
        .await
        .unwrap();
    sqlx::query("DELETE FROM stacks WHERE id=ANY($1)")
        .bind(&stacks[..])
        .execute(pool)
        .await
        .unwrap();
}

async fn cancel_during_revision_scan(pool: &PgPool, journal: &UpdateJournal, key: &[u8]) {
    // Hold the first page until the validator has entered the Stack scan.
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE stackfilerevisions IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let cancellation = CancellationToken::new();
    let check = check_target_update_database(pool, journal, None, key, &cancellation);
    tokio::pin!(check);
    loop {
        tokio::select! {
            result = &mut check => panic!("Validation ended before cancellation: {result:?}"),
            waiting = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM pg_locks WHERE relation='stackfilerevisions'::regclass
                 AND database=(SELECT oid FROM pg_database WHERE datname=current_database()) AND NOT granted)"
            ).fetch_one(&mut *lock) => if waiting.unwrap() { break },
        }
    }
    cancellation.cancel();
    lock.rollback().await.unwrap();
    assert!(matches!(check.await, Err(UpdateError::Cancelled)));
}

async fn verify_delivery_credentials(pool: &PgPool, journal: &UpdateJournal, key: &[u8]) {
    let cancellation = CancellationToken::new();
    let id = Uuid::now_v7();
    let actor = citadel_identity::SYSTEM_ACTOR_ID;
    let protector = AesGcmSecretProtector::new(key).unwrap();
    let url = protector
        .protect(b"generic://receiver.test/sentinel")
        .unwrap();
    let secret = protector.protect(b"stack-hook").unwrap();
    sqlx::query("INSERT INTO alertchannels(id,alertdestination,name,url,isactive,createdbyactorid) VALUES($1,'Generic','Recovery',$2,true,$3)")
        .bind(id).bind(url).bind(actor).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate,lastappliedspec) VALUES($1,'retained hook',$2,'Git','{}','{}',$3)")
        .bind(id).bind(actor).bind(serde_json::json!({"Webhook":{"Secret":secret}})).execute(pool).await.unwrap();
    check_target_update_database(pool, journal, None, key, &cancellation)
        .await
        .unwrap();
    sqlx::query("UPDATE stacks SET lastappliedspec=$2 WHERE id=$1")
        .bind(id)
        .bind(serde_json::json!({"Webhook":{"Secret":"plaintext-hook"}}))
        .execute(pool)
        .await
        .unwrap();
    assert!(
        check_target_update_database(pool, journal, None, key, &cancellation)
            .await
            .is_err()
    );
    sqlx::query("DELETE FROM stacks WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    for invalid in [
        "generic://receiver.test/plaintext".to_owned(),
        protector.protect(&[0xff]).unwrap(),
    ] {
        sqlx::query("UPDATE alertchannels SET url=$2 WHERE id=$1")
            .bind(id)
            .bind(invalid)
            .execute(pool)
            .await
            .unwrap();
        assert!(
            check_target_update_database(pool, journal, None, key, &cancellation)
                .await
                .is_err()
        );
    }
    sqlx::query("DELETE FROM alertchannels WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
}
