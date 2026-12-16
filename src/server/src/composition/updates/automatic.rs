//! Resolve Compose's fixed internal mount before normal startup admission.
use citadel_adapters::{
    external::updates::{
        AUTOMATIC_STATE_MOUNT, AutomaticComposeSetup, HostUpdateClient, HostUpdateRequest,
        HostUpdateResponse, discover_automatic_setup, empty_automatic_mount,
    },
    persistence::postgres::{
        connection,
        updates::{can_initialize_registration, check_startup_updates, set_registration_deferred},
    },
};
use citadel_server::config::Config;
use citadel_updates::UpdateError;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(crate) enum AutomaticStartup {
    #[default]
    Inactive,
    Pending(AutomaticComposeSetup),
    Deferred(UpdateError),
}

impl AutomaticStartup {
    pub(crate) async fn persist(
        &self,
        pool: &sqlx::PgPool,
        configured: bool,
    ) -> Result<(), UpdateError> {
        let deferred = matches!(self, Self::Deferred(_));
        if deferred || configured {
            tokio::time::timeout(
                Duration::from_secs(5),
                set_registration_deferred(pool, deferred),
            )
            .await
            .map_err(|_| {
                UpdateError::Unavailable("Saving update registration status timed out.".into())
            })??;
        }
        if let Self::Deferred(reason) = self {
            tracing::warn!(%reason, "Automatic update registration deferred. In-app installation is unavailable. Check Docker and Compose settings, then restart Core to retry.");
        }
        Ok(())
    }
}

pub(crate) async fn prepare(config: &mut Config) -> Result<AutomaticStartup, UpdateError> {
    if config.update_state_directory.as_deref() != Some(std::path::Path::new(AUTOMATIC_STATE_MOUNT))
    {
        return Ok(AutomaticStartup::Inactive);
    }
    let cancellation = CancellationToken::new();
    let process = Arc::new(citadel_processes::SystemProcess);
    let discovered = discover_automatic_setup(process.as_ref(), &cancellation).await;
    // Recovery needs the resolved host path even when an owner blocks admission.
    if let Ok(setup) = &discovered {
        config.update_state_directory = Some(setup.state_directory.clone());
    }
    let pool = connection::connect_pool(&config.database_url, 1, Duration::from_secs(5))
        .await
        .map_err(|_| {
            UpdateError::Unavailable("Cannot inspect automatic setup database state.".into())
        })?;
    let empty_mount = empty_automatic_mount();
    let eligible = tokio::time::timeout(Duration::from_secs(5), async {
        check_startup_updates(&pool, None).await?;
        can_initialize_registration(&pool, empty_mount).await
    })
    .await;
    tokio::time::timeout(Duration::from_secs(5), pool.close())
        .await
        .map_err(|_| {
            UpdateError::Unavailable("Automatic setup database inspection did not close.".into())
        })?;
    let eligible = match eligible {
        Err(_) | Ok(Err(UpdateError::Storage(_))) => {
            return Err(UpdateError::Unavailable(
                "Cannot verify automatic update setup. Check database availability and schema."
                    .into(),
            ));
        }
        Ok(result) => result?,
    };
    let may_defer = eligible && empty_mount;
    let result = async {
        let setup = discovered?;
        let (response, _, _) = HostUpdateClient::new(process, setup.state_directory.clone())
            .exchange(
                HostUpdateRequest::AutomaticStartup {
                    setup: setup.clone(),
                    allow_initialize: eligible,
                },
                &cancellation,
            )
            .await.map_err(|error| match error {
                UpdateError::Unavailable(_) => UpdateError::Unavailable(
                    "Cannot verify the automatic update helper. Check the official Core image, Docker socket, Compose directory and .citadel-updates permissions. Preserve any existing update state.".into(),
                ),
                _ => error,
            })?;
        match response {
            HostUpdateResponse::Registered(_) => Ok(AutomaticStartup::Inactive),
            HostUpdateResponse::RegistrationPending => {
                config.update_registration_ready.store(false, Ordering::Release);
                Ok(AutomaticStartup::Pending(setup))
            }
            _ => Err(UpdateError::Conflict("Unexpected automatic update setup response.".into())),
        }
    }.await;
    match result {
        // A helper may have persisted evidence before its response was lost.
        // Never skip the host checks once the state directory has changed.
        Err(error @ UpdateError::Unavailable(_)) if may_defer && empty_automatic_mount() => {
            config.update_state_directory = None;
            config
                .update_registration_ready
                .store(false, Ordering::Release);
            Ok(AutomaticStartup::Deferred(error))
        }
        result => result,
    }
}

pub(crate) fn registration(
    setup: AutomaticComposeSetup,
    ready: Arc<std::sync::atomic::AtomicBool>,
) -> Arc<dyn citadel_updates::UpdateRegistrationRuntime> {
    Arc::new(
        citadel_adapters::external::updates::AutomaticComposeRegistration::new(
            setup,
            ready,
            Arc::new(citadel_processes::SystemProcess),
        ),
    )
}
