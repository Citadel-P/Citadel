#[cfg(target_os = "linux")]
mod create;
#[cfg(target_os = "linux")]
mod editor;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
mod project;
#[cfg(target_os = "linux")]
pub use project::execute;

#[cfg(not(target_os = "linux"))]
pub async fn execute(
    _: &crate::client::DockerClient,
    _: citadel_stacks::host::HostRequest,
    _: &tokio_util::sync::CancellationToken,
) -> Result<citadel_stacks::host::HostSnapshot, citadel_stacks::StackError> {
    Err(citadel_stacks::StackError::Forbidden)
}
#[cfg(target_os = "linux")]
pub(crate) mod compose;
#[cfg(target_os = "linux")]
pub(crate) use files::Project;

#[cfg(all(test, target_os = "linux"))]
mod tests;
