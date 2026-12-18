use citadel_registries::RegistryError;
use citadel_registries::registry_images::*;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone)]
pub struct RegistryBrowser {
    credentials: Option<std::sync::Arc<dyn citadel_credentials::RegistryLogin>>,
    client: reqwest::Client,
    docker_hub: String,
    github: String,
}
impl RegistryBrowser {
    pub fn new() -> Result<Self, RegistryError> {
        Self::with_endpoints("https://hub.docker.com", "https://api.github.com")
    }
    /// Infrastructure injection for external-service fixtures. End-user input never sets these origins.
    pub fn with_endpoints(docker_hub: &str, github: &str) -> Result<Self, RegistryError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Citadel")
            .build()
            .map_err(|_| failure())?;
        Ok(Self {
            credentials: None,
            client,
            docker_hub: docker_hub.trim_end_matches('/').into(),
            github: github.trim_end_matches('/').into(),
        })
    }
    pub fn with_credentials(
        mut self,
        credentials: std::sync::Arc<dyn citadel_credentials::RegistryLogin>,
    ) -> Self {
        self.credentials = Some(credentials);
        self
    }
    async fn login(
        &self,
        id: Option<uuid::Uuid>,
        provider: &str,
        host: &str,
    ) -> Result<Option<(i64, citadel_credentials::Material)>, RegistryError> {
        let Some(id) = id else { return Ok(None) };
        self.credentials
            .as_ref()
            .ok_or_else(failure)?
            .resolve_registry(id, provider, host)
            .await
            .map(Some)
            .map_err(|_| {
                RegistryError::Validation("Registry credential unavailable or incompatible.".into())
            })
    }
    pub async fn browse(
        &self,
        registry: &citadel_registries::RegistryDetails,
        kind: RegistryBrowseKind,
        name: Option<&str>,
    ) -> Result<Value, RegistryError> {
        let cfg_type = registry.registry_type.as_str();
        let configuration = &registry.configuration;
        let material = self
            .login(registry.credential_id, cfg_type, &registry.registry_host)
            .await?;
        let login = material.as_ref().map(|(_, m)| m);
        match (cfg_type, kind) {
            (
                "DockerHub",
                RegistryBrowseKind::Repositories
                | RegistryBrowseKind::DockerHubRepositories
                | RegistryBrowseKind::DockerHubTags,
            ) => self.docker(configuration, login, kind, name).await,
            ("GitHub", RegistryBrowseKind::Repositories | RegistryBrowseKind::GithubVersions) => {
                self.github(configuration, login, kind, name).await
            }
            _ => Err(RegistryError::NotFound),
        }
    }
    async fn docker(
        &self,
        cfg: &Value,
        login: Option<&citadel_credentials::Material>,
        kind: RegistryBrowseKind,
        name: Option<&str>,
    ) -> Result<Value, RegistryError> {
        let username = cfg["nameSpace"].as_str().ok_or_else(failure)?;
        let token = self.docker_token(login).await?;
        let namespace = urlencoding::encode(username);
        let path = if kind == RegistryBrowseKind::DockerHubTags {
            format!(
                "/v2/namespaces/{namespace}/repositories/{}/tags?page=1&page_size=100",
                urlencoding::encode(name.unwrap_or_default())
            )
        } else {
            format!("/v2/repositories/{namespace}?page=1&page_size=100")
        };
        let response = body(
            self.client
                .get(format!("{}{path}", self.docker_hub))
                .bearer_auth(token)
                .send()
                .await
                .map_err(|_| failure())?,
        )
        .await?;
        let values = response
            .get("results")
            .and_then(Value::as_array)
            .ok_or_else(failure)?;
        if values.len() > 100 {
            return Err(failure());
        }
        let mut result = Vec::with_capacity(values.len());
        for value in values {
            if kind == RegistryBrowseKind::DockerHubTags {
                result.push(tag_view(value));
            } else {
                let repo: DockerHubRepositoryInfo =
                    serde_json::from_value(value.clone()).map_err(|_| failure())?;
                let repo = if kind == RegistryBrowseKind::Repositories {
                    serde_json::to_value(ExternalRepository::DockerHub {
                        name: repo.name,
                        namespace: repo.namespace,
                        last_updated: repo.last_updated,
                        is_private: repo.is_private,
                        pull_count: repo.pull_count,
                    })
                } else {
                    serde_json::to_value(repo)
                }
                .map_err(|_| failure())?;
                result.push(repo);
            }
        }
        Ok(Value::Array(result))
    }
    async fn docker_token(
        &self,
        login: Option<&citadel_credentials::Material>,
    ) -> Result<String, RegistryError> {
        let material = login.ok_or_else(failure)?;
        let username = material.username.as_deref().ok_or_else(failure)?;
        let secret = &material.secret;
        let response = self
            .client
            .post(format!("{}/v2/auth/token", self.docker_hub))
            .json(&json!({"identifier": username, "secret": secret}))
            .send()
            .await
            .map_err(|_| failure())?;
        if matches!(response.status().as_u16(), 401 | 403) {
            return Err(RegistryError::Validation(
                "Docker Hub rejected these credentials. Check your username and personal access token.".into(),
            ));
        }
        let payload = body(response).await?;
        payload
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_owned)
            .ok_or_else(failure)
    }
    async fn github(
        &self,
        cfg: &Value,
        login: Option<&citadel_credentials::Material>,
        kind: RegistryBrowseKind,
        name: Option<&str>,
    ) -> Result<Value, RegistryError> {
        let namespace = cfg["nameSpace"].as_str().ok_or_else(failure)?;
        let owner = if cfg["ownerKind"] == "Organization" {
            "orgs"
        } else {
            "users"
        };
        let account = format!("/{owner}/{}", urlencoding::encode(namespace));
        let path = if kind == RegistryBrowseKind::GithubVersions {
            format!(
                "{account}/packages/container/{}/versions?page=1&per_page=100",
                urlencoding::encode(name.unwrap_or_default())
            )
        } else {
            format!("{account}/packages?package_type=container&page=1&per_page=100")
        };
        let mut request = self
            .client
            .get(format!("{}{path}", self.github))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(material) = login {
            let token = &material.secret;
            request = request.bearer_auth(token);
        }
        let response = body(request.send().await.map_err(|_| failure())?).await?;
        let values = response.as_array().ok_or_else(failure)?;
        if values.len() > 100 {
            return Err(failure());
        }
        let mut result = Vec::with_capacity(values.len());
        for value in values {
            if kind == RegistryBrowseKind::GithubVersions {
                let version: GithubPackageVersion =
                    serde_json::from_value(value.clone()).map_err(|_| failure())?;
                result.push(serde_json::to_value(version).map_err(|_| failure())?);
            } else {
                let id = value
                    .get("id")
                    .and_then(Value::as_i64)
                    .ok_or_else(failure)?;
                result.push(json!(ExternalRepository::GitHub {
                    id: id.to_string(),
                    name: text(value, "name"),
                    created_at: text(value, "created_at"),
                    updated_at: text(value, "updated_at"),
                    url: text(value, "url"),
                    html_url: text(value, "html_url"),
                }));
            }
        }
        Ok(Value::Array(result))
    }
}

impl citadel_registries::RegistryConnectionChecker for RegistryBrowser {
    fn check<'a>(
        &'a self,
        registry: &'a citadel_registries::NewRegistry,
    ) -> futures_util::future::BoxFuture<'a, Result<Option<i64>, RegistryError>> {
        Box::pin(async move {
            let kind = citadel_registries::registry_type(&registry.configuration)?;
            let Some((revision, login)) = self
                .login(registry.credential_id, &kind, &registry.registry_host)
                .await?
            else {
                return Ok(None);
            };
            match kind.as_str() {
                "DockerHub" => {
                    self.docker_token(Some(&login)).await?;
                }
                "GitHub" => {
                    self.github(&registry.configuration,Some(&login),RegistryBrowseKind::Repositories,None).await.map_err(|_|RegistryError::Validation("GitHub registry connection failed. Check connectivity, namespace, and read:packages permission.".into()))?;
                }
                _ => {}
            }
            Ok(Some(revision))
        })
    }
}

fn failure() -> RegistryError {
    RegistryError::Validation(
        "Registry request failed. Check registry connectivity and credentials.".into(),
    )
}
async fn body(response: reqwest::Response) -> Result<Value, RegistryError> {
    if !response.status().is_success() {
        return Err(failure());
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| failure())?;
        if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
            return Err(failure());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| failure())
}
fn text(value: &Value, field: &str) -> Option<String> {
    value.get(field).and_then(Value::as_str).map(str::to_owned)
}
fn tag_view(value: &Value) -> Value {
    let status = |v: &Value| {
        if v.as_str() == Some("active") {
            RegistryTagStatus::Active
        } else {
            RegistryTagStatus::Inactive
        }
    };
    let image = value
        .get("images")
        .and_then(Value::as_array)
        .and_then(|images| images.first())
        .map(|image| DockerHubTagImage {
            architecture: text(image, "architecture"),
            digest: text(image, "digest"),
            os: text(image, "os"),
            size: image["size"].as_i64(),
            status: status(&image["status"]),
            last_pulled: text(image, "last_pulled"),
        });
    json!(DockerHubTag {
        id: value["id"].as_i64(),
        name: text(value, "name"),
        image,
        last_updated: text(value, "last_updated"),
        full_size: value["full_size"].as_i64(),
        status: status(&value["status"]),
        last_pulled: text(value, "tag_last_pulled"),
    })
}

impl RegistryBrowsePort for RegistryBrowser {
    fn browse<'a>(
        &'a self,
        registry: &'a citadel_registries::RegistryDetails,
        kind: RegistryBrowseKind,
        name: Option<&'a str>,
    ) -> futures_util::future::BoxFuture<'a, Result<Value, RegistryError>> {
        Box::pin(self.browse(registry, kind, name))
    }
}
/// Preserve lazy client initialization while keeping concrete HTTP clients out of routes.
#[derive(Default)]
pub struct DefaultRegistryBrowser(std::sync::OnceLock<Result<RegistryBrowser, String>>);
impl RegistryBrowsePort for DefaultRegistryBrowser {
    fn browse<'a>(
        &'a self,
        registry: &'a citadel_registries::RegistryDetails,
        kind: RegistryBrowseKind,
        name: Option<&'a str>,
    ) -> futures_util::future::BoxFuture<'a, Result<Value, RegistryError>> {
        Box::pin(async move {
            let browser = self
                .0
                .get_or_init(|| RegistryBrowser::new().map_err(|e| e.to_string()))
                .as_ref()
                .map_err(|error| RegistryError::Storage(error.clone()))?;
            browser.browse(registry, kind, name).await
        })
    }
}
