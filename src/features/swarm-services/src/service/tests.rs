use super::*;

#[test]
fn binding_references_are_unique_and_case_insensitive() {
    let references = referenced_binding_names(&[
        "TOKEN=${API_TOKEN}".to_owned(),
        "URL=https://${HOST}/api/${api_token}".to_owned(),
        "PLAIN".to_owned(),
    ])
    .unwrap();

    assert_eq!(references, ["API_TOKEN", "HOST", "PLAIN"]);
}

#[test]
fn incomplete_binding_reference_is_rejected() {
    assert!(referenced_binding_names(&["TOKEN=${MISSING".to_owned()]).is_err());
}

#[test]
fn secret_values_are_redacted_from_runtime_errors() {
    assert_eq!(
        redact(
            "Docker rejected value very-secret".to_owned(),
            &["very-secret".to_owned()]
        ),
        "Docker rejected value ********"
    );
}

#[test]
fn duplicate_clears_triggers_and_provenance_without_changing_mounts_or_placement() {
    let source: SwarmServiceSpec = serde_json::from_value(serde_json::json!({
        "image": {"$type": "External", "registryId": Uuid::from_u128(123), "imageTag": "nginx:latest", "resolvedDigest": "sha256:old"},
        "updateBehavior": "AutoDeploy",
        "webhook": {"enabled": true, "secret": "never-copy"},
        "placementConstraints": ["node.hostname==worker-1"],
        "mounts": [{"kind": "Volume", "source": "production", "target": "/data", "readOnly": true}]
    })).unwrap();
    let copy = source.clone().for_duplicate();
    assert!(copy.validate_duplicate().is_ok());
    assert!(source.validate_duplicate().is_err());
    assert_eq!(copy.mounts, source.mounts);
    assert_eq!(copy.placement_constraints, source.placement_constraints);
    assert!(copy.webhook.is_none());
    assert!(source.webhook.is_some());
    assert_eq!(
        source.clone().for_create().update_behavior,
        UpdateBehavior::AutoDeploy
    );
    let mut forged = copy;
    forged.webhook = source.webhook;
    assert!(forged.validate_duplicate().is_err());
}

#[tokio::test]
async fn encrypted_environment_is_literal_rechecked_and_only_injected_into_the_dispatch_copy() {
    use citadel_bindings::sops::{OpenedDocuments, SopsError, SopsResolver, SopsSource};
    use futures_util::future::BoxFuture;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Bindings {
        checks: AtomicUsize,
        revoke: bool,
    }

    impl SwarmServiceBindingResolverPort for Bindings {
        fn resolve<'a>(
            &'a self,
            _: Uuid,
            _: &'a [String],
            _: &'a [citadel_primitives::file_binding::FileBinding],
            _: Option<i64>,
        ) -> BoxFuture<'a, Result<ResolvedSwarmServiceBindings, SwarmServiceError>> {
            Box::pin(async {
                Ok(ResolvedSwarmServiceBindings {
                    entries: vec![ResolvedSwarmServiceBinding {
                        name: "NAME".into(),
                        value: zeroize::Zeroizing::new("reference".into()),
                        secret: true,
                    }],
                    evidence: Default::default(),
                })
            })
        }
        fn sops(&self) -> Result<&dyn SopsResolver, SwarmServiceError> {
            Ok(self)
        }
    }

    impl SopsResolver for Bindings {
        fn unseal(&self, _: &str) -> Result<zeroize::Zeroizing<Vec<u8>>, SopsError> {
            Ok(zeroize::Zeroizing::new(b"APP_MODE=ENC[AES256_GCM,...]\nsops_age__list_0__map_recipient=age1fixture\nsops_age__list_0__map_enc=-----BEGIN AGE ENCRYPTED FILE-----\nsops_version=3.13.3\nsops_mac=ENC[AES256_GCM,...]\n".to_vec()))
        }

        fn open<'a>(
            &'a self,
            actor: Option<ActorId>,
            _: Uuid,
            source: &'a SopsSource,
            _: Vec<&'a [u8]>,
            _: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<OpenedDocuments, SopsError>> {
            assert!(actor.is_none());
            assert!(
                matches!(source, SopsSource::SwarmService(platform) if *platform == Uuid::from_u128(42))
            );
            Box::pin(async { Ok((vec![b"APP_MODE=literal=${NAME}".to_vec()], 7)) })
        }

        fn verify<'a>(
            &'a self,
            _: Option<ActorId>,
            _: Uuid,
            _: &'a SopsSource,
            revision: i64,
        ) -> BoxFuture<'a, Result<(), SopsError>> {
            assert_eq!(revision, 7);
            Box::pin(async move {
                if self.checks.fetch_add(1, Ordering::Relaxed) == 1 && self.revoke {
                    return Err(SopsError::Forbidden);
                }
                Ok(())
            })
        }
    }

    for (name, revision, revoke, accepted) in [
        ("APP_MODE", 7, false, false),
        ("OTHER", 6, false, false),
        ("OTHER", 7, true, false),
        ("OTHER", 7, false, true),
    ] {
        let claim = ServiceOperationClaim {
            registry_association: None,
            actor_id: Uuid::now_v7(),
            operation_id: Uuid::now_v7(),
            id: Uuid::now_v7(),
            platform_id: Uuid::from_u128(42),
            docker_name: "test".into(),
            docker_service_id: None,
            docker_version_index: None,
            row_version: 1,
            desired_hash: "hash".into(),
            spec: serde_json::from_value(serde_json::json!({
                "image": {"$type":"External","registryId":Uuid::now_v7(),"imageTag":"nginx:latest"},
                "environment":[format!("{name}=${{NAME}}")],
                "sops":{"path":".env","credentialId":Uuid::now_v7(),"materialRevision":revision}
            }))
            .unwrap(),
        };
        let mut dispatch = claim.clone();
        let bindings = Bindings {
            checks: AtomicUsize::new(0),
            revoke,
        };
        let result = resolve_environment(&bindings, &mut dispatch, &CancellationToken::new()).await;
        assert_eq!(result.is_ok(), accepted);
        if accepted {
            let (values, message) = result.unwrap();
            assert!(message.contains("SOPS") && !message.contains("literal"));
            assert_eq!(
                dispatch.spec.environment,
                ["OTHER=reference", "APP_MODE=literal=${NAME}"]
            );
            assert!(dispatch.spec.sops.is_none());
            assert_eq!(
                dispatch.spec.labels[citadel_primitives::SOPS_ENV_LABEL],
                "true"
            );
            assert_eq!(
                redact("reference literal=${NAME}".into(), &values),
                "******** ********"
            );
        } else {
            assert_eq!(dispatch.spec.environment, claim.spec.environment);
            assert!(
                !dispatch
                    .spec
                    .labels
                    .contains_key(citadel_primitives::SOPS_ENV_LABEL)
            );
        }
    }
}
