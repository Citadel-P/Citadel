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
    let deletes = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/version", get(|| async { Json(json!({"ApiVersion":"1.49","MinAPIVersion":"1.41"})) }))
        .route("/v1.49/volumes", get(|| async {
            Json(json!({"Volumes":[{"Name":"a"},{"Name":"b"},{"Name":"db"}]}))
        }))
        .route("/v1.49/volumes/{name}", get(|axum::extract::Path(name): axum::extract::Path<String>| async move {
            Json(json!({"Name":name}))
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
                        {"Name":"db","UsageData":{"Size":64,"RefCount":-1}}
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
        .route("/v1.49/volumes", get(|| async { Json(json!({"Volumes":[{"Name":"data"}]})) }))
        .route("/v1.49/system/df", get(|| async {
            Json(json!({"Volumes":[{"Name":"data","UsageData":{"Size":128,"RefCount":-1}}]}))
        }))
        .route("/v1.49/containers/json", get(move || {
            let read = reads.fetch_add(1, Ordering::Relaxed);
            async move {
                Json(match read {
                    0 => json!([{"Id":"web"}]),
                    1 => json!([{"Id":"web","Mounts":[{"Type":"volume"}]}]),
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
    for expected in [-1, -1, 2] {
        let volumes = client.list_volumes().await.unwrap();
        assert_eq!(
            volumes[0].usage_data,
            Some(json!({"Size":128, "RefCount":expected}))
        );
    }
    server.abort();
    let _ = server.await;
    std::fs::remove_file(path).unwrap();
}
