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
    fn root_details<'a>(
        &'a self,
        _: &'a Target,
        _: CancellationToken,
    ) -> SourceResult<'a, Vec<citadel_stacks::host::HostRoot>> {
        Box::pin(async {
            Ok(vec![citadel_stacks::host::HostRoot {
                id: "apps".into(),
                can_render: false,
                writable: false,
            }])
        })
    }

    fn preview_file<'a>(
        &'a self,
        _: &'a Target,
        mut request: citadel_stacks::host::PreviewFile,
        _: CancellationToken,
    ) -> SourceResult<'a, citadel_stacks::host::FilePreview> {
        use citadel_stacks::host::{FilePreview, HostDirectory, ProjectFile, ProjectGrant};
        self.host_reads.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            assert_eq!(request.directory, "/opt/private-parent/photos");
            assert!(request.infer_name(["name: family_photos"].into_iter()));
            let directory = HostDirectory {
                preview_revision: Some(request.selection.preview_revision(["1:2", "1:3"])?),
                approval: request.approval,
                id: request.selection.root_id.clone(),
                path: request.directory,
                identity: Some("project".into()),
                project: vec![ProjectGrant {
                    path: "private-original".into(),
                    directory: true,
                    read_only: false,
                }],
            };
            Ok(FilePreview {
                selection: request.selection,
                directory: Some(directory),
                can_render: true,
                needs_name: false,
                services: vec!["web".into()],
                files: vec![
                    ProjectFile {
                        role: "compose".into(),
                        path: "compose.yaml".into(),
                        content: request.include_compose.then(|| "private-canary".into()),
                        read_only: true,
                        optional: false,
                        present: true,
                    },
                    ProjectFile {
                        role: "bind".into(),
                        path: "private-original".into(),
                        content: None,
                        read_only: false,
                        optional: false,
                        present: true,
                    },
                ],
            })
        })
    }

    fn read_input<'a>(
        &'a self,
        _: &'a Target,
        _: &'a HostSpec,
        input: &'a citadel_stacks::host::ProjectInput,
        _: CancellationToken,
    ) -> SourceResult<'a, Input> {
        self.host_reads.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            assert_eq!(input.path, ".env");
            assert_eq!(input.role, "project");
            Ok(Input {
                optional: true,
                role: input.role.clone(),
                path: input.path.clone(),
                identity: "1:3".into(),
                contents: Some("KEY=env-canary".into()),
            })
        })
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

    fn inspect_project<'a>(
        &'a self,
        target: &'a Target,
        selection: &'a HostSpec,
        inspection: citadel_stacks::host::ProjectInspection,
        cancel: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        assert!(inspection == citadel_stacks::host::ProjectInspection::Review);
        Box::pin(async move {
            let mut captured = self.capture(target, selection, false, cancel).await?;
            captured.project = Some(citadel_stacks::host::HostProject {
                boot: Uuid::from_u128(42),
                name: selection.project_name().to_owned(),
                storage_breaks: Default::default(),
                images: Default::default(),
                resources: [1; 32],
                continuity: [2; 32],
                volume_identity: None,
                instances: Default::default(),
            });
            Ok(captured)
        })
    }

    fn capture<'a>(
        &'a self,
        _: &'a Target,
        selection: &'a HostSpec,
        require_empty: bool,
        _: CancellationToken,
    ) -> SourceResult<'a, Capture> {
        self.host_reads.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            Ok(Capture {
                private_inputs: Default::default(),
                project: None,
                model: None,
                verified_project_mapping: None,
                binds: vec![citadel_stacks::host::BindEvidence {
                    object: None,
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
                inputs: vec![
                    Input {
                        optional: false,
                        role: "compose".into(),
                        path: selection.compose_paths[0].clone(),
                        identity: "1:2".into(),
                        contents: Some("private-canary".into()),
                    },
                    Input {
                        optional: true,
                        role: "project".into(),
                        path: ".env".into(),
                        identity: "1:3".into(),
                        contents: Some("KEY=env-canary".into()),
                    },
                ],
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
    host_request(app, principal, Method::POST, path, body, script).await
}

async fn host_request(
    app: &Router,
    principal: &ActorPrincipal,
    method: Method,
    path: &str,
    body: Value,
    script: bool,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("Content-Type", "application/json")
        .header("Authorization", "Bearer fixture")
        .extension(principal.clone())
        .extension(citadel_stacks::host::SourceSession {
            id: principal.subject_id,
            expires: chrono::Utc::now().timestamp() + 3600,
        })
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
    existing_name: &str,
) {
    sqlx::query("INSERT INTO refreshtokens(id,createdat,expiresat,userid) VALUES($1,now(),now()+interval '30 minutes',$1)")
        .bind(admin.subject_id).execute(pool).await.unwrap();
    let platform = Uuid::now_v7();
    sqlx::query("INSERT INTO platforms(id,address,connectortype,cpucount,imagecount,memtotal,name,networkcount,platformdescriptor,status,volumecount)
        VALUES($1,$2,'Local',1,0,1,$3,0,$4,'Online',0)")
        .bind(platform).bind(format!("host-{platform}")).bind(format!("platform-{platform}"))
        .bind(json!({"$type":"Docker","daemonId":platform})).execute(pool).await.unwrap();
    let route = format!("/api/v1/platforms/{platform}/host-stack-projects");
    // Abandoned selections are purged on the next load and review.
    sqlx::query(
        "WITH expired AS (
            INSERT INTO hoststackprojectpaths(id,platformid,daemonid,actorid,credentialid,sessionid,expiresat,directory)
            VALUES($1,$1,'old',uuidv7(),uuidv7(),uuidv7(),now()-interval '1 minute','{}')
            RETURNING id,platformid,actorid,credentialid,expiresat
         )
         INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,purpose,issuedat,expiresat,sealedevidence)
         SELECT id,actorid,credentialid,platformid,'Import',now()-interval '1 hour',expiresat,'expired' FROM expired",
    )
    .bind(platform)
    .execute(pool)
    .await
    .unwrap();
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
    // A user-scoped automation credential and an unattended principal
    // must not reach the executor even with a valid user session attached.
    for principal in [
        ActorPrincipal {
            credential_id: Some(Uuid::now_v7()),
            ..admin.clone()
        },
        ActorPrincipal {
            principal_type: AuthenticatedPrincipalType::ServiceAccount,
            ..admin.clone()
        },
    ] {
        assert_eq!(
            post(app, &principal, &route, review.clone(), false)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let input_route = format!("/api/v1/platforms/{platform}/host-stack-input");
    let reveal = json!({"selection":selection,"path":".env","role":"project"});
    let file_route = format!("/api/v1/platforms/{platform}/host-stack-file");
    let file = json!({"path":"/opt/private-parent/photos/compose.yaml", "includeCompose":true});
    let reader = ActorPrincipal {
        roles: vec![],
        ..admin.clone()
    };
    for (endpoint, body) in [
        (&input_route, reveal.clone()),
        (&file_route, file.clone()),
        (
            &route,
            json!({"rootId":"apps","selection":selection,"includeCompose":true}),
        ),
    ] {
        assert_eq!(
            post(app, &reader, endpoint, body, false).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    for (peer, ingress, forwarded, duplicate) in [
        ("192.0.2.1:1234", IngressTransport::Cleartext, false, false),
        ("127.0.0.1:1234", IngressTransport::Cleartext, true, false),
        (
            "127.0.0.1:1234",
            IngressTransport::ReverseProxy {
                https_reported: false,
            },
            true,
            false,
        ),
        // An untrusted remote peer cannot certify its own HTTPS header.
        ("192.0.2.1:1234", IngressTransport::Cleartext, true, false),
        ("127.0.0.1:1234", IngressTransport::Cleartext, false, true),
    ] {
        for (endpoint, payload) in [
            (&route, &review),
            (&file_route, &file),
            (&input_route, &reveal),
        ] {
            let mut req = Request::builder()
                .method(Method::POST)
                .uri(endpoint)
                .header("Content-Type", "application/json")
                .header("Authorization", "Bearer fixture")
                .extension(admin.clone())
                .extension(citadel_stacks::host::SourceSession {
                    id: admin.subject_id,
                    expires: chrono::Utc::now().timestamp() + 3600,
                })
                .extension(axum::extract::ConnectInfo(
                    peer.parse::<std::net::SocketAddr>().unwrap(),
                ))
                .extension(ingress.clone());
            if forwarded {
                req = req
                    .header("X-Forwarded-Proto", "https")
                    .header("X-Forwarded-For", "192.0.2.8");
            }
            if duplicate {
                req = req.header("Authorization", "Bearer alternate");
            }
            let response = app
                .clone()
                .oneshot(req.body(Body::from(payload.to_string())).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::FORBIDDEN,
                "{endpoint} {peer} forwarded={forwarded} duplicate={duplicate}"
            );
        }
    }
    assert_eq!(
        post(app, admin, &file_route, file.clone(), true)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(app, admin, &input_route, reveal.clone(), true)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(
            app,
            admin,
            &input_route,
            json!({"selection":selection,"path":"key","role":"secrets"}),
            false
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(runtime.host_reads.load(Ordering::Relaxed), 0);
    let response = post(app, admin, &input_route, reveal, false).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert_eq!(
        response_json(response).await,
        json!({"contents":"KEY=env-canary"})
    );
    // ADR 0018 permits HTTPS only when the trusted proxy middleware has
    // verified both the peer and its HTTPS report for this request.
    let trusted = Request::builder()
        .method(Method::POST)
        .uri(&file_route)
        .header("Content-Type", "application/json")
        .header("Authorization", "Bearer fixture")
        .header("X-Forwarded-Proto", "https")
        .header("X-Forwarded-For", "192.0.2.8")
        .extension(admin.clone())
        .extension(citadel_stacks::host::SourceSession {
            id: admin.subject_id,
            expires: chrono::Utc::now().timestamp() + 3600,
        })
        .extension(axum::extract::ConnectInfo(
            "192.0.2.1:1234".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .extension(IngressTransport::ReverseProxy {
            https_reported: true,
        })
        .body(Body::from(file.to_string()))
        .unwrap();
    let response = app.clone().oneshot(trusted).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let loaded = response_json(response).await;
    assert_eq!(loaded["files"][0]["content"], "private-canary");
    assert!(loaded["files"][1].get("content").is_none());
    assert_eq!(loaded["services"], json!(["web"]));
    assert_eq!(loaded["selection"]["projectName"], "family_photos");
    assert!(!loaded.to_string().contains("private-parent"));
    assert!(loaded.get("directory").is_none());
    // Loading one project must leave shared discovery unchanged and read-only.
    let roots = format!("/api/v1/platforms/{platform}/host-stack-roots");
    let response = host_request(app, admin, Method::GET, &roots, Value::Null, false).await;
    assert_eq!(response.status(), StatusCode::OK);
    let listing = response_json(response).await;
    assert_eq!(listing["canLoadFile"], true);
    assert_eq!(listing["roots"].as_array().unwrap().len(), 1);
    assert_eq!(listing["roots"][0]["id"], "apps");
    assert!(!listing.to_string().contains("private-parent"));
    assert_eq!(
        post(
            app,
            admin,
            &roots,
            json!({"action":"Add","path":"/opt/stacks"}),
            false
        )
        .await
        .status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
    let mut scoped = loaded["selection"].clone();
    scoped["$type"] = json!("Host");
    let scoped_review = json!({"rootId":scoped["rootId"],"selection":scoped,"includeCompose":true});
    let response = post(
        app,
        admin,
        &input_route,
        json!({"selection":scoped,"path":".env","role":"project"}),
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = post(app, admin, &route, scoped_review.clone(), false).await;
    let status = response.status();
    let preview = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["files"][0]["content"], "private-canary");
    assert_eq!(preview["binds"][0]["source"], "private-original");
    assert!(!preview.to_string().contains("env-canary"));
    assert!(!preview.to_string().contains("private-identity"));
    // The browser session ends before this fixture's bearer credential.
    let active_only: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT FROM hoststackprojectpaths WHERE id=$1)
            AND NOT EXISTS(SELECT FROM hoststackreviews WHERE id=$1)
            AND EXISTS(SELECT FROM refreshtokens s
                JOIN hoststackprojectpaths p ON p.sessionid=s.id AND p.expiresat=s.expiresat
                JOIN hoststackreviews r ON r.platformid=p.platformid AND r.expiresat=s.expiresat
                WHERE p.platformid=$1 AND s.id=$2 AND r.id=$3)",
    )
    .bind(platform)
    .bind(admin.subject_id)
    .bind(Uuid::parse_str(preview["linkReviewId"].as_str().unwrap()).unwrap())
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(active_only);
    // A name collision must leave both the file selection and its review usable.
    let mut input = json!({"name":existing_name,"platformId":platform,"spec":scoped,"stackSource":"Host","hostReviewId":preview["linkReviewId"]});
    let conflict = post(app, admin, "/api/v1/stacks", input.clone(), false).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    assert_eq!(response_json(conflict).await["type"], "stack_name_conflict");
    input["name"] = json!(format!("scoped-{platform}"));
    let response = post(app, admin, "/api/v1/stacks", input, false).await;
    let status = response.status();
    let created = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["spec"], json!({"$type":"Host"}));
    assert_eq!(
        post(app, admin, &route, scoped_review, false)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let id = created["id"].as_str().unwrap();
    let documents = post(
        app,
        admin,
        &format!("/api/v1/stacks/{id}/host-source/review"),
        json!({"$type":"Documents"}),
        false,
    )
    .await;
    assert_eq!(documents.status(), StatusCode::OK);
    let listed = response_json(documents).await;
    assert_eq!(listed["$type"], "Documents");
    assert_eq!(listed["inputs"][0]["path"], ".env");
    assert!(!listed.to_string().contains("env-canary"));
    let before = runtime.host_reads.load(Ordering::Relaxed);
    for body in [
        json!({"stackId":id,"selection":selection,"role":"project","path":".env"}),
        json!({"stackId":id,"role":"env_file","path":".env"}),
        json!({"stackId":id,"role":"project","path":"other.env"}),
    ] {
        assert_eq!(
            post(app, admin, &input_route, body, false).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(runtime.host_reads.load(Ordering::Relaxed), before);
    let response = post(
        app,
        admin,
        &input_route,
        json!({"stackId":id,"role":"project","path":".env"}),
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert_eq!(
        response_json(response).await,
        json!({"contents":"KEY=env-canary"})
    );
    let unmanage = format!(
        "/api/v1/stacks/{}/unmanage",
        created["id"].as_str().unwrap()
    );
    assert_eq!(
        post(
            app,
            admin,
            &unmanage,
            json!({"rowVersion":created["rowVersion"],"projectName":"family_photos"}),
            false
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let response = post(app, admin, &route, review, false).await;
    assert!(runtime.host_reads.load(Ordering::Relaxed) > 0);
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
    let check = request(
        app,
        Method::POST,
        &format!("/api/v1/stacks/{id}/check-updates"),
        Some(admin.clone()),
        None,
    )
    .await;
    assert_eq!(check.status(), StatusCode::BAD_REQUEST);
    assert!(
        response_json(check)
            .await
            .to_string()
            .contains("Host Stacks do not support image update checks")
    );
    let op = Uuid::now_v7();
    let stolen = json!({"operationId":op,"reviewId":preview["linkReviewId"],"acknowledge":true});
    let before = runtime.host_reads.load(Ordering::Relaxed);
    let review_route = format!("/api/v1/stacks/{id}/host-source/review");
    for body in [
        json!({}),
        json!({"$type":"Unknown"}),
        json!({"$type":"Comparison","documents":true}),
        json!({"$type":"Documents","extra":false}),
        json!({"$type":"History","operationId":op}),
        json!({"$type":"Deployment","operationId":op,"reviewId":Uuid::now_v7()}),
        json!({"$type":"Status","reviewId":Uuid::now_v7()}),
        json!({"$type":"Status","operationId":op}),
        json!({"$type":"Status","operationId":op,"reviewId":Uuid::now_v7(),"history":true}),
    ] {
        let response = post(app, admin, &review_route, body.clone(), false).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    for rollback in [None, Some(Uuid::now_v7())] {
        let body = json!({"$type":"Status","operationId":op,"reviewId":Uuid::now_v7(),"rollbackReleaseId":rollback});
        let response = post(app, admin, &review_route, body, false).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    assert_eq!(runtime.host_reads.load(Ordering::Relaxed), before);
    {
        use sha2::{Digest, Sha256};
        let credential = Uuid::from_slice(&Sha256::digest(b"Bearer fixture")[..16]).unwrap();
        let stack = Uuid::parse_str(id).unwrap();
        let key =
            citadel_adapters::security::identity::crypto::AesGcmSecretProtector::new(&[17; 32])
                .unwrap();
        sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
            .bind(platform)
            .execute(pool)
            .await
            .unwrap();
        for rollback in [None, Some(Uuid::now_v7())] {
            let operation = Uuid::now_v7();
            let review = Uuid::now_v7();
            let request = citadel_stacks::host::DeployRequest {
                stack,
                operation,
                review: Some(review),
                rollback,
            };
            let proof = key.protect(&serde_json::to_vec(&request).unwrap()).unwrap();
            sqlx::query("INSERT INTO hoststackattempts(id,generation,operationkey,actorid,credentialid,purpose,claimfence,
                grantrevision,deploymentrevision,membershiprevision,sealedevidence,decision,settledat)
                SELECT uuidv7(),generation,$2,$3,$4,$5,uuidv7(),0,0,0,$6,'Rejected',now() FROM hoststacklinks WHERE stackid=$1")
                .bind(stack).bind(operation).bind(admin.actor_id.value()).bind(credential)
                .bind(request.purpose()).bind(proof).execute(pool).await.unwrap();
            let mut query = json!({"$type":"Status","operationId":operation,"reviewId":review,"rollbackReleaseId":rollback});
            let response = post(app, admin, &review_route, query.clone(), false).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(
                response.headers()["cache-control"]
                    .to_str()
                    .unwrap()
                    .contains("no-store")
            );
            let status = response_json(response).await;
            assert_eq!(status["$type"], "Deployment");
            assert_eq!(status["outcome"], "Rejected");
            assert_eq!(status["binds"], json!([]));
            assert!(status["reviewId"].is_null());
            let fresh = json!({"$type":"Deployment","operationId":Uuid::now_v7(),"rollbackReleaseId":rollback});
            assert_eq!(
                post(app, admin, &review_route, fresh, false).await.status(),
                StatusCode::CONFLICT
            );
            query["reviewId"] = json!(Uuid::now_v7());
            assert_eq!(
                post(app, admin, &review_route, query, false).await.status(),
                StatusCode::CONFLICT
            );
        }
        let history = post(app, admin, &review_route, json!({"$type":"History"}), false).await;
        assert_eq!(history.status(), StatusCode::OK);
        let history = response_json(history).await;
        assert_eq!(history["$type"], "History");
        assert_eq!(history["attempts"].as_array().unwrap().len(), 2);
        sqlx::query("UPDATE platforms SET status='Online' WHERE id=$1")
            .bind(platform)
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(runtime.host_reads.load(Ordering::Relaxed), before);
    }
    for (path, body) in [
        ("apply", json!({"id":id,"host":stolen})),
        (
            "rollback",
            json!({"stackId":id,"releaseId":Uuid::now_v7(),"host":stolen}),
        ),
    ] {
        let path = format!("/api/v1/stacks/{path}");
        assert_eq!(
            post(app, admin, &path, body.clone(), true).await.status(),
            StatusCode::FORBIDDEN
        );
        let mut legacy = body.clone();
        legacy.as_object_mut().unwrap().remove("host");
        for payload in [legacy, body] {
            let status = post(app, admin, &path, payload, false).await.status();
            assert!(
                matches!(
                    status,
                    StatusCode::CONFLICT | StatusCode::FORBIDDEN | StatusCode::BAD_REQUEST
                ),
                "{path} returned {status}"
            );
        }
    }
    for body in [
        json!({"id":id,"host":stolen,"recreate":true}),
        json!({"id":id,"host":stolen,"decision":"Confirmed"}),
        json!({"id":id,"host":{"operationId":op,"reviewId":Uuid::now_v7(),"acknowledge":true,"platformId":platform}}),
    ] {
        let status = post(app, admin, "/api/v1/stacks/apply", body, false)
            .await
            .status();
        assert!(
            matches!(status, StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN),
            "{status}"
        );
    }
    for patch in [
        json!({"stackSource":"WebEditor","spec":{"composeFile":"services: {}"}}),
        json!({"spec":{"deploymentAuthorized":true}}),
        json!({"spec":{"composePaths":["../new.yml"]}}),
    ] {
        let status = request(
            app,
            Method::PATCH,
            &format!("/api/v1/stacks/{id}"),
            Some(admin.clone()),
            Some(patch),
        )
        .await
        .status();
        assert!(
            matches!(
                status,
                StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN | StatusCode::CONFLICT
            ),
            "{status}"
        );
    }
    assert!(runtime.apply_calls.lock().unwrap().is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM hoststackattempts WHERE operationkey=$1"
        )
        .bind(op)
        .fetch_one(pool)
        .await
        .unwrap(),
        0
    );
    let response = post(
        app,
        admin,
        &review_route,
        json!({"$type":"Comparison"}),
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let comparison = response_json(response).await;
    assert_eq!(comparison["$type"], "Comparison");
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
    let change = format!("/api/v1/stacks/{id}/host-source/relink");
    let mut next = selection.clone();
    next["composePaths"] = json!(["deploy/new.yaml"]);
    let mut body = json!({"selection":next});
    assert_eq!(
        post(app, admin, &change, body.clone(), true).await.status(),
        StatusCode::FORBIDDEN
    );
    let response = post(app, admin, &change, body.clone(), false).await;
    assert_eq!(response.status(), StatusCode::OK);
    let reviewed = response_json(response).await;
    assert_eq!(reviewed["selectionChanged"], true);
    assert!(!reviewed.to_string().contains("private-"));
    body["reviewId"] = reviewed["reviewId"].clone();
    assert!(body["reviewId"].is_string());
    let stale = json!({"selection":selection,"reviewId":body["reviewId"]});
    assert_eq!(
        post(app, admin, &change, stale, false).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(app, admin, &change, body.clone(), false)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        post(app, admin, &change, body, false).await.status(),
        StatusCode::CONFLICT
    );
    let current = post(
        app,
        admin,
        &review_route,
        json!({"$type":"Comparison"}),
        false,
    )
    .await;
    let current = response_json(current).await;
    assert_eq!(current["$type"], "Comparison");
    assert_eq!(
        current["selection"]["composePaths"],
        json!(["deploy/new.yaml"])
    );
    assert_eq!(
        current["changedFiles"],
        json!(["deploy/compose.yaml", "deploy/new.yaml"])
    );
    assert_eq!(current["selectionChanged"], true);
    let original:bool=sqlx::query_scalar("SELECT r.spec<>l.desiredselection AND l.sealedgraph IS NOT NULL AND l.confirmedreleaseid IS NULL AND r.status='Created'
        FROM hoststacklinks l JOIN stackreleases r ON l.stackid=r.stackid WHERE l.stackid=$1")
        .bind(Uuid::parse_str(id).unwrap()).fetch_one(pool).await.unwrap();
    assert!(original);
    sqlx::query("UPDATE platforms SET status='Offline' WHERE id=$1")
        .bind(platform)
        .execute(pool)
        .await
        .unwrap();
    // Both approvals remain visible to the administrator without an executor.
    let before = runtime.host_reads.load(Ordering::Relaxed);
    let automatic = Uuid::now_v7();
    let deployment = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO hoststackdecisions(generation,kind,revision,administratorid,sealedscope,decisionid)
         SELECT l.generation,d.kind,1,$2,'fixture',d.id FROM hoststacklinks l
         CROSS JOIN (VALUES ('Automatic',$3::uuid),('Deployment',$4::uuid)) d(kind,id)
         WHERE l.stackid=$1",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .bind(admin.actor_id.value())
    .bind(automatic)
    .bind(deployment)
    .execute(pool)
    .await
    .unwrap();
    let approvals = format!("/api/v1/stacks/{id}/host-source/approvals");
    let denied = host_request(app, &reader, Method::GET, &approvals, Value::Null, false).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let response = host_request(app, admin, Method::GET, &approvals, Value::Null, false).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let decisions = response_json(response).await;
    assert_eq!(decisions["automatic"], json!(automatic));
    assert_eq!(decisions["deployment"], json!(deployment));
    assert_eq!(runtime.host_reads.load(Ordering::Relaxed), before);
    let response = post(
        app,
        admin,
        &format!("/api/v1/stacks/{id}/unmanage"),
        json!({"rowVersion":created["rowVersion"].as_i64().unwrap()+1,"projectName":"family_photos"}),
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(runtime.delete_calls.load(Ordering::SeqCst), 0);
    assert!(runtime.apply_calls.lock().unwrap().is_empty());
}
