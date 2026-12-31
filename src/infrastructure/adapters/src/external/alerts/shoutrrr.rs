use citadel_alerts::{AlertDelivery, AlertError, AlertEvent};
use citadel_execution::{OutputLimitPolicy, ProcessLimits, ProcessRequest};
use citadel_processes::run;
use futures_util::future::BoxFuture;
use std::borrow::Cow;
use std::ffi::OsString;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Shoutrrr splits Discord descriptions at every newline by default.
/// Change only the outgoing URL, leaving the encrypted channel configuration intact.
fn delivery_url(url: &str) -> Cow<'_, str> {
    if !url
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("discord"))
    {
        return Cow::Borrowed(url);
    }
    let Ok(mut discord) = url::Url::parse(url) else {
        return Cow::Borrowed(url);
    };
    let options: Vec<_> = discord
        .query_pairs()
        .into_owned()
        .filter(|(key, _)| !key.eq_ignore_ascii_case("splitLines"))
        .collect();
    discord
        .query_pairs_mut()
        .clear()
        .extend_pairs(options)
        .append_pair("splitLines", "false");
    Cow::Owned(discord.into())
}

#[derive(Clone)]
pub struct ShoutrrrAlertDelivery {
    executable: OsString,
    timeout: Duration,
}

impl ShoutrrrAlertDelivery {
    pub fn new(executable: impl Into<OsString>, timeout: Duration) -> Self {
        Self {
            executable: executable.into(),
            timeout,
        }
    }
}

impl AlertDelivery for ShoutrrrAlertDelivery {
    fn send<'a>(
        &'a self,
        url: &'a str,
        event: &'a AlertEvent,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), AlertError>> {
        Box::pin(async move {
            let output = run(
                ProcessRequest::new(self.executable.clone())
                    .args([
                        "send",
                        "--title",
                        &event.notification_title(),
                        "--message",
                        "-",
                    ])
                    .env("SHOUTRRR_URL", delivery_url(url).as_ref())
                    .stdin(event.message.as_bytes().to_vec())
                    .limits(ProcessLimits {
                        timeout: self.timeout,
                        maximum_stdout_bytes: 64 * 1024,
                        maximum_stderr_bytes: 64 * 1024,
                        output_limit_policy: OutputLimitPolicy::Truncate,
                    }),
                cancellation,
            )
            .await
            .map_err(|error| AlertError::Delivery(error.to_string()))?;
            if output.succeeded() {
                Ok(())
            } else {
                Err(AlertError::Delivery(format!(
                    "Shoutrrr exited with code {}.",
                    output
                        .exit_code
                        .map_or_else(|| "unknown".to_owned(), |code| code.to_string())
                )))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_uses_one_description_and_preserves_channel_options() {
        let url = "discord://demo%2Btoken@123456";
        assert_eq!(delivery_url(url), format!("{url}?splitLines=false"));
        let custom = format!(
            "{url}?username=Ops%20Team&thread_id=987&SplitLines=Yes&color=00ff00&splitlines=true"
        );
        let sent = url::Url::parse(&delivery_url(&custom)).unwrap();
        assert_eq!(sent.username(), "demo%2Btoken");
        assert_eq!(sent.host_str(), Some("123456"));
        assert_eq!(
            sent.query_pairs().into_owned().collect::<Vec<_>>(),
            [
                ("username".into(), "Ops Team".into()),
                ("thread_id".into(), "987".into()),
                ("color".into(), "00ff00".into()),
                ("splitLines".into(), "false".into()),
            ]
        );
    }

    #[test]
    fn other_transports_keep_the_original_url() {
        for url in [
            "smtp://user@host?to=ops%40example.org",
            "generic://example.org/discord?splitLines=true",
        ] {
            assert_eq!(delivery_url(url), url);
        }
    }
}
