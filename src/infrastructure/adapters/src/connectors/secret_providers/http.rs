use super::wire::Object;
use citadel_bindings::SecretValueError as Error;
use futures_util::StreamExt;
use reqwest::{Client, Response, header::HeaderValue};
use serde::de::DeserializeOwned;
use std::time::Duration;
use zeroize::Zeroizing;

pub(crate) const MAX_BYTES: usize = 1024 * 1024;
static REQUESTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(16);
pub(crate) async fn permit() -> Result<tokio::sync::SemaphorePermit<'static>, Error> {
    REQUESTS
        .acquire()
        .await
        .map_err(|_| Error::External("Provider unavailable.".into()))
}
pub(crate) fn client() -> Result<Client, Error> {
    Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| Error::External("Provider client unavailable.".into()))
}
pub(crate) fn sensitive(s: &str) -> Result<HeaderValue, Error> {
    let mut value = HeaderValue::from_str(s).map_err(|_| invalid())?;
    value.set_sensitive(true);
    Ok(value)
}
pub(crate) fn invalid() -> Error {
    Error::External("Invalid provider response.".into())
}
pub(crate) fn transport(e: reqwest::Error) -> Error {
    Error::External(
        if e.is_timeout() {
            "Request timed out."
        } else {
            "Provider unavailable."
        }
        .into(),
    )
}
pub(crate) async fn payload<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    if response.status() != reqwest::StatusCode::OK {
        return Err(Error::External(
            match response.status().as_u16() {
                401 => "Authentication failed.",
                403 => "Access denied.",
                404 => "Reference missing or access denied.",
                429 => "Rate limited.",
                500..=599 => "Provider unavailable.",
                _ => "Provider request failed.",
            }
            .into(),
        ));
    }
    let mut body = Zeroizing::new(Vec::new());
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(transport)?;
        if body.len().saturating_add(chunk.len()) > MAX_BYTES {
            return Err(Error::External("Response exceeded 1 MiB.".into()));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice::<Object<T>>(&body)
        .map(|object| object.0)
        .map_err(|_| invalid())
}

pub(super) fn bearer(token: &str) -> Result<reqwest::header::HeaderValue, Error> {
    sensitive(&Zeroizing::new(format!("Bearer {token}")))
}
