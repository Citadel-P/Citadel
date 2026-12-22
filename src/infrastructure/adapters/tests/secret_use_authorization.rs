#[path = "secret_value_resolution/fixture.rs"]
mod fixture;
use citadel_adapters::{
    persistence::postgres::bindings::{
        PostgresBindingRepository, secret_resolver::PostgresSecretValueResolver,
    },
    security::identity::crypto::AesGcmSecretProtector,
};
use citadel_bindings::{
    BindingChange, BindingEntry, BindingRepository, BindingSource, ResourceBindingScope,
    SecretService, SecretUseScope,
};
use citadel_primitives::ResourceType;
use std::sync::Arc;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires disposable CITADEL_METADATA_DATABASE_URL"]
async fn known_secret_ids_cannot_cross_scopes_and_resolution_rechecks_grants() {
    let url = std::env::var("CITADEL_METADATA_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let store = Arc::new(PostgresBindingRepository::new(pool.clone()));
    let protector = Arc::new(AesGcmSecretProtector::new(&[17; 32]).unwrap());
    let service = SecretService::new(store.clone(), protector.clone());
    let resolver = PostgresSecretValueResolver::new(pool.clone(), protector.clone()).unwrap();
    let a = Uuid::now_v7();
    let b = Uuid::now_v7();
    for id in [a, b] {
        sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,$2,$3,'WebEditor','{}','{}')")
            .bind(id).bind(format!("security-{id}")).bind(citadel_identity::SYSTEM_ACTOR_ID).execute(&pool).await.unwrap();
    }
    assert!(matches!(
        service
            .create_internal_secret(
                "MISSING",
                "synthetic-secret",
                SecretUseScope::Resource {
                    resource_type: ResourceType::Stack,
                    resource_id: Uuid::now_v7(),
                }
            )
            .await,
        Err(citadel_bindings::BindingError::NotFound)
    ));
    let secret = service
        .create_internal_secret(
            "SCOPED",
            "synthetic-secret",
            SecretUseScope::Resource {
                resource_type: ResourceType::Stack,
                resource_id: a,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .secret_definition(
                secret.id,
                SecretUseScope::Resource {
                    resource_type: ResourceType::Stack,
                    resource_id: b,
                }
            )
            .await,
        Err(citadel_bindings::BindingError::NotFound)
    ));
    let global = service
        .create_internal_secret("GLOBAL", "synthetic-global", SecretUseScope::Global)
        .await
        .unwrap();
    let actor = citadel_primitives::ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO actorroles(actorid,roleid) SELECT $1,id FROM roles WHERE name='Admin'",
    )
    .bind(actor.value())
    .execute(&pool)
    .await
    .unwrap();
    let binding = |resource, secret_id| BindingChange {
        actor,
        scope: ResourceBindingScope::Stack,
        resource_id: Some(resource),
        id: None,
        expected: None,
        inherited: None,
        incoming: None,
        entry: Some(BindingEntry {
            name: "TOKEN".into(),
            source: BindingSource::Existing(secret_id),
        }),
    };
    store.change_binding(binding(a, secret.id)).await.unwrap();
    assert!(store.change_binding(binding(b, secret.id)).await.is_err());
    let own = store.change_binding(binding(b, global.id)).await.unwrap();
    assert!(!own.credential_usage_changed);
    let mut patch = binding(b, secret.id);
    patch.id = Some(own.value.entries[0].id);
    patch.expected = Some(own.value.entries[0].revision.clone());
    assert!(store.change_binding(patch).await.is_err());
    let mut inline = binding(b, global.id);
    inline.entry = Some(BindingEntry {
        name: "token".into(),
        source: service.encrypted_source("synthetic-value").unwrap(),
    });
    let count = async || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM secretdefinitions")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let before = count().await;
    assert!(store.change_binding(inline).await.is_err());
    assert_eq!(count().await, before);
    let name = format!("PRIVATE_{}", a.simple());
    let make = |scope, resource_id, source| BindingChange {
        scope,
        resource_id,
        entry: Some(BindingEntry {
            name: name.clone(),
            source,
        }),
        ..binding(a, global.id)
    };
    let global_change = || {
        make(
            ResourceBindingScope::Global,
            None,
            BindingSource::Existing(global.id),
        )
    };
    let (left, right) = tokio::join!(
        store.change_binding(global_change()),
        store.change_binding(global_change())
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let parent = left
        .or(right)
        .unwrap()
        .value
        .entries
        .into_iter()
        .find(|e| e.name == name)
        .unwrap();
    let local = || {
        make(
            ResourceBindingScope::Stack,
            Some(a),
            service.encrypted_source("private-value").unwrap(),
        )
    };
    assert!(store.change_binding(local()).await.is_err());
    let mut create = local();
    create.incoming = Some(parent.revision.clone());
    create.entry.as_mut().unwrap().name.make_ascii_lowercase();
    let child = store
        .change_binding(create)
        .await
        .unwrap()
        .value
        .entries
        .into_iter()
        .find(|e| e.name.eq_ignore_ascii_case(&name))
        .unwrap();
    assert_eq!(child.inherited_revision.as_ref(), Some(&parent.revision));
    assert_eq!(child.inherited_secret_id, Some(global.id));
    let private = child.secret_id.unwrap();
    assert!(resolver.resolve(private, "Stack", b).await.is_err());
    assert_eq!(
        resolver
            .resolve(private, "Stack", a)
            .await
            .unwrap()
            .as_str(),
        "private-value"
    );
    assert!(
        store
            .change_binding(make(
                ResourceBindingScope::Stack,
                Some(b),
                BindingSource::Existing(private)
            ))
            .await
            .is_err()
    );
    let restore = |inherited| BindingChange {
        id: Some(child.id),
        expected: Some(child.revision.clone()),
        inherited,
        entry: None,
        ..local()
    };
    assert!(store.change_binding(restore(None)).await.is_err());
    let changed = store
        .change_binding(BindingChange {
            id: Some(parent.id),
            expected: Some(parent.revision.clone()),
            ..global_change()
        })
        .await
        .unwrap();
    assert!(
        store
            .change_binding(restore(Some(parent.revision)))
            .await
            .is_err()
    );
    let next = changed
        .value
        .entries
        .into_iter()
        .find(|e| e.name == name)
        .unwrap();
    sqlx::query("DELETE FROM secretusegrants WHERE secretid=$1 AND scope='Global'")
        .bind(global.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .change_binding(restore(Some(next.revision)))
            .await
            .is_err()
    );
    let latest = || async {
        store
            .get_bindings(ResourceBindingScope::Stack, Some(a))
            .await
            .unwrap()
            .entries
            .into_iter()
            .find(|row| row.id == child.id)
            .unwrap()
            .inherited_revision
    };
    assert!(store.change_binding(restore(latest().await)).await.is_err());
    assert!(resolver.resolve(private, "Stack", a).await.is_ok());
    sqlx::query("INSERT INTO secretusegrants(secretid,scope,resourceid) VALUES($1,'Global',$2)")
        .bind(global.id)
        .bind(Uuid::nil())
        .execute(&pool)
        .await
        .unwrap();
    store.change_binding(restore(latest().await)).await.unwrap();
    assert_eq!(count().await, before);
    assert!(resolver.resolve(private, "Stack", a).await.is_err());
    assert_eq!(
        resolver
            .resolve(secret.id, "Stack", a)
            .await
            .unwrap()
            .as_str(),
        "synthetic-secret"
    );
    assert!(resolver.resolve(secret.id, "Stack", b).await.is_err());
    assert_eq!(
        resolver
            .resolve(global.id, "Stack", b)
            .await
            .unwrap()
            .as_str(),
        "synthetic-global"
    );
    assert!(
        store
            .list_secret_definitions(SecretUseScope::Resource {
                resource_type: ResourceType::Stack,
                resource_id: b
            })
            .await
            .unwrap()
            .iter()
            .all(|s| s.id != secret.id)
    );
    let add_alias = |scope, resource_id, key: &str, source| {
        let mut change = make(scope, resource_id, source);
        change.entry.as_mut().unwrap().name = key.to_owned();
        change
    };
    let root = store
        .change_binding(add_alias(
            ResourceBindingScope::Global,
            None,
            "SHARED_SOURCE",
            service.encrypted_source("shared").unwrap(),
        ))
        .await
        .unwrap()
        .value
        .entries
        .into_iter()
        .find(|r| r.name == "SHARED_SOURCE")
        .unwrap();
    let shared = root.secret_id.unwrap();
    let alias = |key| {
        add_alias(
            ResourceBindingScope::Stack,
            Some(a),
            key,
            BindingSource::Existing(shared),
        )
    };
    let remove = |row: &citadel_bindings::ResourceBinding| BindingChange {
        scope: row.scope,
        resource_id: row.resource_id,
        id: Some(row.id),
        expected: Some(row.revision.clone()),
        entry: None,
        ..global_change()
    };
    store.change_binding(alias("ONE")).await.unwrap();
    let aliases = store.change_binding(alias("TWO")).await.unwrap();
    store.change_binding(remove(&root)).await.unwrap();
    assert!(resolver.resolve(shared, "Stack", b).await.is_err());
    for key in ["ONE", "TWO"] {
        assert!(resolver.resolve(shared, "Stack", a).await.is_ok());
        let row = aliases
            .value
            .entries
            .iter()
            .find(|r| r.name == key)
            .unwrap();
        store.change_binding(remove(row)).await.unwrap();
    }
    assert!(store.change_binding(alias("THREE")).await.is_err());
    assert_eq!(count().await, before);
    let independent = store
        .get_bindings(ResourceBindingScope::Stack, Some(a))
        .await
        .unwrap()
        .entries
        .into_iter()
        .find(|r| r.secret_id == Some(secret.id))
        .unwrap();
    store.change_binding(remove(&independent)).await.unwrap();
    assert!(resolver.resolve(secret.id, "Stack", a).await.is_ok());
    store.change_binding(binding(a, secret.id)).await.unwrap();

    // Revoking a use grant invalidates an already persisted binding at resolution.
    sqlx::query(
        "DELETE FROM secretusegrants WHERE secretid=$1 AND scope='Stack' AND resourceid=$2",
    )
    .bind(secret.id)
    .bind(a)
    .execute(&pool)
    .await
    .unwrap();
    assert!(resolver.resolve(secret.id, "Stack", a).await.is_err());
    // Backup credentials obey the same use boundary at create and patch time.
    use citadel_backups::{BackupPersistence, BackupRepositoryConfiguration};
    let backups = citadel_adapters::persistence::postgres::backups::PostgresBackupPersistence::new(
        pool.clone(),
    );
    let mut input: BackupRepositoryConfiguration = serde_json::from_value(serde_json::json!({
        "name": format!("security-repository-{}", Uuid::now_v7()),
        "spec": {"$type":"FileSystem","location":"Core","path":"/tmp/disposable-backup-fixture"},
        "passwordSecretId":secret.id
    }))
    .unwrap();
    assert!(
        backups
            .create_repository(
                citadel_primitives::ActorId::new(citadel_identity::SYSTEM_ACTOR_ID),
                &input
            )
            .await
            .is_err()
    );
    input.password_secret_id = global.id;
    let repository = backups
        .create_repository(
            citadel_primitives::ActorId::new(citadel_identity::SYSTEM_ACTOR_ID),
            &input,
        )
        .await
        .unwrap();

    // Password identity is immutable in the metadata patch API.
    let unchanged = backups
        .update_repository(
            actor,
            repository.id,
            &serde_json::json!({"passwordSecretId":secret.id}),
        )
        .await
        .unwrap();
    assert_eq!(unchanged.password_secret_id, global.id);
    input.name = format!("security-s3-{}", Uuid::now_v7());
    input.spec = serde_json::from_value(serde_json::json!({"$type":"S3Compatible","endpoint":"https://fixture.invalid","bucket":"fixture","accessKeySecretId":global.id,"secretKeySecretId":global.id})).unwrap();
    let repository = backups
        .create_repository(
            citadel_primitives::ActorId::new(citadel_identity::SYSTEM_ACTOR_ID),
            &input,
        )
        .await
        .unwrap();
    let operation = Uuid::now_v7();
    assert!(
        backups
            .acquire_repository_operation(
                repository.id,
                operation,
                "Credentials",
                chrono::Utc::now() + chrono::Duration::minutes(5)
            )
            .await
            .unwrap()
    );
    let credentials = citadel_backups::BackupRepositoryCredentials {
        access_key_secret_id: secret.id,
        secret_key_secret_id: global.id,
        session_token_secret_id: None,
    };
    assert!(matches!(
        backups
            .commit_repository_credentials(
                actor,
                repository.id,
                operation,
                repository.row_version,
                &credentials
            )
            .await,
        Err(citadel_backups::BackupError::Validation(_))
    ));
    let (_, _, provider) = fixture::vault(
        &pool,
        protector,
        "https://vault.example.test".into(),
        "kv",
        "token",
    )
    .await;
    let mut keys = Vec::new();
    for name in ["ACCESS_KEY", "SECRET_KEY", "SESSION_TOKEN"] {
        let binding = store
            .change_binding(add_alias(
                ResourceBindingScope::Global,
                None,
                name,
                if name == "ACCESS_KEY" {
                    BindingSource::External(citadel_bindings::ExternalSecretInput {
                        name: name.into(),
                        reference: citadel_bindings::ExternalReference::VaultKvV2(
                            citadel_bindings::VaultReference {
                                credential_id: provider,
                                external_path: "backup".into(),
                                external_key: "access".into(),
                                external_version: None,
                            },
                        ),
                    })
                } else {
                    service.encrypted_source(name).unwrap()
                },
            ))
            .await
            .unwrap()
            .value
            .entries
            .into_iter()
            .find(|r| r.name == name)
            .unwrap();
        keys.push(binding);
    }
    let access_id = keys[0].secret_id.unwrap();
    let retained_id = keys[1].secret_id.unwrap();
    let session_id = keys[2].secret_id.unwrap();
    let credentials = citadel_backups::BackupRepositoryCredentials {
        access_key_secret_id: access_id,
        secret_key_secret_id: retained_id,
        session_token_secret_id: Some(session_id),
    };
    let updated = backups
        .commit_repository_credentials(
            actor,
            repository.id,
            operation,
            repository.row_version,
            &credentials,
        )
        .await
        .unwrap();
    for key in [&keys[0], &keys[2]] {
        store.change_binding(remove(key)).await.unwrap();
    }
    assert!(
        resolver
            .resolve(session_id, "BackupRepository", repository.id)
            .await
            .is_ok()
    );
    use citadel_adapters::persistence::postgres::notifications::PostgresNotifications;
    use citadel_runtime::notifications::{NotificationSource, RuntimeNotification};
    let mut changes = PostgresNotifications::connect(&pool, "citadel_credential_usage")
        .await
        .unwrap();
    // A UUID in an unrelated S3 field is not a consumer of the secret.
    sqlx::query("UPDATE backuprepositories SET spec=jsonb_set(spec,'{prefix}',to_jsonb($1::text)) WHERE id=$2")
        .bind(session_id.to_string()).bind(repository.id).execute(&pool).await.unwrap();
    let credentials = citadel_backups::BackupRepositoryCredentials {
        access_key_secret_id: global.id,
        secret_key_secret_id: global.id,
        session_token_secret_id: None,
    };
    backups
        .commit_repository_credentials(
            actor,
            repository.id,
            operation,
            updated.row_version,
            &credentials,
        )
        .await
        .unwrap();
    assert!(
        resolver
            .resolve(session_id, "BackupRepository", repository.id)
            .await
            .is_err()
    );
    let remaining: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM secretdefinitions WHERE id=ANY($1)")
            .bind([access_id, retained_id, session_id])
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, [retained_id]);
    assert!(matches!(
        tokio::time::timeout(std::time::Duration::from_secs(3), changes.recv())
            .await
            .unwrap()
            .unwrap(),
        RuntimeNotification::CredentialUsageChanged
    ));
    let detached: Vec<Uuid> = sqlx::query_scalar("SELECT createdbyactorid FROM activityevents WHERE resourceid=$1 AND eventtype='CredentialChanged' AND info::jsonb->>'Action'='Detached'")
        .bind(provider).fetch_all(&pool).await.unwrap();
    assert_eq!(detached, [actor.value()]);
    store.change_binding(remove(&keys[1])).await.unwrap();
    backups
        .release_repository_operation(repository.id, operation)
        .await
        .unwrap();
    // Credentials created while configuring a new resource are private to that creator.
    let pending = service
        .create_internal_secret(
            "PENDING",
            "pending-value",
            SecretUseScope::Creator(citadel_primitives::ActorId::new(
                citadel_identity::SYSTEM_ACTOR_ID,
            )),
        )
        .await
        .unwrap();
    input.name = format!("security-pending-{}", Uuid::now_v7());
    input.password_secret_id = pending.id;
    let wrong_actor = citadel_primitives::ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,type) VALUES($1,'User')")
        .bind(wrong_actor.value())
        .execute(&pool)
        .await
        .unwrap();
    let unassigned = Uuid::now_v7();
    sqlx::query("INSERT INTO secretdefinitions(id,name,providertype) VALUES($1,'UNASSIGNED','InternalEncrypted')").bind(unassigned).execute(&pool).await.unwrap();
    assert!(
        store
            .unassigned_secrets(wrong_actor)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .delete_secret_definition(wrong_actor, unassigned)
            .await
            .is_err()
    );
    assert!(
        store
            .unassigned_secrets(actor)
            .await
            .unwrap()
            .iter()
            .any(|d| d.id == unassigned)
    );
    assert!(store.change_binding(binding(b, unassigned)).await.is_err());
    store
        .delete_secret_definition(actor, unassigned)
        .await
        .unwrap();
    assert!(
        backups
            .create_repository(wrong_actor, &input)
            .await
            .is_err()
    );
    let creator = citadel_primitives::ActorId::new(citadel_identity::SYSTEM_ACTOR_ID);
    let original_name = input.name.clone();
    input.name = repository.name.clone();
    assert!(backups.create_repository(creator, &input).await.is_err());
    input.name = original_name;
    let repository = backups
        .create_repository(
            citadel_primitives::ActorId::new(citadel_identity::SYSTEM_ACTOR_ID),
            &input,
        )
        .await
        .unwrap();
    input.name = format!("second-{}", Uuid::now_v7());
    assert!(backups.create_repository(creator, &input).await.is_err());
    assert!(
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM secretusegrants WHERE secretid=$1 AND scope='Creator')"
        )
        .bind(pending.id)
        .fetch_one(&pool)
        .await
        .unwrap()
    );
    assert_eq!(
        resolver
            .resolve(pending.id, "BackupRepository", repository.id)
            .await
            .unwrap()
            .as_str(),
        "pending-value"
    );
    assert!(
        resolver
            .resolve(pending.id, "BackupRepository", Uuid::now_v7())
            .await
            .is_err()
    );
}
