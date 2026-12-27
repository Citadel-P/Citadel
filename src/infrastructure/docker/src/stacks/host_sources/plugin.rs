use citadel_stacks::StackError;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Installed {
    pub(crate) path: &'static str,
    stamp: (u64, u64, u64, i64, i64),
}

fn unavailable() -> StackError {
    StackError::Conflict(
        "Install a trusted system Docker Compose plugin and retry the review.".into(),
    )
}
impl Installed {
    pub(crate) fn resolve() -> Result<Self, StackError> {
        // System plugin locations only. A suspicious higher-precedence
        // installation is a failure, never a request to search PATH.
        for path in [
            "/usr/local/libexec/docker/cli-plugins/docker-compose",
            "/usr/libexec/docker/cli-plugins/docker-compose",
        ] {
            let file = match std::fs::symlink_metadata(path) {
                Ok(meta) => meta,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(unavailable()),
            };
            let system = std::fs::metadata("/usr").map_err(|_| unavailable())?.uid();
            for entry in Path::new(path).ancestors() {
                let meta = std::fs::symlink_metadata(entry).map_err(|_| unavailable())?;
                if (meta.uid() != 0 && meta.uid() != system)
                    || meta.mode() & 0o022 != 0
                    || (entry == Path::new(path) && (!meta.is_file() || meta.mode() & 0o111 == 0))
                    || (entry != Path::new(path) && !meta.is_dir())
                {
                    return Err(unavailable());
                }
            }
            return Ok(Self {
                path,
                stamp: (
                    file.dev(),
                    file.ino(),
                    file.len(),
                    file.ctime(),
                    file.ctime_nsec(),
                ),
            });
        }
        Err(unavailable())
    }

    pub(super) fn identity(&self) -> String {
        format!("{}:{:?}", self.path, self.stamp)
    }
    pub(crate) fn recheck(&self) -> Result<(), StackError> {
        if Self::resolve()? != *self {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(())
    }
}
