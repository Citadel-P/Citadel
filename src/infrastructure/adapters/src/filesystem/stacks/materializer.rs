use std::sync::Arc;

use citadel_git::GitRepositoryExecutionService;
use citadel_stacks::{
    GitRevision, GitStackSnapshot, StackError, StackSourceFile, StackSourceMaterializerPort,
    StackSpec,
};
use futures_util::future::BoxFuture;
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
        repository: uuid::Uuid,
        revision: GitRevision<'a>,
        paths: Option<&'a [String]>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<GitStackSnapshot, StackError>> {
        Box::pin(async move {
            let synchronized;
            let reference = match revision {
                GitRevision::Cached(reference) => reference,
                GitRevision::Synchronize { actor, branch } => {
                    synchronized = self
                        .git
                        .synchronize_commit(actor, repository, branch, cancellation)
                        .await
                        .map_err(|error| StackError::Validation(error.to_string()))?;
                    &synchronized
                }
            };
            let snapshot = self
                .git
                .stack_snapshot_files(repository, Some(reference), paths, cancellation)
                .await
                .map_err(|error| {
                    if paths.is_some() {
                        StackError::Runtime(error.to_string())
                    } else {
                        StackError::Validation(error.to_string())
                    }
                })?;
            Ok(GitStackSnapshot {
                resolved_commit_sha: snapshot.resolved_commit_sha,
                files: snapshot
                    .files
                    .into_iter()
                    .map(|file| StackSourceFile {
                        relative_path: file.relative_path,
                        content: file.content,
                    })
                    .collect(),
            })
        })
    }
}
