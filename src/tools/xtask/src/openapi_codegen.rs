//! Pinned external OpenAPI generator shared by Docker and secret providers.
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
pub(super) struct Source {
    pub(super) schema_path: String,
    pub(super) schema_sha256: String,
    pub(super) api_version: String,
    pub(super) generator_version: String,
    pub(super) generator_url: String,
    pub(super) generator_mirror_url: String,
    pub(super) generator_sha256: String,
}

pub(super) fn generator_jar(workspace: &Path, source: &Source) -> Result<PathBuf> {
    let jar = std::env::var_os("CITADEL_OPENAPI_GENERATOR_JAR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            workspace.join(format!(
                "target/codegen/openapi-generator-cli-{}.jar",
                source.generator_version
            ))
        });
    if !jar.exists() {
        if std::env::var_os("CITADEL_OPENAPI_GENERATOR_JAR").is_some() {
            return Err(format!("Generator JAR does not exist: {}", jar.display()).into());
        }
        fs::create_dir_all(jar.parent().unwrap())?;
        let download = Scratch(jar.with_extension(format!("download-{}", std::process::id())));
        let mut downloaded = false;
        for url in [&source.generator_url, &source.generator_mirror_url] {
            let status = Command::new("curl")
                .args([
                    "--fail",
                    "--location",
                    "--silent",
                    "--show-error",
                    "--connect-timeout",
                    "10",
                    "--max-time",
                    "60",
                    "--retry",
                    "2",
                    "--retry-max-time",
                    "90",
                ])
                .arg(url)
                .arg("--output")
                .arg(&download.0)
                .status()?;
            if status.success() {
                downloaded = true;
                break;
            }
        }
        if !downloaded {
            return Err("Could not download the pinned OpenAPI Generator JAR".into());
        }
        verify_hash(
            &fs::read(&download.0)?,
            &source.generator_sha256,
            "Generator JAR",
        )?;
        fs::rename(&download.0, &jar)?;
    }
    verify_hash(&fs::read(&jar)?, &source.generator_sha256, "Generator JAR")?;
    Ok(jar)
}

pub(super) fn verify_hash(bytes: &[u8], expected: &str, label: &str) -> Result<()> {
    let actual = super::hex_digest(bytes);
    if actual != expected {
        return Err(format!("{label} checksum mismatch: expected {expected}, got {actual}").into());
    }
    Ok(())
}

pub(super) struct Scratch(pub(super) PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = fs::remove_dir_all(&self.0);
        } else {
            let _ = fs::remove_file(&self.0);
        }
    }
}

pub(super) fn run(
    jar: &Path,
    input: &Path,
    config: &Path,
    templates: &Path,
    output: &Path,
    properties: &str,
) -> Result<()> {
    let java = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/java"))
        .unwrap_or_else(|| "java".into());
    let result = Command::new(java)
        .args([
            "-Dfile.encoding=UTF-8",
            "-Duser.language=en",
            "-Duser.country=US",
            "-jar",
        ])
        .arg(jar)
        .args(["generate", "-g", "rust", "-i"])
        .arg(input)
        .arg("-c")
        .arg(config)
        .arg("-t")
        .arg(templates)
        .arg("-o")
        .arg(output)
        .args(["--global-property", properties])
        .output()
        .map_err(|error| format!("Cannot run Java (install Java 17+ or set JAVA_HOME): {error}"))?;
    if !result.status.success() {
        return Err(format!(
            "OpenAPI Generator failed:\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    Ok(())
}
pub(super) fn check_files(
    label: &str,
    command: &str,
    expected: &BTreeMap<PathBuf, Vec<u8>>,
    actual: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<()> {
    let differences: Vec<_> = expected
        .keys()
        .chain(actual.keys())
        .filter(|path| expected.get(*path) != actual.get(*path))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if !differences.is_empty() {
        return Err(format!(
            "Generated {label} differs at {differences:?}. Run cargo xtask {command}"
        )
        .into());
    }
    Ok(())
}
