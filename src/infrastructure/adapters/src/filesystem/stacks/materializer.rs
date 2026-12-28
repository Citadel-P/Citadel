use std::collections::HashSet;
use std::sync::Arc;

use citadel_git::GitRepositoryExecutionService;
use citadel_stacks::{
    StackApplySource, StackError, StackOperationClaim, StackSourceFile,
    StackSourceMaterializerPort, StackSpec,
};
use futures_util::{FutureExt, future::BoxFuture};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct GitStackSourceMaterializer {
    git: Arc<GitRepositoryExecutionService>,
}

impl GitStackSourceMaterializer {
    #[must_use]
    pub fn new(git: Arc<GitRepositoryExecutionService>) -> Self {
        Self { git }
    }
}

impl StackSourceMaterializerPort for GitStackSourceMaterializer {
    fn compose_contents<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<String>, StackError>> {
        Box::pin(async move {
            if let StackSpec::Host { host, snapshot, .. } = &claim.spec {
                return snapshot
                    .as_ref()
                    .ok_or(StackError::NotFound)?
                    .source(host)?
                    .compose_contents();
            }
            let StackSpec::Git {
                git_repo_id,
                commit_sha: Some(commit),
                compose_paths,
                ..
            } = &claim.spec
            else {
                return Err(StackError::Validation(
                    "Git drift requires a pinned release commit.".into(),
                ));
            };
            let snapshot = self
                .git
                .stack_snapshot_files(
                    *git_repo_id,
                    Some(commit),
                    Some(compose_paths),
                    cancellation,
                )
                .await
                .map_err(|error| StackError::Runtime(error.to_string()))?;
            StackApplySource {
                host: None,
                config_volumes: Default::default(),
                private_environment: false,
                generated_env_path: None,
                files: snapshot
                    .files
                    .into_iter()
                    .map(|file| StackSourceFile {
                        relative_path: file.relative_path,
                        content: file.content,
                    })
                    .collect(),
                compose_paths: compose_paths.clone(),
                env_file_paths: Vec::new(),
                working_directory: ".".into(),
                labels_override_path: None,
                resolved_commit_sha: Some(snapshot.resolved_commit_sha),
            }
            .compose_contents()
        })
    }

    fn branch_head<'a>(
        &'a self,
        repository: uuid::Uuid,
        branch: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Option<String>, StackError>> {
        Box::pin(async move {
            self.git
                .synchronize_commit(
                    citadel_primitives::ActorId::new(uuid::Uuid::from_u128(1)),
                    repository,
                    branch,
                    cancellation,
                )
                .await
                .map(Some)
                .map_err(|error| StackError::Validation(error.to_string()))
        })
    }

    fn no_relevant_webhook_changes<'a>(
        &'a self,
        spec: &'a StackSpec,
        source: &'a citadel_stacks::StackReleaseSource,
        head: &'a str,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let Some(repository) = source.git_repository_id else {
                return false;
            };
            self.git
                .compare(repository, &source.resolved_commit_sha, head, cancellation)
                .await
                .is_ok_and(|changes| {
                    !changes.is_truncated
                        && !changes.files.iter().any(|file| {
                            citadel_stacks::stack_git_path_matches(spec, source, &file.path)
                                || file.previous_path.as_deref().is_some_and(|path| {
                                    citadel_stacks::stack_git_path_matches(spec, source, path)
                                })
                        })
                })
        })
    }

    fn materialize<'a>(
        &'a self,
        claim: &'a StackOperationClaim,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<StackApplySource, StackError>> {
        async move {
            if let StackSpec::Host{host,snapshot,..}=&claim.spec{
              return snapshot.as_ref().ok_or(StackError::NotFound)?.source(host);
            }
            let StackSpec::Git {
                git_repo_id,
                branch,
                commit_sha,
                compose_paths,
                working_directory,
                compose_env_files_from_repo,
                additional_env_file_from_repo,
                ..
            } = &claim.spec
            else {
                return Err(StackError::Validation(
                    "Only Git Stack sources require Git materialization.".to_owned(),
                ));
            };
            // A webhook can arrive before the repository's periodic sync. Resolve
            // an unpinned branch through the existing serialized worker, then
            // materialize that exact commit rather than a moving cached ref.
            let synchronized;
            let revision = if let Some(commit) = commit_sha.as_deref().filter(|sha| !sha.trim().is_empty()) {
                commit
            } else {
                synchronized = self.git.synchronize_commit(citadel_primitives::ActorId::new(claim.actor_id), *git_repo_id, branch, cancellation)
                    .await.map_err(|error| StackError::Validation(error.to_string()))?;
                &synchronized
            };
            let snapshot = self
                .git
                .stack_snapshot(*git_repo_id, Some(revision), cancellation)
                .await
                .map_err(|error| StackError::Validation(error.to_string()))?;
            let available = snapshot
                .files
                .iter()
                .map(|file| file.relative_path.as_str())
                .collect::<HashSet<_>>();
            for path in compose_paths {
                if !available.contains(path.as_str()) {
                    return Err(StackError::Validation(format!(
                        "Git Stack Compose file '{path}' does not exist at commit {}.",
                        snapshot.resolved_commit_sha
                    )));
                }
            }
            let env_file_paths = if compose_env_files_from_repo.is_empty() {
                additional_env_file_from_repo.clone()
            } else {
                compose_env_files_from_repo.clone()
            };
            for path in &env_file_paths {
                if !available.contains(path.as_str()) {
                    return Err(StackError::Validation(format!(
                        "Git Stack environment file '{path}' does not exist at commit {}.",
                        snapshot.resolved_commit_sha
                    )));
                }
            }
            let working_directory = working_directory.clone().unwrap_or_else(|| {
                compose_paths[0]
                    .rsplit_once('/')
                    .map_or_else(|| ".".to_owned(), |(parent, _)| parent.to_owned())
            });
            if working_directory != "." {
                let prefix = format!("{}/", working_directory.trim_end_matches('/'));
                if !available.iter().any(|path| path.starts_with(&prefix)) {
                    return Err(StackError::Validation(format!(
                        "Git Stack working directory '{working_directory}' does not exist at commit {}.",
                        snapshot.resolved_commit_sha
                    )));
                }
            }
            Ok(StackApplySource {
            host:None,
                config_volumes: Default::default(),
                private_environment: false, generated_env_path:None,
                files: snapshot
                    .files
                    .into_iter()
                    .map(|file| StackSourceFile {
                        relative_path: file.relative_path,
                        content: file.content,
                    })
                    .collect(),
                compose_paths: compose_paths.clone(),
                env_file_paths,
                working_directory,
                labels_override_path: None,
                resolved_commit_sha: Some(snapshot.resolved_commit_sha),
            })
        }
        .boxed()
    }
}
