use super::Runtime;
use citadel_contracts::citadel::deployments::v1::{
    deployment_service_server::DeploymentService, *,
};
use citadel_deployments::{DeploymentError, RuntimeContainerState};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use tonic::{Request, Response, Status};

#[tonic::async_trait]
impl DeploymentService for Runtime {
    async fn verify_deployment_admission(
        &self,
        req: Request<VerifyDeploymentAdmissionRequest>,
    ) -> Result<Response<()>, Status> {
        let req = req.into_inner();
        self.docker
            .verify_workload_binds(&req.sources)
            .await
            .map_err(Status::failed_precondition)?;
        self.docker
            .prepare_configs(&req.image_id, req.config_contents, &self.shutdown)
            .await
            .map_err(error)?;
        Ok(Response::new(()))
    }

    async fn apply_with_admission(
        &self,
        request: Request<ApplyDeploymentRequest>,
    ) -> Result<Response<ApplyDeploymentResponse>, Status> {
        let r = request.into_inner();
        let body = create_body(&r)?;
        let result = self
            .docker
            .apply_container_config(&r.name, &r.image_id, &body, r.create_only, &self.shutdown)
            .await
            .map_err(error)?;
        Ok(Response::new(ApplyDeploymentResponse {
            container_id: result.docker_container_id,
            start_error: result.start_error,
            deployed_container_state: match result.state {
                RuntimeContainerState::Created => DeployedContainerState::Created,
                RuntimeContainerState::Running => DeployedContainerState::Running,
                RuntimeContainerState::Exited => DeployedContainerState::Exited,
                RuntimeContainerState::Timeout => DeployedContainerState::Timeout,
            } as i32,
        }))
    }
}

fn create_body(r: &ApplyDeploymentRequest) -> Result<Value, Status> {
    let spec = r.spec.clone().unwrap_or_default();
    let resource = spec.resource_spec.unwrap_or_default();
    let number = |v: Option<f32>| -> Result<Option<i64>, Status> {
        v.map(|v| {
            if v.is_finite() && v >= 0.0 && (v as f64) < i64::MAX as f64 {
                Ok(v as i64)
            } else {
                Err(Status::invalid_argument("Invalid resource limit"))
            }
        })
        .transpose()
    };
    let restart = spec
        .life_cycle_spec
        .as_ref()
        .map(|v| match v.restart_policy {
            0 => Ok("no"),
            1 => Ok("always"),
            2 => Ok("on-failure"),
            3 => Ok("unless-stopped"),
            _ => Err(Status::invalid_argument("Invalid restart policy")),
        })
        .transpose()?;
    let signal = spec
        .life_cycle_spec
        .as_ref()
        .and_then(|v| v.stop_signal)
        .map(|v| match v {
            0 => Ok("SIGTERM"),
            1 => Ok("SIGKILL"),
            2 => Ok("SIGINT"),
            3 => Ok("SIGQUIT"),
            _ => Err(Status::invalid_argument("Invalid stop signal")),
        })
        .transpose()?;
    citadel_docker::client::deployments::CreateConfig {
        run_as_uid: spec.life_cycle_spec.as_ref().and_then(|v| v.run_as_uid),
        read_only_root: spec
            .life_cycle_spec
            .as_ref()
            .is_some_and(|v| v.read_only_root),
        no_new_privileges: r.no_new_privileges,
        private_cgroup_namespace: r.private_cgroup_namespace,
        image: &r.image_id,
        labels: spec.labels.into_iter().collect(),
        command: (!spec.command.is_empty()).then_some(&spec.command),
        environment: (!spec.env_vars.is_empty()).then_some(&spec.env_vars),
        ports: &spec.ports,
        volumes: &spec.volumes,
        networks: &spec.networks,
        memory: number(resource.memory_limit)?,
        nano_cpus: number(resource.nano_cpus)?,
        restart,
        stop_signal: signal,
        stop_timeout: spec.life_cycle_spec.as_ref().and_then(|v| v.stop_timeout),
    }
    .body()
    .and_then(|body| {
        citadel_docker::client::deployments::with_configs(
            body,
            spec.config_targets
                .into_iter()
                .map(|(target, name)| (name, target)),
        )
    })
    .map_err(error)
}
fn error(e: DeploymentError) -> Status {
    match e {
        DeploymentError::Cancelled => Status::cancelled("Deployment cancelled"),
        DeploymentError::Conflict(v) => Status::failed_precondition(v),
        DeploymentError::Validation(v) => Status::invalid_argument(v),
        e => Status::unavailable(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_volume_can_supply_multiple_config_targets() {
        let volume = format!("citadel-file-{}-{}", "a".repeat(32), "b".repeat(32));
        let body = create_body(&ApplyDeploymentRequest {
            image_id: "app".into(),
            spec: Some(DeploymentSpec {
                config_targets: [
                    ("/app/config".into(), volume.clone()),
                    ("/app/config-cache".into(), volume.clone()),
                ]
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .unwrap();
        let mounts = body["HostConfig"]["Mounts"].as_array().unwrap();
        assert_eq!(mounts.len(), 2);
        for path in ["/app/config", "/app/config-cache"] {
            assert!(
                mounts
                    .iter()
                    .any(|m| m["Target"] == path && m["Source"] == volume)
            );
        }
    }

    #[test]
    fn wire_units_mounts_and_presence_are_preserved() {
        let r = ApplyDeploymentRequest {
            create_only: false,
            no_new_privileges: false,
            private_cgroup_namespace: false,
            image_id: "nginx".into(),
            name: "test".into(),
            spec: Some(DeploymentSpec {
                config_targets: Default::default(),
                ports: vec!["8080:80".into(), "53/udp".into()],
                volumes: vec!["data:/data:ro".into()],
                networks: vec!["frontend".into()],
                resource_spec: Some(ResourceSpec {
                    nano_cpus: Some(1_000_000_000.0),
                    memory_limit: Some(0.0),
                }),
                life_cycle_spec: Some(LifeCycleSpec {
                    stop_timeout: Some(0),
                    run_as_uid: Some(101),
                    read_only_root: true,
                    stop_signal: Some(1),
                    restart_policy: 3,
                }),
                ..Default::default()
            }),
        };
        let v = create_body(&r).unwrap();
        assert_eq!(v["User"], "101");
        assert_eq!(v["HostConfig"]["ReadonlyRootfs"], true);
        assert_eq!(v["HostConfig"]["NanoCpus"], 1_000_000_000i64);
        assert_eq!(v["ExposedPorts"]["53/udp"], json!({}));
        assert_eq!(v["ExposedPorts"]["80/tcp"], json!({}));
        assert_eq!(v["HostConfig"]["Memory"], 0);
        assert_eq!(v["StopTimeout"], 0);
        assert_eq!(v["StopSignal"], "SIGKILL");
        assert_eq!(
            v["HostConfig"]["Mounts"][0],
            json!({"Type":"volume","Source":"data","Target":"/data","ReadOnly":true})
        );
        assert_eq!(
            v["HostConfig"]["PortBindings"],
            json!({"80/tcp":[{"HostPort":"8080"}]})
        );
        assert_eq!(
            v["NetworkingConfig"]["EndpointsConfig"],
            json!({"frontend":{}})
        );
    }
}
