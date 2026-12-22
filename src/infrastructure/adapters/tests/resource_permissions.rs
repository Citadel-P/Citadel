#[path = "resource_permissions/team_scope.rs"]
mod team_scope;

use citadel_adapters::persistence::postgres::alerts::PostgresAlertRepository;
use citadel_adapters::persistence::postgres::scripts::PostgresScriptRepository;
use citadel_alerts::{AlertChannelConfiguration, AlertRepository};
use citadel_database::MigrationRunner;
use citadel_primitives::{ActorId, PermissionLevel, ResourceType};
use citadel_scripts::{ScriptConfiguration, ScriptRepository};
use citadel_tags::{NewTag, TagRepository};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires disposable CITADEL_EXECUTION_DATABASE_URL"]
async fn migrated_lists_and_capabilities_reject_invalid_permission_levels() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let actor = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(actor.value())
        .execute(&pool)
        .await
        .unwrap();
    let tags =
        citadel_adapters::persistence::postgres::tags::PostgresTagRepository::new(pool.clone());
    let tag = tags
        .create_tag(
            actor,
            &NewTag {
                name: format!("ordinal-{}", actor.value()),
                color: "#abcdef".into(),
            },
        )
        .await
        .unwrap();
    let alerts = PostgresAlertRepository::new(pool.clone()).with_protector(std::sync::Arc::new(
        citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
            .unwrap(),
    ));
    let channel = alerts
        .create_channel(
            actor,
            &AlertChannelConfiguration {
                name: format!("ordinal-{}", actor.value()),
                alert_destination: "Generic".into(),
                url: "https://example.test/hook".into(),
                is_active: true,
            },
        )
        .await
        .unwrap();
    let scripts = PostgresScriptRepository::new(pool.clone());
    let mut input: ScriptConfiguration = serde_json::from_value(json!({
        "name":format!("ordinal-{}", actor.value()), "code":"console.log('ok')",
        "enabled":true,"scheduleEnabled":false,"alertOnFailure":false
    }))
    .unwrap();
    input.validate(actor).unwrap();
    let action = scripts.create(actor, &input).await.unwrap();
    sqlx::query("INSERT INTO resourcetags(resourcetype, resourceid, tagid, createdbyactorid) VALUES ('Script',$1,$2,$3)")
        .bind(action.id).bind(tag.id).bind(actor.value()).execute(&pool).await.unwrap();
    // Create grants are unrelated to this reader: test only the explicit ACLs.
    let reader = ActorId::new(Uuid::now_v7());
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'System')")
        .bind(reader.value())
        .execute(&pool)
        .await
        .unwrap();
    for (kind, id) in [
        (ResourceType::Tag, tag.id),
        (ResourceType::AlertChannel, channel.id),
        (ResourceType::Script, action.id),
    ] {
        sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,0,$3,$4,0)")
            .bind(Uuid::now_v7()).bind(reader.value()).bind(id).bind(kind as i32)
            .execute(&pool).await.unwrap();
    }
    for (raw, visible, level) in [
        (0, false, PermissionLevel::None),
        (1, true, PermissionLevel::Read),
        (2, true, PermissionLevel::Write),
        (4, true, PermissionLevel::Execute),
        (3, false, PermissionLevel::None),
        (7, false, PermissionLevel::None),
    ] {
        sqlx::query("UPDATE resourceaccesses SET permissionlevel=$2 WHERE actorid=$1")
            .bind(reader.value())
            .bind(raw)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            alerts
                .list_channels(reader, false)
                .await
                .unwrap()
                .iter()
                .any(|c| c.id == channel.id),
            visible,
            "Alert level {raw}"
        );
        assert_eq!(
            scripts
                .list(reader, false, &[], None)
                .await
                .unwrap()
                .iter()
                .any(|a| a.id == action.id),
            visible,
            "Script level {raw}"
        );
        // Reuse the same tagged statement across administrator and restricted
        // reads. Both the grant and owner must be checked on every execution.
        for (principal, admin, expected) in [(actor, true, true), (reader, false, visible)] {
            let rows = scripts
                .list(
                    principal,
                    admin,
                    std::slice::from_ref(&tag.name),
                    Some(action.id),
                )
                .await
                .unwrap();
            assert_eq!(rows.len(), usize::from(expected));
        }
        assert!(
            scripts
                .list(
                    actor,
                    true,
                    std::slice::from_ref(&tag.name),
                    Some(Uuid::now_v7())
                )
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            tags.list_tags(reader, false)
                .await
                .unwrap()
                .iter()
                .any(|item| item.id == tag.id),
            visible,
            "Tag level {raw}"
        );
        let permissions = scripts.permissions(reader, &[action.id]).await;
        if matches!(raw, 3 | 7) {
            // Lists filter corrupt grants out; loading explicit capabilities
            // rejects invalid persisted enum values instead of granting access.
            assert!(matches!(
                permissions,
                Err(citadel_scripts::ScriptError::Storage(message))
                    if message.contains("unknown persisted PermissionLevel")
            ));
        } else {
            assert_eq!(permissions.unwrap()[&action.id], level);
        }
    }
    pool.close().await;
}
