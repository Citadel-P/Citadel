mod client;
mod verification;

pub use client::GithubReleaseArtifacts;
pub(crate) use client::{release_bytes, release_client};
