use super::*;
use citadel_primitives::AuthorizedResource;
use citadel_swarm_services::{SwarmServiceImageInfo, SwarmServiceSynchronizationState};
use citadel_tags::TagSummary;

pub(super) fn map_service(
    key: Protector<'_>,
    row: PgRow,
) -> Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError> {
    let spec = SwarmServiceSpec::from_storage_value(
        open_spec(key, row.try_get("spec").map_err(storage)?).map_err(storage)?,
    )?;
    let desired: String = row.try_get("desiredspechash").map_err(storage)?;
    let applied: Option<String> = row.try_get("lastapplieddesiredspechash").map_err(storage)?;
    let live: Option<String> = row.try_get("liveruntimehash").map_err(storage)?;
    let applied_runtime: Option<String> = row.try_get("lastappliedruntimehash").map_err(storage)?;
    let is_adopted = adoption::is_adopted(&row)?;
    let mut digest: Option<String> = row.try_get("monitor_digest").map_err(storage)?;
    let mut synchronization_state = row
        .try_get::<&str, _>("effective_synchronization_state")
        .map_err(storage)?
        .parse()
        .map_err(storage)?;
    let pending = if is_adopted {
        if digest.is_some() && !matches_adopted_tag(&row, &spec)? {
            digest = None;
        }
        let pending = !adoption::matches_baseline(&row, &spec)?;
        if !pending
            && synchronization_state == SwarmServiceSynchronizationState::DesiredChangesPending
        {
            synchronization_state = SwarmServiceSynchronizationState::InSync;
        }
        pending
    } else {
        applied.as_deref() != Some(desired.as_str())
    };
    let level: i32 = row.try_get("permission_level").map_err(storage)?;
    let specific: i32 = row.try_get("permission_specific").map_err(storage)?;
    let operation_id: Option<Uuid> = row.try_get("operationid").map_err(storage)?;
    let current_operation = operation_id
        .map(|id| {
            Ok(SwarmServiceOperation {
                id,
                kind: row
                    .try_get::<&str, _>("operationkind")
                    .map_err(storage)?
                    .parse()
                    .map_err(storage)?,
                state: row
                    .try_get::<&str, _>("operationstate")
                    .map_err(storage)?
                    .parse()
                    .map_err(storage)?,
                prepared_at: row.try_get("preparedat").map_err(storage)?,
                attempted_at: row.try_get("attemptedat").map_err(storage)?,
                completed_at: row.try_get("completedat").map_err(storage)?,
                result_code: row.try_get("resultcode").map_err(storage)?,
                warnings: row
                    .try_get::<Option<Value>, _>("warnings")
                    .map_err(storage)?
                    .map(json)
                    .transpose()?
                    .unwrap_or_default(),
                result_message: row.try_get("resultmessage").map_err(storage)?,
            })
        })
        .transpose()?;
    let last_checked = match row.try_get::<Option<DateTime<Utc>>, _>("effective_last_checked_at") {
        Ok(Some(value)) => value,
        _ => dotnet_min_datetime(),
    };
    let binding_status: Option<String> = row.try_get("binding_status").map_err(storage)?;
    let checked_digest: Option<String> = row
        .try_get("autoupdatestate_currentdigest")
        .map_err(storage)?;
    // Apply (including recovered Apply) can change the image before another
    // registry check. Its predecessor's notification no longer describes it.
    let stale_check = (is_adopted && digest.is_none())
        || checked_digest
            .as_deref()
            .zip(digest.as_deref())
            .is_some_and(|(checked, active)| {
                !citadel_primitives::image_digests_equal(checked, active)
            });
    Ok(AuthorizedResource {
        resource: citadel_swarm_services::SwarmService {
            published_ports: super::super::workload_ports::swarm(
                row.try_get("published_ports").map_err(storage)?,
            ),
            probe_health: citadel_swarm_services::health::assess(
                json(row.try_get("health_members").map_err(storage)?)?,
                row.try_get::<Option<String>, _>("health_mode")
                    .map_err(storage)?
                    .map(|mode| {
                        Ok::<_, SwarmServiceError>(
                            citadel_primitives::health::AppliedServiceHealth {
                                stack_service_count: None,
                                release_id: None,
                                service: row
                                    .try_get::<Option<String>, _>("dockerserviceid")
                                    .map_err(storage)?
                                    .unwrap_or_default(),
                                mode,
                                desired: row
                                    .try_get::<Option<i32>, _>("desiredtaskcount")
                                    .map_err(storage)?
                                    .unwrap_or(0)
                                    .max(0) as usize,
                                running: row
                                    .try_get::<Option<i32>, _>("runningtaskcount")
                                    .map_err(storage)?
                                    .unwrap_or(0)
                                    .max(0) as usize,
                                stale: row.try_get("health_stale").map_err(storage)?,
                                update_state: row
                                    .try_get::<Option<String>, _>("projection_update_state")
                                    .map_err(storage)?
                                    .unwrap_or_default(),
                                ownership: row
                                    .try_get::<Option<String>, _>("projection_ownership")
                                    .map_err(storage)?
                                    .unwrap_or_default(),
                            },
                        )
                    })
                    .transpose()?,
                row.try_get::<&str, _>("platform_status").map_err(storage)? == "Online",
                row.try_get::<&str, _>("synchronizationstate")
                    .map_err(storage)?
                    == "NeverApplied",
                current_operation.as_ref().map(|operation| operation.state),
                Utc::now().timestamp_millis(),
            ),
            id: row.try_get("id").map_err(storage)?,
            platform_id: row.try_get("platformid").map_err(storage)?,
            name: row.try_get("name").map_err(storage)?,
            description: row.try_get("description").map_err(storage)?,
            docker_name: row.try_get("dockername").map_err(storage)?,
            docker_service_id: row.try_get("dockerserviceid").map_err(storage)?,
            spec,
            health: row
                .try_get::<&str, _>("effective_health")
                .map_err(storage)?
                .parse()
                .map_err(storage)?,
            synchronization_state,
            control_state: row
                .try_get::<&str, _>("controlstate")
                .map_err(storage)?
                .parse()
                .map_err(storage)?,
            auto_update_state: if stale_check {
                AutoUpdateState {
                    last_checked_at: dotnet_min_datetime(),
                    status: citadel_primitives::AutoUpdateStatus::Unknown,
                    current_digest: None,
                    remote_digest: None,
                    last_error: None,
                    image_details: Vec::new(),
                }
            } else {
                AutoUpdateState {
                    last_checked_at: last_checked,
                    image_details: if digest.is_some() && checked_digest.is_some() {
                        row.try_get::<Option<sqlx::types::Json<Vec<_>>>, _>(
                            "autoupdatestate_imagedetails",
                        )
                        .map_err(storage)?
                        .map(|details| details.0)
                        .unwrap_or_default()
                    } else {
                        Vec::new()
                    },
                    status: row
                        .try_get::<&str, _>("autoupdatestate_status")
                        .map_err(storage)?
                        .parse()
                        .map_err(storage)?,
                    current_digest: checked_digest,
                    remote_digest: row
                        .try_get("autoupdatestate_remotedigest")
                        .map_err(storage)?,
                    last_error: row.try_get("autoupdatestate_lasterror").map_err(storage)?,
                }
            },
            is_adopted,
            applied_image_digest: digest,
            binding_status: binding_status.clone(),
            has_pending_desired_changes: binding_status.is_some() || pending,
            has_runtime_drift: matches!((&applied_runtime,&live),(Some(a),Some(b)) if a!=b),
            row_version: row.try_get("rowversion").map_err(storage)?,
            audit: citadel_primitives::AuditMetadata {
                created_at: row.try_get("createdat").map_err(storage)?,
                created_by_actor_id: ActorId::new(
                    row.try_get("createdbyactorid").map_err(storage)?,
                ),
            },
            updated_at: row.try_get("updatedat").map_err(storage)?,

            platform_name: row.try_get("platform_name").map_err(storage)?,
            platform_status: row
                .try_get::<String, _>("platform_status")
                .map_err(storage)?
                .parse()
                .map_err(storage)?,
            running_task_count: row.try_get("runningtaskcount").map_err(storage)?,
            desired_task_count: row.try_get("desiredtaskcount").map_err(storage)?,
            update_state: row.try_get("projection_update_state").map_err(storage)?,
            update_message: row.try_get("updatemessage").map_err(storage)?,
            current_operation,
            tags: decode_tags(row.try_get("tags").map_err(storage)?)?,
            tasks: Some(json(row.try_get("tasks").map_err(storage)?)?),
        },
        effective_permission: decode_permission(
            row.try_get("permission_administrator").map_err(storage)?,
            level,
            specific,
        )?,
    })
}

fn matches_adopted_tag(row: &PgRow, spec: &SwarmServiceSpec) -> Result<bool, SwarmServiceError> {
    let (SwarmServiceImageInfo::External { image_tag, .. }, Some(live), Some(host)) = (
        &spec.image,
        row.try_get::<Option<&str>, _>("service_image")
            .map_err(storage)?,
        row.try_get::<Option<&str>, _>("registryhost")
            .map_err(storage)?,
    ) else {
        return Ok(false);
    };
    let namespace = row.try_get("registry_namespace").map_err(storage)?;
    Ok(
        citadel_platforms::image_reference::qualify_reference(host, namespace, image_tag)
            .is_ok_and(|reference| adoption::tracks_tag(live, &reference)),
    )
}

pub(super) fn ensure_idle(row: &PgRow) -> Result<(), SwarmServiceError> {
    if row.try_get::<String, _>("controlstate").map_err(storage)? == "Idle" {
        Ok(())
    } else {
        Err(SwarmServiceError::Conflict(
            "The Service already has an operation in progress.".to_owned(),
        ))
    }
}
pub(super) fn ensure_swarm_manager(row: &PgRow) -> Result<(), SwarmServiceError> {
    let descriptor: Value = row.try_get("platformdescriptor").map_err(storage)?;
    if descriptor.get("$type").and_then(Value::as_str) != Some("DockerSwarm") {
        return Err(SwarmServiceError::Validation(
            "Managed Services require a Docker Swarm platform.".to_owned(),
        ));
    }
    if row
        .try_get::<String, _>("platform_status")
        .map_err(storage)?
        != "Online"
        || descriptor.get("controlAvailable").and_then(Value::as_bool) == Some(false)
    {
        return Err(SwarmServiceError::Conflict(
            "The Docker Swarm manager is not available.".to_owned(),
        ));
    }
    Ok(())
}
pub(super) fn docker_name(name: &str, id: Uuid) -> String {
    let mut out = String::with_capacity(name.len().min(48) + 9);
    let mut separator = false;
    for ch in name.trim().to_ascii_lowercase().chars() {
        let normalized = if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            ch
        } else {
            '-'
        };
        if normalized == '-' && separator {
            continue;
        }
        out.push(normalized);
        separator = normalized == '-';
        if out.len() >= 48 {
            break;
        }
    }
    let base = out.trim_matches(['-', '_']);
    let base = if base.is_empty() { "service" } else { base };
    format!("{base}-{}", &id.simple().to_string()[..8])
}
pub(super) fn json<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, SwarmServiceError> {
    serde_json::from_value(value).map_err(storage)
}
pub(super) fn dotnet_min_datetime() -> DateTime<Utc> {
    DateTime::from_timestamp(-62_135_596_800, 0).expect(".NET minimum date is representable")
}
pub(super) fn database_error(error: sqlx::Error) -> SwarmServiceError {
    if let sqlx::Error::Database(db) = &error
        && db.code().as_deref() == Some("23505")
    {
        return SwarmServiceError::Conflict(
            "A Service with the same name already exists on this Platform.".to_owned(),
        );
    }
    storage(error)
}
pub(super) fn storage(error: impl std::fmt::Display) -> SwarmServiceError {
    SwarmServiceError::Storage(error.to_string())
}

pub(super) fn decode_permission(
    administrator: bool,
    level: i32,
    specific: i32,
) -> Result<EffectivePermission, SwarmServiceError> {
    super::super::authorization::workload_permission(administrator, level, specific)
        .map_err(SwarmServiceError::Storage)
}
fn decode_tags(value: Value) -> Result<Vec<TagSummary>, SwarmServiceError> {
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
            resource_type: citadel_primitives::ResourceType::SwarmService,
            level: PermissionLevel::Write,
            specific: None
        }));
        assert!(!known.allows(PermissionRequirement {
            resource_type: citadel_primitives::ResourceType::SwarmService,
            level: PermissionLevel::Read,
            specific: Some(citadel_primitives::SpecificPermission::Apply)
        }));
    }
}
