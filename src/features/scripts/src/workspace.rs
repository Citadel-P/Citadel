use futures_util::future::BoxFuture;
use std::path::Path;

pub const OUTPUT_FILE: &str = ".citadel-outputs.json";
pub const MAX_OUTPUT_BYTES: usize = 8192;

/// A private, temporary script directory. Dropping it transfers removal of credential-bearing source to tracked cleanup.
pub trait ScriptWorkspaceLease: Send + Sync {
    fn directory(&self) -> &Path;
    /// Trusted entry module which dynamically loads the Script under Deno permissions.
    fn entrypoint(&self) -> &Path;
    /// Packaged SDK: the sandbox grants read access to this file only.
    fn sdk(&self) -> &Path;
    /// Run-local mapping from the stable SDK specifier to this executor's asset.
    fn import_map(&self) -> &Path;
    /// Read at most MAX_OUTPUT_BYTES + 1 bytes from the original reserved file.
    fn read_outputs(&mut self) -> BoxFuture<'_, Result<Vec<u8>, std::io::Error>>;
    fn cleanup(&mut self) -> BoxFuture<'_, Result<(), String>>;
}
pub trait ScriptWorkspacePort: Send + Sync {
    fn prepare<'a>(
        &'a self,
        directory: &'a Path,
        source: &'a str,
    ) -> BoxFuture<'a, Result<Box<dyn ScriptWorkspaceLease>, String>>;
}
