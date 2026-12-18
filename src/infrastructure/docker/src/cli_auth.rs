//! Docker CLI config keys differ from image authorities only for Docker Hub.
use crate::stacks::{runtime_io, set_private_directory, set_private_file};
use citadel_stacks::StackError;
use tempfile::TempDir;
use zeroize::Zeroizing;

pub(crate) fn config_key(host: &str) -> &str {
    match host {
        "docker.io" | "index.docker.io" | "registry-1.docker.io" => "https://index.docker.io/v1/",
        _ => host,
    }
}

// This directory is owned by the CLI invocation, separate from hook HOME.
pub(crate) async fn stack_login(host: &str, auth: &str) -> Result<TempDir, StackError> {
    let dir = tempfile::tempdir().map_err(runtime_io)?;
    set_private_directory(dir.path()).await?;
    let key = config_key(host);
    let bytes = Zeroizing::new(
        serde_json::to_vec(&serde_json::json!({
            "auths": {key: {"auth": auth}}
        }))
        .map_err(runtime_io)?,
    );
    let file = dir.path().join("config.json");
    tokio::fs::write(&file, bytes.as_slice())
        .await
        .map_err(runtime_io)?;
    set_private_file(&file).await?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn private_config_uses_cli_lookup_keys_and_is_removed_on_drop() {
        for (host, key) in [
            ("docker.io", "https://index.docker.io/v1/"),
            ("ghcr.io", "ghcr.io"),
            ("registry.example:5000", "registry.example:5000"),
            ("docker.io:443", "docker.io:443"),
        ] {
            let config = stack_login(host, "Zml4dHVyZQ==").await.unwrap();
            let path = config.path().join("config.json");
            let value: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(value["auths"][key]["auth"], "Zml4dHVyZQ==");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
                assert_eq!(
                    config.path().metadata().unwrap().permissions().mode() & 0o777,
                    0o700
                );
            }
            drop(config);
            assert!(!path.exists());
        }
    }
}
