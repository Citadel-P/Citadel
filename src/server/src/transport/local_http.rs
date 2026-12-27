use crate::config::{Config, TransportConfig, TransportMode};
use axum::http::{
    HeaderMap,
    header::{HOST, ORIGIN},
    uri::Authority,
};
use citadel_docker::client::DockerClient;
use std::net::IpAddr;

pub struct DockerLoopback {
    docker: DockerClient,
    listen_port: u16,
    public_port: u16,
}

impl DockerLoopback {
    pub fn new(config: &Config, docker: DockerClient) -> Option<Self> {
        Some(Self {
            docker,
            listen_port: config.listen_address.port(),
            public_port: loopback_port(&config.transport)?,
        })
    }

    pub(crate) async fn allows(&self, headers: &HeaderMap, peer: IpAddr) -> bool {
        if !local_request(headers, self.public_port) {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                self.docker
                    .is_loopback_publication(self.listen_port, self.public_port, peer),
            )
            .await
            .unwrap_or(false)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (&self.docker, self.listen_port, peer);
            false
        }
    }
}

fn loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn loopback_port(transport: &TransportConfig) -> Option<u16> {
    let url = &transport.public_url;
    if transport.mode != TransportMode::Disabled
        || url.scheme() != "http"
        || !loopback_host(url.host_str()?)
    {
        return None;
    }
    url.port_or_known_default()
}

fn local_authority(headers: &HeaderMap, public_port: u16) -> Option<Authority> {
    let mut hosts = headers.get_all(HOST).iter();
    let host = hosts.next()?.to_str().ok()?.parse::<Authority>().ok()?;
    if hosts.next().is_some()
        || !loopback_host(host.host())
        || host.as_str().contains('@')
        || !(host.port_u16() == Some(public_port)
            || public_port == 80 && host.as_str() == host.host())
    {
        return None;
    }
    Some(host)
}

// Browsers send Origin on a same-origin POST even when the preceding GET
// omitted it. A loopback alias must match the request itself. This does
// not grant CORS access or establish that the socket peer is local.
pub(super) fn same_loopback_origin(transport: &TransportConfig, headers: &HeaderMap) -> bool {
    let Some(port) = loopback_port(transport) else {
        return false;
    };
    let Some(host) = local_authority(headers, port) else {
        return false;
    };
    let mut origins = headers.get_all(ORIGIN).iter();
    let Some(origin) = origins.next().and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let expected = if port == 80 {
        format!("http://{}", host.host())
    } else {
        format!("http://{}:{port}", host.host())
    };
    origins.next().is_none()
        && !super::has_forwarding_headers(headers)
        && origin.eq_ignore_ascii_case(&expected)
}

// Origin authorization is also enforced by security_middleware. Local
// development may serve the UI on a different loopback port from Core.
fn local_request(headers: &HeaderMap, public_port: u16) -> bool {
    if local_authority(headers, public_port).is_none() {
        return false;
    }
    let mut origins = headers.get_all(ORIGIN).iter();
    let Some(origin) = origins.next() else {
        return true;
    };
    origins.next().is_none()
        && origin
            .to_str()
            .ok()
            .and_then(|s| url::Url::parse(s).ok())
            .is_some_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.host_str().is_some_and(loopback_host)
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_request_checks_host_port_and_browser_origin() {
        let mut headers = HeaderMap::new();
        assert!(!local_request(&headers, 8000));
        headers.insert(HOST, "localhost:8000".parse().unwrap());
        assert!(local_request(&headers, 8000));
        assert!(!local_request(&headers, 18000));
        headers.insert(ORIGIN, "http://127.0.0.1:5173".parse().unwrap());
        headers.insert(HOST, "[::1]:8000".parse().unwrap());
        assert!(local_request(&headers, 8000));
        headers.insert(HOST, "172.18.0.1:8000".parse().unwrap());
        assert!(!local_request(&headers, 8000));
        headers.insert(HOST, "localhost".parse().unwrap());
        assert!(local_request(&headers, 80));
        headers.insert(ORIGIN, "http://example.test".parse().unwrap());
        assert!(!local_request(&headers, 80));
        headers.remove(ORIGIN);
        headers.append(HOST, "localhost".parse().unwrap());
        assert!(!local_request(&headers, 80));
    }
}
