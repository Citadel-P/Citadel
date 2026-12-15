use super::*;
use axum::{Json, Router, http::StatusCode, routing::get};
use citadel_platforms::{RuntimeErrorKind, resource_mutations::delete_volumes};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn volume_removal_requires_confirmed_absence_and_shares_batch_mounts() {
    let path = temp_socket();
    let scans = Arc::new(AtomicUsize::new(0));
    let inventories = Arc::new(AtomicUsize::new(0));
    let missing_reads = Arc::new(AtomicUsize::new(0));
    let deletes = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/version", get(|| async { Json(json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }))
        .route("/v1.49/volumes", get(|| async {
            Json(json!({"Volumes":[{"Name":"a"},{"Name":"b"},{"Name":"db"}]}))
        }))
        .route("/v1.49/volumes/{name}", get({
            let missing_reads = missing_reads.clone();
            move |axum::extract::Path(name): axum::extract::Path<String>| {
                let result = if name.starts_with("gone-") {
                    missing_reads.fetch_add(1, Ordering::Relaxed);
                    Err(StatusCode::NOT_FOUND)
                } else {
                    Ok(Json(json!({"Name":name})))
                };
                async move { result }
            }
        }).delete({
            let deletes = deletes.clone();
            move || {
                deletes.fetch_add(1, Ordering::Relaxed);
                async { StatusCode::NO_CONTENT }
            }
        }))
        .route("/v1.49/system/df", get({
            let scans = scans.clone();
            move || {
                let first = scans.fetch_add(1, Ordering::Relaxed) == 0;
                async move {
                    if first {
                        return Err(StatusCode::NOT_FOUND);
                    }
                    Ok(Json(json!({"Volumes":[
                        {"Name":"a","UsageData":{"Size":128,"RefCount":-1}},
                        {"Name":"db","UsageData":{"Size":64,"RefCount":0}}
                    ]})))
                }
            }
        }))
        .route("/v1.49/containers/json", get({
            let inventories = inventories.clone();
            move || {
                inventories.fetch_add(1, Ordering::Relaxed);
                async {
                    Json(json!([{"Id":"postgres","State":"exited","Mounts":[{"Type":"volume","Name":"db"}]}]))
                }
            }
        }));
    let listener = UnixListener::bind(&path).unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = DockerClient::new(&path, Duration::from_secs(3)).unwrap();
    let cancel = CancellationToken::new();

    // The volume exists. A 404 from /system/df must not publish a removal.
    let error = delete_volumes(&client, &["a".into()], true, &cancel, |_| {
        panic!("false removal")
    })
    .await
    .unwrap_err();
    assert_eq!(error.kind, RuntimeErrorKind::Conflict);
    assert_eq!(deletes.load(Ordering::Relaxed), 0);

    // A stopped container mounts db even though the earlier disk scan
    // reported zero references. The entire batch must be rejected.
    let before = inventories.load(Ordering::Relaxed);
    for last in ["db", "b"] {
        let names = ["a".into(), last.into()];
        let result = delete_volumes(&client, &names, true, &cancel, |_| {}).await;
        if last == "db" {
            assert!(result.unwrap_err().message.contains("in use"));
            assert_eq!(deletes.load(Ordering::Relaxed), 0);
        } else {
            result.unwrap();
            assert_eq!(deletes.load(Ordering::Relaxed), 2);
        }
    }
    assert_eq!(scans.load(Ordering::Relaxed), 3);
    assert_eq!(inventories.load(Ordering::Relaxed) - before, 2);

    // Missing batch entries need only one metadata read each.
    let mut names: Vec<_> = (0..10).map(|i| format!("gone-{i}")).collect();
    names.push("a".into());
    delete_volumes(&client, &names, true, &cancel, |_| {})
        .await
        .unwrap();
    assert_eq!(missing_reads.load(Ordering::Relaxed), 10);
    assert_eq!(scans.load(Ordering::Relaxed), 4);
    assert_eq!(inventories.load(Ordering::Relaxed) - before, 3);
    assert_eq!(deletes.load(Ordering::Relaxed), 3);
    server.abort();
    let _ = server.await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn volume_reference_counts_require_complete_mounts_and_count_containers_once() {
    let path = temp_socket();
    let reads = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/version", get(|| async { Json(json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }))
        .route("/v1.49/volumes", get(|| async {
            Json(json!({"Volumes":[
                {"Name":"data"}, {"Name":"empty"}, {"Name":"reported"},
                {"Name":"inline","UsageData":{"size":512,"refCount":0}}
            ]}))
        }))
        .route("/v1.49/system/df", get(|| async {
            Json(json!({"Volumes":[
                {"Name":"data","UsageData":{"Size":128,"RefCount":-1}},
                {"Name":"empty","UsageData":{"RefCount":0}},
                {"Name":"reported","UsageData":{"size":256,"refCount":1}}
            ]}))
        }))
        .route("/v1.49/containers/json", get(move || {
            let read = reads.fetch_add(1, Ordering::Relaxed);
            async move {
                Json(match read {
                    0 => json!([{"Id":"web"}]),
                    1 => json!([{"Id":"web","Mounts":[{"Type":"volume"}]}]),
                    2 => json!([{"Id":"other"},{"Id":"web","Mounts":[{"Type":"volume","Name":"data"}]}]),
                    _ => json!([
                        {"Id":"web","Mounts":[{"Type":"volume","Name":"data"},{"Type":"volume","Name":"data"}]},
                        {"Id":"worker","State":"exited","Mounts":[{"Type":"volume","Name":"data"}]}
                    ])
                })
            }
        }));
    let listener = UnixListener::bind(&path).unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = DockerClient::new(&path, Duration::from_secs(3)).unwrap();
    for (expected, empty) in [(-1, -1), (-1, -1), (1, -1), (2, 0)] {
        let volumes = client.list_volumes().await.unwrap();
        assert_eq!(
            volumes[2].usage_data,
            Some(json!({"Size":256,"RefCount":1}))
        );
        assert_eq!(
            volumes[3].usage_data,
            Some(json!({"Size":512,"RefCount":empty}))
        );
        assert_eq!(
            volumes[1].usage_data,
            Some(json!({"Size":-1,"RefCount":empty}))
        );
        assert_eq!(
            volumes[0].usage_data,
            Some(json!({"Size":128, "RefCount":expected}))
        );
    }
    server.abort();
    let _ = server.await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn incomplete_volume_mounts_use_one_filtered_lookup_for_the_entire_batch() {
    use axum::http::Uri;
    let path = temp_socket();
    let scans = Arc::new(AtomicUsize::new(0));
    let inventories = Arc::new(AtomicUsize::new(0));
    let filtered = Arc::new(AtomicUsize::new(0));
    let deletes = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/version", get(|| async { Json(json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }))
        .route("/v1.49/volumes", get({
            let filtered = filtered.clone();
            move |uri: Uri| {
                let mut volumes = vec![
                    json!({"Name":"a"}), json!({"Name":"b"}), json!({"Name":"c"}),
                    json!({"Name":"d","UsageData":{"size":512,"refCount":0}}),
                    json!({"Name":"e"}),
                ];
                if let Some(query) = uri.query() {
                    let filters = url::form_urlencoded::parse(query.as_bytes())
                        .find(|(key,_)| key == "filters").unwrap().1;
                    assert_eq!(serde_json::from_str::<serde_json::Value>(&filters).unwrap(), json!({"dangling":["true"]}));
                    // Neither spelling of a zero count proves the volume is free.
                    match filtered.fetch_add(1, Ordering::Relaxed) {
                        0 => volumes.retain(|v| v["Name"] != "e"),
                        1 => volumes.retain(|v| v["Name"] != "d"),
                        _ => {}
                    }
                }
                async move { Json(json!({"Volumes":volumes})) }
            }
        }))
        .route("/v1.49/volumes/{name}", axum::routing::delete({
            let deletes = deletes.clone();
            move || {
                deletes.fetch_add(1, Ordering::Relaxed);
                async { StatusCode::NO_CONTENT }
            }
        }))
        .route("/v1.49/system/df", get({
            let scans = scans.clone();
            move || {
                scans.fetch_add(1, Ordering::Relaxed);
                // A zero count cannot overrule the filtered lookup when mounts are incomplete.
                async { Json(json!({"Volumes":[{"Name":"e","UsageData":{"Size":1024,"RefCount":0}}]})) }
            }
        }))
        .route("/v1.49/containers/json", get({
            let inventories = inventories.clone();
            move || {
                inventories.fetch_add(1, Ordering::Relaxed);
                async { Json(json!([{"Id":"other","State":"running"}])) }
            }
        }));
    let listener = UnixListener::bind(&path).unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = DockerClient::new(&path, Duration::from_secs(3)).unwrap();
    let names = ["a", "b", "c", "d", "e"].map(String::from);
    for attempt in 1..=3 {
        let result = delete_volumes(&client, &names, true, &CancellationToken::new(), |_| {}).await;
        if attempt < 3 {
            assert_eq!(result.unwrap_err().kind, RuntimeErrorKind::Conflict);
            assert_eq!(deletes.load(Ordering::Relaxed), 0);
        } else {
            result.unwrap();
            assert_eq!(deletes.load(Ordering::Relaxed), names.len());
        }
        for count in [&scans, &inventories, &filtered] {
            assert_eq!(count.load(Ordering::Relaxed), attempt);
        }
    }
    server.abort();
    let _ = server.await;
    std::fs::remove_file(path).unwrap();
}
