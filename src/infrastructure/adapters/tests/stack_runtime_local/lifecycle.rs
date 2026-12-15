use super::*;
use citadel_stacks::StackReleaseStatus;
use std::collections::BTreeMap;

impl Fixture {
    async fn apply_private(&self, actor: Uuid, mut source: StackApplySource, services: &[&str]) {
        source.private_environment = true;
        let mut claim = self.claim();
        claim.actor_id = actor;
        claim.service_names = services.iter().map(|name| name.to_string()).collect();
        let result = self
            .runtime
            .apply(&claim, &source, &[], &self.cancellation, None)
            .await
            .unwrap();
        assert_eq!(
            result.status,
            StackReleaseStatus::Healthy,
            "{:?}",
            result.messages
        );
        assert!(!format!("{:?}", result.messages).contains("fixture-value-"));
    }

    async fn delete_project(&self) {
        self.runtime
            .delete(
                &StackDeletionClaim {
                    stack_id: self.stack_id,
                    platform_id: self.platform_id,
                    platform_offline: false,
                    project_name: self.project_name.clone(),
                    platform_type: self.claim().platform_type,
                },
                &self.cancellation,
            )
            .await
            .unwrap();
    }

    async fn compose_ids(&self) -> BTreeMap<String, String> {
        let mut ids = BTreeMap::new();
        for container in self.docker.list_containers(true).await.unwrap() {
            if container.labels.get("com.docker.compose.project") != Some(&self.project_name) {
                continue;
            }
            assert_eq!(
                container.labels["com.citadel.stack-id"],
                self.stack_id.to_string()
            );
            let name = &container.labels["com.docker.compose.service"];
            assert!(
                ids.insert(name.clone(), container.id).is_none(),
                "duplicate {name}"
            );
        }
        ids
    }

    fn compose_pair(&self, other: &str, value: &str) -> StackApplySource {
        let mut source = self.source_for(format!(
            r#"services:
  web:
    image: {image}
    entrypoint: [sleep, '180']
    security_opt: [no-new-privileges:true]
    cgroup: private
    env_file: app.env
    volumes: [data:/data]
  {other}:
    image: {image}
    entrypoint: [sleep, '180']
    environment:
      WORKER_VALUE: fixture-value-{value}
    security_opt: [no-new-privileges:true]
    cgroup: private
volumes:
  data: {{}}
"#,
            image = self.image
        ));
        source.files.push(StackSourceFile {
            relative_path: "app.env".into(),
            content: format!("APP_VALUE=fixture-value-{value}\n").into_bytes(),
        });
        source
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Docker Compose"]
async fn local_compose_scoped_env_update_and_full_rename_preserve_data() {
    let f = Fixture::new("Docker").await;
    let actor = container_exec::volume_user(&f.pool, f.platform_id).await;
    f.apply_private(actor, f.compose_pair("worker", "one"), &[])
        .await;
    let first = f.compose_ids().await;
    assert_eq!(first.len(), 2);
    container_exec::check(
        &f.docker,
        &first["web"],
        r#"test "$APP_VALUE" = fixture-value-one && echo saved >/data/marker"#,
    )
    .await;
    f.apply_private(actor, f.compose_pair("worker", "two"), &["web"])
        .await;
    let scoped = f.compose_ids().await;
    assert_eq!(scoped.len(), 2);
    assert_eq!(scoped["worker"], first["worker"]);
    container_exec::check(
        &f.docker,
        &scoped["worker"],
        r#"test "$WORKER_VALUE" = fixture-value-one"#,
    )
    .await;
    assert_ne!(scoped["web"], first["web"]);
    container_exec::check(
        &f.docker,
        &scoped["web"],
        r#"test "$APP_VALUE" = fixture-value-two && grep -qx saved /data/marker"#,
    )
    .await;

    f.docker
        .delete_container(&scoped["web"], false, true)
        .await
        .unwrap();
    f.apply_private(actor, f.compose_pair("queue", "one"), &[])
        .await;
    let restored = f.compose_ids().await;
    assert_eq!(restored.len(), 2);
    assert!(restored.contains_key("queue"));
    assert_ne!(restored["web"], scoped["web"]);
    container_exec::check(
        &f.docker,
        &restored["web"],
        r#"test "$APP_VALUE" = fixture-value-one && grep -qx saved /data/marker"#,
    )
    .await;

    f.delete_project().await;
    assert!(f.compose_ids().await.is_empty());
    f.docker
        .delete_volume(&format!("{}_data", f.project_name), false)
        .await
        .unwrap();
    f.dispose().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Docker Compose"]
async fn compose_network_replacement_preserves_aliases_and_volume_data() {
    let f = Fixture::new("Docker").await;
    let actor = container_exec::volume_user(&f.pool, f.platform_id).await;
    let project = |revision: &str| {
        f.source_for(format!(
            r#"services:
  app: &base
    image: {image}
    entrypoint: [sleep, '180']
    stop_grace_period: 1s
    security_opt: [no-new-privileges:true]
    cgroup: private
  redis:
    <<: *base
    volumes: [data:/data]
    networks:
      default:
        aliases: [cache]
  other:
    <<: *base
    networks: [separate]
volumes:
  data: {{}}
networks:
  default:
    labels:
      revision: "{revision}"
  separate: {{}}
"#,
            image = f.image
        ))
    };
    f.apply_private(actor, project("one"), &[]).await;
    let first = f.compose_ids().await;
    container_exec::check(&f.docker, &first["redis"], "echo saved >/data/marker").await;

    f.apply_private(actor, project("two"), &[]).await;
    let second = f.compose_ids().await;
    assert_eq!(first["other"], second["other"]);
    for service in ["app", "redis"] {
        let inspect = f
            .docker
            .inspect_container_document(&second[service])
            .await
            .unwrap();
        let aliases = &inspect["NetworkSettings"]["Networks"]
            [format!("{}_default", f.project_name)]["Aliases"];
        let has_alias = |alias: &str| {
            aliases
                .as_array()
                .is_some_and(|names| names.iter().any(|name| name == alias))
        };
        assert!(has_alias(service), "missing {service} in {aliases}");
        if service == "redis" {
            assert!(has_alias("cache"), "missing cache in {aliases}");
        }
    }
    container_exec::check(&f.docker, &second["redis"], "grep -qx saved /data/marker").await;
    f.apply_private(actor, project("two"), &[]).await;
    assert_eq!(second, f.compose_ids().await);
    f.delete_project().await;
    f.docker
        .delete_volume(&format!("{}_data", f.project_name), false)
        .await
        .unwrap();
    f.dispose().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Docker Compose"]
async fn local_compose_partial_start_retries_without_duplicating_the_running_service() {
    let f = Fixture::new("Docker").await;
    let source = |worker: &str| {
        f.source_for(format!(
            r#"services:
  web:
    image: {image}
    entrypoint: [sleep, '180']
    security_opt: [no-new-privileges:true]
    cgroup: private
  worker:
    image: {image}
    depends_on: [web]
    entrypoint: [{worker}, '180']
    security_opt: [no-new-privileges:true]
    cgroup: private
"#,
            image = f.image
        ))
    };
    let mut broken = source("/missing-worker");
    broken.private_environment = true;
    let failed = f
        .runtime
        .apply(&f.claim(), &broken, &[], &f.cancellation, None)
        .await
        .unwrap();
    assert_eq!(failed.status, StackReleaseStatus::Failed);
    let partial = f.compose_ids().await;
    assert_eq!(partial.len(), 2);
    container_exec::check(&f.docker, &partial["web"], "true").await;
    f.apply_private(Uuid::nil(), source("sleep"), &[]).await;
    let fixed = f.compose_ids().await;
    assert_eq!(fixed.len(), 2);
    assert_eq!(partial["web"], fixed["web"]);
    assert_ne!(partial["worker"], fixed["worker"]);
    container_exec::check(&f.docker, &fixed["worker"], "true").await;
    f.delete_project().await;
    assert!(f.compose_ids().await.is_empty());
    f.dispose().await;
}

#[tokio::test]
#[ignore = "requires a disposable Swarm manager and workload database"]
async fn local_swarm_full_apply_updates_env_and_prunes_only_removed_services() {
    let f = Fixture::new("DockerSwarm").await;
    let mut web_id = None;
    for (other, value) in [("worker", "one"), ("queue", "two"), ("worker", "one")] {
        let source = f.source_for(format!(
            r#"services:
  web:
    image: {image}
    environment:
      APP_VALUE: fixture-value-{value}
    deploy: {{replicas: 0}}
  {other}:
    image: {image}
    deploy: {{replicas: 0}}
"#,
            image = f.image
        ));
        f.apply_private(Uuid::nil(), source, &[]).await;
        let services = f.docker.list_swarm_services().await.unwrap();
        let owned: Vec<_> = services
            .iter()
            .filter(|s| s.spec["Labels"]["com.docker.stack.namespace"] == f.project_name)
            .collect();
        assert_eq!(owned.len(), 2);
        assert!(
            owned
                .iter()
                .any(|s| s.spec["Name"] == format!("{}_{other}", f.project_name))
        );
        let web = owned
            .iter()
            .find(|s| s.spec["Name"] == format!("{}_web", f.project_name))
            .unwrap();
        assert_eq!(web.id, *web_id.get_or_insert_with(|| web.id.clone()));
        assert_eq!(
            web.spec["TaskTemplate"]["ContainerSpec"]["Env"],
            serde_json::json!([format!("APP_VALUE=fixture-value-{value}")])
        );
    }
    f.delete_project().await;
    assert!(
        f.docker
            .list_swarm_services()
            .await
            .unwrap()
            .iter()
            .all(|s| s.spec["Labels"]["com.docker.stack.namespace"] != f.project_name)
    );
    f.dispose().await;
}
