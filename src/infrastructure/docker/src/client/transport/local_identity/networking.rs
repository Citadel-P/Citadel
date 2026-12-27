//! Compare configured ports and aliases with the private Compose render.
//! Engine-assigned addresses and ephemeral ports are observations, while
//! the requested host address, port and container destination are fixed.
use super::super::DockerError;
use super::inventory::rejected;
use super::project::field;
use serde_json::Value;
use std::collections::BTreeSet;
use std::net::IpAddr;

type Result<T> = std::result::Result<T, DockerError>;

fn ports(raw: &Value, service: &Value, image: &Value) -> Result<()> {
    let host = &raw["HostConfig"];
    if host["PublishAllPorts"] != false {
        return Err(rejected());
    }
    let mut exposed = image["ExposedPorts"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, _)| key.to_owned())
        .collect::<BTreeSet<_>>();
    for port in service["expose"].as_array().into_iter().flatten() {
        let value = port.as_str().ok_or_else(rejected)?;
        let (range, protocol) = value.split_once('/').unwrap_or((value, "tcp"));
        let (start, end) = range.split_once('-').unwrap_or((range, range));
        let parse = |v: &str| v.parse::<u16>().map_err(|_| rejected());
        let (start, end) = (parse(start)?, parse(end)?);
        if start == 0 || end < start || end - start > 4096 {
            return Err(rejected());
        }
        for number in start..=end {
            exposed.insert(format!("{number}/{protocol}"));
        }
    }
    let mut wanted = Vec::new();
    for spec in service["ports"].as_array().into_iter().flatten() {
        let target = spec["target"]
            .as_u64()
            .filter(|n| (1..=65535).contains(n))
            .ok_or_else(rejected)?;
        let key = format!("{target}/{}", spec["protocol"].as_str().unwrap_or("tcp"));
        exposed.insert(key.clone());
        wanted.push((
            key,
            spec["host_ip"].as_str().unwrap_or(""),
            spec["published"].as_str().unwrap_or(""),
        ));
    }
    let mut observed = Vec::new();
    for (key, bindings) in host["PortBindings"].as_object().into_iter().flatten() {
        for binding in bindings.as_array().ok_or_else(rejected)? {
            observed.push((
                key.clone(),
                binding["HostIp"].as_str().ok_or_else(rejected)?,
                binding["HostPort"].as_str().ok_or_else(rejected)?,
            ));
        }
    }
    observed.sort();
    wanted.sort();
    let actual = raw["Config"]["ExposedPorts"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, _)| key.to_owned())
        .collect::<BTreeSet<_>>();
    if observed != wanted || exposed != actual {
        return Err(rejected());
    }
    Ok(())
}

pub(super) fn verify(
    raw: &Value,
    name: &str,
    replica: i32,
    service: &Value,
    model: &Value,
    image: &Value,
) -> Result<()> {
    let generated = format!("{}-{name}-{replica}", field(model, "name")?);
    if replica < 1 || raw["Name"] != format!("/{generated}") {
        return Err(rejected());
    }
    ports(raw, service, image)?;
    let networks = raw["NetworkSettings"]["Networks"]
        .as_object()
        .ok_or_else(rejected)?;
    let mode = field(&raw["HostConfig"], "NetworkMode")?;
    if service["network_mode"] == "none" {
        if mode != "none" || networks.len() != 1 || !networks.contains_key("none") {
            return Err(rejected());
        }
        return Ok(());
    }
    let wanted = service["networks"].as_object().ok_or_else(rejected)?;
    if networks.len() != wanted.len() || !networks.contains_key(mode) {
        return Err(rejected());
    }
    for (key, settings) in wanted {
        let network = field(&model["networks"][key], "name")?;
        let actual = networks.get(network).ok_or_else(rejected)?;
        // Compose 5.6.1 supplies an empty address configuration for
        // endpoints with aliases. An explicit address is never equivalent.
        if !(actual["IPAMConfig"].is_null()
            || actual["IPAMConfig"]
                .as_object()
                .is_some_and(|o| o.is_empty()))
            || !actual["DriverOpts"].is_null()
            || !actual["Links"].is_null()
        {
            return Err(rejected());
        }
        let mut aliases = BTreeSet::from([generated.clone(), name.into()]);
        for value in settings["aliases"].as_array().into_iter().flatten() {
            aliases.insert(value.as_str().ok_or_else(rejected)?.replace("$$", "$"));
        }
        let observed = actual["Aliases"]
            .as_array()
            .ok_or_else(rejected)?
            .iter()
            .map(|s| s.as_str().map(str::to_owned).ok_or_else(rejected))
            .collect::<Result<BTreeSet<_>>>()?;
        if aliases != observed {
            return Err(rejected());
        }
    }
    Ok(())
}

pub(super) fn matches_publication(
    container: &Value,
    id: &str,
    listen_port: u16,
    public_port: u16,
    peer: IpAddr,
) -> bool {
    if container["Id"] != id
        || container["State"]["Running"] != true
        || peer.is_unspecified()
        || peer.is_multicast()
    {
        return false;
    }
    let network = &container["NetworkSettings"];
    let Some(bindings) = network["Ports"][format!("{listen_port}/tcp")].as_array() else {
        return false;
    };
    let ip = |value: &Value| {
        value
            .as_str()?
            .parse::<IpAddr>()
            .ok()
            .map(|ip| ip.to_canonical())
    };
    let public_port = public_port.to_string();
    bindings
        .iter()
        .all(|binding| ip(&binding["HostIp"]).is_some_and(|host| host.is_loopback()))
        && bindings
            .iter()
            .any(|binding| binding["HostPort"] == public_port)
        && network["Networks"].as_object().is_some_and(|networks| {
            networks.values().any(|net| {
                ip(&net["Gateway"]) == Some(peer) || ip(&net["IPv6Gateway"]) == Some(peer)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn loopback_publication_requires_own_running_container_gateway_and_exclusive_bindings() {
        let mut container = json!({
            "Id":"core", "State":{"Running":true},
            "NetworkSettings":{
                "Ports":{"8000/tcp":[{"HostIp":"127.0.0.1","HostPort":"18000"}]},
                "Networks":{"default":{"Gateway":"172.18.0.1","IPAddress":"172.18.0.3"}}
            }
        });
        let peer = "172.18.0.1".parse().unwrap();
        let allows = |v: &Value| matches_publication(v, "core", 8000, 18000, peer);
        assert!(allows(&container));
        assert!(!matches_publication(&container, "other", 8000, 18000, peer));
        assert!(!matches_publication(&container, "core", 8001, 18000, peer));
        assert!(!matches_publication(&container, "core", 8000, 8000, peer));
        assert!(!matches_publication(
            &container,
            "core",
            8000,
            18000,
            "172.18.0.2".parse().unwrap()
        ));
        container["State"]["Running"] = json!(false);
        assert!(!allows(&container));
        container["State"]["Running"] = json!(true);
        container["NetworkSettings"]["Ports"]["8000/tcp"]
            .as_array_mut()
            .unwrap()
            .push(json!({"HostIp":"::1","HostPort":"18000"}));
        assert!(allows(&container));
        for binding in [
            json!("0.0.0.0"),
            json!("::"),
            json!("192.168.1.1"),
            Value::Null,
        ] {
            container["NetworkSettings"]["Ports"]["8000/tcp"][1]["HostIp"] = binding;
            assert!(!allows(&container));
        }
    }

    #[test]
    fn exact_aliases_peers_and_publish_rules_are_independent_of_the_service_hash() {
        let model = json!({"name":"site","networks":{"default":{"name":"site_default"}}});
        let service = json!({"networks":{"default":{"aliases":["files"]}},"ports":[{"target":81,"host_ip":"127.0.0.1","published":"8081"},{"target":82,"protocol":"udp"}],"expose":["90"]});
        let raw = json!({
            "Name":"/site-web-1",
            "NetworkSettings":{"Networks":{"site_default":{"Aliases":["site-web-1","web","files"]}}},
            "Config":{"ExposedPorts":{"81/tcp":{},"82/udp":{},"90/tcp":{}}},
            "HostConfig":{"PublishAllPorts":false,"NetworkMode":"site_default","PortBindings":{
                "81/tcp":[{"HostIp":"127.0.0.1","HostPort":"8081"}],
                "82/udp":[{"HostIp":"","HostPort":""}]
            }}
        });
        let check = |v: &Value| verify(v, "web", 1, &service, &model, &Value::Null);
        check(&raw).unwrap();
        let mut raw = raw;
        raw["NetworkSettings"]["Networks"]["site_default"]["IPAMConfig"] = json!({});
        check(&raw).unwrap();
        for (path, value) in [
            (
                "/NetworkSettings/Networks/site_default/IPAMConfig",
                json!({"IPv4Address":"10.0.0.3"}),
            ),
            (
                "/NetworkSettings/Networks/site_default/IPAMConfig",
                json!([]),
            ),
            (
                "/NetworkSettings/Networks/site_default/Aliases/2",
                json!("foreign"),
            ),
            (
                "/NetworkSettings/Networks",
                json!({"foreign":{"Aliases":["web"]}}),
            ),
            (
                "/HostConfig/PortBindings/81~1tcp/0/HostIp",
                json!("0.0.0.0"),
            ),
            ("/HostConfig/PortBindings/82~1udp/0/HostPort", json!("1000")),
            ("/HostConfig/PublishAllPorts", json!(true)),
            ("/Name", json!("/site-web-2")),
        ] {
            let mut changed = raw.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(check(&changed).is_err(), "{path}");
        }
    }
}
