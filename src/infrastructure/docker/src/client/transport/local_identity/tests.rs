use super::{connection::Responder, inventory::exchange};
use crate::client::{DockerClient, DockerEndpoint};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
};

async fn serve(socket: UnixListener, id: &str, root_changes: bool, partial: bool) -> Vec<String> {
    let mut count = 0;
    respond(socket,|route|{
        match route.split('?').next().unwrap(){
            "/version"=>serde_json::json!({"ApiVersion":"1.53","MinAPIVersion":"1.41"}),
            "/v1.49/info"=>{
                count+=1;
                let root=if count>1 && root_changes{"/different"}else{"/var/lib/docker"};
                serde_json::json!({"ID":id,"OSType":"linux","Swarm":{"LocalNodeState":"inactive","ControlAvailable":false},"DockerRootDir":root})
            }
            "/v1.49/volumes" if partial =>serde_json::json!({"Volumes":[],"Warnings":["incomplete"]}),
            "/v1.49/volumes"=>serde_json::json!({"Volumes":[]}),
            "/v1.49/containers/json"|"/v1.49/networks"=>serde_json::json!([]),
            other=>panic!("unexpected {other}"),
        }
    }).await
}

async fn respond(
    socket: UnixListener,
    mut body: impl FnMut(&str) -> serde_json::Value,
) -> Vec<String> {
    let (stream, _) = socket.accept().await.unwrap();
    let mut stream = BufReader::new(stream);
    let mut calls = Vec::new();
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.unwrap_or_default() == 0 {
            break;
        }
        let mut parts = line.split_whitespace();
        assert_eq!(
            parts.next(),
            Some("GET"),
            "admission attempted an Engine mutation"
        );
        let route = parts.next().unwrap().to_string();
        loop {
            line.clear();
            if stream.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                break;
            }
        }
        let body = body(&route).to_string();
        calls.push(route);
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        if stream.write_all(response.as_bytes()).await.is_err() {
            break;
        }
    }
    calls
}

#[tokio::test]
async fn live_mounts_require_every_consumer_to_report_a_read_only_bind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("docker.sock");
    let socket = UnixListener::bind(&path).unwrap();
    let (result, _) = tokio::join!(
        exchange(&path, "A", None, false, None, Responder::fixture),
        respond(socket, |route| match route {
            "/version" => serde_json::json!({"ApiVersion":"1.53","MinAPIVersion":"1.41"}),
            "/v1.49/info" =>
                serde_json::json!({"ID":"A","OSType":"linux","Swarm":{"LocalNodeState":"inactive","ControlAvailable":false},"DockerRootDir":"/var/lib/docker"}),
            "/v1.49/containers/json?all=true" => serde_json::json!([
                {"Id":"a".repeat(64),"Mounts":[
                    {"Type":"bind","Source":"/config","RW":false},
                    {"Type":"bind","Source":"/mixed","RW":true},
                    {"Type":"bind","Source":"/unknown"},
                    {"Type":"volume","Source":"/data","RW":false}
                ]},
                {"Id":"b".repeat(64),"Mounts":[{"Type":"bind","Source":"/mixed","RW":false}]}
            ]),
            _ => panic!("unexpected {route}"),
        })
    );
    let (daemon, _) = result.unwrap();
    assert_eq!(
        daemon.live,
        [
            ("/config".into(), true),
            ("/mixed".into(), false),
            ("/unknown".into(), false),
            ("/data".into(), false)
        ]
        .into()
    );
}

#[tokio::test]
async fn stale_pool_cannot_authenticate_a_new_socket_or_start_inventory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("docker.sock");
    let a = UnixListener::bind(&path).unwrap();
    let client = DockerClient::new(&path, Duration::from_secs(2)).unwrap();
    let operation = async {
        assert_eq!(client.info().await.unwrap().id, "A");
        std::fs::rename(&path, dir.path().join("previous.sock")).unwrap();
        let b = UnixListener::bind(&path).unwrap();
        assert_eq!(client.info().await.unwrap().id, "A");
        let (result, calls) = tokio::join!(
            exchange(&path, "A", Some("photos"), false, None, Responder::fixture),
            serve(b, "B", false, false)
        );
        assert!(result.is_err());
        assert_eq!(calls, ["/version", "/v1.49/info"]);
        drop(client);
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(serve(a, "A", false, false), operation)
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn changed_root_and_incomplete_inventory_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    for inspect in [false, true] {
        for (change, partial) in [(false, false), (true, false), (false, true)] {
            let path = dir
                .path()
                .join(format!("{inspect}-{change}-{partial}.sock"));
            let socket = UnixListener::bind(&path).unwrap();
            let (result, calls) = tokio::join!(
                exchange(
                    &path,
                    "A",
                    Some("photos"),
                    inspect,
                    None,
                    Responder::fixture
                ),
                serve(socket, "A", change, partial)
            );
            assert_eq!(result.is_ok(), !change && !partial);
            if let Ok((daemon, empty)) = result {
                assert!(empty);
                assert_eq!(daemon.project.is_some(), inspect);
            }
            for path in ["containers/json?all=true&", "networks?", "volumes?"] {
                let prefix = format!("/v1.49/{path}filters=");
                assert_eq!(calls.iter().filter(|r| r.starts_with(&prefix)).count(), 1);
            }
        }
    }
}

#[tokio::test]
async fn unrelated_socket_cannot_pass_by_replying_like_docker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unrelated.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let endpoint = DockerEndpoint::Unix(path);
    let (result, calls) = tokio::join!(
        endpoint.verify_local_daemon("A", None, false, None),
        serve(listener, "A", false, false)
    );
    assert!(result.is_err());
    assert_eq!(calls, ["/version"]);
}

// No unsafe project is launched. The fixture accepts only inventory GETs.
// A label filter cannot establish that a resource is private to this project.
#[tokio::test]
async fn c8b_storage_and_foreign_endpoint_vetoes_precede_image_access() {
    use serde_json::json;
    let temp = tempfile::tempdir().unwrap();
    let mut expected:citadel_stacks::host::HostModel=serde_json::from_value(json!({
        "version":"5.6.1","executable":"pinned","digest":vec![1;32],"cli":"config",
        "services":{
            "web":{"image":"web:test","replicas":1,"config_hash":"new"},
            "worker":{"image":"web:test","replicas":1,"config_hash":"worker"}
        },
        "networks":{"photos_default":{"key":"default","internal":false,"ipv6":false,"attachable":false}},
        "volumes":{"photos_state":"state"}
    })).unwrap();
    for case in [
        "clean",
        "driver",
        "peer",
        "duplicate",
        "shared",
        "collision",
        "stopped",
        "inherited",
        "foreign-image",
        "wrong-platform",
    ] {
        expected.services.get_mut("worker").unwrap().platform =
            (case == "wrong-platform").then(|| "linux/arm64".into());
        let path = temp.path().join(case);
        let socket = UnixListener::bind(&path).unwrap();
        let reply = |route: &str| {
            let id = "a".repeat(64);
            let foreign = "b".repeat(64);
            let filtered = route.contains("filters=");
            match route.split('?').next().unwrap() {
                "/version" => json!({"ApiVersion":"1.53","MinAPIVersion":"1.41"}),
                "/v1.49/info" => {
                    json!({"ID":"A","OSType":"linux","Swarm":{"LocalNodeState":"inactive","ControlAvailable":false},"DockerRootDir":"/var/lib/docker"})
                }
                "/v1.49/volumes" => json!({"Volumes":[{"Name":"photos_state"}]}),
                "/v1.49/volumes/photos_state" => json!({
                    "Name":"photos_state","Driver":"local","Scope":"local","CreatedAt":"2026-01-01T00:00:00Z",
                    "Mountpoint":"/var/lib/docker/volumes/photos_state/_data",
                    "Labels":{"com.docker.compose.project":"photos","com.docker.compose.volume":"state"},
                    "Options":if case=="driver"{json!({"device":"/untrusted","o":"bind"})}else{json!(null)}
                }),
                "/v1.49/networks" if !filtered && case == "duplicate" => {
                    json!([{"Id":id,"Name":"photos_default"},{"Id":foreign,"Name":"photos_default"}])
                }
                "/v1.49/networks" => json!([{"Id":id,"Name":"photos_default"}]),
                name if name == format!("/v1.49/networks/{id}") => json!({
                    "Name":"photos_default","Id":id,"Driver":"bridge","Scope":"local",
                    "Labels":{"com.docker.compose.project":"photos","com.docker.compose.network":"default"},
                    "Internal":false,"EnableIPv6":false,"Attachable":false,
                    "Containers":if case=="peer"{json!({foreign:{}})}else{json!({})}
                }),
                "/v1.49/containers/json" if filtered => json!([]),
                "/v1.49/containers/json" => json!([{
                    "Id":foreign,"Labels":{},"Names":[if case=="collision"{"/photos-web-1"}else{"/other"}],
                    "State":"exited","Mounts":if case=="shared"{json!([{"Name":"photos_state","Type":"volume","Source":"/var/lib/docker/volumes/photos_state/_data"}])}else{json!([])},
                    "NetworkSettings":{"Networks":if case=="stopped"{json!({"photos_default":{}})}else{json!({})}}
                }]),
                "/v1.49/images/web:test/json" => json!({
                    "Id":format!("sha256:{id}"),"Architecture":"amd64","Os":"linux",
                    "Config":{"Volumes":if case=="inherited"{json!({"/changed":{}})}else{json!(null)},
                        "Labels":if case=="foreign-image"{json!({"com.citadel.owner":"foreign"})}else{json!({})}}
                }),
                _ => panic!("unplanned Engine route {route}"),
            }
        };
        let (result, calls) = tokio::join!(
            exchange(
                &path,
                "A",
                Some("photos"),
                true,
                Some((&expected, None)),
                Responder::fixture
            ),
            respond(socket, reply)
        );
        assert_eq!(result.is_ok(), case == "clean", "{case} {calls:?}");
        if let Ok((daemon, empty)) = result {
            assert!(!empty, "a project can own storage without containers");
            let images = daemon.project.unwrap().images;
            assert_eq!(images["web"], images["worker"]);
        }
        assert_eq!(
            calls.iter().filter(|r| r.contains("/images/")).count(),
            match case {
                "clean" | "inherited" | "foreign-image" => 1,
                "wrong-platform" => 2,
                _ => 0,
            },
            "{case}"
        );
    }
}
