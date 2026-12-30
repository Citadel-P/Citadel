//! Only Core sees the age identity. Hand it to SOPS over a fresh anonymous
//! pipe, with no inherited login, config discovery or command line secret.
use crate::external::sops::executable;
use citadel_bindings::secret_providers::{FileDecryptionError as Error, FileDecryptor};
use citadel_execution::{ProcessLimits, ProcessRequest};
use futures_util::future::BoxFuture;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

pub struct SopsProvider;

impl FileDecryptor for SopsProvider {
    fn decrypt<'a>(
        &'a self,
        key: &'a str,
        documents: Vec<&'a [u8]>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<Vec<u8>>, Error>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let lease = executable().await.map_err(|_| Error::Unavailable)?;
            decrypt(lease.path(), key, documents, cancel).await
        })
    }
}

async fn decrypt(
    tool: &std::path::Path,
    key: &str,
    documents: Vec<&[u8]>,
    cancel: &CancellationToken,
) -> Result<Vec<Vec<u8>>, Error> {
    let dir = tempfile::Builder::new()
        .prefix("citadel-sops-")
        .tempdir()
        .map_err(|_| Error::Invalid)?;
    let mut budget = 4 * 1024 * 1024;
    let mut plaintext = Zeroizing::new(Vec::with_capacity(documents.len()));
    for bytes in documents {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if budget == 0 || bytes.len() > 512 * 1024 {
            return Err(Error::Invalid);
        }
        // The only disk input is a private copy of the already selected ciphertext.
        tokio::fs::write(dir.path().join("input.env"), bytes)
            .await
            .map_err(|_| Error::Invalid)?;
        let req = ProcessRequest::new(tool)
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .env("PATH", "")
            .env("SOPS_AGE_KEY_FILE", "/dev/stdin")
            .args([
                "decrypt",
                "--input-type",
                "dotenv",
                "--output-type",
                "dotenv",
                "input.env",
            ])
            .limits(ProcessLimits {
                timeout: Duration::from_secs(10),
                maximum_stdout_bytes: budget.min(512 * 1024),
                ..Default::default()
            })
            .stdin(key.as_bytes().to_vec());
        let mut out = citadel_processes::run(req, cancel).await.map_err(|_| {
            if cancel.is_cancelled() {
                Error::Cancelled
            } else {
                Error::Invalid
            }
        })?;
        out.stderr.zeroize();
        if !out.succeeded() || out.stdout_truncated || out.stdout.is_empty() {
            out.stdout.zeroize();
            return Err(Error::Invalid);
        }
        budget -= out.stdout.len();
        plaintext.push(out.stdout);
    }
    Ok(std::mem::take(&mut *plaintext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_precedes_tool_access() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert_eq!(
            SopsProvider.decrypt("", vec![b"fixture"], &cancel).await,
            Err(Error::Cancelled)
        );
    }
}
