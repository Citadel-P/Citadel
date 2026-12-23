use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use zbus::object_server::SignalEmitter;

#[test]
fn packagekit_install_actions_are_distinct_from_security_updates() {
    let mut packages = BTreeMap::new();
    candidate(&mut packages, 27, "kernel;1;amd64;updates".into()).unwrap();
    candidate(&mut packages, 6, "apt;1;amd64;updates".into()).unwrap();
    let mut view = HostUpdates::default();
    set_packages(&mut view, packages);
    assert_eq!(view.total, 2);
    assert_eq!(view.security_count, Some(0));
    assert_eq!(view.packages[0].classification.as_deref(), Some("Bug fix"));
    assert_eq!(
        view.packages[1].classification.as_deref(),
        Some("New install")
    );
}

#[test]
fn security_count_includes_updates_beyond_the_display_limit() {
    let mut packages = BTreeMap::new();
    for i in 0..=DISPLAY {
        candidate(&mut packages, 8, format!("fix-{i};1;amd64;updates")).unwrap();
    }
    let mut view = HostUpdates::default();
    set_packages(&mut view, packages);
    assert_eq!(view.security_count, Some(DISPLAY as u32 + 1));
    assert_eq!(view.packages.len(), DISPLAY);
}

#[tokio::test]
async fn unconfigured_monitor_explains_packagekit_setup() {
    use citadel_platforms::PlatformInfoPort;
    let client = DockerClient::new("/unused.sock", Duration::from_secs(1)).unwrap();
    let error = client
        .refresh_host_updates(&CancellationToken::new())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("PackageKit"));
    assert!(error.to_string().contains("Docker host"));
}

#[tokio::test(start_paused = true)]
async fn accepted_manual_checks_coalesce_and_survive_the_cooldown() {
    let client = DockerClient::new("/unused.sock", Duration::from_secs(1)).unwrap();
    *client.packages.snapshot.write().await = Some(HostUpdates::default());
    let last = Instant::now();
    assert!(client.request_host_update_check().await);
    assert!(client.request_host_update_check().await);

    // An event-only check can interrupt the wait. The accepted request is still due
    // at the original deadline, without another click.
    let second = Duration::from_secs(1);
    assert!(
        timeout(
            MANUAL_COOLDOWN - second,
            client.packages.manual_refresh_due(Some(last)),
        )
        .await
        .is_err()
    );
    timeout(2 * second, client.packages.manual_refresh_due(Some(last)))
        .await
        .expect("one manual refresh after cooldown");
    assert!(
        timeout(second, client.packages.manual_refresh_due(None))
            .await
            .is_err()
    );
}

struct Manager;

#[zbus::interface(name = "org.freedesktop.PackageKit")]
impl Manager {
    fn create_transaction(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/org/freedesktop/PackageKit/transactions/test").unwrap()
    }
}

struct Transaction(Arc<AtomicBool>);

#[zbus::interface(name = "org.freedesktop.PackageKit.Transaction")]
impl Transaction {
    fn set_hints(&self, hints: Vec<String>) {
        assert!(hints.iter().any(|hint| hint == "interactive=false"));
        assert!(hints.iter().any(|hint| hint == "cache-age=1"));
    }

    async fn refresh_cache(
        &self,
        force: bool,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        assert!(!force);
        Self::finished(
            &emitter,
            if self.0.load(Ordering::SeqCst) { 2 } else { 1 },
            0,
        )
        .await?;
        Ok(())
    }

    async fn get_updates(
        &self,
        _filters: u64,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let ordinary = (0..DISPLAY)
            .map(|i| (5, format!("normal-{i};1;x86_64;updates"), String::new()))
            .collect();
        Self::packages(&emitter, ordinary).await?;
        for _ in 0..2 {
            Self::package(
                &emitter,
                (7 << 16) | 8,
                "sample;1.2;x86_64;updates",
                "unused",
            )
            .await?;
        }
        Self::finished(&emitter, 1, 0).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn package(
        emitter: &SignalEmitter<'_>,
        info: u32,
        id: &str,
        summary: &str,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn packages(
        emitter: &SignalEmitter<'_>,
        packages: Vec<(u32, String, String)>,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn finished(emitter: &SignalEmitter<'_>, status: u32, elapsed: u32) -> zbus::Result<()>;
}

#[tokio::test]
#[ignore = "run with dbus-run-session and CITADEL_TEST_PACKAGEKIT_BUS=1"]
async fn complete_query_deduplicates_and_failed_refresh_preserves_last_success() {
    assert_eq!(
        std::env::var("CITADEL_TEST_PACKAGEKIT_BUS").as_deref(),
        Ok("1")
    );
    let fail = Arc::new(AtomicBool::new(false));
    let _service = Builder::session()
        .unwrap()
        .name(SERVICE)
        .unwrap()
        .serve_at(PATH, Manager)
        .unwrap()
        .serve_at(
            "/org/freedesktop/PackageKit/transactions/test",
            Transaction(fail.clone()),
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    let client = Connection::session().await.unwrap();
    let manager = Proxy::new(&client, SERVICE, PATH, SERVICE).await.unwrap();
    let monitor = PackageMonitor::default();
    *monitor.snapshot.write().await = Some(HostUpdates::default());
    let mut changes = monitor.changed.subscribe();
    let mut valid = false;
    monitor
        .check(&client, &manager, true, true, &mut valid)
        .await;
    assert!(changes.has_changed().unwrap());
    changes.borrow_and_update();
    let read = monitor.snapshot.read().await.clone().unwrap();
    assert!(valid && !read.unavailable);
    assert_eq!(read.total, DISPLAY as u32 + 1);
    assert_eq!(read.packages.len(), DISPLAY);
    assert_eq!(read.packages[0].name, "sample");
    assert_eq!(read.packages[0].classification.as_deref(), Some("Security"));
    assert!(
        read.packages[1..]
            .iter()
            .all(|p| p.classification.as_deref() == Some("Normal"))
    );
    assert_eq!(read.security_count, Some(1));
    fail.store(true, Ordering::SeqCst);
    monitor
        .check(&client, &manager, true, true, &mut valid)
        .await;
    monitor
        .check(&client, &manager, false, true, &mut valid)
        .await;
    assert!(changes.has_changed().unwrap());
    let stale = monitor.snapshot.read().await.clone().unwrap();
    assert!(stale.unavailable && !valid);
    assert_eq!(stale.queried_at, read.queried_at);
    assert_eq!(stale.packages, read.packages);
    assert_eq!(stale.security_count, read.security_count);
}

#[tokio::test]
#[ignore = "requires a disposable PackageKit host with a dedicated test bus"]
async fn disposable_backend_refresh_and_observe() {
    let address = std::env::var("CITADEL_TEST_PACKAGEKIT_ADDRESS").expect("disposable test bus");
    let bus = Builder::address(address.as_str())
        .unwrap()
        .build()
        .await
        .unwrap();
    let manager = Proxy::new(&bus, SERVICE, PATH, SERVICE).await.unwrap();
    let monitor = PackageMonitor::default();
    *monitor.snapshot.write().await = Some(HostUpdates::default());
    let mut valid = false;
    monitor.check(&bus, &manager, true, true, &mut valid).await;
    let read = monitor.snapshot.read().await.clone().unwrap();
    assert!(valid && !read.unavailable && !read.checking);
    assert!(read.queried_at.is_some() && read.refreshed_at.is_some());
    assert_eq!(read.packages.len(), DISPLAY.min(read.total as usize));
}
