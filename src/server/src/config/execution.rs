//! Startup settings for external tools and workload execution.
use super::ConfigError;
use std::{ffi::OsString, io::Read, path::PathBuf, sync::Arc};

#[derive(Debug, Clone)]
pub struct PathsConfig {
    pub data_root: PathBuf,
    pub host_root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ExternalToolsConfig {
    pub docker: OsString,
    pub restic: OsString,
    pub pg_dump: OsString,
    pub pg_restore: OsString,
    pub shoutrrr: OsString,
}

#[derive(Debug, Clone)]
pub struct ScriptExecutionConfig {
    pub deno: OsString,
    pub work_root: PathBuf,
    pub internal_base_url: String,
    pub maximum_log_bytes: usize,
    pub allow_net: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EdgeAgentConfig {
    pub image: String,
    pub setup_policy: citadel_platforms::node_agents::setup::NodeAgentSetupPolicy,
    pub allow_insecure: bool,
    pub node_agent_ca_bundle: Option<Arc<[u8]>>,
    pub ca_certificate: Option<Arc<[u8]>>,
}

#[derive(Debug, Clone)]
pub struct BackupExecutionConfig {
    pub settings: citadel_adapters::external::backups::settings::BackupExecutionSettings,
    pub core_data_path: PathBuf,
    pub maximum_log_bytes: usize,
    pub repository_lease_seconds: i32,
    pub source_lease_seconds: i32,
}

#[derive(Debug, Clone)]
pub struct ExecutionConfig {
    pub git_known_hosts: PathBuf,
    pub backups: BackupExecutionConfig,
    pub paths: PathsConfig,
    pub tools: ExternalToolsConfig,
    pub scripts: ScriptExecutionConfig,
    pub edge_agent: EdgeAgentConfig,
    pub restic_image: String,
    pub volume_helper_image: Option<String>,
    pub core_container_hostname: String,
}

impl ExecutionConfig {
    pub(super) fn from_env(
        http_port: u16,
        instance: &citadel_instance::InstanceConfiguration,
    ) -> Result<Self, ConfigError> {
        Self::read(|key| std::env::var_os(key), http_port, instance)
    }

    // An injected source keeps configuration tests independent of process-global env.
    fn read(
        get: impl Fn(&str) -> Option<OsString>,
        http_port: u16,
        instance: &citadel_instance::InstanceConfiguration,
    ) -> Result<Self, ConfigError> {
        let string = |key: &str| get(key).and_then(|value| value.into_string().ok());
        let data_root =
            PathBuf::from(get("CITADEL_DATA_ROOT").unwrap_or_else(|| "/app/data".into()));
        let maximum_log_bytes = string("CITADEL_SCRIPTS_MAX_LOG_BYTES")
            .map(|value| value.parse::<usize>())
            .transpose()
            .map_err(|error| invalid("CITADEL_SCRIPTS_MAX_LOG_BYTES", error))?
            .unwrap_or(1024 * 1024)
            .clamp(1024, 16 * 1024 * 1024);
        let bounded =
            |key: &'static str, default: i64, min: i64, max: i64| -> Result<i64, ConfigError> {
                let value = string(key)
                    .map(|s| s.parse::<i64>())
                    .transpose()
                    .map_err(|e| invalid(key, e))?
                    .unwrap_or(default);
                if !(min..=max).contains(&value) {
                    return Err(invalid(key, format!("must be between {min} and {max}")));
                }
                Ok(value)
            };
        let architectures: Vec<_> = (0..32)
            .filter_map(|i| {
                string(&format!(
                    "{}{i}",
                    "CITADEL_EDGE_AGENT_SUPPORTED_NODE_ARCHITECTURE_"
                ))
            })
            .collect();
        let architectures = if architectures.is_empty() {
            vec!["amd64".into(), "arm64".into()]
        } else {
            architectures
        };
        if architectures
            .iter()
            .any(|s| !matches!(s.as_str(), "amd64" | "arm64"))
        {
            return Err(invalid(
                "CITADEL_EDGE_AGENT_SUPPORTED_NODE_ARCHITECTURE_N",
                "supported values are amd64 and arm64",
            ));
        }
        let setup_policy = citadel_platforms::node_agents::setup::NodeAgentSetupPolicy {
            bootstrap_lifetime: std::time::Duration::from_secs(
                bounded("CITADEL_EDGE_AGENT_NODE_AGENT_BOOTSTRAP_MINUTES", 10, 1, 30)? as u64 * 60,
            ),
            setup_timeout: std::time::Duration::from_secs(
                bounded("CITADEL_EDGE_AGENT_NODE_AGENT_SETUP_MINUTES", 5, 1, 20)? as u64 * 60,
            ),
            supported_architectures: architectures,
            packagekit_enabled: string("CITADEL_SWARM_NODE_AGENT_PACKAGEKIT_ENABLED")
                .map(|value| value.parse::<bool>())
                .transpose()
                .map_err(|e| invalid("CITADEL_SWARM_NODE_AGENT_PACKAGEKIT_ENABLED", e))?
                .unwrap_or(false),
            limits: citadel_platforms::node_agents::setup::NodeAgentLimits {
                nano_cpus: bounded(
                    "CITADEL_EDGE_AGENT_NODE_AGENT_LIMIT_NANO_CPUS",
                    500_000_000,
                    100_000_000,
                    2_000_000_000,
                )?,
                memory_bytes: bounded(
                    "CITADEL_EDGE_AGENT_NODE_AGENT_LIMIT_MEMORY_BYTES",
                    536_870_912,
                    134_217_728,
                    2_147_483_648,
                )?,
                pids: bounded("CITADEL_EDGE_AGENT_NODE_AGENT_PIDS_LIMIT", 256, 64, 4096)?,
            },
        };
        let image = if !instance.agent_image_override.is_empty() {
            instance.agent_image_override.clone()
        } else {
            let repository = string("CITADEL_EDGE_AGENT_IMAGE_REPOSITORY")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "ghcr.io/citadel-p/citadel.agent".into());
            let version = string("CITADEL_EDGE_AGENT_IMAGE_TAG")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| env!("CITADEL_BUILD_VERSION").into());
            format!("{}:{}", repository.trim(), image_tag(&version))
        };
        let allow_insecure = !instance.require_direct_agent_https;
        let absolute = |name, default| {
            std::path::absolute(get(name).map(PathBuf::from).unwrap_or(default))
                .map_err(|error| invalid(name, error))
        };
        const NODE_CA: &str = "CITADEL_NODE_AGENT_CA_CERTIFICATE_PATH";
        const DIRECT_CA: &str = "CITADEL_CORE_AGENT_CA_CERTIFICATE_PATH";
        let node_agent_ca_bundle = get(NODE_CA)
            .map(|path| read_ca_bundle(NODE_CA, path.into()))
            .transpose()?;
        let allowed_core_paths: Vec<_> = (0..128)
            .filter_map(|i| {
                get(&format!("{}{i}", "CITADEL_BACKUPS_ALLOWED_CORE_PATH_")).map(PathBuf::from)
            })
            .collect();
        if allowed_core_paths.iter().any(|p: &PathBuf| {
            p.as_os_str().is_empty() || p.to_str().is_some_and(|s| s.trim().is_empty())
        }) {
            return Err(invalid(
                "CITADEL_BACKUPS_ALLOWED_CORE_PATH_N",
                "paths cannot be empty",
            ));
        }
        let backups = BackupExecutionConfig {
            settings: citadel_adapters::external::backups::settings::BackupExecutionSettings {
                working_directory: absolute(
                    "CITADEL_BACKUPS_WORKING_DIRECTORY",
                    data_root.join("backups/work"),
                )?,
                allowed_core_paths: if allowed_core_paths.is_empty() {
                    vec![data_root.join("backups/repositories")]
                } else {
                    allowed_core_paths
                },
                default_timeout: std::time::Duration::from_secs(u64::from(
                    instance.backup_default_timeout_seconds,
                )),
                maximum_log_line_bytes: bounded(
                    "CITADEL_BACKUPS_MAX_LOG_LINE_BYTES",
                    8192,
                    1024,
                    16 * 1024 * 1024,
                )? as usize,
            },
            core_data_path: absolute("CITADEL_BACKUPS_CORE_DATA_PATH", data_root.clone())?,
            maximum_log_bytes: bounded(
                "CITADEL_BACKUPS_MAX_LOG_BYTES",
                1_048_576,
                1024,
                64 * 1024 * 1024,
            )? as usize,
            repository_lease_seconds: bounded(
                "CITADEL_BACKUPS_REPOSITORY_LEASE_SECONDS",
                300,
                90,
                604800,
            )? as i32,
            source_lease_seconds: bounded("CITADEL_BACKUPS_SOURCE_LEASE_SECONDS", 300, 90, 604800)?
                as i32,
        };
        Ok(Self {
            git_known_hosts: absolute(
                "CITADEL_GIT_KNOWN_HOSTS_PATH",
                data_root.join("git-known-hosts"),
            )?,
            backups,
            tools: ExternalToolsConfig {
                docker: get("CITADEL_DOCKER_PATH").unwrap_or_else(|| "docker".into()),
                restic: get("CITADEL_RESTIC_PATH").unwrap_or_else(|| "restic".into()),
                pg_restore: get("CITADEL_PG_RESTORE_PATH").unwrap_or_else(|| "pg_restore".into()),
                pg_dump: get("CITADEL_PG_DUMP_PATH").unwrap_or_else(|| "pg_dump".into()),
                shoutrrr: get("CITADEL_SHOUTRRR_PATH").unwrap_or_else(|| "shoutrrr".into()),
            },
            scripts: ScriptExecutionConfig {
                deno: get("CITADEL_DENO_PATH").unwrap_or_else(|| "deno".into()),
                work_root: absolute("CITADEL_SCRIPTS_WORK_DIR", data_root.join("scripts/runs"))?,
                internal_base_url: string("CITADEL_INTERNAL_BASE_URL")
                    .unwrap_or_else(|| format!("http://127.0.0.1:{http_port}")),
                maximum_log_bytes,
                allow_net: string("CITADEL_SCRIPTS_ALLOW_NET"),
            },
            paths: PathsConfig {
                data_root,
                host_root: get("CITADEL_HOST_ROOT")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| "/host".into()),
            },
            edge_agent: EdgeAgentConfig {
                image,
                setup_policy,
                allow_insecure,
                node_agent_ca_bundle,
                ca_certificate: get(DIRECT_CA)
                    .filter(|path| !path.is_empty())
                    .map(|path| read_ca_bundle(DIRECT_CA, path.into()))
                    .transpose()?,
            },
            restic_image: string("CITADEL_RESTIC_IMAGE")
                .unwrap_or_else(|| "restic/restic:0.18.1".into()),
            volume_helper_image: string("CITADEL_VOLUME_HELPER_IMAGE"),
            core_container_hostname: string("HOSTNAME").unwrap_or_default(),
        })
    }
}

fn image_tag(value: &str) -> String {
    let value = value.trim().split('+').next().unwrap_or_default();
    let value = if value.len() > 1
        && matches!(value.as_bytes()[0], b'v' | b'V')
        && value.as_bytes()[1].is_ascii_digit()
    {
        &value[1..]
    } else {
        value
    };
    let tag: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let tag = tag.trim_matches(['.', '-']);
    if tag.is_empty() {
        "latest".into()
    } else {
        tag.into()
    }
}

fn invalid(name: &'static str, error: impl std::fmt::Display) -> ConfigError {
    ConfigError::Invalid {
        name,
        message: error.to_string(),
    }
}

fn read_ca_bundle(name: &'static str, path: PathBuf) -> Result<Arc<[u8]>, ConfigError> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use rustls::pki_types::{CertificateDer, pem::PemObject};

    const MAX_BYTES: usize = 1024 * 1024;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .map_err(|error| invalid(name, error))?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| invalid(name, error))?;
    if data.len() > MAX_BYTES {
        return Err(invalid(name, "CA bundle exceeds 1 MiB"));
    }
    if data
        .split(|&b| b == b'\n')
        .any(|line| line.trim_ascii().ends_with(b"PRIVATE KEY-----"))
    {
        return Err(invalid(name, "CA bundle must not include private keys"));
    }

    // Swarm receives a public Docker Config. Never forward the original file.
    let mut bundle = Vec::new();
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(&data) {
        let cert = cert.map_err(|_| invalid(name, "invalid certificate PEM"))?;
        roots
            .add(cert.clone())
            .map_err(|_| invalid(name, "invalid CA certificate"))?;
        bundle.extend_from_slice(b"-----BEGIN CERTIFICATE-----\n");
        for line in STANDARD.encode(cert).as_bytes().chunks(64) {
            bundle.extend_from_slice(line);
            bundle.push(b'\n');
        }
        bundle.extend_from_slice(b"-----END CERTIFICATE-----\n");
    }
    if bundle.is_empty() || bundle.len() > MAX_BYTES {
        return Err(invalid(name, "expected PEM certificates up to 1 MiB"));
    }
    Ok(bundle.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(values: &[(&str, &str)]) -> Result<ExecutionConfig, ConfigError> {
        ExecutionConfig::read(
            |key| {
                values
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| (*value).into())
            },
            8000,
            &citadel_instance::InstanceConfiguration::default().effective(
                &super::super::instance::read_overrides(|key| {
                    values
                        .iter()
                        .find(|(name, _)| *name == key)
                        .map(|(_, value)| (*value).to_owned())
                })?,
            ),
        )
    }

    #[test]
    fn backup_lease_minimum_has_heartbeat_and_timeout_margin() {
        for key in [
            "CITADEL_BACKUPS_REPOSITORY_LEASE_SECONDS",
            "CITADEL_BACKUPS_SOURCE_LEASE_SECONDS",
        ] {
            for value in ["30", "60", "89"] {
                assert!(
                    matches!(parse(&[(key, value)]), Err(ConfigError::Invalid { name, .. }) if name == key)
                );
            }
            let config = parse(&[(key, "90")]).unwrap();
            let seconds = if key.contains("REPOSITORY") {
                config.backups.repository_lease_seconds
            } else {
                config.backups.source_lease_seconds
            };
            assert_eq!(seconds, 90);
        }
    }

    #[test]
    fn defaults_preserve_execution_contract() {
        let config = parse(&[]).unwrap();
        assert_eq!(config.paths.data_root, PathBuf::from("/app/data"));
        assert_eq!(config.paths.host_root, PathBuf::from("/host"));
        assert_eq!(
            config.scripts.work_root,
            PathBuf::from("/app/data/scripts/runs")
        );
        assert_eq!(config.scripts.internal_base_url, "http://127.0.0.1:8000");
        assert_eq!(config.scripts.maximum_log_bytes, 1024 * 1024);
        assert_eq!(config.tools.restic, OsString::from("restic"));
        assert_eq!(config.restic_image, "restic/restic:0.18.1");
        assert!(config.volume_helper_image.is_none());
        assert!(config.edge_agent.allow_insecure);
        assert!(config.edge_agent.node_agent_ca_bundle.is_none());
    }

    #[test]
    fn explicit_tools_and_execution_values_reach_consumers() {
        let values = [
            ("CITADEL_DENO_PATH", "/primary/deno"),
            ("CITADEL_INTERNAL_BASE_URL", "http://primary:8000"),
            ("CITADEL_RESTIC_PATH", "/tools/restic"),
            ("CITADEL_PG_DUMP_PATH", "/tools/pg_dump"),
            ("CITADEL_DATA_ROOT", "/data"),
            ("CITADEL_SCRIPTS_MAX_LOG_BYTES", "1"),
            ("CITADEL_CORE_AGENT_ALLOW_INSECURE", "false"),
        ];
        let config = parse(&values).unwrap();
        assert_eq!(config.scripts.deno, OsString::from("/primary/deno"));
        assert_eq!(config.tools.restic, OsString::from("/tools/restic"));
        assert_eq!(config.tools.pg_dump, OsString::from("/tools/pg_dump"));
        assert_eq!(config.scripts.internal_base_url, "http://primary:8000");
        assert_eq!(
            config.scripts.work_root,
            PathBuf::from("/data/scripts/runs")
        );
        assert_eq!(config.scripts.maximum_log_bytes, 1024);
        assert!(!config.edge_agent.allow_insecure);
        assert_eq!(
            parse(&[("CITADEL_SCRIPTS_MAX_LOG_BYTES", "999999999")])
                .unwrap()
                .scripts
                .maximum_log_bytes,
            16 * 1024 * 1024
        );
    }

    #[test]
    fn malformed_settings_fail_at_configuration_boundary() {
        for (key, value) in [
            ("CITADEL_SCRIPTS_MAX_LOG_BYTES", "invalid"),
            ("CITADEL_CORE_AGENT_ALLOW_INSECURE", "yes"),
            ("CITADEL_NODE_AGENT_CA_CERTIFICATE_PATH", ""),
            (
                "CITADEL_NODE_AGENT_CA_CERTIFICATE_PATH",
                "/missing-citadel-ca",
            ),
        ] {
            assert!(
                matches!(parse(&[(key,value)]), Err(ConfigError::Invalid { name, .. }) if name == key)
            );
        }
    }

    #[test]
    fn ca_bundle_is_bounded_and_loaded_before_services() {
        let path = std::env::temp_dir().join(format!("citadel-ca-{}", uuid::Uuid::now_v7()));
        let fixture = std::process::Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=agent-test",
                "-keyout",
            ])
            .arg(path.with_extension("key"))
            .output()
            .unwrap();
        assert!(fixture.status.success());
        let key = std::fs::read(path.with_extension("key")).unwrap();
        std::fs::remove_file(path.with_extension("key")).unwrap();
        let cert = fixture.stdout;
        let bundle = [cert.as_slice(), &cert].concat();
        std::fs::write(&path, [b"# local comment\n".as_slice(), &bundle].concat()).unwrap();
        let direct = "CITADEL_CORE_AGENT_CA_CERTIFICATE_PATH";
        let node = "CITADEL_NODE_AGENT_CA_CERTIFICATE_PATH";
        let file = path.to_str().unwrap();
        let config = parse(&[(direct, file), (node, file)]).unwrap();
        assert_eq!(
            config.edge_agent.node_agent_ca_bundle.as_deref(),
            Some(bundle.as_slice())
        );
        assert_eq!(
            config.edge_agent.ca_certificate.as_deref(),
            Some(bundle.as_slice())
        );
        for bytes in [
            vec![],
            b"not a certificate".to_vec(),
            [cert.as_slice(), &key].concat(),
            [
                cert.as_slice(),
                b"-----BEGIN CERTIFICATE-----\nbm90LWRlcg==\n-----END CERTIFICATE-----\n",
            ]
            .concat(),
            vec![0; 1024 * 1024 + 1],
        ] {
            std::fs::write(&path, bytes).unwrap();
            for setting in [direct, node] {
                assert!(
                    matches!(parse(&[(setting, file)]), Err(ConfigError::Invalid { name, .. }) if name == setting)
                );
            }
        }
        std::fs::remove_file(path).unwrap();
    }
}
