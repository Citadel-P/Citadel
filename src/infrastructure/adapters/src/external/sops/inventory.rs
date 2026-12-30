use citadel_execution::{ProcessLimits, ProcessRequest};
use citadel_instance::tools::ToolVersion;
use futures_util::StreamExt;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

// Match install-server-deps.sh; only fixed tools and arguments can run here.
type Tool = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);
const DOCKER_PATH: &str = "CITADEL_DOCKER_PATH";
const VERSION: &[&str] = &["--version"];
const COMMANDS: &[Tool] = &[
    ("Docker CLI", "docker", VERSION, DOCKER_PATH),
    ("Compose", "docker", &["compose", "version"], DOCKER_PATH),
    ("Buildx", "docker", &["buildx", "version"], DOCKER_PATH),
    ("Git", "git", VERSION, ""),
    ("OpenSSH", "ssh", &["-V"], ""),
    ("Restic", "restic", &["version"], "CITADEL_RESTIC_PATH"),
    ("Deno", "deno", VERSION, "CITADEL_DENO_PATH"),
    ("Cosign", "cosign", &["version"], ""),
    ("Shoutrrr", "shoutrrr", VERSION, "CITADEL_SHOUTRRR_PATH"),
];
const POSTGRES_CLIENTS: &[Tool] = &[
    ("pg_dump", "pg_dump", VERSION, "CITADEL_PG_DUMP_PATH"),
    (
        "pg_restore",
        "pg_restore",
        VERSION,
        "CITADEL_PG_RESTORE_PATH",
    ),
    ("psql", "psql", VERSION, ""),
    ("createdb", "createdb", VERSION, ""),
];

fn version(raw: &str) -> Option<String> {
    raw.split_whitespace()
        .map(|word| {
            word.trim_start_matches("OpenSSH_")
                .trim_start_matches('v')
                .trim_end_matches(',')
        })
        .find(|word| {
            word.len() <= 64
                && word.as_bytes().first().is_some_and(u8::is_ascii_digit)
                && word.contains('.')
                && word
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-+_".contains(&c))
        })
        .map(str::to_owned)
}

pub async fn inventory() -> Vec<ToolVersion> {
    static CACHE: tokio::sync::Mutex<Option<(Instant, Vec<ToolVersion>)>> =
        tokio::sync::Mutex::const_new(None);
    let mut cached = CACHE.lock().await;
    if let Some((at, rows)) = cached.as_ref()
        && at.elapsed() < Duration::from_secs(300)
    {
        return rows.clone();
    }
    let bundled = tokio::fs::read_to_string("/usr/local/share/citadel/tool-versions")
        .await
        .unwrap_or_default();
    let commands = [COMMANDS, POSTGRES_CLIENTS].concat();
    let mut rows: Vec<_> = futures_util::stream::iter(0..commands.len())
        .map(|index| {
            let (name, program, args, setting) = commands[index];
            let configured = (!setting.is_empty())
                .then(|| std::env::var_os(setting))
                .flatten();
            let from_image = bundled
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                .filter(|_| configured.is_none());
            async move {
                let found = if let Some(raw) = from_image {
                    version(raw)
                } else {
                    let request = ProcessRequest::new(configured.unwrap_or_else(|| program.into()))
                        .args(args.iter().copied())
                        .env("DENO_NO_UPDATE_CHECK", "1")
                        .env("COSIGN_EXPERIMENTAL", "0")
                        .limits(ProcessLimits {
                            timeout: Duration::from_secs(3),
                            maximum_stdout_bytes: 8192,
                            maximum_stderr_bytes: 8192,
                            ..Default::default()
                        });
                    citadel_processes::run(request, &CancellationToken::new())
                        .await
                        .ok()
                        .filter(|o| o.succeeded())
                        .and_then(|o| {
                            version(&String::from_utf8_lossy(&o.stdout))
                                .or_else(|| version(&String::from_utf8_lossy(&o.stderr)))
                        })
                };
                ToolVersion {
                    name: name.into(),
                    version: found,
                    bundled: from_image.is_some(),
                }
            }
        })
        .buffered(4)
        .collect()
        .await;
    let pg = &rows[COMMANDS.len()..];
    if pg[0].version.is_some()
        && pg
            .iter()
            .all(|row| row.version == pg[0].version && row.bundled == pg[0].bundled)
    {
        rows.truncate(COMMANDS.len() + 1);
        rows[COMMANDS.len()].name = "PostgreSQL clients".into();
    }
    *cached = Some((Instant::now(), rows.clone()));
    rows
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_output_is_bounded_and_sanitized() {
        for (raw, expected) in [
            ("Docker version 29.2.0, build 42", "29.2.0"),
            ("Docker Compose version v5.8.1", "5.8.1"),
            ("OpenSSH_9.6p1, OpenSSL 3.2", "9.6p1"),
            ("pg_dump (PostgreSQL) 19.0", "19.0"),
            ("GitVersion: v3.1.2", "3.1.2"),
        ] {
            assert_eq!(super::version(raw).as_deref(), Some(expected));
        }
        assert_eq!(super::version("cannot execute /private/path"), None);
    }
}
