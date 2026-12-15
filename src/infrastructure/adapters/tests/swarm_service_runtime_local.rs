#![cfg(unix)]

#[path = "fixtures/swarm_service.rs"]
mod swarm_service;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use citadel_adapters::connectors::routing::swarm_services::SwarmServiceRuntimeRouter;
use citadel_adapters::persistence::postgres::swarm_services::PostgresSwarmServiceRepository;
use citadel_docker::client::DockerClient;
use citadel_identity::SYSTEM_ACTOR_ID;
use citadel_primitives::ActorId;
use citadel_swarm_services::{
    CreateSwarmService, EmptySwarmServiceBindingResolver, PortPublishMode, SwarmServiceError,
    SwarmServiceOperationState, SwarmServicePort, SwarmServiceRepository, SwarmServiceService,
    SwarmServiceTaskSpawner, UpdateSwarmService,
};
use futures_util::future::BoxFuture;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

type Operation = BoxFuture<'static, Result<(), SwarmServiceError>>;

#[derive(Default)]
struct Tasks(Mutex<Option<Operation>>);
impl SwarmServiceTaskSpawner for Tasks {
    fn spawn(&self, _: &'static str, task: Operation) -> bool {
        assert!(self.0.lock().unwrap().replace(task).is_none());
        true
    }
}

impl Tasks {
    async fn apply(
        &self,
        service: &SwarmServiceService,
        id: Uuid,
    ) -> Result<(), SwarmServiceError> {
        let mut events = service.apply(ActorId::new(SYSTEM_ACTOR_ID), true, id);
        let task = self.0.lock().unwrap().take().unwrap();
        let (result, last) = tokio::join!(task, async {
            let mut last = None;
            while let Some(item) = events.recv().await {
                last = Some(item);
            }
            last.unwrap()
        });
        assert_eq!(
            last.error_message.is_some(),
            result.is_err(),
            "{}",
            last.message
        );
        result
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database and Swarm manager"]
async fn local_swarm_service_port_conflict_can_be_corrected_without_losing_identity() {
    let url = std::env::var("CITADEL_WORKLOAD_DATABASE_URL").unwrap();
    citadel_database::MigrationRunner::migrate(&url)
        .await
        .unwrap();
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let suffix = Uuid::now_v7().simple().to_string();
    let (platform_id, registry_id) = swarm_service::platform_and_registry(&pool, &suffix).await;
    let docker = DockerClient::new(
        std::env::var("CITADEL_RUNTIME_DOCKER_SOCKET")
            .unwrap_or_else(|_| "/var/run/docker.sock".into()),
        Duration::from_secs(15),
    )
    .unwrap();
    let tasks = Arc::new(Tasks::default());
    let store = Arc::new(PostgresSwarmServiceRepository::new(pool.clone()));
    let service = SwarmServiceService::new(
        tasks.clone(),
        store.clone(),
        Arc::new(SwarmServiceRuntimeRouter::new(
            pool.clone(),
            docker.clone(),
            None,
        )),
        Arc::new(EmptySwarmServiceBindingResolver),
        CancellationToken::new(),
    );
    let actor = ActorId::new(SYSTEM_ACTOR_ID);

    let occupied = 30_000 + (platform_id.as_u128() % 20_000) as i32;
    let holder = docker
        .create_swarm_service(&json!({
            "Name": format!("holder-{suffix}"),
            "TaskTemplate": {"ContainerSpec":{"Image": "redis:7-alpine"}},
            "Mode": {"Replicated":{"Replicas":0}},
            "EndpointSpec":{"Ports":[{"TargetPort":80, "PublishedPort":occupied, "Protocol":"tcp", "PublishMode":"ingress"}]}
        }))
        .await
        .unwrap();
    let holder = holder["ID"].as_str().unwrap();
    let mut desired = swarm_service::spec(registry_id, 0);
    desired.ports.push(SwarmServicePort {
        target_port: 80,
        published_port: Some(occupied),
        protocol: "tcp".into(),
        publish_mode: PortPublishMode::Ingress,
    });
    let created = store
        .create(
            actor,
            true,
            &CreateSwarmService {
                name: format!("retry-{suffix}"),
                platform_id,
                description: None,
                spec: desired.clone(),
                tag_ids: vec![],
                duplicate_source: None,
            },
        )
        .await
        .unwrap();
    let id = created.id;
    let mut identity = None;
    for value in ["one", "two"] {
        let error = tasks.apply(&service, id).await.unwrap_err();
        assert!(error.to_string().contains("port"), "{error}");
        let failed = store.get_authorized(actor, true, id).await.unwrap();
        assert_eq!(
            failed.current_operation.as_ref().unwrap().state,
            SwarmServiceOperationState::Rejected
        );
        assert_eq!(failed.docker_service_id, identity);
        assert!(failed.has_pending_desired_changes);
        desired.ports[0].published_port = Some(occupied + 1);
        desired.environment = vec![format!("APP_VALUE={value}")];
        let corrected = store
            .update(
                actor,
                true,
                id,
                &UpdateSwarmService {
                    spec: desired.clone(),
                    row_version: failed.row_version,
                },
            )
            .await
            .unwrap();
        assert!(corrected.has_pending_desired_changes);
        tasks.apply(&service, id).await.unwrap();
        tokio::time::timeout(Duration::from_secs(25), async {
            while service.observe_active_operations(None, 10).await.unwrap().1 > 0 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        let applied = store.get_authorized(actor, true, id).await.unwrap();
        assert!(!applied.has_pending_desired_changes);
        let docker_id = applied.docker_service_id.clone().unwrap();
        assert_eq!(
            docker_id,
            *identity.get_or_insert_with(|| docker_id.clone())
        );
        let actual = docker.inspect_swarm_service(&docker_id).await.unwrap();
        assert_eq!(
            actual.spec["EndpointSpec"]["Ports"][0]["PublishedPort"],
            occupied + 1
        );
        assert_eq!(
            actual.spec["TaskTemplate"]["ContainerSpec"]["Env"],
            json!(desired.environment)
        );
        if value == "one" {
            desired.ports = created.spec.ports.clone();
            store
                .update(
                    actor,
                    true,
                    id,
                    &UpdateSwarmService {
                        spec: desired.clone(),
                        row_version: applied.row_version,
                    },
                )
                .await
                .unwrap();
        }
    }
    service.delete(actor, true, &[id]).await.unwrap();
    assert!(
        docker
            .list_swarm_services()
            .await
            .unwrap()
            .iter()
            .all(|s| Some(&s.id) != identity.as_ref())
    );
    docker.delete_swarm_service(holder).await.unwrap();
    sqlx::query("DELETE FROM platforms WHERE id=$1")
        .bind(platform_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registries WHERE id=$1")
        .bind(registry_id)
        .execute(&pool)
        .await
        .unwrap();
}
