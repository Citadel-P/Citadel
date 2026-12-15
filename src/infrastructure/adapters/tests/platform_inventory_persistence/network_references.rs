use super::*;
use citadel_platforms::network_usage::{
    ComposeNetwork, NetworkRelationship, NetworkUsageQuery, NetworkUsageScope, NetworkWorkloadKind,
};

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn stopped_workloads_resolve_configured_networks_without_endpoints_and_preserve_authorization()
 {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&url)
        .await
        .unwrap();
    let platform = Uuid::now_v7();
    let actor = Uuid::now_v7();
    seed_platform(&pool, platform, actor, Uuid::now_v7()).await;
    let deployment = Uuid::now_v7();
    let stack = Uuid::now_v7();
    let release = Uuid::now_v7();
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,'Stopped deployment',$2,'{\"Networks\":[\"shared\"]}','Stopped',$3)")
        .bind(deployment).bind(platform).bind(actor).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,'Renamed Stack',$2,'WebEditor','{}','{}')")
        .bind(stack).bind(actor).execute(&pool).await.unwrap();
    let compose = "services:\n  app:\n    image: nginx\n    networks: [backend, shared]\n  worker:\n    image: redis\nnetworks:\n  backend: {}\n  shared:\n    external: true\n  dynamic:\n    name: ${NETWORK}\n";
    sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,$4,$5,'Stopped','1')")
        .bind(release).bind(actor).bind(platform).bind(json!({"composeFile":compose,"projectName":"frozen-project"})).bind(stack).execute(&pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$1 WHERE id=$2")
        .bind(release)
        .bind(stack)
        .execute(&pool)
        .await
        .unwrap();
    let mut networks: Vec<_> = [
        "frozen-project_default",
        "frozen-project_backend",
        "shared",
        "other-project_default",
        "frozen-project_dynamic",
    ]
    .into_iter()
    .map(|name| NetworkUsageQuery {
        id: format!("id-{name}"),
        name: name.into(),
        scope: "local".into(),
        docker_node_id: None,
        container_ids: vec![],
        stack_project: None,
    })
    .collect();
    for network in &mut networks[..2] {
        network.stack_project = Some("frozen-project".into());
    }
    // The same saved project identity supports a retained Swarm overlay.
    networks[1].scope = "swarm".into();
    networks[1].name = "custom-overlay-name".into();
    networks[3].stack_project = Some("other-project".into());

    networks.push(NetworkUsageQuery {
        docker_node_id: Some("worker-node".into()),
        ..networks[0].clone()
    });
    let reader = PostgresPlatformReader::new(pool.clone());
    let denied = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(denied.iter().all(|usage| usage.entries.is_empty()));
    let admin = reader
        .network_usage(
            ActorId::new(actor),
            true,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    for usage in &admin[..2] {
        assert_eq!(usage.entries.len(), 1);
        let entry = &usage.entries[0];
        assert_eq!(entry.workload_id, Some(stack));
        assert_eq!(entry.relationship, NetworkRelationship::SavedReference);
        assert_eq!(entry.workload_status.as_deref(), Some("Stopped"));
        assert!(entry.container_id.is_none());
        assert!(entry.docker_container_id.is_none());
    }
    // The default network only matches by Compose project. An explicit
    // external network name still appears in the saved references.
    assert_eq!(admin[0].entries[0].reference, None);
    assert_eq!(
        admin[1].entries[0].reference.as_deref(),
        Some("custom-overlay-name")
    );
    assert_eq!(admin[2].entries.len(), 2);
    assert!(
        admin[2]
            .entries
            .iter()
            .all(|entry| entry.reference.as_deref() == Some("shared"))
    );
    let many: Vec<_> = (0..205).map(|_| networks[2].clone()).collect();
    let batched = reader
        .network_usage(
            ActorId::new(actor),
            true,
            platform,
            &many,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert_eq!(batched.len(), 205);
    assert!(
        batched
            .iter()
            .all(|usage| usage.entries.len() == 2 && !usage.truncated)
    );

    assert!(admin[3..].iter().all(|usage| usage.entries.is_empty()));
    let grant = Uuid::now_v7();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,1,0)")
        .bind(grant).bind(actor).bind(deployment).execute(&pool).await.unwrap();
    let allowed = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(allowed[..2].iter().all(|usage| usage.entries.is_empty()));
    assert_eq!(allowed[2].entries.len(), 1);
    assert_eq!(
        allowed[2].entries[0].workload_kind,
        Some(NetworkWorkloadKind::Deployment)
    );
    sqlx::query("UPDATE resourceaccesses SET resourceid=$1,resourcetype=2 WHERE id=$2")
        .bind(stack)
        .bind(grant)
        .execute(&pool)
        .await
        .unwrap();
    let allowed = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(
        allowed[..3]
            .iter()
            .all(|usage| usage.entries.len() == 1 && usage.entries[0].workload_id == Some(stack))
    );
    // Git releases have no inline Compose. Runtime project labels still
    // identify retained project networks, without fetching source files.
    sqlx::query("UPDATE stackreleases SET spec=spec-'composeFile' WHERE id=$1")
        .bind(release)
        .execute(&pool)
        .await
        .unwrap();
    let git = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(git[..2].iter().all(|usage| usage.entries.len() == 1));
    assert!(git[2..].iter().all(|usage| usage.entries.is_empty()));
    // Missing, unparsable, and over-budget source cannot confirm a project-only
    // match. This must also hold when the parsed result is cached.
    assert_eq!(
        git[0].entries[0].reference.as_deref(),
        Some("frozen-project_default")
    );
    for source in ["services: [".to_owned(), " ".repeat(4 * 1024 * 1024 + 1)] {
        sqlx::query("UPDATE stackreleases SET spec=jsonb_set(spec,'{composeFile}',to_jsonb($2::text)) WHERE id=$1")
            .bind(release).bind(source).execute(&pool).await.unwrap();
        for _ in 0..2 {
            let check = reader
                .network_usage(
                    ActorId::new(actor),
                    false,
                    platform,
                    &networks[..1],
                    Default::default(),
                )
                .await
                .unwrap()
                .usage;
            assert_eq!(
                check[0].entries[0].reference.as_deref(),
                Some("frozen-project_default")
            );
        }
    }
    // Without an explicit project name, use the same normalization as Stack execution.
    sqlx::query("UPDATE stackreleases SET spec=spec-'projectName'-'composeFile' WHERE id=$1")
        .bind(release)
        .execute(&pool)
        .await
        .unwrap();
    for network in &mut networks[..2] {
        network.stack_project = Some("renamed-stack".into());
    }
    let fallback = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(fallback[..2].iter().all(|usage| usage.entries.len() == 1));
    sqlx::query("UPDATE deployments SET spec='{}' WHERE id=$1")
        .bind(deployment)
        .execute(&pool)
        .await
        .unwrap();
    let bridge = [NetworkUsageQuery {
        id: "default-bridge-id".into(),
        name: "bridge".into(),
        scope: "local".into(),
        docker_node_id: None,
        container_ids: vec![],
        stack_project: None,
    }];
    let hidden_bridge = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &bridge,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(hidden_bridge[0].entries.is_empty());
    sqlx::query("UPDATE resourceaccesses SET resourceid=$1,resourcetype=1 WHERE id=$2")
        .bind(deployment)
        .bind(grant)
        .execute(&pool)
        .await
        .unwrap();
    let default_bridge = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &bridge,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert_eq!(default_bridge[0].entries.len(), 1);
    assert_eq!(default_bridge[0].entries[0].workload_id, Some(deployment));
    assert_eq!(
        default_bridge[0].entries[0].relationship,
        NetworkRelationship::SavedReference
    );
    sqlx::query("DELETE FROM resourceaccesses WHERE id=$1")
        .bind(grant)
        .execute(&pool)
        .await
        .unwrap();
    let revoked = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(revoked.iter().all(|usage| usage.entries.is_empty()));
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn swarm_networks_survive_scale_to_zero_and_runtime_removal() {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&url)
        .await
        .unwrap();
    let platform = Uuid::now_v7();
    let actor = Uuid::now_v7();
    let service = Uuid::now_v7();
    seed_platform(&pool, platform, actor, Uuid::now_v7()).await;
    sqlx::query("INSERT INTO swarmservices(id,name,dockername,platformid,createdbyactorid,desiredspechash,health,spec,synchronizationstate,updatedat,dockerserviceid) VALUES($1,'worker','worker',$2,$3,'hash','Stopped','{\"networkIds\":[\"overlay-id\"]}','InSync',now(),'docker-worker')")
        .bind(service).bind(platform).bind(actor).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO swarmserviceprojections(platformid,dockerserviceid,configids,desiredtaskcount,image,labels,mode,name,networkids,observedat,ports,runningtaskcount,secretids,updatestate,versionindex,ownership,swarmserviceid) VALUES($1,'docker-worker','[]',0,'nginx','{}','Replicated','worker','[\"overlay-id\"]',now(),'[]',0,'[]','',1,'CitadelService',$2)")
        .bind(platform).bind(service).execute(&pool).await.unwrap();
    let networks = [NetworkUsageQuery {
        id: "overlay-id".into(),
        name: "shared".into(),
        scope: "swarm".into(),
        docker_node_id: None,
        container_ids: vec![],
        stack_project: None,
    }];
    let reader = PostgresPlatformReader::new(pool.clone());
    let hidden = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(hidden[0].entries.is_empty());
    let grant = Uuid::now_v7();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions) VALUES($1,$2,1,$3,20,0)")
        .bind(grant).bind(actor).bind(service).execute(&pool).await.unwrap();
    for replicas in [2, 0] {
        sqlx::query("UPDATE swarmserviceprojections SET runningtaskcount=$1,desiredtaskcount=$1 WHERE platformid=$2")
            .bind(replicas).bind(platform).execute(&pool).await.unwrap();
        let usage = reader
            .network_usage(
                ActorId::new(actor),
                false,
                platform,
                &networks,
                Default::default(),
            )
            .await
            .unwrap()
            .usage;
        assert_eq!(usage[0].entries.len(), 2);
        assert!(
            usage[0]
                .entries
                .iter()
                .all(|entry| entry.workload_id == Some(service) && entry.container_id.is_none())
        );
        let observed = usage[0]
            .entries
            .iter()
            .find(|entry| entry.relationship == NetworkRelationship::ServiceNetwork)
            .unwrap();
        assert_eq!(observed.docker_service_id.as_deref(), Some("docker-worker"));
        if replicas == 0 {
            assert_eq!(observed.workload_status.as_deref(), Some("Stopped"));
        }
    }
    sqlx::query("DELETE FROM swarmserviceprojections WHERE platformid=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    let saved = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert_eq!(saved[0].entries.len(), 1);
    assert_eq!(
        saved[0].entries[0].relationship,
        NetworkRelationship::SavedReference
    );
    assert_eq!(saved[0].entries[0].workload_id, Some(service));
    assert!(saved[0].entries[0].docker_service_id.is_none());
    sqlx::query("DELETE FROM resourceaccesses WHERE id=$1")
        .bind(grant)
        .execute(&pool)
        .await
        .unwrap();
    let revoked = reader
        .network_usage(
            ActorId::new(actor),
            false,
            platform,
            &networks,
            Default::default(),
        )
        .await
        .unwrap()
        .usage;
    assert!(revoked[0].entries.is_empty());
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn orphan_cleanup_shares_one_scan_and_requires_complete_cross_project_evidence() {
    let (pool, platform, actor) = cleanup_fixture().await;
    let reader = PostgresPlatformReader::new(pool.clone());
    let (candidate, query) = local_network("original".into(), "counter_default");
    let candidates = [candidate];
    let networks = [query];
    let save = |id, compose| save_stopped_stack(&pool, platform, actor, id, compose);
    let external = "services:\n  app:\n    image: nginx\n    networks: [shared]\nnetworks:\n  shared:\n    external: true\n    name: counter_default\n";
    let mut ids = [
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    ];
    ids.sort();
    let release = save(
        ids[3],
        external.replace("counter_default", "${SHARED_NET:-counter_default}"),
    )
    .await;
    let inspect = async |admin| {
        reader
            .network_usage(
                ActorId::new(actor),
                admin,
                platform,
                &networks,
                cleanup_scope(&candidates),
            )
            .await
            .unwrap()
    };
    let deletable = async || {
        reader
            .removable_orphan_networks(platform, cleanup_scope(&candidates))
            .await
            .unwrap()
            .contains("original")
    };
    let scans = async || {
        sqlx::query_scalar::<_, i64>(
        "SELECT coalesce(sum(generic_plans + custom_plans),0)::bigint FROM pg_prepared_statements WHERE statement LIKE $1"
    ).bind("%composeFile%").fetch_one(&pool).await.unwrap()
    };
    // Both cold and cached reads must preserve uncertainty without issuing
    // separate visible and hidden Compose scans.
    for admin in [true, false] {
        let before = scans().await;
        assert!(inspect(admin).await.removable.is_empty());
        assert_eq!(scans().await - before, 1);
        assert!(!deletable().await);
    }
    let update = async |compose: &str| {
        sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
            .bind(release)
            .bind(json!({"composeFile": compose}))
            .execute(&pool)
            .await
            .unwrap();
    };
    update("services:\n  app:\n    image: nginx\n").await;
    assert!(inspect(false).await.removable.contains("original"));
    assert!(deletable().await);
    for compose in [
        "include: [base.yml]\nservices: {app: {image: nginx}}",
        "services: {app: {image: nginx, extends: {file: base.yml, service: shared}}}",
    ] {
        update(compose).await;
        let restricted = inspect(false).await;
        assert!(restricted.usage[0].entries.is_empty());
        assert!(restricted.removable.is_empty());
        assert!(!deletable().await);
    }
    for mode in ["host", "none", "another_network"] {
        update(&format!(
            "services: {{app: {{image: nginx, network_mode: {mode}}}}}"
        ))
        .await;
        assert!(inspect(true).await.removable.contains("original"), "{mode}");
        assert!(deletable().await, "{mode}");
    }
    update(r#"services: {app: {image: nginx, network_mode: "${NET:-counter_default}"}}"#).await;
    for admin in [false, true] {
        let report = inspect(admin).await;
        assert!(report.usage[0].entries.is_empty());
        assert!(report.removable.is_empty());
        assert!(!deletable().await);
    }
    update(external).await;
    assert_eq!(inspect(true).await.usage[0].entries.len(), 1);
    let restricted = inspect(false).await;
    assert!(restricted.usage[0].entries.is_empty());
    assert!(restricted.removable.is_empty());
    assert!(!deletable().await);
    for compose in [
        "services: {app: {image: nginx, network_mode: counter_default}}",
        "services: {app: {image: nginx, networks: [counter_default]}}\nnetworks: {counter_default: {external: yes}}",
        "services: {app: {image: nginx, networks: [counter_default]}}\nnetworks: {counter_default: {external: 'ON'}}",
        "x-shared: &settings
  networks:
    shared: {external: true, name: counter_default}
<<: *settings
services:
  app: {image: nginx, networks: [shared]}",
        "x-networks: &shared
  shared: {external: true, name: counter_default}
networks:
  <<: [*shared]
services:
  app: {image: nginx, networks: [shared]}",
    ] {
        update(compose).await;
        let admin = inspect(true).await;
        assert_eq!(
            admin.usage[0].entries[0].reference.as_deref(),
            Some("counter_default")
        );
        let restricted = inspect(false).await;
        assert!(restricted.usage[0].entries.is_empty());
        assert!(restricted.removable.is_empty());
        assert!(!deletable().await);
    }
    // Three individually valid releases exhaust the aggregate 4 MiB budget
    // before the literal external reference. The usable cached name is also
    // outside the admitted prefix.
    for id in &ids[..3] {
        save(
            *id,
            format!(
                "services:\n  app:\n    image: nginx\n# {}\n",
                "x".repeat(1_500_000)
            ),
        )
        .await;
    }
    let over_budget = inspect(true).await;
    assert!(over_budget.usage[0].entries.is_empty());
    assert!(over_budget.removable.is_empty());
    assert!(!deletable().await);
    pool.close().await;
}

async fn save_stopped_stack(
    pool: &sqlx::PgPool,
    platform: Uuid,
    actor: Uuid,
    id: Uuid,
    compose: String,
) -> Uuid {
    let release = Uuid::now_v7();
    sqlx::query("INSERT INTO stacks(id,name,createdbyactorid,stacksource,driftpolicy,stackupdatestate) VALUES($1,$2,$3,'WebEditor','{}','{}')")
        .bind(id).bind(format!("stack-{id}")).bind(actor).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO stackreleases(id,createdbyactorid,platformid,spec,stackid,status,version) VALUES($1,$2,$3,$4,$5,'Stopped','1')")
        .bind(release).bind(actor).bind(platform).bind(json!({"composeFile":compose})).bind(id).execute(pool).await.unwrap();
    sqlx::query("UPDATE stacks SET currentstackreleaseid=$1 WHERE id=$2")
        .bind(release)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    release
}

async fn cleanup_fixture() -> (sqlx::PgPool, Uuid, Uuid) {
    let url = std::env::var("CITADEL_PLATFORM_DATABASE_URL").unwrap();
    MigrationRunner::migrate(&url).await.unwrap();
    // A single session lets us count actual executions of the saved Compose query.
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let platform = Uuid::now_v7();
    let actor = Uuid::now_v7();
    seed_platform(&pool, platform, actor, Uuid::now_v7()).await;
    sqlx::query("UPDATE platforms SET platformdescriptor='{\"$type\":\"Docker\"}' WHERE id=$1")
        .bind(platform)
        .execute(&pool)
        .await
        .unwrap();
    (pool, platform, actor)
}

fn cleanup_scope(candidates: &[ComposeNetwork]) -> NetworkUsageScope<'_> {
    NetworkUsageScope {
        candidates,
        ..Default::default()
    }
}

fn local_network(id: String, name: &str) -> (ComposeNetwork, NetworkUsageQuery) {
    let candidate = ComposeNetwork {
        id,
        name: name.into(),
        project: "counter".into(),
        owner: Some(Uuid::now_v7()),
    };
    let query = NetworkUsageQuery {
        id: candidate.id.clone(),
        name: candidate.name.clone(),
        scope: "local".into(),
        docker_node_id: None,
        container_ids: vec![],
        stack_project: Some(candidate.project.clone()),
    };
    (candidate, query)
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn short_network_ids_protect_matching_candidates_even_for_hidden_workloads() {
    let (pool, platform, actor) = cleanup_fixture().await;
    let reader = PostgresPlatformReader::new(pool.clone());
    let prefix = "fb438e671f7f";
    let (candidates, networks): (Vec<_>, Vec<_>) = [
        local_network(format!("{prefix}{}", "1".repeat(52)), "counter_default"),
        local_network(format!("{prefix}{}", "2".repeat(52)), "counter_aux"),
        local_network("b".repeat(64), "counter_other"),
    ]
    .into_iter()
    .unzip();
    let release = save_stopped_stack(
        &pool,
        platform,
        actor,
        Uuid::now_v7(),
        format!("services: {{app: {{image: nginx, network_mode: '{prefix}'}}}}"),
    )
    .await;
    let inspect = async |admin| {
        reader
            .network_usage(
                ActorId::new(actor),
                admin,
                platform,
                &networks,
                cleanup_scope(&candidates),
            )
            .await
            .unwrap()
    };
    let admin = inspect(true).await;
    for usage in &admin.usage[..2] {
        assert_eq!(usage.entries[0].reference.as_deref(), Some(prefix));
    }
    assert!(admin.usage[2].entries.is_empty());
    let restricted = inspect(false).await;
    assert!(
        restricted
            .usage
            .iter()
            .all(|usage| usage.entries.is_empty())
    );
    let expected = std::collections::BTreeSet::from([candidates[2].id.clone()]);
    assert_eq!(restricted.removable, expected);
    assert_eq!(admin.removable, expected);
    assert!(
        reader
            .removable_orphan_networks(platform, cleanup_scope(&candidates[..1]))
            .await
            .unwrap()
            .is_empty()
    );
    // Compose looks up external networks by name, not by short Docker ID.
    let compose = format!(
        "services: {{app: {{image: nginx, networks: [shared]}}}}\nnetworks: {{shared: {{external: true, name: '{prefix}'}}}}"
    );
    sqlx::query("UPDATE stackreleases SET spec=$2 WHERE id=$1")
        .bind(release)
        .bind(json!({"composeFile":compose}))
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(inspect(true).await.removable.len(), 3);
    sqlx::query("INSERT INTO deployments(id,name,platformid,spec,status,createdbyactorid) VALUES($1,'short-id',$2,$3,'Stopped',$4)")
        .bind(Uuid::now_v7()).bind(platform).bind(json!({"Networks":[prefix]})).bind(actor).execute(&pool).await.unwrap();
    assert_eq!(inspect(false).await.removable, expected);
    assert_eq!(
        reader
            .removable_orphan_networks(platform, cleanup_scope(&candidates))
            .await
            .unwrap(),
        expected
    );
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn exact_network_name_takes_precedence_over_a_matching_id_prefix() {
    let (pool, platform, actor) = cleanup_fixture().await;
    let reader = PostgresPlatformReader::new(pool.clone());
    let (candidates, networks): (Vec<_>, Vec<_>) = [
        local_network(format!("49bed793{}", "1".repeat(56)), "counter_default"),
        local_network("b".repeat(64), "49bed793"),
    ]
    .into_iter()
    .unzip();
    save_stopped_stack(
        &pool,
        platform,
        actor,
        Uuid::now_v7(),
        "services: {app: {image: nginx, network_mode: '49bed793'}}".into(),
    )
    .await;
    let scope = || NetworkUsageScope {
        candidates: &candidates,
        local_names: std::collections::HashSet::from(["49bed793".to_owned()]),
    };
    let expected = std::collections::BTreeSet::from([candidates[0].id.clone()]);
    for admin in [false, true] {
        let report = reader
            .network_usage(ActorId::new(actor), admin, platform, &networks, scope())
            .await
            .unwrap();
        assert!(report.usage[0].entries.is_empty());
        if admin {
            assert_eq!(
                report.usage[1].entries[0].reference.as_deref(),
                Some("49bed793")
            );
        } else {
            assert!(report.usage[1].entries.is_empty());
        }
        assert_eq!(report.removable, expected);
    }
    assert_eq!(
        reader
            .removable_orphan_networks(platform, scope())
            .await
            .unwrap(),
        expected
    );
    // Missing inventory evidence must keep the short-ID guard, even on a cache hit.
    assert!(
        reader
            .removable_orphan_networks(platform, cleanup_scope(&candidates[..1]))
            .await
            .unwrap()
            .is_empty()
    );
    pool.close().await;
}

// Measure actual reads of out-of-line JSON on this session's private copy.
async fn toast_reads(pool: &sqlx::PgPool) -> i64 {
    sqlx::raw_sql("SELECT pg_stat_force_next_flush(); SELECT pg_stat_clear_snapshot();")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query_scalar("SELECT toast_blks_hit + toast_blks_read FROM pg_statio_all_tables WHERE relid='pg_temp.stackreleases'::regclass")
            .fetch_one(pool).await.unwrap()
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn unresolved_stack_skips_deferred_hidden_files_until_revision_or_visibility_changes() {
    let (pool, platform, actor) = cleanup_fixture().await;
    let mut ids = [Uuid::now_v7(), Uuid::now_v7()];
    ids.sort();
    let first = save_stopped_stack(
        &pool,
        platform,
        actor,
        ids[0],
        r#"services: {app: {image: nginx, network_mode: "${NET:-shared}"}}"#.into(),
    )
    .await;
    let last = save_stopped_stack(
        &pool,
        platform,
        actor,
        ids[1],
        format!(
            "services: {{app: {{image: nginx, network_mode: counter_default}}}}\n# {}",
            "x".repeat(500_000)
        ),
    )
    .await;
    sqlx::query(
        "CREATE TEMP TABLE stackreleases AS SELECT * FROM public.stackreleases WHERE platformid=$1",
    )
    .bind(platform)
    .execute(&pool)
    .await
    .unwrap();
    let (candidate, query) = local_network("a".repeat(64), "counter_default");
    let scope = || cleanup_scope(std::slice::from_ref(&candidate));
    let inspect = async |reader: &PostgresPlatformReader, admin| {
        reader
            .network_usage(
                ActorId::new(actor),
                admin,
                platform,
                std::slice::from_ref(&query),
                scope(),
            )
            .await
            .unwrap()
    };
    // A different viewer can see the deferred file even while cleanup is blocked.
    let shared = PostgresPlatformReader::new(pool.clone());
    assert!(inspect(&shared, false).await.removable.is_empty());
    let visible = inspect(&shared, true).await;
    assert_eq!(
        visible.usage[0].entries[0].reference.as_deref(),
        Some("counter_default")
    );
    assert!(visible.removable.is_empty());
    assert!(inspect(&shared, false).await.usage[0].entries.is_empty());

    // Warm a separate cache without an administrator reading the file.
    let reader = PostgresPlatformReader::new(pool.clone());
    assert!(inspect(&reader, false).await.removable.is_empty());
    let cold = toast_reads(&pool).await;
    let restricted = inspect(&reader, false).await;
    assert!(restricted.usage[0].entries.is_empty());
    assert!(restricted.removable.is_empty());
    assert!(
        reader
            .removable_orphan_networks(platform, scope())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        toast_reads(&pool).await,
        cold,
        "blocked cleanup must reuse hidden file sizes"
    );

    let clear = async |id| {
        sqlx::query("UPDATE pg_temp.stackreleases SET spec=$2 WHERE id=$1")
            .bind(id)
            .bind(json!({"composeFile":"services: {app: {image: nginx}}"}))
            .execute(&pool)
            .await
            .unwrap();
    };
    clear(first).await;
    assert!(inspect(&reader, false).await.removable.is_empty());
    assert!(
        toast_reads(&pool).await > cold,
        "a revised blocker must readmit the hidden file"
    );
    clear(last).await;
    assert!(
        inspect(&reader, false)
            .await
            .removable
            .contains(&candidate.id)
    );
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires CITADEL_PLATFORM_DATABASE_URL"]
async fn over_budget_releases_reuse_sizes_and_parse_after_readmission() {
    let (pool, platform, actor) = cleanup_fixture().await;
    let mut ids = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
    ids.sort();
    let plain = "services: {app: {image: nginx}}";
    let first = save_stopped_stack(
        &pool,
        platform,
        actor,
        ids[0],
        format!("{plain}\n# {}", "x".repeat(2_200_000)),
    )
    .await;
    save_stopped_stack(
        &pool,
        platform,
        actor,
        ids[1],
        format!("{plain}\n# {}", "y".repeat(2_200_000)),
    )
    .await;
    let last = save_stopped_stack(
        &pool,
        platform,
        actor,
        ids[2],
        format!(
            "services: {{app: {{image: nginx, network_mode: counter_default}}}}\n# {}",
            "z".repeat(500_000)
        ),
    )
    .await;
    sqlx::query(
        "CREATE TEMP TABLE stackreleases AS SELECT * FROM public.stackreleases WHERE platformid=$1",
    )
    .bind(platform)
    .execute(&pool)
    .await
    .unwrap();
    let reader = PostgresPlatformReader::new(pool.clone());
    let (candidate, query) = local_network("a".repeat(64), "counter_default");
    let inspect = async |admin| {
        reader
            .network_usage(
                ActorId::new(actor),
                admin,
                platform,
                std::slice::from_ref(&query),
                cleanup_scope(std::slice::from_ref(&candidate)),
            )
            .await
            .unwrap()
    };
    let before = toast_reads(&pool).await;
    assert!(inspect(false).await.removable.is_empty());
    let cold = toast_reads(&pool).await;
    assert!(cold > before);
    assert!(inspect(false).await.removable.is_empty());
    assert!(inspect(true).await.usage[0].entries.is_empty());
    assert!(
        reader
            .removable_orphan_networks(platform, cleanup_scope(std::slice::from_ref(&candidate)))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        toast_reads(&pool).await,
        cold,
        "warm reads must reuse metadata even after the first over-budget hidden release"
    );

    // Updating the first release frees budget. Both later releases must now
    // be parsed, including the hidden reference after the original cutoff.
    let shrink = async |id| {
        sqlx::query("UPDATE pg_temp.stackreleases SET spec=$2 WHERE id=$1")
            .bind(id)
            .bind(json!({"composeFile":plain}))
            .execute(&pool)
            .await
            .unwrap();
    };
    shrink(first).await;
    let visible = inspect(true).await;
    assert_eq!(
        visible.usage[0].entries[0].reference.as_deref(),
        Some("counter_default")
    );
    assert!(visible.removable.is_empty());
    assert!(inspect(false).await.removable.is_empty());
    shrink(last).await;
    assert!(inspect(false).await.removable.contains(&candidate.id));
    assert!(inspect(true).await.removable.contains(&candidate.id));
    pool.close().await;
}
