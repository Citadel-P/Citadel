use super::*;
use crate::connectors::routing::swarm_services::SwarmServiceRuntimeRouter;
use citadel_contracts::citadel::swarm::v1::SwarmServiceMessage;
use citadel_platforms::image_reference::{canonical_reference, repository};
use citadel_primitives::AuthorizedResource;
use citadel_swarm_services::{adoption::*, *};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use sqlx::ValueRef;
use subtle::ConstantTimeEq;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub struct PostgresSwarmServiceAdoption {
    pool: PgPool,
    runtime: SwarmServiceRuntimeRouter,
    key: Zeroizing<Vec<u8>>,
}
impl PostgresSwarmServiceAdoption {
    pub fn new(pool: PgPool, runtime: SwarmServiceRuntimeRouter, key: &[u8]) -> Self {
        Self {
            pool,
            runtime,
            key: Zeroizing::new(key.to_vec()),
        }
    }
    async fn load(
        &self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<(String, SwarmServiceMessage), SwarmServiceError> {
        if platform.is_nil() || id.is_empty() || id.len() > 255 {
            return Err(validation("Invalid Platform or Docker Service id."));
        }
        let mut tx = self.pool.begin().await.map_err(storage)?;
        ensure_platform(&mut tx, actor, admin, platform, true).await?;
        if !admin
            && (!has_access(
                &mut tx,
                actor,
                Uuid::nil(),
                policy::CreateSwarmService::REQUIREMENT,
            )
            .await?
                || !has_access(
                    &mut tx,
                    actor,
                    platform,
                    PermissionRequirement {
                        resource_type: ResourceType::Platform,
                        level: PermissionLevel::Read,
                        specific: Some(citadel_primitives::SpecificPermission::Inspect),
                    },
                )
                .await?)
        {
            return Err(SwarmServiceError::Forbidden);
        }
        eligible(&mut tx, platform, id).await?;
        let name = sqlx::query_scalar("SELECT name FROM platforms WHERE id=$1")
            .bind(platform)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        let service = self.runtime.inspect_service(platform, id, cancel).await?;
        if service.id != id || service.name.len() > 63 || service.definition.is_none() {
            return Err(conflict(
                "Docker did not return a Service that Citadel can adopt.",
            ));
        }
        let mut tx = self.pool.begin().await.map_err(storage)?;
        ownership(
            &mut tx,
            &serde_json::to_value(&service.labels).map_err(storage)?,
        )
        .await?;
        tx.commit().await.map_err(storage)?;
        Ok((name, service))
    }
    fn fingerprint(
        &self,
        platform: Uuid,
        service: &SwarmServiceMessage,
    ) -> Result<String, SwarmServiceError> {
        let labels: std::collections::BTreeMap<_, _> = service.labels.iter().collect();
        let value = serde_json::to_vec(&(
            platform,
            &service.id,
            service.version_index,
            &service.runtime_hash,
            &service.name,
            &service.image,
            labels,
        ))
        .map_err(storage)?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).map_err(storage)?;
        mac.update(b"citadel-swarm-service-adoption-v1\0");
        mac.update(&value);
        Ok(mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect())
    }
}
fn validation(message: &str) -> SwarmServiceError {
    SwarmServiceError::Validation(message.into())
}
fn conflict(message: &str) -> SwarmServiceError {
    SwarmServiceError::Conflict(message.into())
}

async fn eligible(
    tx: &mut Transaction<'_, Postgres>,
    platform: Uuid,
    id: &str,
) -> Result<i64, SwarmServiceError> {
    let row = sqlx::query("SELECT isstale,ownership,labels,versionindex FROM swarmserviceprojections WHERE platformid=$1 AND dockerserviceid=$2 FOR UPDATE")
        .bind(platform).bind(id).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or(SwarmServiceError::NotFound)?;
    if row.get::<bool, _>("isstale") {
        return Err(conflict(
            "Swarm Service inventory is stale. Refresh the platform and try again.",
        ));
    }
    if !matches!(
        row.get::<String, _>("ownership").as_str(),
        "Unmanaged" | "CitadelService"
    ) {
        return Err(conflict(
            "Service is managed or belongs to a Stack. Import a Stack together.",
        ));
    }
    ownership(tx, &row.get::<Value, _>("labels")).await?;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM swarmservices WHERE platformid=$1 AND dockerserviceid=$2)",
    )
    .bind(platform)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(storage)?;
    if exists {
        return Err(conflict("Swarm Service is already managed by Citadel."));
    }
    row.try_get("versionindex").map_err(storage)
}
async fn ownership(
    tx: &mut Transaction<'_, Postgres>,
    labels: &Value,
) -> Result<(), SwarmServiceError> {
    if labels.get(citadel_primitives::SOPS_ENV_LABEL).is_some() {
        return Err(conflict(
            "Services using SOPS cannot be adopted from Docker.",
        ));
    }
    if labels["com.docker.stack.namespace"]
        .as_str()
        .is_some_and(|v| !v.trim().is_empty())
    {
        return Err(conflict(
            "Services owned by a Docker stack must be imported with their stack.",
        ));
    }
    if !labels.as_object().is_some_and(|l| {
        l.keys()
            .any(|k| k.to_ascii_lowercase().starts_with("com.citadel."))
    }) {
        return Ok(());
    }
    let owner = labels["com.citadel.service-id"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok());
    if owner.is_none()
        || !labels["com.citadel.managed"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        || labels.get("com.citadel.stack-id").is_some()
        || labels.get("com.citadel.deployment-id").is_some()
        || labels.get("com.citadel.system").is_some()
    {
        return Err(conflict(
            "Swarm Service has conflicting Citadel ownership labels.",
        ));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM swarmservices WHERE id=$1)")
        .bind(owner)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
    if exists {
        return Err(conflict(
            "Swarm Service is owned by an existing Citadel Service.",
        ));
    }
    Ok(())
}

impl SwarmServiceAdoptionPort for PostgresSwarmServiceAdoption {
    fn draft<'a>(
        &'a self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<SwarmServiceAdoptionDraft, SwarmServiceError>> {
        Box::pin(async move {
            let (platform_name, service) = self.load(actor, admin, platform, id, cancel).await?;
            let mut spec = definition(&service)?;
            let mut issues: Vec<_> = service
                .adoption_warnings
                .iter()
                .enumerate()
                .map(|(i, message)| SwarmServiceAdoptionIssue {
                    code: format!("unsupported-{}", i + 1),
                    message: message.clone(),
                })
                .collect();
            for entry in &mut spec.environment {
                if let Some((name, value)) = entry.split_once('=')
                    && citadel_primitives::is_sensitive_environment_name(name)
                    && !value.is_empty()
                {
                    issues.push(SwarmServiceAdoptionIssue { code: format!("sensitive-environment-{}",issues.len()+1),
                            message: format!("Enter a new value or Citadel binding for sensitive environment variable '{name}'.") });
                    *entry = format!("{name}=********");
                }
            }
            Ok(SwarmServiceAdoptionDraft {
                name: available_service_name(&self.pool, platform, &service.name, false).await?,
                description: Some(format!(
                    "Adopted from Docker Swarm Service {}.",
                    service.name
                )),
                preview_fingerprint: self.fingerprint(platform, &service)?,
                source: SwarmServiceAdoptionSource {
                    docker_service_id: service.id,
                    name: service.name,
                    platform_id: platform,
                    platform_name,
                },
                spec,
                issues,
            })
        })
    }
    fn adopt<'a>(
        &'a self,
        actor: ActorId,
        admin: bool,
        platform: Uuid,
        id: &'a str,
        input: &'a AdoptSwarmService,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<
        'a,
        Result<AuthorizedResource<citadel_swarm_services::SwarmService>, SwarmServiceError>,
    > {
        Box::pin(async move {
            if input.spec.sops.is_some() {
                return Err(validation(
                    "Add encrypted environment files after adoption.",
                ));
            }
            let (_, service) = self.load(actor, admin, platform, id, cancel).await?;
            if !bool::from(
                self.fingerprint(platform, &service)?
                    .as_bytes()
                    .ct_eq(input.preview_fingerprint.as_bytes()),
            ) {
                return Err(conflict(
                    "Docker Service configuration changed. Reload the adoption draft and review it again.",
                ));
            }
            let SwarmServiceImageInfo::External {
                registry_id,
                image_tag,
                ..
            } = &input.spec.image
            else {
                return Err(validation(
                    "Select an external image from the Docker Service's current image repository.",
                ));
            };
            if input
                .spec
                .environment
                .iter()
                .filter_map(|v| v.split_once('='))
                .any(|(n, v)| {
                    citadel_primitives::is_sensitive_environment_name(n) && v == "********"
                })
            {
                return Err(validation(
                    "Enter new values or Citadel bindings for redacted sensitive environment variables.",
                ));
            }
            let create = CreateSwarmService {
                name: input.name.clone(),
                platform_id: platform,
                description: input.description.clone(),
                spec: input.spec.clone(),
                tag_ids: input.tag_ids.clone(),
                duplicate_source: None,
            };
            let mut tx = self.pool.begin().await.map_err(storage)?;
            ensure_platform(&mut tx, actor, admin, platform, true).await?;
            // Serialize adopters on the projected identity; no Docker mutation is performed.
            let version = i64::try_from(service.version_index).map_err(storage)?;
            if eligible(&mut tx, platform, id).await? > version {
                return Err(conflict(
                    "Swarm inventory has a newer Service version. Reload the adoption draft.",
                ));
            }
            ownership(
                &mut tx,
                &serde_json::to_value(&service.labels).map_err(storage)?,
            )
            .await?;
            validate_references(&mut tx, actor, admin, &create).await?;
            let (host, namespace) =
                super::super::registries::pull_configuration::adoption_scope(&mut tx, *registry_id)
                    .await
                    .map_err(storage)?
                    .ok_or(SwarmServiceError::NotFound)?;
            let reference = citadel_platforms::image_reference::qualify_reference(
                &host,
                namespace.as_deref(),
                image_tag,
            )
            .map_err(validation)?;
            if repository(&service.image).is_none()
                || repository(&service.image) != repository(&reference)
            {
                return Err(validation(
                    "Select an external image from the Docker Service's current image repository.",
                ));
            }
            validate_tags(&mut tx, &input.tag_ids).await?;
            let new_id = Uuid::now_v7();
            let health = if service.desired_task_count == 0 {
                citadel_swarm_services::SwarmServiceHealth::Stopped
            } else if service.update_state.contains("paused")
                || service.running_task_count < service.desired_task_count
            {
                citadel_swarm_services::SwarmServiceHealth::Degraded
            } else {
                citadel_swarm_services::SwarmServiceHealth::Healthy
            };
            let mut observed = definition(&service)?;
            // Docker has no Citadel Registry ID. Swarm may have resolved a
            // matching selected tag to tag@digest on the manager.
            if canonical_reference(&reference) == canonical_reference(&service.image)
                || tracks_tag(&service.image, &reference)
            {
                observed.image = input.spec.image.clone();
            } else if let SwarmServiceImageInfo::External {
                registry_id: observed_registry,
                image_tag: observed_tag,
                ..
            } = &mut observed.image
            {
                // A different tag chosen during review is a pending edit. Keep
                // the observed tag comparable if that edit is later reverted.
                *observed_registry = *registry_id;
                if !reference.contains('@')
                    && let Some(tag) = resolved_tag(&service.image)
                {
                    *observed_tag = tag.to_owned();
                }
            }
            // Never retain an inspection-derived hash of redacted secrets.
            let redacted = observed.environment.iter().any(|entry| {
                entry.split_once('=').is_some_and(|(key, value)| {
                    !value.is_empty()
                        && citadel_primitives::is_sensitive_environment_name(key)
                        && !input.spec.environment.contains(entry)
                })
            });
            let reference_hash = (!redacted).then(|| observed.desired_hash());
            let in_sync = reference_hash.as_deref() == Some(comparison_hash(&input.spec).as_str());
            sqlx::query("INSERT INTO swarmservices(id,platformid,name,description,dockername,dockerserviceid,dockerversionindex,spec,desiredspechash,lastappliedruntimehash,health,synchronizationstate,controlstate,rowversion,createdbyactorid,createdat,updatedat,autoupdatestate_lastcheckedat,autoupdatestate_status,adopteddesiredspechash) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$13,'Idle',0,$12,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,'-infinity','Unknown',$14)")
                .bind(new_id).bind(platform).bind(&input.name).bind(&input.description).bind(&service.name).bind(id).bind(version)
                .bind(seal_spec(None, input.spec.to_storage_value()?).map_err(storage)?).bind(input.spec.desired_hash()).bind(&service.runtime_hash).bind(health.as_str()).bind(actor.value())
                .bind(if in_sync { "InSync" } else { "DesiredChangesPending" }).bind(reference_hash)
                .execute(&mut *tx).await.map_err(database_error)?;
            insert_tags(&mut tx, new_id, actor, &input.tag_ids).await?;
            sqlx::query("UPDATE swarmserviceprojections SET swarmserviceid=$3,ownership='CitadelService',ownershipdiagnostic=NULL,runningtaskcount=$4,desiredtaskcount=$5,versionindex=$6,updatestate=$7,updatemessage=$8,liveruntimehash=$9,image=$10 WHERE platformid=$1 AND dockerserviceid=$2")
                .bind(platform).bind(id).bind(new_id).bind(service.running_task_count).bind(service.desired_task_count)
                .bind(version).bind(&service.update_state).bind(&service.update_message).bind(&service.runtime_hash).bind(&service.image).execute(&mut *tx).await.map_err(storage)?;
            insert_swarm_activity(
                &mut tx,
                new_id,
                &input.name,
                platform,
                actor,
                ActivityEventInfo::SwarmServiceAdopted {
                    service: SwarmServiceActivitySnapshot {
                        id: new_id,
                        platform_id: platform,
                        name: input.name.clone(),
                        description: input.description.clone(),
                        docker_name: service.name,
                        docker_service_id: Some(id.into()),
                        spec: input.spec.to_storage_value()?,
                    },
                    docker_service_id: id.into(),
                },
                ActivityStatus::Information,
            )
            .await?;
            tx.commit().await.map_err(storage)?;
            get_authorized(None, &self.pool, actor, admin, new_id).await
        })
    }
}

/// A linked Docker service has a runtime hash and no acknowledged full Apply.
pub(super) fn is_adopted(row: &PgRow) -> Result<bool, SwarmServiceError> {
    let present = |column: &str| {
        row.try_get_raw(column)
            .map(|value| !value.is_null())
            .map_err(storage)
    };
    Ok(present("dockerserviceid")?
        && present("lastappliedruntimehash")?
        && !present("lastappliedspec")?)
}

/// Notification settings are independent of the Docker service definition.
pub(super) fn comparison_hash(spec: &SwarmServiceSpec) -> String {
    if spec.update_behavior == UpdateBehavior::Disabled {
        return spec.desired_hash();
    }
    let mut definition = spec.clone();
    definition.update_behavior = UpdateBehavior::Disabled;
    definition.desired_hash()
}

/// Scale can acknowledge a replica change without a full Apply. A successful
/// Scale then supplies the comparison hash instead of the original adoption.
pub(super) fn matches_baseline(
    row: &PgRow,
    spec: &SwarmServiceSpec,
) -> Result<bool, SwarmServiceError> {
    let scaled = row
        .try_get::<Option<&str>, _>("lastapplieddesiredspechash")
        .map_err(storage)?;
    let original = row
        .try_get::<Option<&str>, _>("adopteddesiredspechash")
        .map_err(storage)?;
    Ok(scaled
        .filter(|hash| !hash.is_empty())
        .or(original)
        .is_some_and(|baseline| baseline == comparison_hash(spec)))
}

pub(super) fn tracks_tag(live: &str, reference: &str) -> bool {
    !reference.contains('@')
        && resolved_tag(live)
            .is_some_and(|tag| canonical_reference(tag) == canonical_reference(reference))
}

fn resolved_tag(live: &str) -> Option<&str> {
    let (tag, digest) = live.rsplit_once("@sha256:")?;
    // A digest-only reference does not imply the latest tag.
    (digest.len() == 64
        && digest.bytes().all(|b| b.is_ascii_hexdigit())
        && tag
            .rsplit('/')
            .next()
            .is_some_and(|part| part.contains(':')))
    .then_some(tag)
}

fn definition(service: &SwarmServiceMessage) -> Result<SwarmServiceSpec, SwarmServiceError> {
    let d = service
        .definition
        .as_ref()
        .ok_or_else(|| validation("Docker did not return a Service definition."))?;
    fn parse<T: serde::de::DeserializeOwned>(v: &str) -> Result<T, SwarmServiceError> {
        serde_json::from_value(Value::String(v.into()))
            .map_err(|_| validation("Unsupported Service setting in Docker inspection."))
    }
    Ok(SwarmServiceSpec {
        config_files: None,
        sops: None,
        environment_import: Vec::new(),
        image: SwarmServiceImageInfo::External {
            registry_id: Uuid::nil(),
            image_tag: d.image.clone(),
            resolved_digest: None,
        },
        update_behavior: UpdateBehavior::Disabled,
        scheduling_mode: parse(&d.scheduling_mode)?,
        replicas: d.replicas,
        command: d.command.clone(),
        arguments: d.arguments.clone(),
        environment: d.environment.clone(),
        labels: service
            .labels
            .iter()
            .filter(|(k, _)| !k.to_ascii_lowercase().starts_with("com.citadel."))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        user: (!d.user.is_empty()).then(|| d.user.clone()),
        read_only_root: d.read_only_root,
        working_directory: (!d.working_directory.is_empty()).then(|| d.working_directory.clone()),
        health_check: d.health_check.as_ref().map(|h| SwarmServiceHealthCheck {
            test: h.test.clone(),
            interval_nanoseconds: h.interval_nanoseconds,
            timeout_nanoseconds: h.timeout_nanoseconds,
            retries: h.retries,
            start_period_nanoseconds: h.start_period_nanoseconds,
        }),
        stop_grace_period_nanoseconds: d.stop_grace_period_nanoseconds,
        ports: d
            .ports
            .iter()
            .map(|p| {
                Ok(SwarmServicePort {
                    target_port: p.target_port,
                    published_port: p.published_port,
                    protocol: p.protocol.clone(),
                    publish_mode: parse(&p.publish_mode)?,
                })
            })
            .collect::<Result<_, SwarmServiceError>>()?,
        network_ids: d.network_ids.clone(),
        mounts: d
            .mounts
            .iter()
            .map(|m| {
                Ok(SwarmServiceMount {
                    kind: parse(&m.kind)?,
                    source: m.source.clone(),
                    target: m.target.clone(),
                    read_only: m.read_only,
                })
            })
            .collect::<Result<_, SwarmServiceError>>()?,
        secrets: d
            .secrets
            .iter()
            .map(|s| SwarmServiceSecretReference {
                secret_id: s.id.clone(),
                secret_name: s.name.clone(),
                target_name: s.target_name.clone(),
            })
            .collect(),
        configs: d
            .configs
            .iter()
            .map(|s| SwarmServiceConfigReference {
                config_id: s.id.clone(),
                config_name: s.name.clone(),
                target_name: s.target_name.clone(),
            })
            .collect(),
        resources: d.resources.as_ref().map(|r| SwarmServiceResources {
            limit_nano_cpus: r.limit_nano_cpus,
            limit_memory_bytes: r.limit_memory_bytes,
            reservation_nano_cpus: r.reservation_nano_cpus,
            reservation_memory_bytes: r.reservation_memory_bytes,
        }),
        placement_constraints: d.placement_constraints.clone(),
        restart_policy: d
            .restart_policy
            .as_ref()
            .map(|r| {
                Ok(SwarmServiceRestartPolicy {
                    condition: parse(&r.condition)?,
                    delay_nanoseconds: r.delay_nanoseconds,
                    maximum_attempts: r.maximum_attempts,
                    window_nanoseconds: r.window_nanoseconds,
                })
            })
            .transpose()?,
        update_policy: d
            .update_policy
            .as_ref()
            .map(|u| {
                Ok(SwarmServiceUpdatePolicy {
                    parallelism: u.parallelism,
                    delay_nanoseconds: u.delay_nanoseconds,
                    order: parse(&u.order)?,
                    failure_action: parse(&u.failure_action)?,
                })
            })
            .transpose()?,
        webhook: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopted_monitoring_requires_a_resolved_matching_tag() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let tagged = format!("redis:Current@{digest}");
        assert!(tracks_tag(&tagged, "docker.io/library/redis:Current"));
        assert!(!tracks_tag(&tagged, "redis:current"));
        assert!(!tracks_tag(&tagged, "registry.example/redis:Current"));
        assert!(!tracks_tag(&tagged, &tagged));
        assert!(!tracks_tag("redis:7@sha256:bad", "redis:7"));
        assert!(!tracks_tag(
            &format!("localhost:5000/redis@{digest}"),
            "localhost:5000/redis:latest"
        ));
    }

    #[test]
    fn adopted_comparison_ignores_notifications_but_keeps_service_edits() {
        let mut spec: SwarmServiceSpec = serde_json::from_value(serde_json::json!({
            "image":{"$type":"External","registryId":Uuid::now_v7(),"imageTag":"redis:7"}
        }))
        .unwrap();
        let original = comparison_hash(&spec);
        spec.update_behavior = UpdateBehavior::Notify;
        assert_eq!(comparison_hash(&spec), original);
        spec.replicas = Some(2);
        assert_ne!(comparison_hash(&spec), original);
    }

    #[test]
    fn image_repository_check_accepts_tags_and_digests_but_not_unrelated_images() {
        for image in [
            "redis",
            "redis:latest",
            "redis@sha256:abc",
            "docker.io/library/redis:7",
            "index.docker.io/library/redis",
            "docker.io/redis",
        ] {
            assert_eq!(
                repository(image),
                Some("docker.io/library/redis".into()),
                "{image}"
            );
        }
        assert_ne!(repository("redis"), repository("nginx"));
        assert_ne!(repository("example.org/redis"), repository("redis"));
        assert_eq!(repository("sha256:abc"), None);
        assert_eq!(repository(""), None);
        assert_eq!(
            repository("localhost:5000/team/redis:7"),
            Some("localhost:5000/team/redis".into())
        );
    }
}
