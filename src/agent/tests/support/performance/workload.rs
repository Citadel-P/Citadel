use citadel_adapters::connectors::{
    agent::client::AgentClient,
    edge::{EdgeRuntime, EdgeSession},
};
use citadel_contracts::citadel::{
    edge::v1::EdgeCommandKind as Kind,
    images::v1::CheckBuildHostResponse,
    platforms::v1::{CheckHealthResponse, DaemonEventResponse},
};
use citadel_platforms::{ContainerInventoryPort, PlatformHealthPort, PlatformInfoPort};
use futures_util::{StreamExt, stream};
use prost::Message;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub(super) enum Client {
    Direct(AgentClient),
    Edge(EdgeRuntime),
}

async fn unary<T: Message + Default>(
    session: &Arc<EdgeSession>,
    kind: Kind,
    stop: &CancellationToken,
) -> T {
    let mut call = session
        .command(kind, vec![], Duration::from_secs(10), false)
        .unwrap();
    let data = call.next(stop).await.unwrap().unwrap();
    assert!(call.next(stop).await.unwrap().is_none());
    T::decode(data.as_slice()).unwrap()
}
impl Client {
    async fn health(&self, stop: &CancellationToken) {
        match self {
            Self::Direct(client) => client.probe(stop).await.unwrap(),
            Self::Edge(client) => assert!(
                unary::<CheckHealthResponse>(&client.session, Kind::PlatformCheckHealth, stop)
                    .await
                    .healthy
            ),
        }
    }

    async fn host(&self, stop: &CancellationToken) {
        let host: CheckBuildHostResponse = match self {
            Self::Direct(client) => client.check_build_host(stop).await.unwrap(),
            Self::Edge(client) => unary(&client.session, Kind::ImageCheckBuildHost, stop).await,
        };
        assert!(host.available && host.data_capacity > 0);
        assert!(host.docker_daemon_id.starts_with("fixture-"));
    }

    async fn inventory(&self, stop: &CancellationToken) {
        let client: &dyn ContainerInventoryPort = match self {
            Self::Direct(c) => c,
            Self::Edge(c) => c,
        };
        assert_eq!(client.list_containers(stop).await.unwrap().len(), 24);
    }

    async fn observe(&self, stop: &CancellationToken) {
        let client: &dyn PlatformInfoPort = match self {
            Self::Direct(c) => c,
            Self::Edge(c) => c,
        };
        client.get_info(stop).await.unwrap();
    }

    async fn event(&self, stop: &CancellationToken) {
        match self {
            Self::Direct(client) => {
                let mut events = client.stream_daemon_events(stop).await.unwrap();
                events.next().await.unwrap().unwrap();
            }
            Self::Edge(client) => {
                let mut events = client
                    .session
                    .command(
                        Kind::PlatformDaemonEventsStream,
                        vec![],
                        Duration::from_secs(10),
                        true,
                    )
                    .unwrap();
                let data = events.next(stop).await.unwrap().unwrap();
                assert!(
                    DaemonEventResponse::decode(data.as_slice())
                        .unwrap()
                        .kind
                        .is_some()
                );
            }
        }
    }
}

pub(super) async fn probes(platforms: &[Client]) {
    let stop = CancellationToken::new();
    stream::iter(platforms)
        .for_each_concurrent(4, |c| c.health(&stop))
        .await;
}

pub(super) async fn cold(clients: &[Client]) {
    let stop = CancellationToken::new();
    let (pool, platforms) = clients.split_last().unwrap();
    probes(platforms).await;
    pool.host(&stop).await;
}

pub(super) async fn inventory(client: &Client) {
    let stop = CancellationToken::new();
    stream::iter(0..1024)
        .for_each_concurrent(8, |_| client.inventory(&stop))
        .await;
}

// Each timed sample covers a complete concurrent refresh, including opening
// and consuming a real Docker event stream. Host checks run alongside it.
pub(super) async fn mixed(clients: &[Client], rounds: usize) -> Vec<u128> {
    let stop = CancellationToken::new();
    let (pool, platforms) = clients.split_last().unwrap();
    let refresh = stream::iter(platforms.iter().cycle().take(platforms.len() * rounds))
        .map(|c| async {
            let at = Instant::now();
            tokio::join!(
                c.health(&stop),
                c.inventory(&stop),
                c.observe(&stop),
                c.event(&stop)
            );
            at.elapsed().as_micros()
        })
        .buffer_unordered(4.min(platforms.len()))
        .collect::<Vec<_>>();
    let hosts = async {
        for _ in 0..20 {
            // The first step of backup data admission, plus pool availability.
            tokio::join!(platforms[0].host(&stop), pool.host(&stop));
        }
    };
    let (mut times, ()) = tokio::join!(refresh, hosts);
    times.sort_unstable();
    times
}

pub(super) async fn reconnect(clients: &[Client]) {
    let stop = CancellationToken::new();
    let (pool, platforms) = clients.split_last().unwrap();
    stream::iter(platforms)
        .for_each_concurrent(4, |c| c.inventory(&stop))
        .await;
    pool.host(&stop).await;
}
