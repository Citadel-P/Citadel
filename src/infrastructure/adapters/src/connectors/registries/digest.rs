//! Shared distribution inspection; neither pull nor credentials appear in errors.
use crate::connectors::agent::execution::AgentExecutionClient;
use citadel_contracts::citadel::{
    edge::v1::EdgeCommandKind,
    images::v1::{DistributionInspectRequest, DistributionInspectResponse},
};
use citadel_docker::client::DockerClient;
use serde_json::Value;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) const CHECK_FAILED: &str =
    "Registry update check failed. Verify registry connectivity and credentials.";

pub(crate) async fn inspect(
    pool: &PgPool,
    credentials: Option<&citadel_credentials::CredentialService>,
    docker: &DockerClient,
    agent: Option<AgentExecutionClient>,
    registry: Uuid,
    reference: &str,
    cancel: &CancellationToken,
) -> Result<citadel_primitives::auto_update::ImageDigestObservation, &'static str> {
    let checked_at = chrono::Utc::now();
    let (image, auth, revision) = if registry.is_nil() {
        use citadel_platforms::image_reference::{canonical_reference, reference_host};
        if canonical_reference(reference) != reference {
            return Err(CHECK_FAILED);
        }
        let image = citadel_platforms::image_reference::qualify_reference(
            &reference_host(reference),
            None,
            reference,
        )
        .map_err(|_| CHECK_FAILED)?;
        (image, None, None)
    } else {
        let configuration =
            crate::persistence::postgres::registries::pull_configuration::load(pool, registry)
                .await
                .map_err(|_| CHECK_FAILED)?
                .filter(|registry| registry.status != "Disabled")
                .ok_or("The configured Registry does not exist or is disabled.")?;
        let image =
            super::credentials::qualify(&configuration, reference).map_err(|_| CHECK_FAILED)?;
        let auth = super::credentials::registry_auth(&configuration, credentials, &image)
            .await
            .map_err(|_| CHECK_FAILED)?;
        (image, auth, Some(configuration.revision()))
    };
    let digest = match agent {
        None => {
            let response = docker
                .distribution_inspect_authenticated(&image, auth.as_deref().map(String::as_str))
                .await
                .map_err(|_| CHECK_FAILED)?;
            response
                .get("Descriptor")
                .and_then(|v| v.get("digest"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        }
        Some(agent) => {
            let request = DistributionInspectRequest {
                target_platform: None,
                image_name: image,
                auth: auth.as_deref().cloned(),
            };
            let response: DistributionInspectResponse = match agent {
                AgentExecutionClient::Direct(agent) => agent
                    .node_agent_distribution(request, cancel)
                    .await
                    .map_err(|_| CHECK_FAILED)?,
                AgentExecutionClient::Edge(session) => crate::connectors::agent::execution::unary(
                    &session,
                    EdgeCommandKind::ImageDistributionInspect,
                    request,
                    cancel,
                )
                .await
                .map_err(|_| CHECK_FAILED)?,
            };
            response.descriptor.map(|v| v.digest).unwrap_or_default()
        }
    };
    if let Some(ref revision) = revision
        && crate::persistence::postgres::registries::pull_configuration::current_revision(
            pool, registry,
        )
        .await
        .map_err(|_| CHECK_FAILED)?
        .as_ref()
            != Some(revision)
    {
        return Err(CHECK_FAILED);
    }
    if !digest
        .strip_prefix("sha256:")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(CHECK_FAILED);
    }
    Ok(citadel_primitives::auto_update::ImageDigestObservation {
        digest,
        checked_at,
        revision: revision.unwrap_or_else(|| "anonymous".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        connectors::registries::digest_cache::ImageDigestCache,
        persistence::postgres::{
            credentials::PostgresCredentialRepository, registries::pull_configuration,
        },
        security::identity::crypto::AesGcmSecretProtector,
    };
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode, Uri},
        routing::get,
    };
    use citadel_credentials::{CreateCredential, CredentialService, Material, Method, Scope};
    use citadel_primitives::ActorId;
    use serde_json::json;
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    #[tokio::test]
    #[ignore = "requires a disposable CITADEL_CREDENTIALS_DATABASE_URL"]
    async fn compose_dispatch_scopes_auth_and_does_not_retry_denials() {
        let url = std::env::var("CITADEL_CREDENTIALS_DATABASE_URL").unwrap();
        assert!(
            url::Url::parse(&url)
                .unwrap()
                .path()
                .starts_with("/citadel_credentials_")
        );
        citadel_database::MigrationRunner::migrate(&url)
            .await
            .unwrap();
        let pool = PgPool::connect(&url).await.unwrap();
        let actor = ActorId::new(Uuid::now_v7());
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
        let credentials = CredentialService::new(
            Arc::new(PostgresCredentialRepository::new(pool.clone())),
            Arc::new(AesGcmSecretProtector::new(&[8; 32]).unwrap()),
        );
        let registry = Uuid::now_v7();
        let login = credentials
            .create(
                actor,
                true,
                CreateCredential {
                    name: format!("test-{registry}"),
                    description: None,
                    tag_ids: vec![],
                    scope: Scope {
                        project: None,
                        environment: None,
                        config: None,
                        mount_path: None,
                        method: Method::GitHub,
                        destination: "ghcr.io".into(),
                    },
                    material: Material {
                        username: Some("fixture".into()),
                        secret: "synthetic-secret".into(),
                    },
                },
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO registries(id,configuration,createdbyactorid,name,registryhost,status,credentialid) VALUES($1,json_build_object('$type','GitHub','nameSpace','example-org'),$2,$1::uuid::text,'ghcr.io','Active',$3)")
            .bind(registry).bind(actor.value()).bind(login.id).execute(&pool).await.unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let capture = calls.clone();
        let app=Router::new().route("/version",get(||async{Json(json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"}))}))
            .fallback(get(move |uri:Uri,headers:HeaderMap|{
                let capture=capture.clone();
                async move{
                    let path=uri.path().replace("%2F","/").replace("%3A",":");
                    let denied=path.contains("/denied:");
                    capture.lock().unwrap().push((path,headers.contains_key("x-registry-auth")));
                    if denied {return Err(StatusCode::UNAUTHORIZED);}
                    Ok(Json(json!({"Descriptor":{"digest":format!("sha256:{}","a".repeat(64)),"size":2,"mediaType":"application/vnd.oci.image.manifest.v1+json"},"Platforms":[]})))
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let docker = DockerClient::with_endpoint(
            format!("tcp://{address}").parse().unwrap(),
            Duration::from_secs(3),
            "/host",
        )
        .unwrap();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let daemon = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
                .unwrap()
        });
        let cache = ImageDigestCache::default();
        let scope = pull_configuration::scan_scopes(&pool, &[registry])
            .await
            .unwrap()
            .remove(&registry)
            .unwrap();
        let spec = citadel_stacks::StackSpec::WebEditor {
            compose_file: String::new(),
            update_behavior: citadel_stacks::StackUpdateBehavior::Notify,
            common: citadel_stacks::StackSpecCommon {
                registry_id: Some(registry),
                ..Default::default()
            },
        };
        let files=["services:\n  api:\n    image: ghcr.io/example-org/api:latest\n  cache:\n    image: redis:7\n  db:\n    image: docker.io/library/postgres:19\n  other:\n    image: private.test/denied:7\n  bad:\n    image: ghcr.io/example-org/denied:7\n".into()];
        let mut checks = citadel_stacks::stack_checks_for_compose(&spec, &files).unwrap();
        assert_eq!(checks.len(), 5);
        for check in &mut checks {
            check.resolve_registry(&scope).unwrap();
            let reference = check.lookup_reference();
            let id = check.key.registry_id;
            let response = inspect(
                &pool,
                Some(&credentials),
                &docker,
                None,
                id,
                &reference,
                &cancel,
            )
            .await;
            if reference.contains("/denied:") {
                assert!(response.is_err());
                continue;
            }
            let revision = if id.is_nil() {
                "anonymous"
            } else {
                &scope.revision
            };
            cache.set_revision(
                Uuid::nil(),
                id,
                revision.into(),
                &reference,
                response.unwrap().digest,
                chrono::Utc::now(),
            );
            assert!(
                cache
                    .get_revision(Uuid::nil(), id, &reference, revision)
                    .is_some()
            );
            assert!(
                cache
                    .get(
                        Uuid::nil(),
                        if id.is_nil() { registry } else { Uuid::nil() },
                        &reference
                    )
                    .is_none()
            );
        }
        let api = "ghcr.io/example-org/api:latest";
        let mut page = Default::default();
        let observed = cache
            .current(&pool, &mut page, Uuid::nil(), registry, api)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        assert!(
            pull_configuration::lock_observation(&mut tx, Some(registry), &observed)
                .await
                .unwrap()
                .is_some()
        );
        tx.commit().await.unwrap();
        credentials
            .replace(
                actor,
                true,
                login.id,
                login.row_version,
                Material {
                    username: Some("fixture".into()),
                    secret: "rotated-synthetic".into(),
                },
            )
            .await
            .unwrap();
        assert!(
            cache
                .current(&pool, &mut Default::default(), Uuid::nil(), registry, api)
                .await
                .is_none()
        );
        // Even a page that still holds the old scope cannot authorize a write.
        let stale = cache
            .current(&pool, &mut page, Uuid::nil(), registry, api)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        assert!(
            pull_configuration::lock_observation(&mut tx, Some(registry), &stale)
                .await
                .unwrap()
                .is_none()
        );
        tx.commit().await.unwrap();
        let revision = pull_configuration::current_revision(&pool, registry)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(revision, scope.revision);
        cache.set_revision(
            Uuid::nil(),
            registry,
            revision,
            api,
            "new".into(),
            chrono::Utc::now(),
        );
        sqlx::query("UPDATE registries SET credentialid=NULL WHERE id=$1")
            .bind(registry)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            cache
                .current(&pool, &mut Default::default(), Uuid::nil(), registry, api)
                .await
                .is_none()
        );
        sqlx::query("UPDATE registries SET status='Disabled' WHERE id=$1")
            .bind(registry)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            pull_configuration::scan_scopes(&pool, &[registry])
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            pull_configuration::current_revision(&pool, registry)
                .await
                .unwrap()
                .is_none()
        );
        cancel.cancel();
        daemon.await.unwrap();
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 5);
        for (reference, auth) in [
            ("ghcr.io/example-org/api:latest", true),
            ("docker.io/library/redis:7", false),
            ("docker.io/library/postgres:19", false),
            ("private.test/denied:7", false),
            ("ghcr.io/example-org/denied:7", true),
        ] {
            assert!(
                calls.iter().any(|(path, present)| path
                    .ends_with(&format!("/distribution/{reference}/json"))
                    && *present == auth),
                "{reference} {calls:?}"
            );
        }
    }
}
