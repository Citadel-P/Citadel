//! Reuse successful validated membership across pages within one periodic sweep.
use super::*;
use crate::StackDriftContext;
use sha2::{Digest, Sha256};

pub(super) fn compile(files: &[String]) -> Result<BTreeSet<String>, StackError> {
    Ok(parse_compose(files)?
        .services
        .into_iter()
        .map(|s| s.name)
        .collect())
}

#[derive(Default)]
pub struct DriftPass {
    entries: BTreeMap<[u8; 32], Arc<BTreeSet<String>>>,
    bytes: usize,
}
fn field(hash: &mut Sha256, data: &[u8]) {
    hash.update((data.len() as u64).to_be_bytes());
    hash.update(data);
}
impl DriftPass {
    pub(super) async fn load(
        &mut self,
        materializer: Option<&dyn crate::StackSourceMaterializerPort>,
        cancel: &CancellationToken,
        stack: &StackDriftContext,
    ) -> Result<Arc<BTreeSet<String>>, StackError> {
        if let Some(reference) = &stack.import_reference {
            return Ok(Arc::new(reference.services.iter().cloned().collect()));
        }
        let mut hash = Sha256::new();
        let spec = stack.spec.as_ref().ok_or(StackError::NotFound)?;
        match spec {
            StackSpec::Host { revision, .. } => {
                hash.update([2]);
                field(&mut hash, revision.as_bytes());
            }
            StackSpec::WebEditor { compose_file, .. } => {
                hash.update([0]);
                field(&mut hash, compose_file.as_bytes());
            }
            StackSpec::Git {
                git_repo_id,
                compose_paths,
                ..
            } => {
                hash.update([1]);
                field(&mut hash, git_repo_id.as_bytes());
                field(
                    &mut hash,
                    stack
                        .deployed_commit
                        .as_deref()
                        .unwrap_or_default()
                        .as_bytes(),
                );
                for path in compose_paths {
                    field(&mut hash, path.as_bytes());
                }
            }
        }
        let key = hash.finalize().into();
        if let Some(names) = self.entries.get(&key) {
            return Ok(names.clone());
        }
        let names = Arc::new(match spec {
            StackSpec::Host { services, .. } => services.iter().cloned().collect(),
            StackSpec::WebEditor { compose_file, .. } => {
                compile(std::slice::from_ref(compose_file))?
            }
            StackSpec::Git { .. } => compile(&git_compose(materializer, stack, cancel).await?)?,
        });
        // Include allowance for allocation and tree nodes, including empty models.
        let size = 128 + names.iter().map(|s| s.capacity() + 96).sum::<usize>();
        if self.entries.len() < 100 && size <= 1024 * 1024 - self.bytes {
            self.entries.insert(key, names.clone());
            self.bytes += size;
        }
        Ok(names)
    }
}

/// Drift always reads the deployed commit, never a moving branch or unapplied pin.
pub(super) async fn git_compose(
    reader: Option<&dyn StackSourceMaterializerPort>,
    stack: &StackDriftContext,
    cancel: &CancellationToken,
) -> Result<Vec<String>, StackError> {
    let Some(StackSpec::Git {
        git_repo_id,
        compose_paths,
        ..
    }) = &stack.spec
    else {
        return Err(validation("A Git Stack is required."));
    };
    stack.platform_id.ok_or(StackError::NotFound)?;
    let commit = stack.deployed_commit.as_deref().filter(|s| !s.trim().is_empty())
        .ok_or_else(|| StackError::Conflict("The deployed Git commit is unavailable. Reapply the Stack to establish its drift baseline.".into()))?;
    let reader = reader
        .ok_or_else(|| StackError::Runtime("Git Stack source reading is unavailable.".into()))?;
    let snapshot = reader
        .materialize(
            *git_repo_id,
            GitRevision::Cached(commit),
            Some(compose_paths),
            cancel,
        )
        .await?;
    if !snapshot.resolved_commit_sha.eq_ignore_ascii_case(commit) {
        return Err(StackError::Conflict(
            "The Git source did not resolve to the deployed commit.".into(),
        ));
    }
    StackSourceFile::compose_contents(&snapshot.files, compose_paths)
}
