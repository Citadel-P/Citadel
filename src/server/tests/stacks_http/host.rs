use super::*;
use citadel_platforms::edge_management::IngressTransport;
use citadel_stacks::host::{
    Capture, DirectoryPage, HostRuntime, HostSpec, Input, SourceResult, Target,
};

impl HostRuntime for CompletingStackRuntime {
    fn observe<'a>(
        &'a self,
        _: &'a Target,
        _: Capture,
        _: CancellationToken,
    ) -> SourceResult<'a, citadel_stacks::host::SourceState> {
        panic!("HTTP review must never run the periodic worker")
    }
    fn roots<'a>(&'a self, _: &'a Target, _: CancellationToken) -> SourceResult<'a, Vec<String>> {
        Box::pin(async { Ok(vec!["apps".into()]) })
    }

    fn discover<'a>(
        &'a self,
        _: &'a Target,
        _: &'a str,
        _: CancellationToken,
    ) -> SourceResult<'a, DirectoryPage> {
        Box::pin(async {
            Ok(DirectoryPage {
                candidates: vec![],
                incomplete: false,
            })
        })
    }

    fn capture<'a>(
        &'a self,
        _: &'a Target,
        selection: &'a HostSpec,
        require_empty: bool,
        _: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        Box::pin(async move {
            Ok(Capture {
                verified_project_mapping: None,
                binds: vec![citadel_stacks::host::BindEvidence {
                    service: "web".into(),
                    target: "/data".into(),
                    source: if require_empty {
                        "private-original"
                    } else {
                        "private-changed"
                    }
                    .into(),
                    directory: true,
                    read_only: false,
                    creation: Some(true),
                    identities: vec!["private-identity".into()],
                    effective: true,
                }],
                selection: selection.clone(),
                tree: "project".into(),
                mapping: "root".into(),
                inputs: vec![Input {
                    optional: false,
                    role: "compose".into(),
                    path: selection.compose_paths[0].clone(),
                    identity: "1:2".into(),
                    contents: Some("private-canary".into()),
                }],
            })
        })
    }
}

async fn post(
    app: &Router,
    principal: &ActorPrincipal,
    path: &str,
    body: Value,
    script: bool,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("Content-Type", "application/json")
        .header("Authorization", "Bearer fixture")
        .extension(principal.clone())
        .extension(IngressTransport::Tls {
            version: "TLSv1.3",
            cipher: None,
            key_exchange: None,
        })
        .body(Body::from(body.to_string()))
        .unwrap();
    if script {
        request
            .extensions_mut()
            .insert(citadel_stacks::StackCaller::Action {
                actor: principal.actor_id,
                run: Uuid::now_v7(),
            });
    }
    app.clone().oneshot(request).await.unwrap()
}

pub(super) async fn verify(
    app: &Router,
    pool: &sqlx::PgPool,
    admin: &ActorPrincipal,
    runtime: &CompletingStackRuntime,
) {
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',1,0,1,$3,0,$4,'Online',0)")
        .bind(platform).bind(format!("host-{platform}")).bind(format!("platform-{platform}"))
        .bind(json!({"$type":"Docker","daemonId":platform})).execute(pool).await.unwrap();
    let route = format!("/api/v1/platforms/{platform}/host-stack-projects");
    let selection = json!({"$type":"Host","projectName":"family_photos","rootId":"apps","projectDirectory":"photos","composePaths":["deploy/compose.yaml"],"workingDirectory":".","envMode":"Default"});
    let review = json!({"rootId":"apps","selection":selection});
    assert_eq!(
        request(
            app,
            Method::POST,
            &route,
            Some(admin.clone()),
            Some(review.clone())
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(app, admin, &route, review.clone(), true)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let response = post(app, admin, &route, review, false).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let preview = response_json(response).await;
    let input = json!({"name":format!("files-{platform}"),"platformId":platform,"spec":selection,"stackSource":"Host","hostReviewId":preview["linkReviewId"]});
    assert_eq!(
        post(app, admin, "/api/v1/stacks", input.clone(), true)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let response = post(app, admin, "/api/v1/stacks", input, false).await;
    let status = response.status();
    let created = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["spec"], json!({"$type":"Host"}));
    assert_eq!(created["capabilities"]["canApply"], false);
    assert_eq!(created["capabilities"]["canDelete"], false);
    assert_eq!(created["capabilities"]["canUnmanage"], true);
    assert_eq!(created["capabilities"]["canReviewHostSource"], true);
    assert_eq!(created["capabilities"]["canViewReleases"], false);
    let id = created["id"].as_str().unwrap();
    let response = post(
        app,
        admin,
        &format!("/api/v1/stacks/{id}/host-source/review"),
        json!({}),
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let comparison = response_json(response).await;
    assert_eq!(comparison["selection"]["projectDirectory"], "photos");
    assert_eq!(comparison["selection"]["workingDirectory"], ".");
    assert_eq!(
        comparison["selection"]["composePaths"],
        json!(["deploy/compose.yaml"])
    );
    assert_eq!(comparison["changedFiles"], json!([]));
    assert_eq!(comparison["bindSourcesChanged"], false);
    assert_eq!(
        comparison["bindChanges"],
        json!([{"service":"web","target":"/data","kind":"SourceChanged"}])
    );
    assert!(!comparison.to_string().contains("private-"));
    assert!(!preview.to_string().contains("private-"));
    assert!(!comparison.to_string().contains("private-canary"));
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
    let response = post(
        app,
        admin,
        &format!("/api/v1/stacks/{id}/unmanage"),
        json!({"rowVersion":created["rowVersion"],"projectName":"family_photos"}),
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(runtime.delete_calls.load(Ordering::SeqCst), 0);
    assert!(runtime.apply_calls.lock().unwrap().is_empty());
}
