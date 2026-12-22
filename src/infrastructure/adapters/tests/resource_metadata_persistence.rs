use std::sync::Arc;

use citadel_adapters::persistence::postgres::bindings::PostgresBindingRepository;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_bindings::BindingRepository;
use citadel_bindings::BindingValidation;
use citadel_bindings::ExternalSecretInput;
use citadel_bindings::ExternalSecretPatch;
#[path = "secret_value_resolution/fixture.rs"]
mod fixture;

use citadel_bindings::ResourceBindingKind;
use citadel_bindings::ResourceBindingScope;
use citadel_bindings::SecretDeliveryMode;

use citadel_bindings::SecretService;
use citadel_bindings::validate_binding;
use citadel_database::MigrationRunner;
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_primitives::ActorId;
use citadel_registries::NewRegistry;
use citadel_registries::RegistryMutationKind;
use citadel_registries::RegistryPatch;
use citadel_registries::RegistryStatus;
use citadel_tags::NewTag;
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires CITADEL_METADATA_DATABASE_URL"]
async fn metadata_mutations_are_atomic_and_credentials_are_protected() {
    let database_url = std::env::var("CITADEL_METADATA_DATABASE_URL")
        .expect("CITADEL_METADATA_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let store = Arc::new(PostgresBindingRepository::new(pool.clone()));
    let tag_store =
        citadel_adapters::persistence::postgres::tags::PostgresTagRepository::new(pool.clone());
    let registry_store =
        citadel_adapters::persistence::postgres::registries::PostgresRegistryRepository::new(
            pool.clone(),
        );
    use citadel_registries::RegistryRepository;
    use citadel_tags::TagRepository;
    let actor = ActorId::new(SYSTEM_ACTOR_ID);

    let suffix = Uuid::now_v7().simple().to_string();
    let tag = tag_store
        .create_tag(
            actor,
            &NewTag {
                name: format!("metadata-{suffix}"),
                color: "#112233".into(),
            },
        )
        .await
        .unwrap();
    let registry = registry_store
        .create_registry(
            actor,
            &NewRegistry {
                checked_revision: None,
                credential_id: None,
                name: format!("registry-{suffix}"),
                registry_host: "registry.example.test".into(),
                status: RegistryStatus::Active,
                configuration: json!({"$type":"Custom"}),
                description: None,
                tag_ids: vec![tag.id],
            },
        )
        .await
        .unwrap();
    assert_eq!(registry.tags.len(), 1);
    assert_eq!(registry.audit.created_by_actor_id, actor);
    let referenced = [registry.id, registry.id, Uuid::now_v7()];
    for (admin, expected) in [(true, vec![registry.id]), (false, vec![])] {
        let rows = registry_store
            .list_registries(
                ActorId::new(Uuid::now_v7()),
                admin,
                citadel_registries::RegistryListFilter::Ids(&referenced),
            )
            .await
            .unwrap();
        assert_eq!(
            rows.into_iter().map(|row| row.id).collect::<Vec<_>>(),
            expected
        );
    }
    let (activity_status, activity_info): (String, String) = sqlx::query_as(
        "SELECT status, info FROM activityevents WHERE resourceid=$1 AND eventtype='RegistryCreated'",
    )
    .bind(registry.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(activity_status, "Success");
    assert!(activity_info.contains("\"Configuration\""));
    let activity: serde_json::Value = serde_json::from_str(&activity_info).unwrap();
    assert!(
        activity["Registry"]["Configuration"]
            .get("Password")
            .is_none()
    );
    assert!(!activity_info.contains("credentialId"));
    assert!(!activity_info.contains("CredentialId"));
    assert!(!activity_info.contains("\"Password\":\"secret\""));

    let missing_tag = Uuid::now_v7();
    let failed = registry_store
        .update_registry(
            actor,
            registry.id,
            &RegistryPatch {
                name: Some(format!("must-not-commit-{suffix}")),
                tag_ids: Some(vec![missing_tag]),
                ..RegistryPatch::default()
            },
            RegistryMutationKind::Update,
        )
        .await;
    assert!(matches!(
        failed,
        Err(citadel_registries::RegistryError::Validation(_))
    ));
    let unchanged = registry_store.get_registry(registry.id).await.unwrap();
    assert_eq!(unchanged.name, registry.name);
    assert_eq!(unchanged.tags[0].id, tag.id);
    assert_eq!(unchanged.audit, registry.audit);
    let editor = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(editor.value())
        .execute(&pool)
        .await
        .unwrap();
    let updated = registry_store
        .update_registry(
            editor,
            registry.id,
            &RegistryPatch {
                description: citadel_primitives::PatchField::Value("Updated description".into()),
                ..RegistryPatch::default()
            },
            RegistryMutationKind::Update,
        )
        .await
        .unwrap();
    assert_eq!(updated.audit, registry.audit);
    assert_eq!(
        registry_store
            .get_registry(registry.id)
            .await
            .unwrap()
            .audit,
        registry.audit
    );

    let service = SecretService::new(
        store.clone(),
        Arc::new(AesGcmSecretProtector::new(&[17_u8; 32]).unwrap()),
    );
    let secret = service
        .create_internal_secret(
            &format!("secret-{suffix}"),
            "not-plain-text",
            citadel_bindings::SecretUseScope::Global,
        )
        .await
        .unwrap();
    let encrypted: String =
        sqlx::query_scalar("SELECT encryptedvalue FROM internalsecretvalues WHERE secretid=$1")
            .bind(secret.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_ne!(encrypted, "not-plain-text");
    assert!(!encrypted.contains("not-plain-text"));

    validate_binding(BindingValidation {
        name: "TOKEN",
        kind: ResourceBindingKind::Secret,
        scope: ResourceBindingScope::Global,
        resource_id: None,
        value: None,
        secret_id: Some(secret.id),
        delivery: Some(SecretDeliveryMode::EnvironmentVariable),
        target_path: None,
    })
    .unwrap();
    let (admin, credentials, provider) = fixture::vault(
        &pool,
        Arc::new(AesGcmSecretProtector::new(&[17; 32]).unwrap()),
        "https://vault.example.test/".into(),
        "/secret/",
        "vault-token",
    )
    .await;
    let change = |id, expected, entry| citadel_bindings::BindingChange {
        actor: admin,
        id,
        scope: ResourceBindingScope::Global,
        resource_id: None,
        expected,
        inherited: None,
        incoming: None,
        entry,
    };
    let bindings = store
        .change_binding(change(
            None,
            None,
            Some(citadel_bindings::BindingEntry {
                name: "TOKEN".into(),
                source: citadel_bindings::BindingSource::Existing(secret.id),
            }),
        ))
        .await
        .unwrap();
    assert!(!bindings.credential_usage_changed);
    let bindings = bindings.value;
    assert_eq!(bindings.entries.len(), 1);
    assert_eq!(bindings.entries[0].value, None);
    let provider_configuration: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(provider)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!provider_configuration.contains("vault-token"));

    let updated_provider = credentials
        .update(
            admin,
            true,
            provider,
            citadel_credentials::UpdateCredential {
                row_version: 1,
                name: Some(format!("updated-{suffix}")),
                description: citadel_primitives::PatchField::Missing,
                tag_ids: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        updated_provider.scope.destination,
        "https://vault.example.test"
    );
    assert_eq!(updated_provider.scope.mount_path.as_deref(), Some("secret"));
    let preserved_configuration: String =
        sqlx::query_scalar("SELECT protectedconfiguration FROM credentials WHERE id=$1")
            .bind(provider)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(preserved_configuration, provider_configuration);

    let external_secret = store
        .create_external_secret(
            admin,
            &ExternalSecretInput {
                name: format!("METADATA_{suffix}").to_uppercase(),
                reference: citadel_bindings::ExternalReference::VaultKvV2(
                    citadel_bindings::VaultReference {
                        credential_id: provider,
                        external_path: "services/citadel".into(),
                        external_key: "token".into(),
                        external_version: Some(3),
                    },
                ),
            },
        )
        .await
        .unwrap();
    let omitted_version = ExternalSecretPatch {
        expected: external_secret.revision,
        confirm_impact: true,
        reference: Some(citadel_bindings::ExternalReference::VaultKvV2(
            citadel_bindings::VaultReference {
                credential_id: provider,
                external_path: "services/citadel".into(),
                external_key: "rotated-token".into(),
                external_version: Some(3),
            },
        )),
        ..Default::default()
    };
    let external_secret = store
        .update_external_secret(admin, external_secret.id, &omitted_version)
        .await
        .unwrap();
    assert!(!external_secret.credential_usage_changed);
    let external_secret = external_secret.value;
    assert_eq!(
        external_secret.external_key.as_deref(),
        Some("rotated-token")
    );
    assert_eq!(external_secret.external_version, Some(3));
    // Change the row at commit so a second read would return another edit's metadata.
    sqlx::raw_sql(
        "
        CREATE FUNCTION edit_reference_at_commit() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            UPDATE secretdefinitions SET externalkey='later-edit' WHERE id=NEW.id;
            RETURN NULL;
        END $$;
        CREATE CONSTRAINT TRIGGER edit_reference_at_commit AFTER UPDATE ON secretdefinitions
        DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
        WHEN (OLD.externalversion IS NOT NULL AND NEW.externalversion IS NULL)
        EXECUTE FUNCTION edit_reference_at_commit();
    ",
    )
    .execute(&pool)
    .await
    .unwrap();
    let cleared_version = ExternalSecretPatch {
        expected: external_secret.revision,
        confirm_impact: true,
        reference: Some(citadel_bindings::ExternalReference::VaultKvV2(
            citadel_bindings::VaultReference {
                credential_id: provider,
                external_path: "services/citadel".into(),
                external_key: "rotated-token".into(),
                external_version: None,
            },
        )),
        ..Default::default()
    };
    let external_secret = store
        .update_external_secret(admin, external_secret.id, &cleared_version)
        .await
        .unwrap();
    assert!(!external_secret.credential_usage_changed);
    let external_secret = external_secret.value;
    sqlx::raw_sql("DROP TRIGGER edit_reference_at_commit ON secretdefinitions; DROP FUNCTION edit_reference_at_commit()")
        .execute(&pool).await.unwrap();
    assert_eq!(external_secret.external_version, None);
    assert_eq!(
        external_secret.external_key.as_deref(),
        Some("rotated-token")
    );
    let latest = store
        .secret_definition(external_secret.id, citadel_bindings::SecretUseScope::Global)
        .await
        .unwrap();
    assert_eq!(latest.external_key.as_deref(), Some("later-edit"));
    store
        .delete_secret_definition(admin, external_secret.id)
        .await
        .unwrap();

    credentials.delete(admin, &[provider]).await.unwrap();
    store
        .change_binding(change(
            Some(bindings.entries[0].id),
            Some(bindings.entries[0].revision.clone()),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM secretdefinitions WHERE id=$1 OR name=$2",
        )
        .bind(secret.id)
        .bind(format!("secret-{suffix}"))
        .fetch_one(&pool)
        .await
        .unwrap(),
        1,
        "a separately saved definition survives removal of its binding"
    );
    store
        .delete_secret_definition(admin, secret.id)
        .await
        .unwrap();
    registry_store
        .delete_registries(actor, &[registry.id])
        .await
        .unwrap();
    tag_store.delete_tag(tag.id).await.unwrap();
}

#[tokio::test]
#[ignore = "requires CITADEL_METADATA_DATABASE_URL"]
async fn concurrent_tag_creation_keeps_one_normalized_name() {
    let database_url = std::env::var("CITADEL_METADATA_DATABASE_URL")
        .expect("CITADEL_METADATA_DATABASE_URL is required for this fixture");
    MigrationRunner::migrate(&database_url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .unwrap();
    let tag_store = citadel_adapters::persistence::postgres::tags::PostgresTagRepository::new(pool);
    use citadel_tags::TagRepository;
    let actor = ActorId::new(SYSTEM_ACTOR_ID);
    let suffix = Uuid::now_v7().simple().to_string();
    let first = NewTag {
        name: format!("Concurrent-{suffix}"),
        color: "#112233".into(),
    };
    let second = NewTag {
        name: format!("concurrent-{suffix}"),
        color: "#445566".into(),
    };

    let (first_result, second_result) = tokio::join!(
        tag_store.create_tag(actor, &first),
        tag_store.create_tag(actor, &second)
    );
    let results = [first_result, second_result];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(citadel_tags::TagError::Conflict(_))))
            .count(),
        1
    );

    let created = results.into_iter().find_map(Result::ok).unwrap();
    tag_store.delete_tag(created.id).await.unwrap();
}
