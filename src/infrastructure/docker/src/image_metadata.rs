//! Bounded OCI metadata reads. No layers, redirects with credentials, or registry writes.
use base64::Engine;
use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind,
    image_updates::{
        ImageMetadata, ImageMetadataRecord, ImagePlatform, RegistryImageObservation, reference_host,
    },
};
use futures_util::StreamExt;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
const LIMIT: usize = 2 * 1024 * 1024;
fn failed() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Remote,
        "Registry metadata check failed. Verify Registry credentials and HTTPS connectivity.",
        false,
    )
}
fn response_error(status: reqwest::StatusCode) -> RuntimeCapabilityError {
    use RuntimeErrorKind::*;
    let (kind, message) = match status {
        reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN => (
            Authentication,
            "The Registry denied access to this image/tag. It may be private or unpublished; verify the reference and Registry credentials.",
        ),
        reqwest::StatusCode::NOT_FOUND => (
            NotFound,
            "The Registry could not find this image/tag. Locally built images must be published before registry updates can be checked.",
        ),
        reqwest::StatusCode::TOO_MANY_REQUESTS => (
            ResourceExhausted,
            "The Registry is limiting requests. Try again later.",
        ),
        _ => return failed(),
    };
    RuntimeCapabilityError::new(kind, message, false)
}
fn unknown() -> RuntimeCapabilityError {
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Unavailable,
        "The Registry did not supply an unambiguous manifest for this image's OS, architecture and variant.",
        false,
    )
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}
fn valid_digest(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn hash(bytes: &[u8]) -> String {
    digest_string(&Sha256::digest(bytes))
}
fn digest_string(bytes: &[u8]) -> String {
    format!(
        "sha256:{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

fn metadata_record(values: &Value) -> Option<ImageMetadataRecord> {
    let field = |key| match values.get(key) {
        Some(value) => value.as_str(),
        None => Some(""),
    };
    ImageMetadataRecord::bounded(
        field("org.opencontainers.image.version")?,
        field("org.opencontainers.image.source")?,
        field("org.opencontainers.image.revision")?,
    )
}

// Compare the ordered, fixed-width layer identities without retaining layer
// lists or fetching a layer. Incomplete evidence must not imply a rebuild.
fn rootfs_digest(config: &Value) -> Option<String> {
    let rootfs = &config["rootfs"];
    let ids = rootfs["diff_ids"].as_array()?;
    if rootfs["type"] != "layers" || ids.is_empty() || ids.len() > 1024 {
        return None;
    }
    let mut digest = Sha256::new();
    for id in ids {
        let value = id.as_str()?;
        if !valid_digest(value) || value.bytes().any(|b| b.is_ascii_uppercase()) {
            return None;
        }
        digest.update(value.as_bytes());
    }
    Some(digest_string(&digest.finalize()))
}

impl crate::client::DockerClient {
    // Separate from the daemon's Unix-socket transport. Clones share this pool,
    // but every inspection creates its own credentials and bearer-token session.
    fn registry_metadata_client(&self) -> Result<reqwest::Client, RuntimeCapabilityError> {
        self.image_metadata_client
            .get_or_init(|| {
                reqwest::Client::builder()
                    .connect_timeout(std::time::Duration::from_secs(5))
                    .timeout(std::time::Duration::from_secs(30))
                    .redirect(reqwest::redirect::Policy::none())
                    .pool_idle_timeout(std::time::Duration::from_secs(90))
                    .pool_max_idle_per_host(1)
                    .build()
            })
            .as_ref()
            .cloned()
            .map_err(|_| failed())
    }

    /// Local enrichment can reuse a verified observation for the same
    /// repository and platform. Agents revalidate the pinned manifest.
    pub async fn inspect_image_metadata(
        &self,
        reference: &str,
        auth: Option<&str>,
        target: &ImagePlatform,
        verified: Option<&RegistryImageObservation>,
        cancel: &CancellationToken,
    ) -> Result<RegistryImageObservation, RuntimeCapabilityError> {
        let client = self.registry_metadata_client()?;
        let host = reference_host(reference);
        let endpoint = if host == "docker.io" {
            "registry-1.docker.io"
        } else {
            &host
        };
        let base = url::Url::parse(&format!("https://{endpoint}/")).map_err(|_| failed())?;
        inspect_with_client(client, base, reference, auth, target, verified, cancel).await
    }
}
async fn inspect_with_client(
    client: reqwest::Client,
    base: url::Url,
    reference: &str,
    auth: Option<&str>,
    target: &ImagePlatform,
    verified: Option<&RegistryImageObservation>,
    cancel: &CancellationToken,
) -> Result<RegistryImageObservation, RuntimeCapabilityError> {
    let operation = async {
        let host = reference_host(reference);
        let mut name = reference.to_owned();
        let first = reference.split('/').next().unwrap_or_default();
        if reference.contains('/')
            && (first.contains('.') || first.contains(':') || first == "localhost")
        {
            name = reference.split_once('/').unwrap().1.into();
        }
        let pinned = name.split_once('@');
        let (repository, tag) =
            pinned.unwrap_or_else(|| name.rsplit_once(':').unwrap_or((&name, "latest")));
        let valid_reference = if pinned.is_some() {
            valid_digest(tag)
        } else {
            !tag.is_empty()
                && tag
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        };
        if !valid_reference
            || repository.split('/').any(|s| {
                s.is_empty()
                    || s == "."
                    || s == ".."
                    || !s.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b)
                    })
            })
        {
            return Err(failed());
        }
        let repository = if host == "docker.io" && !repository.contains('/') {
            format!("library/{repository}")
        } else {
            repository.into()
        };
        let credentials = match auth {
            Some(value) => {
                let bytes = zeroize::Zeroizing::new(
                    base64::engine::general_purpose::STANDARD
                        .decode(value)
                        .map_err(|_| failed())?,
                );
                let cfg: Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
                if citadel_platforms::image_updates::registry_host(text(&cfg, "serveraddress"))
                    != host
                {
                    return Err(failed());
                }
                Some((
                    zeroize::Zeroizing::new(text(&cfg, "username").to_owned()),
                    zeroize::Zeroizing::new(text(&cfg, "password").to_owned()),
                ))
            }
            None => None,
        };
        let mut session = Session {
            client,
            base,
            repository,
            credentials,
            token: None,
        };
        if let Some(verified) = verified {
            if pinned.is_none() || tag != verified.manifest_digest {
                return Err(failed());
            }
            let mut observed = verified.clone();
            session
                .read_config(&observed.config_digest, target, &mut observed.metadata)
                .await?;
            return Ok(observed);
        }
        let (top_digest, mut manifest) = session.document("manifests", tag).await?;
        if pinned.is_some() && top_digest != tag {
            return Err(failed());
        }
        let mut manifest_digest = top_digest.clone();
        let mut metadata = ImageMetadata::default();
        let standalone = !manifest["manifests"].is_array();
        if let Some(manifests) = manifest.get("manifests").and_then(Value::as_array) {
            if manifests.len() > 256 {
                return Err(unknown());
            }
            let matches: Vec<_> = manifests
                .iter()
                .filter(|m| {
                    let p = &m["platform"];
                    text(p, "os") == target.os
                        && text(p, "architecture") == target.architecture
                        && text(p, "variant") == target.variant
                })
                .collect();
            if matches.len() != 1 {
                return Err(unknown());
            }
            metadata.descriptor = metadata_record(&matches[0]["annotations"]);
            let digest = text(matches[0], "digest");
            if !valid_digest(digest) {
                return Err(unknown());
            }
            let (observed, selected) = session.document("manifests", digest).await?;
            if observed != digest {
                return Err(failed());
            }
            manifest = selected;
            manifest_digest = observed;
        }
        if manifest["schemaVersion"].as_u64() != Some(2)
            || !matches!(
                text(&manifest, "mediaType"),
                "application/vnd.oci.image.manifest.v1+json"
                    | "application/vnd.docker.distribution.manifest.v2+json"
            )
        {
            return Err(unknown());
        }
        let config = &manifest["config"];
        if !matches!(
            text(config, "mediaType"),
            "application/vnd.oci.image.config.v1+json"
                | "application/vnd.docker.container.image.v1+json"
        ) || !valid_digest(text(config, "digest"))
        {
            return Err(unknown());
        }
        metadata.manifest = metadata_record(&manifest["annotations"]);
        let config_digest = text(config, "digest");
        if standalone {
            // Standalone images have no platform descriptor. The config
            // read remains mandatory for platform verification.
            session
                .read_config(config_digest, target, &mut metadata)
                .await?;
        }
        Ok(RegistryImageObservation {
            config_digest: config_digest.into(),
            manifest_digest,
            index_digest: top_digest,
            metadata,
            observed_at: chrono::Utc::now(),
        })
    };
    tokio::select! { biased; ()=cancel.cancelled()=>Err(RuntimeCapabilityError::new(RuntimeErrorKind::Cancelled,"Image check cancelled.",false)), result=tokio::time::timeout(std::time::Duration::from_secs(35),operation)=>result.map_err(|_|failed())? }
}
struct Session {
    client: reqwest::Client,
    base: url::Url,
    repository: String,
    credentials: Option<(zeroize::Zeroizing<String>, zeroize::Zeroizing<String>)>,
    token: Option<zeroize::Zeroizing<String>>,
}
impl Session {
    async fn read_config(
        &mut self,
        expected_digest: &str,
        target: &ImagePlatform,
        metadata: &mut ImageMetadata,
    ) -> Result<(), RuntimeCapabilityError> {
        if !valid_digest(expected_digest) {
            return Err(unknown());
        }
        let (digest, config) = self.document("blobs", expected_digest).await?;
        if digest != expected_digest {
            return Err(failed());
        }
        if text(&config, "os") != target.os
            || text(&config, "architecture") != target.architecture
            || text(&config, "variant") != target.variant
        {
            return Err(unknown());
        }
        metadata.labels = metadata_record(&config["config"]["Labels"]);
        metadata.rootfs_digest = rootfs_digest(&config);
        Ok(())
    }

    async fn document(
        &mut self,
        kind: &str,
        name: &str,
    ) -> Result<(String, Value), RuntimeCapabilityError> {
        let url = self
            .base
            .join(&format!("v2/{}/{kind}/{name}", self.repository))
            .map_err(|_| failed())?;
        let mut response = self
            .request(url.clone())
            .send()
            .await
            .map_err(|_| failed())?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            let challenge = response
                .headers()
                .get(reqwest::header::WWW_AUTHENTICATE)
                .and_then(|h| h.to_str().ok())
                .ok_or_else(|| response_error(response.status()))?;
            let fields = challenge
                .strip_prefix("Bearer ")
                .or_else(|| challenge.strip_prefix("bearer "))
                .ok_or_else(|| response_error(response.status()))?;
            let fields: std::collections::BTreeMap<_, _> = fields
                .split(',')
                .filter_map(|s| s.trim().split_once('='))
                .map(|(k, v)| (k, v.trim_matches('"')))
                .collect();
            let realm =
                url::Url::parse(fields.get("realm").ok_or_else(failed)?).map_err(|_| failed())?;
            let same_origin = realm.origin() == self.base.origin();
            let docker_auth = self.base.host_str() == Some("registry-1.docker.io")
                && realm.host_str() == Some("auth.docker.io")
                && realm.port_or_known_default() == Some(443);
            if realm.scheme() != "https"
                || !realm.username().is_empty()
                || realm.password().is_some()
                || !(same_origin || docker_auth)
            {
                return Err(failed());
            }
            let mut request = self.client.get(realm).query(&[
                (
                    "service",
                    fields.get("service").copied().unwrap_or_default(),
                ),
                ("scope", &format!("repository:{}:pull", self.repository)),
            ]);
            if let Some((user, password)) = &self.credentials {
                request = request.basic_auth(user.as_str(), Some(password.as_str()));
            }
            let bytes = body(request.send().await.map_err(|_| failed())?).await?;
            let token: Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
            let token = token
                .get("token")
                .or_else(|| token.get("access_token"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.len() < 65536)
                .ok_or_else(failed)?;
            self.token = Some(zeroize::Zeroizing::new(token.to_owned()));
            response = self.request(url).send().await.map_err(|_| failed())?;
        }
        let bytes = if kind == "blobs"
            && matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308)
        {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(failed)?;
            let storage = self
                .storage_request(location)?
                .send()
                .await
                .map_err(|_| failed())?;
            storage_body(storage).await?
        } else {
            body(response).await?
        };
        Ok((
            hash(&bytes),
            serde_json::from_slice(&bytes).map_err(|_| failed())?,
        ))
    }

    fn storage_request(
        &self,
        location: &str,
    ) -> Result<reqwest::RequestBuilder, RuntimeCapabilityError> {
        // URL parsing discards an empty userinfo prefix such as https://@host/.
        let authority = location
            .strip_prefix("https://")
            .and_then(|rest| rest.split(['/', '?', '#']).next())
            .ok_or_else(failed)?;
        if authority.is_empty() || authority.contains(['@', '\\']) {
            return Err(failed());
        }
        let destination = url::Url::parse(location).map_err(|_| failed())?;
        if [&self.base, &destination].iter().any(|url| {
            url.scheme() != "https"
                || url.port_or_known_default() != Some(443)
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
        }) || !matches!(
            (self.base.host_str(), destination.host_str()),
            (
                Some("registry-1.docker.io"),
                Some("production.cloudfront.docker.com" | "production.cloudflare.docker.com")
            ) | (
                Some("ghcr.io"),
                Some("pkg-containers.githubusercontent.com")
            )
        ) {
            return Err(failed());
        }
        // Start clean. In particular, Session::request supplies registry credentials.
        Ok(self.client.get(destination))
    }

    fn request(&self, url: url::Url) -> reqwest::RequestBuilder {
        let request = self.client.get(url).header(reqwest::header::ACCEPT, ACCEPT);
        if let Some(token) = &self.token {
            request.bearer_auth(token.as_str())
        } else if let Some((user, password)) = &self.credentials {
            request.basic_auth(user.as_str(), Some(password.as_str()))
        } else {
            request
        }
    }
}
// A storage error or a second redirect says nothing about whether the image
// is private or unpublished. Never include a signed URL in errors.
async fn storage_body(response: reqwest::Response) -> Result<Vec<u8>, RuntimeCapabilityError> {
    body(response).await.map_err(|_| failed())
}
async fn body(response: reqwest::Response) -> Result<Vec<u8>, RuntimeCapabilityError> {
    if !response.status().is_success() {
        // Classify the status without exposing registry response bodies or auth headers.
        return Err(response_error(response.status()));
    }
    if response.content_length().is_some_and(|n| n > LIMIT as u64) {
        return Err(failed());
    }
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| failed())?;
        if body.len() + chunk.len() > LIMIT {
            return Err(failed());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::Body,
        extract::State,
        http::{Request, Response},
    };
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };
    #[derive(Debug)]
    struct ObservedRequest {
        peer: std::net::SocketAddr,
        authorization: Option<String>,
    }
    struct Fixture {
        base: url::Url,
        paths: Arc<Mutex<Vec<String>>>,
        requests: Arc<Mutex<Vec<ObservedRequest>>>,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    async fn fixture(single: bool, duplicate: bool, arm_digest: &str) -> (Fixture, String) {
        let config = serde_json::json!({
            "architecture":"amd64","os":"linux",
            "config": {"Labels": {
                "org.opencontainers.image.version": "v1.2.3",
                "org.opencontainers.image.source": "https://github.com/app/server",
                "private": "do-not-export"
            }},
            "rootfs":{"type":"layers","diff_ids":[hash(b"layer")]}
        })
        .to_string();
        let config_digest = hash(config.as_bytes());
        let manifest = serde_json::json!({
            "schemaVersion":2, "mediaType":"application/vnd.oci.image.manifest.v1+json",
            "config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":config_digest},
            "annotations":{"org.opencontainers.image.version":"1.2.3-alpine"},
            "layers":[]
        }).to_string();
        let digest = hash(manifest.as_bytes());
        let amd = serde_json::json!({
            "digest":digest, "platform":{"os":"linux","architecture":"amd64"},
            "annotations":{"org.opencontainers.image.source":"https://github.com/app/packaging"}
        });
        let mut entries = vec![
            amd.clone(),
            serde_json::json!({"digest":arm_digest,"platform":{"os":"linux","architecture":"arm64","variant":"v8"}}),
        ];
        if duplicate {
            entries.push(amd);
        }
        let index=serde_json::json!({"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":entries}).to_string();
        let index_digest = hash(index.as_bytes());
        let documents = BTreeMap::from([
            (
                format!("/v2/library/nginx/manifests/{index_digest}"),
                index.clone(),
            ),
            (
                "/v2/library/nginx/manifests/ReleaseA".to_owned(),
                if single { manifest.clone() } else { index },
            ),
            (format!("/v2/library/nginx/manifests/{digest}"), manifest),
            (format!("/v2/library/nginx/blobs/{config_digest}"), config),
        ]);
        let paths = Arc::new(Mutex::new(Vec::new()));
        let state = (Arc::new(documents), paths.clone());
        type FixtureState = (Arc<BTreeMap<String, String>>, Arc<Mutex<Vec<String>>>);
        async fn handle(
            State((documents, paths)): State<FixtureState>,
            request: Request<Body>,
        ) -> Response<Body> {
            let path = request.uri().path().to_owned();
            paths.lock().unwrap().push(path.clone());
            assert_eq!(request.method(), "GET");
            match documents.get(&path) {
                Some(body) => Response::new(Body::from(body.clone())),
                None => Response::builder().status(404).body(Body::empty()).unwrap(),
            }
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let observed = requests.clone();
        let app =
            Router::new()
                .fallback(handle)
                .with_state(state)
                .layer(axum::middleware::from_fn(
                    move |axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<
                        std::net::SocketAddr,
                    >,
                          request: Request<Body>,
                          next: axum::middleware::Next| {
                        let observed = observed.clone();
                        async move {
                            observed.lock().unwrap().push(ObservedRequest {
                                peer,
                                authorization: request
                                    .headers()
                                    .get("authorization")
                                    .map(|value| value.to_str().unwrap().to_owned()),
                            });
                            next.run(request).await
                        }
                    },
                ));
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap()
        });
        (
            Fixture {
                base,
                paths,
                requests,
                task,
            },
            config_digest,
        )
    }
    fn target() -> ImagePlatform {
        ImagePlatform {
            os: "linux".into(),
            architecture: "amd64".into(),
            variant: String::new(),
        }
    }
    async fn read(f: &Fixture) -> Result<RegistryImageObservation, RuntimeCapabilityError> {
        read_target(f, "nginx:ReleaseA", &target(), None).await
    }
    async fn read_target(
        f: &Fixture,
        reference: &str,
        platform: &ImagePlatform,
        verified: Option<&RegistryImageObservation>,
    ) -> Result<RegistryImageObservation, RuntimeCapabilityError> {
        inspect_with_client(
            reqwest::Client::new(),
            f.base.clone(),
            reference,
            None,
            platform,
            verified,
            &CancellationToken::new(),
        )
        .await
    }
    #[tokio::test]
    async fn inspections_reuse_transport_across_clones_without_sharing_credentials() {
        let docker = crate::client::DockerClient::new(
            "/unused-docker.sock",
            std::time::Duration::from_secs(1),
        )
        .unwrap();
        let clone = docker.clone();
        assert!(docker.image_metadata_client.get().is_none());
        let (fixture, config) = fixture(true, false, "").await;
        let mut expected = Vec::new();
        for (owner, credentials) in [
            (&docker, Some("alice")),
            (&clone, Some("bob")),
            (&docker, None),
        ] {
            let auth = credentials.map(|user| base64::engine::general_purpose::STANDARD.encode(
                serde_json::json!({"serveraddress":"docker.io","username":user,"password":"test-password"}).to_string()
            ));
            let result = inspect_with_client(
                owner.registry_metadata_client().unwrap(),
                fixture.base.clone(),
                "nginx:ReleaseA",
                auth.as_deref(),
                &target(),
                None,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            assert_eq!(result.config_digest, config);
            let header = credentials.map(|user| {
                format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD
                        .encode(format!("{user}:test-password"))
                )
            });
            expected.extend([header.clone(), header]);
        }
        let requests = fixture.requests.lock().unwrap();
        assert_eq!(
            requests.len(),
            6,
            "each inspection still fetches fresh metadata"
        );
        assert!(
            requests
                .iter()
                .all(|request| request.peer == requests[0].peer),
            "all inspections must reuse one TCP connection: {requests:?}"
        );
        assert_eq!(
            requests
                .iter()
                .map(|request| request.authorization.clone())
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[tokio::test]
    async fn metadata_comparison_selects_host_config_not_changing_index_or_other_architecture() {
        let (a, config) = fixture(false, false, &format!("sha256:{}", "a".repeat(64))).await;
        let (b, _) = fixture(false, false, &format!("sha256:{}", "b".repeat(64))).await;
        let a_result = read(&a).await.unwrap();
        let b_result = read(&b).await.unwrap();
        assert_ne!(a_result.index_digest, b_result.index_digest);
        assert_eq!(a_result.config_digest, config);
        assert_eq!(a_result.config_digest, b_result.config_digest);
        assert_eq!(
            a.paths.lock().unwrap().len(),
            2,
            "only index and selected manifest are fetched"
        );
        assert!(
            a.paths
                .lock()
                .unwrap()
                .iter()
                .all(|p| p.contains("/manifests/"))
        );
    }
    #[tokio::test]
    async fn single_manifest_verifies_config_and_ambiguous_platforms_remain_unknown() {
        let (single, config) = fixture(true, false, "").await;
        let result = read(&single).await.unwrap();
        assert_eq!(result.config_digest, config);
        assert_eq!(result.metadata.labels.unwrap().version, "v1.2.3");
        assert!(result.metadata.descriptor.is_none());
        assert!(result.metadata.rootfs_digest.is_some());
        assert_eq!(single.paths.lock().unwrap().len(), 2);
        let (ambiguous, _) = fixture(false, true, "").await;
        assert_eq!(
            read(&ambiguous).await.unwrap_err().kind,
            RuntimeErrorKind::Unavailable
        );
        let mut arm = target();
        arm.architecture = "arm64".into();
        assert_eq!(
            read_target(&ambiguous, "nginx:ReleaseA", &arm, None)
                .await
                .unwrap_err()
                .kind,
            RuntimeErrorKind::Unavailable
        );
    }

    #[tokio::test]
    async fn enrichment_uses_only_the_verified_config_and_keeps_each_source_separate() {
        let (f, digest) = fixture(false, false, "").await;
        let comparison = read(&f).await.unwrap();
        assert!(comparison.metadata.labels.is_none());
        assert_eq!(
            comparison.metadata.manifest.as_ref().unwrap().version,
            "1.2.3-alpine"
        );
        assert_eq!(
            comparison.metadata.descriptor.as_ref().unwrap().source,
            "https://github.com/app/packaging"
        );
        f.paths.lock().unwrap().clear();
        let pinned = format!("nginx@{}", comparison.manifest_digest);
        let enriched = read_target(&f, &pinned, &target(), Some(&comparison))
            .await
            .unwrap();
        let labels = enriched.metadata.labels.as_ref().unwrap();
        assert_eq!(labels.version, "v1.2.3");
        assert_eq!(labels.source, "https://github.com/app/server");
        assert!(!format!("{:?}", enriched.metadata).contains("do-not-export"));
        assert_eq!(enriched.metadata.manifest, comparison.metadata.manifest);
        assert_eq!(enriched.observed_at, comparison.observed_at);
        assert_eq!(
            *f.paths.lock().unwrap(),
            [format!("/v2/library/nginx/blobs/{digest}")]
        );

        // A stateless Agent re-verifies the same selected manifest by digest.
        let agent = read_target(&f, &pinned, &target(), None).await.unwrap();
        assert_eq!(agent.metadata.labels, enriched.metadata.labels);
        assert_eq!(
            agent.metadata.rootfs_digest,
            enriched.metadata.rootfs_digest
        );
        assert_eq!(agent.config_digest, digest);
        assert_eq!(agent.index_digest, comparison.manifest_digest);

        f.paths.lock().unwrap().clear();
        for reference in ["nginx:ReleaseA", &format!("nginx@{}", hash(b"other"))] {
            assert!(
                read_target(&f, reference, &target(), Some(&comparison))
                    .await
                    .is_err()
            );
        }
        assert!(f.paths.lock().unwrap().is_empty());
        let mut wrong = target();
        wrong.variant = "v8".into();
        assert!(
            read_target(&f, &pinned, &wrong, Some(&comparison))
                .await
                .is_err()
        );
    }

    #[test]
    fn malformed_or_oversized_evidence_is_unavailable() {
        let valid = "https://github.com/app/one";
        for (version, source) in [
            ("v2\nsecret", valid),
            (&"x".repeat(129), valid),
            ("v1.0", "https://user:password@github.com/app/one"),
            ("v1.0", "https://github.com/app/one?token=secret"),
        ] {
            assert!(
                metadata_record(&serde_json::json!({
                    "org.opencontainers.image.version": version,
                    "org.opencontainers.image.source": source,
                }))
                .is_none()
            );
        }
        let evidence = |ids: &[String]| {
            rootfs_digest(&serde_json::json!({
                "rootfs": {"type":"layers", "diff_ids":ids}
            }))
        };
        assert!(evidence(&[]).is_none());
        assert!(evidence(&[hash(b"a"), "invalid".into()]).is_none());
        assert_ne!(
            evidence(&[hash(b"a"), hash(b"b")]),
            evidence(&[hash(b"b"), hash(b"a")])
        );
    }
    #[tokio::test]
    async fn immutable_local_content_resolves_config_and_rejects_digest_substitution() {
        let (fixture, config) = fixture(false, false, &format!("sha256:{}", "a".repeat(64))).await;
        let current = read(&fixture).await.unwrap();
        for digest in [&current.index_digest, &current.manifest_digest] {
            let result = read_target(&fixture, &format!("nginx@{digest}"), &target(), None)
                .await
                .unwrap();
            assert_eq!(result.index_digest, *digest);
            assert_eq!(result.config_digest, config);
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let app = Router::new().fallback(|| async { "{}" });
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let substitute = Fixture {
            base,
            paths: Default::default(),
            requests: Default::default(),
            task,
        };
        assert!(
            read_target(
                &substitute,
                &format!("nginx@{}", current.manifest_digest),
                &target(),
                Some(&current)
            )
            .await
            .is_err(),
            "config blob digest mismatch"
        );
        assert!(
            read_target(
                &substitute,
                &format!("nginx@{}", current.index_digest),
                &target(),
                None
            )
            .await
            .is_err()
        );
        assert!(
            fixture
                .paths
                .lock()
                .unwrap()
                .iter()
                .all(|p| p.contains("/manifests/") || p.ends_with(&config))
        );
    }

    #[tokio::test]
    async fn credentials_for_another_origin_are_rejected_without_network_access() {
        let (f, _) = fixture(false, false, "").await;
        let auth = base64::engine::general_purpose::STANDARD.encode(
            br#"{"serveraddress":"private.example","username":"user","password":"secret"}"#,
        );
        assert!(
            inspect_with_client(
                reqwest::Client::new(),
                f.base.clone(),
                "nginx:ReleaseA",
                Some(&auth),
                &target(),
                None,
                &CancellationToken::new()
            )
            .await
            .is_err()
        );
        assert!(f.paths.lock().unwrap().is_empty());
    }

    #[test]
    fn storage_redirects_are_exact_and_do_not_reuse_the_registry_request() {
        let session = |base: &str| Session {
            client: reqwest::Client::new(),
            base: base.parse().unwrap(),
            repository: "library/nginx".into(),
            credentials: Some(("demo".to_owned().into(), "private".to_owned().into())),
            token: Some("private".to_owned().into()),
        };
        let hub = session("https://registry-1.docker.io/");
        let github = session("https://ghcr.io/");
        for (registry, host) in [
            (&hub, "production.cloudfront.docker.com"),
            (&hub, "production.cloudflare.docker.com"),
            (&github, "pkg-containers.githubusercontent.com"),
        ] {
            let url = format!("https://{host}/blob?signature=example");
            let request = registry.storage_request(&url).unwrap().build().unwrap();
            assert_eq!(request.url().as_str(), url);
            assert_eq!(request.method(), reqwest::Method::GET);
            assert!(request.headers().is_empty());
        }
        for bad in [
            "https://production.cloudfront.docker.com.example.org/",
            "https://@production.cloudfront.docker.com/",
            "https://user:pass@production.cloudfront.docker.com/",
            "https://production.cloudfront.docker.com:8443/",
            "http://production.cloudfront.docker.com/",
            "https://pkg-containers.githubusercontent.com/",
            "/relative",
        ] {
            assert!(hub.storage_request(bad).is_err());
        }
        for bad in [
            "https://example.test/",
            "http://ghcr.io/",
            "https://ghcr.io:8443/",
        ] {
            assert!(
                session(bad)
                    .storage_request("https://pkg-containers.githubusercontent.com/")
                    .is_err()
            );
        }
    }

    #[tokio::test]
    async fn storage_responses_reject_second_hops_and_do_not_classify_registry_access() {
        for status in [307, 401, 403, 404] {
            let response = Response::builder()
                .status(status)
                .header(
                    "location",
                    "https://production.cloudfront.docker.com/blob?secret",
                )
                .body(Vec::<u8>::new())
                .unwrap();
            let error = storage_body(response.into()).await.unwrap_err();
            assert_eq!(error.kind, RuntimeErrorKind::Remote);
            assert!(!error.message.contains("secret"));
        }
        let too_large = Response::new(vec![b' '; LIMIT + 1]);
        assert!(storage_body(too_large.into()).await.is_err());
    }

    #[tokio::test]
    async fn unpublished_image_errors_preserve_categories_without_exposing_registry_bodies() {
        use RuntimeErrorKind::*;
        async fn rejected(State(status): State<u16>, request: Request<Body>) -> Response<Body> {
            assert_eq!(
                request.uri().path(),
                "/v2/library/citadel-agent/manifests/local"
            );
            Response::builder()
                .status(status)
                .header("www-authenticate", "Basic realm=private-registry")
                .body(Body::from("private-response-with-secret"))
                .unwrap()
        }
        for (status, expected) in [
            (401, Authentication),
            (403, Authentication),
            (404, NotFound),
            (429, ResourceExhausted),
            (500, Remote),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base =
                url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
            let app = Router::new().fallback(rejected).with_state(status);
            let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let fixture = Fixture {
                base,
                paths: Arc::new(Mutex::new(Vec::new())),
                requests: Default::default(),
                task,
            };
            let error = read_target(&fixture, "citadel-agent:local", &target(), None)
                .await
                .unwrap_err();
            assert_eq!(error.kind, expected, "HTTP {status}");
            assert!(!error.message.contains("secret"));
            assert!(!error.message.contains("private-registry"));
            // This is also the path for a second 401 after the Bearer-token exchange.
            let response = reqwest::get(
                fixture
                    .base
                    .join("v2/library/citadel-agent/manifests/local")
                    .unwrap(),
            )
            .await
            .unwrap();
            assert_eq!(body(response).await.unwrap_err().kind, expected);
        }
    }
}
