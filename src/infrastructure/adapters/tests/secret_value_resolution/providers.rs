use super::*;
use citadel_bindings::{
    ExternalReference, ExternalSecretInput, ExternalSecretPatch, SecretTestResult,
    SecretValueError, VaultReference,
    secret_providers::{ProviderReader, Values},
};
use citadel_credentials::{CreateCredential, Material, Method, Scope};
use futures_util::future::BoxFuture;
use std::sync::Mutex;
use zeroize::Zeroizing;

struct Fixture {
    pool: sqlx::PgPool,
    calls: Mutex<Vec<(Method, usize)>>,
    revoke: Mutex<Option<Uuid>>,
}
impl ProviderReader for Fixture {
    fn probe<'a>(
        &'a self,
        _: &'a Scope,
        _: &'a Material,
        _: bool,
    ) -> BoxFuture<'a, Result<SecretTestResult, SecretValueError>> {
        unreachable!()
    }
    fn read<'a>(
        &'a self,
        scope: &'a Scope,
        material: &'a Material,
        keys: &'a [ExternalReference],
    ) -> BoxFuture<'a, Result<Values, SecretValueError>> {
        Box::pin(async move {
            assert_eq!(scope.project.as_deref(), Some("payments"));
            assert!(keys.iter().all(|k| k.method() == scope.method));
            assert_eq!(
                material.username.is_some(),
                scope.method == Method::Infisical
            );
            let epoch = {
                let mut calls = self.calls.lock().unwrap();
                calls.push((scope.method, keys.len()));
                calls.len()
            };
            let revoke = self.revoke.lock().unwrap().take();
            if let Some(id) = revoke {
                sqlx::query("DELETE FROM secretusegrants WHERE secretid=$1")
                    .bind(id)
                    .execute(&self.pool)
                    .await
                    .unwrap();
            }
            Ok(keys
                .iter()
                .map(|k| Zeroizing::new(format!("{}-{epoch}", k.key())))
                .collect())
        })
    }
}

#[tokio::test]
#[ignore = "requires CITADEL_EXECUTION_DATABASE_URL"]
async fn scoped_credentials_switch_deduplicate_and_recheck_grants() {
    let url = std::env::var("CITADEL_EXECUTION_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let protector = Arc::new(AesGcmSecretProtector::new(&[5; 32]).unwrap());
    let (actor, service, vault) = fixture::vault(
        &pool,
        protector.clone(),
        "https://vault.test".into(),
        "kv",
        "fixture",
    )
    .await;
    let store = PostgresBindingRepository::new(pool.clone());
    let remote = Arc::new(Fixture {
        pool: pool.clone(),
        calls: Mutex::default(),
        revoke: Mutex::default(),
    });
    let resolver = PostgresSecretValueResolver::with_readers(
        pool.clone(),
        protector,
        citadel_bindings::secret_providers::ProviderReaders {
            infisical: remote.clone(),
            doppler: remote.clone(),
            ..citadel_adapters::connectors::secret_readers().unwrap()
        },
    );
    let mut ids = Vec::new();
    let mut providers = Vec::new();
    for method in [Method::Infisical, Method::Doppler] {
        let inf = method == Method::Infisical;
        let credential = service
            .create(
                actor,
                true,
                CreateCredential {
                    name: if inf { "inf" } else { "dop" }.into(),
                    description: None,
                    tag_ids: vec![],
                    scope: Scope {
                        method,
                        destination: if inf {
                            "https://example.test/proxy"
                        } else {
                            "https://api.doppler.com"
                        }
                        .into(),
                        mount_path: None,
                        project: Some("payments".into()),
                        environment: inf.then(|| "prod".into()),
                        config: (!inf).then(|| "prod".into()),
                    },
                    material: Material {
                        username: inf.then(|| "fixture-id".into()),
                        secret: if inf {
                            "fixture-secret"
                        } else {
                            "dp.st.prod.fixture"
                        }
                        .into(),
                    },
                },
            )
            .await
            .unwrap();
        providers.push(credential.id);
        for key in ["PRIMARY_DB_URL", "EMPTY", "PRIMARY_DB_URL"] {
            let credential_id = credential.id;
            let reference = if inf {
                ExternalReference::Infisical {
                    credential_id,
                    folder: "/".into(),
                    key: key.into(),
                }
            } else {
                ExternalReference::Doppler {
                    credential_id,
                    key: key.into(),
                }
            };
            let definition = store
                .create_external_secret(
                    actor,
                    &ExternalSecretInput {
                        name: format!("KEY_{}", ids.len()),
                        reference: reference.clone(),
                    },
                )
                .await
                .unwrap();
            assert_eq!(definition.reference().unwrap(), reference);
            ids.push(definition.id);
        }
    }
    assert!(
        resolver
            .resolve_many(&[ids[0], Uuid::now_v7()], "Global", Uuid::nil())
            .await
            .is_err()
    );
    assert!(remote.calls.lock().unwrap().is_empty());
    let resolve = async || resolver.resolve_many(&ids, "Global", Uuid::nil()).await;
    let first = resolve().await.unwrap();
    let second = resolve().await.unwrap();
    for group in ids.chunks(3) {
        assert_eq!(first[&group[0]], first[&group[2]]);
        assert_ne!(first[&group[0]], second[&group[0]]);
    }
    for method in [Method::Infisical, Method::Doppler] {
        assert_eq!(
            remote
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| **c == (method, 2))
                .count(),
            2
        );
    }
    use citadel_adapters::persistence::postgres::{
        backups, builds, deployments, stacks, swarm_services,
    };
    use citadel_backups::BackupSecretResolver;
    use citadel_builds::BuildSecretResolver;
    use citadel_deployments::DeploymentBindingResolverPort;
    use citadel_stacks::StackBindingResolverPort;
    use citadel_swarm_services::SwarmServiceBindingResolverPort;

    let backup = backups::secrets::PostgresBackupSecretResolver::with_resolver(resolver.clone());
    let build = builds::credentials::PostgresBuildSecretResolver::with_resolver(resolver.clone());
    let stack = stacks::bindings::PostgresStackBindingResolver::with_resolver(resolver.clone());
    let deployment =
        deployments::bindings::PostgresDeploymentBindingResolver::with_resolver(resolver.clone());
    let swarm = swarm_services::bindings::PostgresSwarmServiceBindingResolver::with_resolver(
        resolver.clone(),
    );
    let resource = Uuid::now_v7();
    for (index, secret) in [ids[0], ids[3]].into_iter().enumerate() {
        let names = [format!("PAYMENTS_{index}")];
        sqlx::query("INSERT INTO resourcebindings(id,kind,name,scope,secretid,secretdeliverymode) VALUES($1,'Secret',$2,'Global',$3,'EnvironmentVariable')")
            .bind(Uuid::now_v7()).bind(&names[0]).bind(secret).execute(&pool).await.unwrap();
        let initial = stack.resolve(resource, &names, &[], None).await.unwrap();
        let next = stack.resolve(resource, &names, &[], None).await.unwrap();
        assert_ne!(
            initial.entries[0].value.as_str(),
            next.entries[0].value.as_str()
        );
        assert_eq!(next.entries[0].snapshot.value, "********");
        stack.verify(resource, &initial.evidence).await.unwrap();
        let deployed = deployment
            .resolve(resource, &names, &[], None)
            .await
            .unwrap();
        assert!(deployed.entries[0].secret);
        let service_result = swarm.resolve(resource, &names, &[], None).await.unwrap();
        assert!(service_result.entries[0].secret);
        assert!(
            backup
                .resolve(secret, resource)
                .await
                .unwrap()
                .starts_with("PRIMARY_DB_URL")
        );
        assert!(
            build
                .resolve(secret, resource)
                .await
                .unwrap()
                .starts_with("PRIMARY_DB_URL")
        );
        let material = if index == 0 {
            Material {
                username: Some("second-identity".into()),
                secret: "replacement".into(),
            }
        } else {
            fixture::material("dp.st.prod.replacement")
        };
        service
            .replace(actor, true, providers[index], 1, material)
            .await
            .unwrap();
        assert!(stack.verify(resource, &initial.evidence).await.is_err());
        let next = stack.resolve(resource, &names, &[], None).await.unwrap();
        stack.verify(resource, &next.evidence).await.unwrap();
    }
    let pinned = store
        .create_external_secret(
            actor,
            &ExternalSecretInput {
                name: "PINNED".into(),
                reference: ExternalReference::VaultKvV2(VaultReference {
                    credential_id: vault,
                    external_path: "secret".into(),
                    external_key: "app".into(),
                    external_version: Some(3),
                }),
            },
        )
        .await
        .unwrap();
    let patch = |credential_id| ExternalSecretPatch {
        expected: pinned.revision.clone(),
        confirm_impact: true,
        reference: Some(ExternalReference::Doppler {
            credential_id,
            key: "NEW".into(),
        }),
        ..Default::default()
    };
    assert!(
        store
            .update_external_secret(actor, pinned.id, &patch(providers[0]))
            .await
            .is_err()
    );
    let changed = store
        .update_external_secret(actor, pinned.id, &patch(providers[1]))
        .await
        .unwrap();
    assert!(changed.credential_usage_changed);
    assert_eq!(changed.value.external_path, None);
    assert_eq!(changed.value.external_version, None);
    assert!(
        sqlx::query("UPDATE secretdefinitions SET credentialid=$1 WHERE id=$2")
            .bind(providers[0])
            .bind(pinned.id)
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE secretdefinitions SET externalpath='/' WHERE id=$1")
            .bind(pinned.id)
            .execute(&pool)
            .await
            .is_err()
    );
    *remote.revoke.lock().unwrap() = Some(ids[0]);
    assert!(resolve().await.is_err());
    let calls = remote.calls.lock().unwrap().len();
    assert!(resolve().await.is_err());
    assert_eq!(remote.calls.lock().unwrap().len(), calls);
}
