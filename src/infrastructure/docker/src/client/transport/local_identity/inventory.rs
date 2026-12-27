use super::super::{ApiVersion, DockerEndpoint, DockerError, DockerVersion, MAX_JSON_BODY_BYTES};
use super::connection::{Connection, Responder, Verify, denied, object};
use bytes::Bytes;
use citadel_docker_api::models;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::Request;
use hyper::client::conn::http1::{self, SendRequest};
use hyper_util::rt::TokioIo;
use serde::de::DeserializeOwned;
use std::{
    io,
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};

#[derive(PartialEq, Eq)]
pub struct LocalDaemon {
    socket: (u64, u64),
    responder: Responder,
    version: ApiVersion,
    root: String,
    pub(crate) project: Option<citadel_stacks::host::HostProject>,
    pub(crate) live: std::collections::BTreeMap<std::path::PathBuf, bool>,
}

impl LocalDaemon {
    pub fn data_root(&self) -> &Path {
        Path::new(&self.root)
    }
}

impl DockerEndpoint {
    /// A Host read cannot borrow the normal client's negotiated version or
    /// idle connections. Keep every request on one authenticated HTTP/1 stream.
    pub async fn verify_local_daemon(
        &self,
        expected: &str,
        vacant: Option<&str>,
        inspect: bool,
        effects: super::Effects<'_>,
    ) -> Result<(LocalDaemon, bool), DockerError> {
        let Self::Unix(path) = self else {
            return Err(DockerError::InvalidEndpoint("expected a Unix socket"));
        };
        tokio::time::timeout(
            Duration::from_secs(5),
            exchange(path, expected, vacant, inspect, effects, Responder::verify),
        )
        .await
        .map_err(|_| DockerError::ProtocolIo(io::ErrorKind::TimedOut.into()))?
    }
}

pub(super) fn rejected() -> DockerError {
    DockerError::ProtocolIo(denied())
}
pub(super) type Sender = SendRequest<Empty<Bytes>>;

pub(super) async fn get<T: DeserializeOwned>(
    sender: &mut Sender,
    uri: &str,
) -> Result<T, DockerError> {
    let request = Request::get(uri)
        .header("host", "localhost")
        .body(Empty::new())
        .map_err(|_| rejected())?;
    let response = sender.send_request(request).await.map_err(|_| rejected())?;
    if response.status() != hyper::StatusCode::OK {
        return Err(rejected());
    }
    let bytes = Limited::new(response.into_body(), MAX_JSON_BODY_BYTES)
        .collect()
        .await
        .map_err(|_| rejected())?
        .to_bytes();
    Ok(serde_json::from_slice(&bytes)?)
}

pub(super) async fn info(
    sender: &mut Sender,
    version: ApiVersion,
    expected: &str,
) -> Result<String, DockerError> {
    let info: models::SystemInfo = get(sender, &format!("/v{version}/info")).await?;
    if expected.is_empty()
        || info.id.as_deref() != Some(expected)
        || info.os_type.as_deref() != Some("linux")
        || info.swarm.is_none_or(|s| {
            s.local_node_state
                .is_none_or(|state| state.to_string() != "inactive")
                || s.node_id.is_some_and(|id| !id.is_empty())
                || s.control_available == Some(true)
                || s.error.is_some_and(|err| !err.is_empty())
        })
    {
        return Err(rejected());
    }
    info.docker_root_dir
        .filter(|p| Path::new(p).is_absolute())
        .ok_or_else(rejected)
}

// Mount reservations apply even to unmanaged projects and stopped containers.
// Read metadata only. An absent mount list is incomplete evidence.
pub(super) async fn live_sources(
    sender: &mut Sender,
    version: ApiVersion,
    executor: Option<&str>,
) -> Result<std::collections::BTreeMap<std::path::PathBuf, bool>, DockerError> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Container {
        id: String,
        mounts: Vec<Attachment>,
    }
    #[derive(serde::Deserialize)]
    struct Attachment {
        #[serde(rename = "Type")]
        kind: String,
        #[serde(rename = "Source")]
        source: Option<std::path::PathBuf>,
        #[serde(rename = "RW")]
        writable: Option<bool>,
    }
    let containers: Vec<Container> =
        get(sender, &format!("/v{version}/containers/json?all=true")).await?;
    if containers.len() > 16384 {
        return Err(rejected());
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut paths = std::collections::BTreeMap::new();
    for item in containers {
        if item.id.len() != 64
            || !item
                .id
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            || !ids.insert(item.id.clone())
        {
            return Err(rejected());
        }
        if Some(item.id.as_str()) == executor {
            continue;
        }
        for mount in item.mounts {
            if mount.kind == "tmpfs" {
                continue;
            }
            if !matches!(mount.kind.as_str(), "bind" | "volume") {
                return Err(rejected());
            }
            let source = mount
                .source
                .filter(|p| {
                    p.is_absolute()
                        && !p
                            .components()
                            .any(|c| matches!(c, std::path::Component::ParentDir))
                })
                .ok_or_else(rejected)?;
            // The same file can be mounted by multiple containers. An exact
            // config is readable only if every attachment proves read-only.
            let read_only = mount.kind == "bind" && mount.writable == Some(false);
            paths
                .entry(source)
                .and_modify(|access| *access &= read_only)
                .or_insert(read_only);
        }
    }
    if executor.is_some_and(|id| !ids.contains(id)) {
        return Err(rejected());
    }
    Ok(paths)
}

pub(super) async fn vacant(
    sender: &mut Sender,
    version: ApiVersion,
    project: &str,
) -> Result<bool, DockerError> {
    let filters =
        serde_json::json!({"label":[format!("com.docker.compose.project={project}")]}).to_string();
    let filters = urlencoding::encode(&filters);
    let containers: Vec<models::ContainerSummary> = get(
        sender,
        &format!("/v{version}/containers/json?all=true&filters={filters}"),
    )
    .await?;
    let networks: Vec<models::Network> =
        get(sender, &format!("/v{version}/networks?filters={filters}")).await?;
    let volumes: models::VolumeListResponse =
        get(sender, &format!("/v{version}/volumes?filters={filters}")).await?;
    if volumes.warnings.is_some_and(|v| !v.is_empty()) {
        return Err(rejected());
    }
    let volumes = volumes.volumes.ok_or_else(rejected)?;
    Ok(containers.is_empty() && networks.is_empty() && volumes.is_empty())
}

pub(super) async fn exchange(
    path: &Path,
    expected: &str,
    project: Option<&str>,
    inspect: bool,
    effects: super::Effects<'_>,
    verify: Verify,
) -> Result<(LocalDaemon, bool), DockerError> {
    let socket = object(path).map_err(DockerError::ProtocolIo)?;
    let writer = Arc::new(OnceLock::new());
    let stream = Connection::connect(path, writer.clone(), verify)
        .await
        .map_err(DockerError::ProtocolIo)?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| rejected())?;
    let operation = async {
        let daemon: DockerVersion = get(&mut sender, "/version").await?;
        let version = super::super::compatible_version(&daemon)?;
        let root = info(&mut sender, version, expected).await?;
        let live = live_sources(&mut sender, version, None).await?;
        let mut inspection = None;
        let empty = if let Some(name) = project {
            let empty = vacant(&mut sender, version, name).await?;
            if inspect {
                inspection =
                    Some(super::project::inspect(&mut sender, version, name, effects).await?);
            }
            if info(&mut sender, version, expected).await? != root {
                return Err(rejected());
            }
            empty
        } else {
            true
        };
        let responder = writer.get().ok_or_else(rejected)?.clone();
        if object(path).map_err(DockerError::ProtocolIo)? != socket
            || verify(responder.pid).map_err(DockerError::ProtocolIo)? != responder
        {
            return Err(rejected());
        }
        Ok((
            LocalDaemon {
                socket,
                responder,
                live,
                project: inspection,
                version,
                root,
            },
            empty,
        ))
    };
    // Drive the connection in this future. Cancellation drops both halves.
    tokio::select! {
        result=operation=>result,
        _=connection=>Err(rejected())
    }
}
