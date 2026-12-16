//! First-install registration using the same protected inputs and runtime checks as the CLI.
use super::super::{
    InstallerComposeInputs, JournalDirectory, RegisteredComposeInstallation,
    docker::{LocalDocker, failed, refuse, single},
    files::open_secure,
};
use citadel_execution::ProcessRunner;
use citadel_updates::UpdateError;
use serde::{Deserialize, Serialize};
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub const AUTOMATIC_STATE_MOUNT: &str = "/var/lib/citadel-updates";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomaticComposeSetup {
    pub inputs: InstallerComposeInputs,
    pub state_directory: PathBuf,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct PendingRegistration {
    automatic_setup: AutomaticComposeSetup,
    format: u32,
}

/// A failed helper or Docker inspection does not prove that there is no
/// recovery state. Check the actual read-only bind independently, including
/// hidden entries. A missing, private (0700), or ambiguous mount fails closed.
pub fn empty_automatic_mount() -> bool {
    let path = std::path::Path::new(AUTOMATIC_STATE_MOUNT);
    let Ok(directory) = open_secure(path, true) else {
        return false;
    };
    if !std::fs::read_to_string("/proc/self/mountinfo")
        .is_ok_and(|mounts| read_only_state_mount(&mounts))
    {
        return false;
    }
    rustix::fs::Dir::read_from(&directory).is_ok_and(|mut entries| {
        entries.all(|entry| entry.is_ok_and(|e| matches!(e.file_name().to_bytes(), b"." | b"..")))
    })
}

pub(super) fn read_only_state_mount(mounts: &str) -> bool {
    let mut matching = mounts.lines().filter_map(|line| {
        let mut fields = line.split_ascii_whitespace();
        if fields.nth(4)? != AUTOMATIC_STATE_MOUNT {
            return None;
        }
        fields.next()
    });
    matching
        .next()
        .is_some_and(|options| options.split(',').any(|option| option == "ro"))
        && matching.next().is_none()
}

fn hostname_error() -> UpdateError {
    refuse(
        "Automatic update setup requires Docker's default container hostname. Check the server hostname and Docker daemon.",
    )
}

fn compose_error() -> UpdateError {
    refuse(
        "Automatic update setup requires the server service and Compose project, working directory and file labels. Check how the stack was launched.",
    )
}

fn mount_error() -> UpdateError {
    refuse(
        "Automatic update setup requires the project's .citadel-updates directory mounted read-only at /var/lib/citadel-updates. Check Docker host path translation.",
    )
}

/// Read Docker's actual host paths, never PWD or a browser-supplied directory.
pub async fn discover_automatic_setup(
    process: &dyn ProcessRunner,
    cancellation: &CancellationToken,
) -> Result<AutomaticComposeSetup, UpdateError> {
    let hostname =
        std::fs::read_to_string("/proc/sys/kernel/hostname").map_err(|_| hostname_error())?;
    let hostname = hostname.trim();
    if hostname.len() != 12 || !hostname.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(hostname_error());
    }
    let home = tempfile::tempdir().map_err(|_| failed())?;
    let docker = LocalDocker {
        process,
        cancellation,
        home: home.path(),
        deadline: Instant::now() + Duration::from_secs(30),
    };
    let raw = docker.json(&["container", "inspect", hostname]).await.map_err(|error| match error {
        UpdateError::Cancelled => error,
        _ => refuse("Cannot inspect the Core container. Check Docker availability, the /var/run/docker.sock mount and Core's socket permissions."),
    })?;
    discover(single(&raw)?, hostname)
}

pub(super) fn discover(
    core: &serde_json::Value,
    hostname: &str,
) -> Result<AutomaticComposeSetup, UpdateError> {
    if core["Id"]
        .as_str()
        .is_none_or(|id| !citadel_updates::is_sha256(id) || !id.starts_with(hostname))
        || core["Config"]["Hostname"] != hostname
        || core["State"]["Running"] != true
    {
        return Err(hostname_error());
    }
    let labels = &core["Config"]["Labels"];
    if labels["com.docker.compose.service"] != "server"
        || labels["com.docker.compose.oneoff"] != "False"
    {
        return Err(compose_error());
    }
    let directory = PathBuf::from(
        labels["com.docker.compose.project.working_dir"]
            .as_str()
            .ok_or_else(compose_error)?,
    );
    let mounts = core["Mounts"].as_array().ok_or_else(mount_error)?;
    let mut states = mounts
        .iter()
        .filter(|m| m["Destination"] == AUTOMATIC_STATE_MOUNT);
    let state = states.next().ok_or_else(mount_error)?;
    let state_directory = PathBuf::from(state["Source"].as_str().ok_or_else(mount_error)?);
    if states.next().is_some()
        || state["Type"] != "bind"
        || state["RW"] != false
        || state_directory != directory.join(".citadel-updates")
    {
        return Err(mount_error());
    }
    let inputs = InstallerComposeInputs {
        directory,
        project: labels["com.docker.compose.project"]
            .as_str()
            .ok_or_else(compose_error)?
            .into(),
        compose_files: labels["com.docker.compose.project.config_files"]
            .as_str()
            .ok_or_else(compose_error)?
            .split(',')
            .map(PathBuf::from)
            .collect(),
    };
    super::super::files::validate_absolute(&inputs.directory).map_err(|_| compose_error())?;
    for path in &inputs.compose_files {
        super::super::files::validate_absolute(path).map_err(|_| compose_error())?;
    }
    Ok(AutomaticComposeSetup {
        inputs,
        state_directory,
    })
}

pub(in crate::external::updates) async fn prepare_automatic_setup(
    setup: &AutomaticComposeSetup,
    allow_initialize: bool,
    _process: &dyn ProcessRunner,
    cancellation: &CancellationToken,
) -> Result<Option<RegisteredComposeInstallation>, UpdateError> {
    if cancellation.is_cancelled() {
        return Err(UpdateError::Cancelled);
    }
    // Compose creates a bind directory with 0755. Tighten only an empty, owned
    // directory for a new or explicitly deferred setup. Never repair evidence.
    let directory = open_secure(&setup.state_directory, true)?;
    let metadata = directory.metadata().map_err(|_| failed())?;
    if metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(failed());
    }
    if metadata.mode() & 0o077 != 0 {
        let mut entries = rustix::fs::Dir::read_from(&directory).map_err(|_| failed())?;
        if !allow_initialize
            || entries.any(|e| {
                e.map_or(true, |e| {
                    ![b".".as_slice(), b".."].contains(&e.file_name().to_bytes())
                })
            })
        {
            return Err(failed());
        }
        directory
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .map_err(|_| failed())?;
    }
    let state = JournalDirectory::open(setup.state_directory.clone())?;
    let saved = state.read_optional::<serde_json::Value>("installation.json")?;
    let lock = if saved.is_some() {
        state.existing_lock()?
    } else {
        if !allow_initialize {
            return Err(UpdateError::Conflict("Update registration is missing from an initialized installation. Preserve update state and use the explicit setup or recovery command.".into()));
        }
        // Do not create a lock alongside orphaned evidence. Recheck under lock below.
        state.require_unregistered()?;
        state.lock()?
    };
    if state.read_optional::<serde_json::Value>("installation.json")? != saved {
        return Err(failed());
    }
    if let Some(value) = saved {
        if value.get("automatic_setup").is_none() {
            drop(lock);
            return super::super::check_startup_registration(&setup.state_directory).map(Some);
        }
        let pending: PendingRegistration = serde_json::from_value(value).map_err(|_| failed())?;
        if pending.automatic_setup != *setup || pending.format != 1 {
            return Err(failed());
        }
        state.require_registration_only()?;
        state.verify_lock(&lock)?;
        state.sync()?;
        return Ok(None);
    }
    state.require_unregistered()?;
    if cancellation.is_cancelled() {
        return Err(UpdateError::Cancelled);
    }
    state.verify_lock(&lock)?;
    state.create(
        "installation.json",
        &PendingRegistration {
            automatic_setup: setup.clone(),
            format: 1,
        },
    )?;
    Ok(None)
}

pub(in crate::external::updates) async fn complete_automatic_setup(
    setup: &AutomaticComposeSetup,
    process: &dyn ProcessRunner,
    cancellation: &CancellationToken,
) -> Result<RegisteredComposeInstallation, UpdateError> {
    let state = JournalDirectory::open(setup.state_directory.clone())?;
    let lock = state.existing_lock()?;
    let value: serde_json::Value = state.read("installation.json")?;
    if value.get("automatic_setup").is_none() {
        let registered: RegisteredComposeInstallation =
            serde_json::from_value(value).map_err(|_| failed())?;
        if registered.directory != setup.inputs.directory
            || registered.project != setup.inputs.project
            || registered.compose_files != setup.inputs.compose_files
            || registered.state_directory != setup.state_directory
        {
            return Err(failed());
        }
        state.sync()?;
        drop(lock);
        return super::check_registered_compose_installation(
            &setup.state_directory,
            process,
            cancellation,
        )
        .await
        .map(|c| c.registration);
    }
    let pending: PendingRegistration = serde_json::from_value(value).map_err(|_| failed())?;
    if pending.automatic_setup != *setup || pending.format != 1 {
        return Err(failed());
    }
    state.require_registration_only()?;
    let (registration, _) = super::inspection::inspect_installation(
        &setup.inputs,
        setup.state_directory.clone(),
        uuid::Uuid::now_v7(),
        process,
        cancellation,
        true,
    )
    .await?;
    if state.read::<PendingRegistration>("installation.json")? != pending
        || cancellation.is_cancelled()
    {
        return Err(failed());
    }
    state.verify_lock(&lock)?;
    state.require_registration_only()?;
    // One atomic transition: a missing completed registration can never look
    // like a fresh pending setup, including after a crash.
    state.write("installation.json", &registration)?;
    Ok(registration)
}
