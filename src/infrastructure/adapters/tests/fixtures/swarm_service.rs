use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_swarm_services::{
    SchedulingMode, SwarmServiceImageInfo, SwarmServiceSpec, UpdateBehavior,
};
use std::collections::BTreeMap;
use uuid::Uuid;

pub async fn platform_and_registry(pool: &sqlx::PgPool, suffix: &str) -> (Uuid, Uuid) {
    let platform_id = Uuid::now_v7();
    let registry_id = Uuid::now_v7();

    sqlx::query(
        r#"INSERT INTO platforms(
               id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,
               platformdescriptor,status,volumecount)
           VALUES($1,'unix:///var/run/docker.sock','Local',1,0,1048576,$2,0,
                  '{"$type":"DockerSwarm","clusterId":"fixture","controlAvailable":true}'::json,
                  'Online',0)"#,
    )
    .bind(platform_id)
    .bind(format!("swarm-{suffix}"))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status) VALUES($1,json_build_object('$type','Custom')::json,$2,$3,'docker.io','Enabled')",
    )
    .bind(registry_id)
    .bind(SYSTEM_ACTOR_ID)
    .bind(format!("registry-{suffix}"))
    .execute(pool)
    .await
    .unwrap();

    (platform_id, registry_id)
}

pub fn spec(registry_id: Uuid, replicas: i32) -> SwarmServiceSpec {
    SwarmServiceSpec {
        image: SwarmServiceImageInfo::External {
            registry_id,
            image_tag: "redis:7-alpine".to_owned(),
            resolved_digest: None,
        },
        update_behavior: UpdateBehavior::Disabled,
        scheduling_mode: SchedulingMode::Replicated,
        replicas: Some(replicas),
        command: Vec::new(),
        arguments: Vec::new(),
        config_files: None,
        sops: None,
        environment_import: Vec::new(),
        environment: Vec::new(),
        labels: BTreeMap::new(),
        user: None,
        read_only_root: false,
        working_directory: None,
        health_check: None,
        stop_grace_period_nanoseconds: None,
        ports: Vec::new(),
        network_ids: Vec::new(),
        mounts: Vec::new(),
        secrets: Vec::new(),
        configs: Vec::new(),
        resources: None,
        placement_constraints: Vec::new(),
        restart_policy: None,
        update_policy: None,
        webhook: None,
    }
}
