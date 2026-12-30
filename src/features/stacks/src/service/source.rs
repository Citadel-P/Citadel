//! Select an immutable source before preparing project files and bindings.
use super::*;
use std::collections::HashSet;

pub(super) enum Selection<'a> {
    Discovery,
    Review,
    Import(ActorId, StackImportKind),
    Apply(ActorId, Option<&'a str>),
}

impl StackService {
    pub(super) async fn materialize_source(
        &self,
        spec: &StackSpec,
        selection: Selection<'_>,
    ) -> Result<StackApplySource, StackError> {
        materialize(
            self.source_materializer.as_deref(),
            spec,
            selection,
            &self.shutdown.child_token(),
        )
        .await
    }

    pub(super) async fn materialize_import_source(
        &self,
        actor: ActorId,
        spec: &StackSpec,
        kind: StackImportKind,
    ) -> Result<StackApplySource, StackError> {
        self.materialize_source(spec, Selection::Import(actor, kind))
            .await
    }
}

pub(super) async fn materialize(
    reader: Option<&dyn StackSourceMaterializerPort>,
    spec: &StackSpec,
    selection: Selection<'_>,
    cancel: &CancellationToken,
) -> Result<StackApplySource, StackError> {
    match spec {
        StackSpec::Host { host, snapshot, .. } => {
            if matches!(selection, Selection::Import(_, StackImportKind::SwarmStack)) {
                return Err(validation("Host files require Standalone Docker."));
            }
            snapshot.as_ref().ok_or(StackError::Forbidden)?.source(host)
        }
        StackSpec::WebEditor { compose_file, .. } => Ok(project(
            vec![StackSourceFile {
                relative_path: "compose.yml".into(),
                content: compose_file.as_bytes().to_vec(),
            }],
            vec!["compose.yml".into()],
        )),
        StackSpec::Git {
            git_repo_id,
            branch,
            commit_sha,
            compose_paths,
            working_directory,
            compose_env_files_from_repo,
            additional_env_file_from_repo,
            common,
            ..
        } => {
            let reader = reader
                .ok_or_else(|| validation("Git Stack source materialization is unavailable."))?;
            // A webhook or image update may pin just this execution. Leave the
            // branch-following specification untouched when persisting a release.
            let pin = match selection {
                Selection::Apply(_, Some(commit)) => Some(commit),
                _ => commit_sha.as_deref(),
            }
            .filter(|pin| !pin.trim().is_empty());
            let revision = match (pin, &selection) {
                (Some(pin), _) => GitRevision::Cached(pin),
                (_, Selection::Discovery | Selection::Review) => GitRevision::Cached(branch),
                (_, Selection::Import(actor, _) | Selection::Apply(actor, _)) => {
                    GitRevision::Synchronize {
                        actor: *actor,
                        branch,
                    }
                }
            };
            let env_paths = if compose_env_files_from_repo.is_empty() {
                additional_env_file_from_repo
            } else {
                compose_env_files_from_repo
            };
            let directory = working_directory.as_deref().unwrap_or_else(|| {
                compose_paths
                    .first()
                    .and_then(|path| path.rsplit_once('/'))
                    .map_or(".", |(parent, _)| parent)
            });
            let prefix = format!("{}/", directory.trim_end_matches('/'));
            // Staged paths require tree-wide collision checks. Also keep the
            // full snapshot if the Compose paths can't prove the directory exists.
            let targeted = matches!(selection, Selection::Discovery)
                && common.files.as_ref().is_none_or(Vec::is_empty)
                && common.env_file_path.as_deref().is_none_or(str::is_empty)
                && common
                    .sops
                    .iter()
                    .flat_map(|c| &c.files)
                    .all(|f| f.logical() == f.path)
                && (directory == "." || compose_paths.iter().any(|p| p.starts_with(&prefix)));
            let requested = targeted.then(|| [compose_paths.as_slice(), env_paths].concat());
            let snapshot = reader
                .materialize(*git_repo_id, revision, requested.as_deref(), cancel)
                .await?;
            let commit = snapshot.resolved_commit_sha;
            if pin.is_some_and(|pin| !commit.eq_ignore_ascii_case(pin)) {
                return Err(validation(
                    "The Git source did not resolve to the requested commit.",
                ));
            }
            let paths = snapshot
                .files
                .iter()
                .map(|file| file.relative_path.as_str())
                .collect::<HashSet<_>>();
            for path in compose_paths {
                if !paths.contains(path.as_str()) {
                    return Err(validation(&format!(
                        "Git Stack Compose file '{path}' does not exist at commit {commit}."
                    )));
                }
            }
            if matches!(selection, Selection::Apply(..) | Selection::Import(..)) {
                for path in env_paths {
                    let physical = common
                        .sops
                        .as_ref()
                        .and_then(|c| c.files.iter().find(|f| f.logical() == path))
                        .map_or(path.as_str(), |f| f.path.as_str());
                    if !paths.contains(physical) {
                        return Err(validation(&format!(
                            "Git Stack environment file '{path}' does not exist at commit {commit}."
                        )));
                    }
                }
            }
            if directory != "." && !paths.iter().any(|path| path.starts_with(&prefix)) {
                return Err(validation(&format!(
                    "Git Stack working directory '{directory}' does not exist at commit {commit}."
                )));
            }
            let mut source = project(snapshot.files, compose_paths.clone());
            source.env_file_paths = env_paths.clone();
            source.working_directory = directory.to_owned();
            if targeted {
                load_service_files(reader, *git_repo_id, &commit, &mut source, cancel).await?;
            }
            source.resolved_commit_sha = Some(commit);
            Ok(source)
        }
    }
}

// Service env_file references are only known after parsing the Compose files.
// The second read must use the exact same commit, even for a moving branch.
async fn load_service_files(
    reader: &dyn StackSourceMaterializerPort,
    repository: Uuid,
    commit: &str,
    source: &mut StackApplySource,
    cancel: &CancellationToken,
) -> Result<(), StackError> {
    let paths = crate::sops::Plan::service_paths(source)?;
    if paths.is_empty() {
        return Ok(());
    }
    let extra = reader
        .materialize(
            repository,
            GitRevision::Cached(commit),
            Some(&paths),
            cancel,
        )
        .await?;
    if extra.resolved_commit_sha != commit {
        return Err(StackError::Conflict(
            "The Git source changed during discovery.".into(),
        ));
    }
    source.files.extend(extra.files);
    source.validate_input_size(&[])
}

fn project(files: Vec<StackSourceFile>, compose_paths: Vec<String>) -> StackApplySource {
    StackApplySource {
        host: None,
        config_volumes: Default::default(),
        protected_dotenv: false,
        private_environment: false,
        generated_env_path: None,
        files,
        compose_paths,
        env_file_paths: Vec::new(),
        working_directory: ".".into(),
        labels_override_path: None,
        resolved_commit_sha: None,
    }
}
