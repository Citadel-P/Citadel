use super::*;
use citadel_primitives::AuthorizedResource;

pub(super) fn read_spec(key: Protector<'_>, value: Value) -> Result<StackSpec, StackError> {
    StackSpec::from_storage_value(open_spec(key, value).map_err(storage)?)
}

// Keep the envelope from the locked release for unchanged webhook inputs.
// Only a new secret (or explicit key rotation) needs new ciphertext.
pub(super) fn store_spec(
    key: Protector<'_>,
    spec: &StackSpec,
    previous: &Value,
) -> Result<Value, StackError> {
    let mut value = spec.to_storage_value()?;
    if let Some(Value::String(secret)) = value.pointer_mut("/Webhook/Secret")
        && let Some(Value::String(stored)) = previous.pointer("/Webhook/Secret")
        && super::super::protected_fields::open(key, stored).map_err(storage)? == *secret
    {
        secret.clone_from(stored);
        return Ok(value);
    }
    seal_spec(key, value).map_err(storage)
}

pub(super) fn map_stack(
    key: Protector<'_>,
    row: PgRow,
) -> Result<AuthorizedResource<citadel_stacks::Stack>, StackError> {
    let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
    let level: i32 = row.try_get("permission_level").map_err(storage)?;
    let specific: i32 = row.try_get("permission_specific").map_err(storage)?;
    let id = row.try_get("id").map_err(storage)?;
    let name: String = row.try_get("name").map_err(storage)?;
    let desired: Option<String> = row.try_get("desired_project").map_err(storage)?;
    let applied: Option<String> = row.try_get("applied_project").map_err(storage)?;
    let project_changed = applied.is_some_and(|project| {
        project != desired.unwrap_or_else(|| normalize_project_name(&name, id))
    });
    let files_pending: bool = row.try_get("files_pending").map_err(storage)?;
    let binding_status: Option<String> = row.try_get("binding_status").map_err(storage)?;
    Ok(AuthorizedResource {
        resource: citadel_stacks::Stack {
            last_applied_git_commit: row.try_get("lastappliedgitcommitsha").map_err(storage)?,
            files_pending,
            binding_status: binding_status.clone(),
            has_pending_desired_changes: binding_status.is_some()
                || files_pending
                || project_changed
                || row.try_get("spec_pending").map_err(storage)?,
            catalog_git: row
                .try_get::<Option<Value>, _>("catalog_git")
                .map_err(storage)?
                .map(serde_json::from_value)
                .transpose()
                .map_err(storage)?,
            published_ports: super::super::workload_ports::stack(
                row.try_get("published_ports").map_err(storage)?,
            ),
            probe_health: citadel_stacks::health::assess(
                serde_json::from_value(row.try_get("health_members").map_err(storage)?)
                    .map_err(storage)?,
                row.try_get::<Option<Value>, _>("health_applied_spec")
                    .map_err(storage)?
                    .map(StackSpec::from_storage_value)
                    .transpose()?
                    .as_ref(),
                if descriptor.get("$type").and_then(Value::as_str) == Some("DockerSwarm") {
                    Some(
                        serde_json::from_value(row.try_get("health_services").map_err(storage)?)
                            .map_err(storage)?,
                    )
                } else {
                    None
                },
                row.try_get::<&str, _>("release_status")
                    .map_err(storage)?
                    .parse()
                    .map_err(storage)?,
                row.try_get::<&str, _>("platform_status").map_err(storage)? == "Online",
                row.try_get::<&str, _>("controlstate").map_err(storage)? == "Processing",
                Utc::now().timestamp_millis(),
            ),
            id,
            name,
            description: row.try_get("description").map_err(storage)?,
            stack_source: parse_stack_source(row.try_get("stacksource").map_err(storage)?)?,
            stack_update_state: StackUpdateState::from_storage_value(
                row.try_get("stackupdatestate").map_err(storage)?,
            )?,
            drift_policy: StackDriftPolicy::from_storage_value(
                row.try_get("driftpolicy").map_err(storage)?,
            )?,

            control_state: row
                .try_get::<&str, _>("controlstate")
                .map_err(storage)?
                .parse()
                .map_err(storage)?,
            current_stack_release_id: row.try_get("currentstackreleaseid").map_err(storage)?,
            row_version: row.try_get("rowversion").map_err(storage)?,

            audit: citadel_primitives::AuditMetadata {
                created_at: row.try_get("createdat").map_err(storage)?,
                created_by_actor_id: citadel_primitives::ActorId::new(
                    row.try_get("createdbyactorid").map_err(storage)?,
                ),
            },

            status: row
                .try_get::<&str, _>("release_status")
                .map_err(storage)?
                .parse::<StackReleaseStatus>()
                .map_err(storage)?,
            platform_type: crate::persistence::postgres::platforms::classification::platform_kind(
                descriptor
                    .get("$type")
                    .or_else(|| descriptor.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("Docker"),
            )
            .map_err(storage)?,
            platform_id: Some(row.try_get("platformid").map_err(storage)?),
            has_copied_storage: row.try_get("has_copied_storage").map_err(storage)?,
            host_source_access: if let Some(level) = row.try_get("host_level").map_err(storage)? {
                let platform = decode_permission(
                    row.try_get("permission_administrator").map_err(storage)?,
                    level,
                    row.try_get("host_specific").map_err(storage)?,
                )?;
                citadel_stacks::host::HostSourceAccess {
                    has_history: row.try_get("host_history").map_err(storage)?,
                    deployment_enabled: row.try_get("host_deployment").map_err(storage)?,
                    review: platform.allows(policy::HostStackSources::REQUIREMENT),
                    manage: platform.allows(policy::ManageHostStackSources::REQUIREMENT),
                }
            } else {
                Default::default()
            },
            version: Some(row.try_get("version").map_err(storage)?),
            spec: row
                .try_get::<Option<Value>, _>("spec")
                .map_err(storage)?
                .map(|value| read_spec(key, value))
                .transpose()?,
            source: row
                .try_get::<Option<Value>, _>("source")
                .map_err(storage)?
                .map(StackReleaseSource::from_storage_value)
                .transpose()?,
            resource_bindings: row
                .try_get::<Option<Value>, _>("resourcebindings")
                .map_err(storage)?
                .map(ResourceBindingSnapshot::list_from_storage_value)
                .transpose()?,
            platform_status: row
                .try_get::<String, _>("platform_status")
                .map_err(storage)?
                .parse()
                .map_err(storage)?,
            platform_name: Some(row.try_get("platform_name").map_err(storage)?),
            tags: decode_tags(row.try_get("tags").map_err(storage)?)?,
            latest_activity: row
                .try_get::<Option<Value>, _>("latest_activity")
                .map_err(storage)?
                .map(serde_json::from_value)
                .transpose()
                .map_err(storage)?,
        },
        effective_permission: decode_permission(
            row.try_get("permission_administrator").map_err(storage)?,
            level,
            specific,
        )?,
    })
}

pub(super) fn map_release(key: Protector<'_>, row: PgRow) -> Result<StackRelease, StackError> {
    Ok(citadel_stacks::StackRelease {
        id: row.try_get("id").map_err(storage)?,
        stack_id: row.try_get("stackid").map_err(storage)?,
        platform_id: row.try_get("platformid").map_err(storage)?,
        status: row
            .try_get::<&str, _>("status")
            .map_err(storage)?
            .parse::<StackReleaseStatus>()
            .map_err(storage)?,
        version: row.try_get("version").map_err(storage)?,
        spec: read_spec(key, row.try_get("spec").map_err(storage)?)?,
        source: row
            .try_get::<Option<Value>, _>("source")
            .map_err(storage)?
            .map(StackReleaseSource::from_storage_value)
            .transpose()?,
        resource_bindings: row
            .try_get::<Option<Value>, _>("resourcebindings")
            .map_err(storage)?
            .map(ResourceBindingSnapshot::list_from_storage_value)
            .transpose()?,
        created_at: row.try_get("createdat").map_err(storage)?,
        created_by_actor_id: row.try_get("createdbyactorid").map_err(storage)?,

        actor_name: row.try_get("actor_name").map_err(storage)?,
        actor_type: row.try_get("actor_type").map_err(storage)?,
        platform_status: row
            .try_get::<String, _>("platform_status")
            .map_err(storage)?
            .parse()
            .map_err(storage)?,
        platform_name: Some(row.try_get("platform_name").map_err(storage)?),
    })
}
pub(super) fn ensure_idle(row: &PgRow) -> Result<(), StackError> {
    if row.try_get::<&str, _>("stacksource").map_err(storage)? == "Host" {
        return Err(StackError::Validation(
            "Use the reviewed Host operation. To detach this Stack, use Stop managing.".into(),
        ));
    }
    if row
        .try_get::<Option<String>, _>("controlstate")
        .map_err(storage)?
        .as_deref()
        != Some("Idle")
    {
        return Err(StackError::Conflict(
            "The Stack has an operation in progress.".to_owned(),
        ));
    }
    Ok(())
}
pub(super) fn parse_stack_source(value: &str) -> Result<StackSource, StackError> {
    match value {
        "WebEditor" => Ok(StackSource::WebEditor),
        "Git" => Ok(StackSource::Git),
        "Host" => Ok(StackSource::Host),
        _ => Err(StackError::Storage(format!(
            "invalid Stack source '{value}'"
        ))),
    }
}
pub(super) fn storage(error: impl std::fmt::Display) -> StackError {
    StackError::Storage(error.to_string())
}
pub(super) fn database_error(error: sqlx::Error) -> StackError {
    match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            StackError::Conflict("A Stack with the same identity already exists.".to_owned())
        }
        sqlx::Error::Database(db) if db.is_foreign_key_violation() => {
            StackError::Validation("A referenced Stack resource does not exist.".to_owned())
        }
        _ => storage(error),
    }
}

pub(super) fn decode_permission(
    administrator: bool,
    level: i32,
    specific: i32,
) -> Result<EffectivePermission, StackError> {
    super::super::authorization::workload_permission(administrator, level, specific)
        .map_err(StackError::Storage)
}
fn decode_tags(value: Value) -> Result<Vec<TagSummary>, StackError> {
    serde_json::from_value(value).map_err(storage)
}

#[cfg(test)]
mod permission_tests {
    use super::*;

    #[test]
    fn persisted_hierarchy_is_checked_and_admin_is_explicit() {
        for invalid in [3, 7, -1, 8] {
            assert!(decode_permission(false, invalid, 0).is_err());
        }
        assert_eq!(
            decode_permission(true, 0, 0).unwrap(),
            EffectivePermission::Administrator
        );
        let known = decode_permission(false, 4, 1 << 30).unwrap();
        assert!(known.allows(PermissionRequirement {
            resource_type: citadel_primitives::ResourceType::Stack,
            level: citadel_primitives::PermissionLevel::Write,
            specific: None
        }));
        assert!(!known.allows(PermissionRequirement {
            resource_type: citadel_primitives::ResourceType::Stack,
            level: citadel_primitives::PermissionLevel::Read,
            specific: Some(citadel_primitives::SpecificPermission::Apply)
        }));
    }
}
