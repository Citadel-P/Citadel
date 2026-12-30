//! Core owns optional dependencies. Only SOPS can be changed through this port.
use crate::InstanceError;
use citadel_identity::ActorPrincipal;
use futures_util::future::BoxFuture;

pub const MAX_SOPS_BYTES: usize = 55 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ToolVersion {
    pub name: String,
    pub version: Option<String>,
    pub bundled: bool,
}

#[derive(Clone, Debug)]
pub struct SopsStatus {
    pub state: &'static str,
    pub revision: String,
    pub version: Option<String>,
    pub approved_version: &'static str,
    pub architecture: &'static str,
    pub size: usize,
    pub message: Option<&'static str>,
}

pub enum SopsChange {
    Install,
    Offline(Vec<u8>),
    Remove,
}

pub trait CoreTools: Send + Sync {
    fn inventory(&self) -> BoxFuture<'_, Vec<ToolVersion>>;
    fn status(&self) -> BoxFuture<'_, SopsStatus>;
    fn authorize<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
    ) -> BoxFuture<'a, Result<(), InstanceError>>;
    fn change<'a>(
        &'a self,
        principal: &'a ActorPrincipal,
        action: SopsChange,
    ) -> BoxFuture<'a, Result<SopsStatus, InstanceError>>;
}
