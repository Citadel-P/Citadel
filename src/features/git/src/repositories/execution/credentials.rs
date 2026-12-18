use super::*;
impl GitRepositoryExecutionService {
    pub(super) async fn prepare_remote(
        &self,
        source: &GitRepositorySource,
    ) -> Result<PreparedRemote, GitRepositoryExecutionError> {
        let Some(id) = source.credential_id else {
            return citadel_credentials::git_remote(&source.url, None, None)
                .map(PreparedRemote::new)
                .map_err(|_| {
                    GitRepositoryExecutionError::Validation(
                        "Anonymous access requires a complete repository URL".into(),
                    )
                });
        };
        let (url, method, material) = self
            .credentials
            .resolve_git(id, &source.url)
            .await
            .map_err(|_| GitRepositoryExecutionError::Credential)?;
        let mut remote = PreparedRemote::new(url);
        match method {
            citadel_credentials::Method::Basic | citadel_credentials::Method::Token => remote
                .add_basic_header(
                    material.username.as_deref().unwrap_or("git"),
                    &material.secret,
                )?,
            citadel_credentials::Method::SshKey => {
                remote
                    .add_ssh_key(&self.cli, &self.cache_root, &material.secret)
                    .await?
            }
            _ => return Err(GitRepositoryExecutionError::Credential),
        }
        Ok(remote)
    }
}

pub(super) struct PreparedRemote {
    pub(super) url: String,
    pub(super) environment: Vec<(OsString, OsString)>,
    pub(super) credential_file: Option<Box<dyn crate::workspace::GitCredentialFile>>,
}

impl PreparedRemote {
    fn new(url: String) -> Self {
        Self {
            url,
            environment: Vec::new(),
            credential_file: None,
        }
    }

    fn add_basic_header(
        &mut self,
        username: &str,
        password: &str,
    ) -> Result<(), GitRepositoryExecutionError> {
        let url =
            url::Url::parse(&self.url).map_err(|_| GitRepositoryExecutionError::Credential)?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(GitRepositoryExecutionError::Credential);
        }
        // Recursive submodules may point to other hosts. Only send this account's
        // credentials to the source origin, including its scheme and port.
        let origin = url.origin().ascii_serialization();
        let encoded = STANDARD.encode(format!("{username}:{password}"));
        self.environment.extend([
            (OsString::from("GIT_CONFIG_COUNT"), OsString::from("2")),
            ("GIT_CONFIG_KEY_1".into(), "http.followRedirects".into()),
            ("GIT_CONFIG_VALUE_1".into(), "false".into()),
            (
                OsString::from("GIT_CONFIG_KEY_0"),
                OsString::from(format!("http.{origin}/.extraHeader")),
            ),
            (
                OsString::from("GIT_CONFIG_VALUE_0"),
                OsString::from(format!("Authorization: Basic {encoded}")),
            ),
        ]);
        Ok(())
    }

    async fn add_ssh_key(
        &mut self,
        cli: &crate::GitCli,
        cache_root: &Path,
        private_key: &str,
    ) -> Result<(), GitRepositoryExecutionError> {
        self.credential_file = Some(
            cli.workspace
                .credential(cache_root, private_key)
                .await
                .map_err(storage_error)?,
        );
        let path = self
            .credential_file
            .as_ref()
            .expect("credential created")
            .path();
        let command = bound_ssh_command(&self.url, &cli.ssh_command(Some(path)))?;
        self.environment
            .push(("GIT_SSH_VARIANT".into(), "ssh".into()));
        self.environment
            .push((OsString::from("GIT_SSH_COMMAND"), OsString::from(command)));
        Ok(())
    }
}

// Git appends its own SSH arguments to GIT_SSH_COMMAND for every recursive
// fetch. Check them before invoking SSH so another origin never gets this key.
fn bound_ssh_command(url: &str, command: &str) -> Result<String, GitRepositoryExecutionError> {
    let url = url::Url::parse(url).map_err(|_| GitRepositoryExecutionError::Credential)?;
    let host = url
        .host_str()
        .ok_or(GitRepositoryExecutionError::Credential)?
        .trim_matches(['[', ']']);
    let destination = format!("{}@{}", url.username(), host);
    let port = url.port().unwrap_or(22);
    let script = format!(
        r#"port=22
while [ "$#" -gt 2 ]; do
  case "$1" in
    -o) [ "$2" = SendEnv=GIT_PROTOCOL ] || exit 1 ;;
    -p) port=$2 ;;
    *) exit 1 ;;
  esac
  shift 2
done
[ "$#" = 2 ] && [ "$1" = "$CITADEL_GIT_DESTINATION" ] && [ "$port" = "{port}" ] || exit 1
exec {command} -o SendEnv=GIT_PROTOCOL -p "$port" -- "$1" "$2""#
    );
    let quote = |v: &str| format!("'{}'", v.replace(char::from(39), "'\"'\"'"));
    Ok(format!(
        "CITADEL_GIT_DESTINATION={} sh -c {} citadel-ssh",
        quote(&destination),
        quote(&script)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_submodules_cannot_change_host_login_or_effective_port() {
        let command = bound_ssh_command("ssh://git@git.example:2222/org/source", "true").unwrap();
        for (args, expected) in [
            ("-o SendEnv=GIT_PROTOCOL -p 2222 git@git.example", true),
            ("-p 2222 git@other.example", false),
            ("git@git.example", false),
            ("-p 2222 other@git.example", false),
            ("-o ProxyCommand=other -p 2222 git@git.example", false),
        ] {
            let result = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{command} {args} upload-pack"))
                .status()
                .unwrap();
            assert_eq!(result.success(), expected);
        }
    }

    #[test]
    fn http_credentials_match_sibling_repositories_but_not_other_origins() {
        let mut remote = PreparedRemote::new("https://github.com/team/source".into());
        remote.add_basic_header("git", "test-token").unwrap();
        for (url, expected) in [
            ("https://github.com/team/contracts", true),
            ("https://github.com/other/contracts", true),
            ("https://github.com.evil.test/team/contracts", false),
            ("http://github.com/team/contracts", false),
            ("https://github.com:8443/team/contracts", false),
        ] {
            let output = std::process::Command::new("git")
                .args(["config", "--get-urlmatch", "http.extraHeader", url])
                .envs(remote.environment.iter().cloned())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert_eq!(output.status.success(), expected, "{url}");
            if expected {
                assert_eq!(
                    String::from_utf8(output.stdout).unwrap().trim(),
                    format!("Authorization: Basic {}", STANDARD.encode("git:test-token"))
                );
            } else {
                assert!(output.stdout.is_empty());
            }
        }
    }
}
