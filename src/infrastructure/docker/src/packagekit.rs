//! Read-only host package monitoring via PackageKit 1.x. Never install packages.
use crate::client::{DockerClient, DockerEndpoint};
use citadel_platforms::host_updates::{HostPackage, HostUpdates};
use futures_util::{FutureExt, StreamExt};
use std::{collections::BTreeMap, time::Duration};
use tokio::{
    sync::{Notify, RwLock},
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_util::sync::CancellationToken;
use zbus::{Connection, Proxy, connection::Builder, zvariant::OwnedObjectPath};

const SERVICE: &str = "org.freedesktop.PackageKit";
const PATH: &str = "/org/freedesktop/PackageKit";
const INTERVAL: Duration = Duration::from_secs(6 * 3600);
const MANUAL_COOLDOWN: Duration = Duration::from_secs(60);
const TRANSACTION_TIMEOUT: Duration = Duration::from_secs(120);
const DISPLAY: usize = 100;
const MAX_IDS: usize = 65536;

#[derive(Default)]
pub(crate) struct PackageMonitor {
    snapshot: RwLock<Option<HostUpdates>>,
    refresh: Notify,
    changed: tokio::sync::watch::Sender<()>,
}

impl DockerClient {
    /// The inventory stream emits a metadata hint after the snapshot is ready to read.
    pub fn host_update_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.packages.changed.subscribe()
    }
    pub fn packagekit_address(&self) -> Option<String> {
        if !matches!(self.endpoint(), DockerEndpoint::Unix(_)) {
            return None;
        }
        std::env::var("CITADEL_PACKAGEKIT_DBUS_ADDRESS")
            .ok()
            .filter(|v| !v.is_empty())
    }
    pub async fn host_update_snapshot(&self) -> Option<HostUpdates> {
        self.packages.snapshot.read().await.clone()
    }
    pub async fn request_host_update_check(&self) -> bool {
        if self.packages.snapshot.read().await.is_none() {
            return false;
        }
        self.packages.refresh.notify_one();
        true
    }
    pub async fn monitor_host_updates(self, address: String, stop: CancellationToken) {
        let monitor = &self.packages;
        *monitor.snapshot.write().await = Some(HostUpdates::default());
        let mut last_attempt = None;
        while !stop.is_cancelled() {
            let session = async {
                let connection = timeout(
                    Duration::from_secs(10),
                    Builder::address(address.as_str())?.build(),
                )
                .await
                .map_err(|_| zbus::Error::Failure("Host bus connection timed out".into()))??;
                let root = Proxy::new(&connection, SERVICE, PATH, SERVICE).await?;
                let mut events = timeout(
                    Duration::from_secs(10),
                    root.receive_signal("UpdatesChanged"),
                )
                .await
                .map_err(|_| zbus::Error::Failure("Host update subscription timed out".into()))??;
                let mut refresh = true;
                let mut manual = false;
                let mut scheduled = Instant::now();
                let mut refresh_valid = false;
                loop {
                    monitor
                        .check(&connection, &root, refresh, manual, &mut refresh_valid)
                        .await;
                    if refresh {
                        scheduled = Instant::now() + INTERVAL;
                        last_attempt = Some(Instant::now());
                    }
                    manual = false;
                    tokio::select! {
                        () = monitor.manual_refresh_due(last_attempt) => {
                            refresh = true;
                            manual = true;
                        }
                        () = sleep_until(scheduled) => { refresh = true; }
                        event = events.next() => {
                            if event.is_none() {
                                return Err::<(), _>(zbus::Error::Failure("Package service disconnected".into()));
                            }
                            sleep(Duration::from_secs(2)).await;
                            // A burst of metadata changes requires one candidate query.
                            for _ in 0..64 {
                                if !matches!(events.next().now_or_never(), Some(Some(_))) { break; }
                            }
                            refresh = false;
                        }
                    }
                }
            };
            tokio::select! {
                biased;
                ()=stop.cancelled()=>return,
                _=session=>{}
            }
            if let Some(view) = monitor.snapshot.write().await.as_mut() {
                let changed = view.checking || !view.unavailable;
                view.checking = false;
                view.unavailable = true;
                if changed {
                    monitor.changed.send_replace(());
                }
            }
            tokio::select! {
                ()=stop.cancelled()=>return,
                ()=sleep(Duration::from_secs(300))=>{},
                () = monitor.manual_refresh_due(last_attempt) => {}
            }
            last_attempt = Some(Instant::now());
        }
    }
}

impl PackageMonitor {
    async fn manual_refresh_due(&self, last_attempt: Option<Instant>) {
        // Keep Notify's single pending permit through cooldown and event-only checks.
        if let Some(last) = last_attempt {
            sleep_until(last + MANUAL_COOLDOWN).await;
        }
        self.refresh.notified().await;
    }

    async fn check(
        &self,
        connection: &Connection,
        root: &Proxy<'_>,
        refresh: bool,
        manual: bool,
        refresh_valid: &mut bool,
    ) {
        if let Some(view) = self.snapshot.write().await.as_mut() {
            view.checking = true;
        }
        let result = async {
            if refresh {
                *refresh_valid = false;
                timeout(
                    TRANSACTION_TIMEOUT,
                    transaction(connection, root, true, manual),
                )
                .await
                .map_err(|_| ())??;
                *refresh_valid = true;
                if let Some(view) = self.snapshot.write().await.as_mut() {
                    view.refreshed_at = Some(chrono::Utc::now());
                }
            }
            timeout(
                TRANSACTION_TIMEOUT,
                transaction(connection, root, false, manual),
            )
            .await
            .map_err(|_| ())?
        }
        .await;
        let mut snapshot = self.snapshot.write().await;
        let Some(view) = snapshot.as_mut() else {
            return;
        };
        view.checking = false;
        view.unavailable = result.is_err() || !*refresh_valid;
        if let Ok(packages) = result
            && *refresh_valid
        {
            set_packages(view, packages);
            view.queried_at = Some(chrono::Utc::now());
        }
        self.changed.send_replace(());
    }
}

fn set_packages(view: &mut HostUpdates, packages: BTreeMap<String, HostPackage>) {
    // Keep security fixes visible even when the alphabetical list exceeds the display limit.
    let is_security = |p: &&HostPackage| p.classification.as_deref() == Some("Security");
    let security = packages.values().filter(is_security);
    view.total = packages.len() as u32;
    view.security_count = Some(security.clone().count() as u32);
    view.packages = security
        .chain(packages.values().filter(|p| !is_security(p)))
        .take(DISPLAY)
        .cloned()
        .collect();
}

async fn transaction(
    conn: &Connection,
    root: &Proxy<'_>,
    refresh: bool,
    manual: bool,
) -> Result<BTreeMap<String, HostPackage>, ()> {
    let path: OwnedObjectPath = root.call("CreateTransaction", &()).await.map_err(|_| ())?;
    let tx = Proxy::new(
        conn,
        SERVICE,
        path,
        "org.freedesktop.PackageKit.Transaction",
    )
    .await
    .map_err(|_| ())?;
    let mut signals = tx.receive_all_signals().await.map_err(|_| ())?;
    let hints = if manual {
        ["interactive=false", "background=false", "cache-age=1"]
    } else {
        ["interactive=false", "background=true", "cache-age=21600"]
    };
    tx.call::<_, _, ()>("SetHints", &(hints.as_slice(),))
        .await
        .map_err(|_| ())?;
    if refresh {
        tx.call::<_, _, ()>("RefreshCache", &(false,))
            .await
            .map_err(|_| ())?;
    } else {
        tx.call::<_, _, ()>("GetUpdates", &(0u64,))
            .await
            .map_err(|_| ())?;
    }
    let mut packages = BTreeMap::new();
    while let Some(message) = signals.next().await {
        match message.header().member().map(|m| m.as_str()) {
            Some("Package") => {
                let (info, id, _): (u32, String, String) =
                    message.body().deserialize().map_err(|_| ())?;
                candidate(&mut packages, info, id)?;
            }
            Some("Packages") => {
                let rows: Vec<(u32, String, String)> =
                    message.body().deserialize().map_err(|_| ())?;
                for (info, id, _) in rows {
                    candidate(&mut packages, info, id)?;
                }
            }
            Some("ErrorCode") => return Err(()),
            Some("Finished") => {
                let (status, _): (u32, u32) = message.body().deserialize().map_err(|_| ())?;
                return if status == 1 { Ok(packages) } else { Err(()) };
            }
            _ => {}
        }
    }
    Err(())
}

fn candidate(
    packages: &mut BTreeMap<String, HostPackage>,
    info: u32,
    id: String,
) -> Result<(), ()> {
    if id.len() > 1024 {
        return Err(());
    }
    let mut parts = id.splitn(4, ';');
    let name = parts.next().filter(|v| !v.is_empty()).ok_or(())?;
    let version = parts.next().filter(|v| !v.is_empty()).ok_or(())?;
    let architecture = parts.next().ok_or(())?;
    if parts.next().is_none() {
        return Err(());
    }
    // PackageKit packs update severity into the high 16 bits of the Package signal.
    let classification = match info & 0xffff {
        3 => Some("Low"),
        4 => Some("Enhancement"),
        5 => Some("Normal"),
        6 => Some("Bug fix"),
        7 => Some("Important"),
        8 => Some("Security"),
        26 => Some("Critical"),
        27 => Some("New install"),
        28 => Some("Removal"),
        29 => Some("Obsolete"),
        30 => Some("Downgrade"),
        _ => None,
    };
    let pkg = HostPackage {
        name: name.into(),
        version: version.into(),
        architecture: architecture.into(),
        classification: classification.map(str::to_owned),
    };
    packages.insert(id, pkg);
    if packages.len() > MAX_IDS {
        return Err(());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
