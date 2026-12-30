use super::{
    doppler::DopplerProvider,
    http::{self, invalid},
    infisical::InfisicalProvider,
    sops::SopsProvider,
    vault::VaultProvider,
};
use citadel_bindings::{
    SecretValueError as Error,
    secret_providers::{ProviderReaders, Values},
};
use futures_util::{StreamExt, TryStreamExt};
use std::sync::Arc;

pub fn secret_readers() -> Result<ProviderReaders, Error> {
    let client = http::client()?;
    Ok(ProviderReaders {
        sops: Arc::new(SopsProvider),
        vault: Arc::new(VaultProvider {
            client: client.clone(),
        }),
        infisical: Arc::new(InfisicalProvider {
            client: client.clone(),
        }),
        doppler: Arc::new(DopplerProvider {
            client,
            #[cfg(test)]
            fixture: None,
        }),
    })
}

// Drop outstanding requests on the first failure, even if an earlier read is slow.
pub(super) async fn collect<F>(
    requests: impl futures_util::Stream<Item = F>,
    len: usize,
) -> Result<Values, Error>
where
    F: std::future::Future<Output = Result<(usize, Values), Error>>,
{
    let mut result = vec![None; len];
    let mut bytes = 0usize;
    let pending = requests.buffer_unordered(4);
    futures_util::pin_mut!(pending);
    while let Some((start, values)) = pending.try_next().await? {
        for (index, value) in (start..).zip(values) {
            bytes = bytes.saturating_add(value.len());
            if bytes > citadel_bindings::secret_providers::MAX_PROVIDER_BYTES {
                return Err(invalid());
            }
            let slot = result.get_mut(index).ok_or_else(invalid)?;
            if slot.replace(value).is_some() {
                return Err(invalid());
            }
        }
    }
    result.into_iter().map(|v| v.ok_or_else(invalid)).collect()
}

#[cfg(test)]
mod tests;
