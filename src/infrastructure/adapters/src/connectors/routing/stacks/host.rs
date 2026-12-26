use super::*;
use crate::filesystem::stacks::host::Roots;
use citadel_docker::client::DockerEndpoint;
use citadel_stacks::host::*;

fn unavailable() -> StackError {
    StackError::Conflict("Cannot verify the Local Docker daemon. Check the Unix socket, access to the dockerd process in /proc and the shared mount namespace.".into())
}

impl StackRuntimeRouter {
    async fn host_daemon(&self, target: &Target) -> Result<String, StackError> {
        let info = self.docker.info().await.map_err(|_| unavailable())?;
        if info.id != target.daemon
            || info.id.is_empty()
            || info.os_type != "linux"
            || info.swarm.as_ref().is_none_or(|s| {
                s.local_node_state != "inactive"
                    || !s.node_id.is_empty()
                    || s.control_available
                    || !s.error.is_empty()
            })
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(info.docker_root_dir)
    }

    async fn local_source<T: Send + 'static>(
        &self,
        target: &Target,
        cancel: CancellationToken,
        read: impl FnOnce(Roots, &CancellationToken) -> Result<T, StackError> + Send + 'static,
    ) -> Result<T, StackError> {
        if self.platform(target.platform).await?.connector
            != citadel_platforms::ConnectorKind::Local
        {
            return Err(StackError::Forbidden);
        }
        let endpoint = self.docker.endpoint().clone();
        let DockerEndpoint::Unix(_) = &endpoint else {
            return Err(unavailable());
        };
        let permit =
            self.local_calls.clone().try_acquire_owned().map_err(|_| {
                StackError::Conflict("Local Docker is busy. Try again shortly.".into())
            })?;
        let docker_data = self.host_daemon(target).await?;
        let initial_data = docker_data.clone();
        let token = cancel.child_token();
        let _guard = token.clone().drop_guard();
        let task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if token.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            let before = endpoint
                .local_daemon_identity()
                .map_err(|_| unavailable())?;
            if token.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            // Failed reads can return service and destination diagnostics.
            // Verify their origin just as we do for successful reads.
            let result = Roots::load(initial_data.as_ref()).and_then(|roots| read(roots, &token));
            if token.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            if before
                != endpoint
                    .local_daemon_identity()
                    .map_err(|_| unavailable())?
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            Ok(result)
        });
        let source = tokio::select! {
            () = cancel.cancelled() => return Err(StackError::Cancelled),
            result = tokio::time::timeout(std::time::Duration::from_secs(10), task) =>
                result.map_err(|_| unavailable())?.map_err(|_| unavailable())??,
        };
        if self.host_daemon(target).await? != docker_data {
            return Err(StackError::ProjectIdentityChanged);
        }
        source
    }

    async fn require_empty_project(&self, project: &str) -> Result<(), StackError> {
        let filters =
            serde_json::json!({"label":[format!("com.docker.compose.project={project}")]})
                .to_string();
        if !self
            .docker
            .list_containers_filtered(true, Some(&filters))
            .await
            .map_err(|_| unavailable())?
            .is_empty()
            || !self
                .docker
                .list_networks_filtered(Some(&filters))
                .await
                .map_err(|_| unavailable())?
                .is_empty()
        {
            return Err(StackError::ProjectInUse);
        }
        // A driver warning can mean a partial inventory. Avoid the volume
        // details path, which also enumerates attachments and disk usage.
        let inventory = self
            .docker
            .list_volume_models(Some(&filters))
            .await
            .map_err(|_| unavailable())?;
        if inventory
            .warnings
            .is_some_and(|warnings| !warnings.is_empty())
        {
            return Err(unavailable());
        }
        if inventory.volumes.is_some_and(|volumes| !volumes.is_empty()) {
            return Err(StackError::ProjectInUse);
        }
        Ok(())
    }
}

impl HostRuntime for StackRuntimeRouter {
    fn observe<'a>(
        &'a self,
        target: &'a Target,
        baseline: Capture,
        cancel: CancellationToken,
    ) -> SourceResult<'a, SourceState> {
        Box::pin(async move {
            if !target
                .link
                .as_ref()
                .is_some_and(|link| link.mapping == baseline.mapping && link.tree == baseline.tree)
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            self.local_source(target, cancel, move |roots, token| {
                roots
                    .get(&baseline.selection.root_id)?
                    .observe(&baseline, token)
            })
            .await
        })
    }

    fn roots<'a>(
        &'a self,
        target: &'a Target,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Vec<String>> {
        Box::pin(async move {
            if std::env::var_os("CITADEL_STACK_HOST_ROOTS").is_none() {
                return Ok(vec![]);
            }
            self.local_source(target, cancel, |roots, _| Ok(roots.ids()))
                .await
        })
    }

    fn discover<'a>(
        &'a self,
        target: &'a Target,
        root: &'a str,
        cancel: CancellationToken,
    ) -> SourceResult<'a, DirectoryPage> {
        let id = root.to_owned();
        Box::pin(async move {
            self.local_source(target, cancel, move |roots, _| roots.get(&id)?.discover())
                .await
        })
    }

    fn capture<'a>(
        &'a self,
        target: &'a Target,
        selection: &'a HostSpec,
        require_empty: bool,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        Box::pin(async move {
            let spec = selection.clone();
            let link = target.link.clone();
            let source = self
                .local_source(target, cancel.clone(), move |roots, token| {
                    roots
                        .get(&spec.root_id)?
                        .capture(&spec, link.as_ref(), token)
                })
                .await?;
            if require_empty {
                self.require_empty_project(selection.project_name()).await?;
                self.host_daemon(target).await?;
            }
            if cancel.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            Ok(source)
        })
    }
}
