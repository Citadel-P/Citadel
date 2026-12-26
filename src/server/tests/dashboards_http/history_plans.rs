use super::*;
use citadel_dashboards::{
    AttentionTab, DashboardRepository, DashboardViewer, FleetFilter, FleetRead,
};
use sqlx::{PgConnection, postgres::PgPoolOptions};

/// Exercise the statement actually prepared by the repository, including its ACL and tag CTEs.
pub(super) async fn compare(admin: &ActorPrincipal, viewer: &ActorPrincipal, tag: &str) {
    let url = std::env::var("CITADEL_DASHBOARD_DATABASE_URL").unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let repo = PostgresDashboardRepository::new(pool.clone());
    let mut queries = Vec::new();
    for read in [
        FleetRead::Attention,
        FleetRead::Summary,
        FleetRead::OpenAlerts,
    ] {
        repo.fleet(
            DashboardViewer {
                actor: admin.actor_id,
                administrator: true,
                read_only: false,
            },
            FleetFilter {
                read,
                tags: vec![],
                kinds: vec![],
                state: None,
                search: None,
                tab: AttentionTab::All,
                limit: 5,
                offset: 0,
            },
        )
        .await
        .unwrap();
        let sql:String=sqlx::query_scalar("SELECT statement FROM pg_prepared_statements WHERE statement LIKE 'WITH enabled_actor%' ORDER BY prepare_time DESC LIMIT 1").fetch_one(&pool).await.unwrap();
        queries.push((read, sql));
    }
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(include_str!("../fixtures/dashboard_retained_history.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SAVEPOINT with_indexes")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql("DROP INDEX ix_backupruns_policy_completed, ix_alertevents_unresolved_resource")
        .execute(&mut *tx)
        .await
        .unwrap();
    let mut baseline = vec![];
    for indexed in [false, true] {
        if indexed {
            sqlx::query("ROLLBACK TO SAVEPOINT with_indexes")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        let mut index = 0;
        for (read, sql) in &queries {
            for (scope, actor, tags) in [
                ("admin", admin, vec![]),
                ("tag", admin, vec![tag]),
                ("viewer", viewer, vec![]),
            ] {
                let plan = execute(
                    &mut tx,
                    &format!("EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, FORMAT JSON) {sql}"),
                    *read,
                    actor,
                    &tags,
                )
                .await;
                let result = execute(&mut tx, sql, *read, actor, &tags).await;
                let root = &plan[0]["Plan"];
                eprintln!(
                    "{read:?} {scope} indexed={indexed} shared_blocks={} execution_ms={}",
                    root["Shared Hit Blocks"].as_i64().unwrap()
                        + root["Shared Read Blocks"].as_i64().unwrap(),
                    plan[0]["Execution Time"]
                );
                if indexed {
                    assert_eq!(result, baseline[index], "{read:?} {scope}");
                    if scope == "admin" {
                        let nodes = plan.to_string();
                        assert!(
                            nodes.contains("ix_alertevents_unresolved_resource"),
                            "{read:?}"
                        );
                        if *read == FleetRead::Attention {
                            assert!(nodes.contains("ix_backupruns_policy_completed"));
                        }
                    }
                } else {
                    baseline.push(result.clone());
                }
                if *read == FleetRead::Attention {
                    // Bound actual work instead of depending on timings or a specific join type.
                    let probes = reservation_probes(root);
                    let visible_stacks = match scope {
                        "admin" => 300,
                        "tag" => 2,
                        _ => 0,
                    };
                    assert!(
                        probes <= visible_stacks,
                        "{scope}: {probes} reservation probes"
                    );
                    // The viewer sees one Deployment. Each tag adds two Stacks.
                    // Neither case should read the whole table of security checks.
                    if scope != "admin" {
                        let checks = check_rows(root);
                        assert!(
                            checks <= visible_stacks + 1,
                            "{scope}: read {checks} security checks"
                        );
                    }
                    assert!(
                        !result["rows"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|r| r["name"] == "payments-daily")
                    );
                    let failed_archive = result["rows"].as_array().unwrap().iter().any(|row| {
                        row["name"] == "Archive" && row["reasons"][0]["code"] == "Backup Failed"
                    });
                    assert_eq!(failed_archive, scope == "admin");
                    let detail_reads = plan_total(root, "backupruns", |node| {
                        if node["Index Name"] == "pk_backupruns" {
                            1.0
                        } else {
                            0.0
                        }
                    });
                    assert_eq!(
                        detail_reads,
                        u64::from(failed_archive),
                        "{scope}: backup detail lookups"
                    );
                } else {
                    let count = &result[if *read == FleetRead::Summary {
                        "alerts"
                    } else {
                        "total"
                    }];
                    if scope == "admin" {
                        assert_eq!(count, &json!(3));
                    } else if scope == "viewer" {
                        assert_eq!(count, &json!(0));
                    }
                }
                index += 1;
            }
        }
    }
    let (read, sql) = queries
        .iter()
        .find(|(read, _)| *read == FleetRead::Attention)
        .unwrap();
    let explain = format!("EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, FORMAT JSON) {sql}");
    // A widespread outage should not trigger another fleet scan for each displayed row.
    sqlx::raw_sql(
        r#"SAVEPOINT outage;
        UPDATE deployments SET status='Failed';
        INSERT INTO activityevents(id,platformid,resourceid,resourcename,resourcetype,eventtype,info,createdbyactorid,status)
        SELECT gen_random_uuid(),platformid,id,name,'Deployment','DeploymentApplied',
               '{"Result":{"Message":"Port in use"}}',createdbyactorid,'Failure' FROM deployments;
        ANALYZE deployments;
        ANALYZE activityevents;"#,
    ).execute(&mut *tx).await.unwrap();
    let result = execute(&mut tx, sql, *read, admin, &[]).await;
    let failed = result["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "Deployment" && row["reasons"][0]["evidence"] == "Port in use")
        .count();
    assert_eq!(failed, 4); // The offline Platform takes the first slot.
    for mode in [
        "SET LOCAL plan_cache_mode=force_custom_plan",
        "SET LOCAL plan_cache_mode=force_generic_plan",
    ] {
        sqlx::query(mode).execute(&mut *tx).await.unwrap();
        let plan = execute(&mut tx, &explain, *read, admin, &[]).await;
        let root = &plan[0]["Plan"];
        let reads = plan_total(root, "activityevents", |node| {
            node["Actual Rows"].as_f64().unwrap()
                + node["Rows Removed by Filter"].as_f64().unwrap_or(0.0)
        });
        assert!(
            reads <= failed as u64,
            "read {reads} activities for {failed} failures"
        );
        for name in ["owners", "reasons", "events"] {
            let repeated = plan_total(root, name, |node| {
                if node["Actual Loops"].as_u64().unwrap() > 1 {
                    1.0
                } else {
                    0.0
                }
            });
            assert_eq!(repeated, 0, "{mode}: repeated scan of {name}");
        }
    }
    sqlx::query("ROLLBACK TO SAVEPOINT outage")
        .execute(&mut *tx)
        .await
        .unwrap();

    // Platform grants do not increase the viewer's one-workload scope.
    sqlx::raw_sql(
        "SAVEPOINT extra_platforms;
         UPDATE platforms SET status='Online';
         INSERT INTO platforms(id,name,address,connectortype,cpucount,imagecount,memtotal,networkcount,platformdescriptor,status,volumecount)
         SELECT gen_random_uuid(),'Other '||n,n::text,'Local',1,0,1024,0,'{}','Online',0 FROM generate_series(1,40) n;",
    ).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO resourceaccesses(id,actorid,resourceid,resourcetype,permissionlevel,specificpermissions)
        SELECT gen_random_uuid(),$1,id,$2,1,0 FROM platforms WHERE name LIKE 'Other %'")
        .bind(viewer.actor_id.value()).bind(ResourceType::Platform as i32)
        .execute(&mut *tx).await.unwrap();
    // The transaction's now() is fixed. A deadline halfway through the elapsed
    // read is current for this snapshot but already due on the database clock.
    sqlx::query("UPDATE workloadsecuritychecks c SET outcome='Complete',revision=p.policyrevision,
        acknowledged=c.generation,completedat=now(),observedat=now(),validuntil=now()+(clock_timestamp()-now())/2
        FROM platforms p WHERE c.platformid=p.id AND c.id=(SELECT id FROM deployments WHERE name='zz-last')")
        .execute(&mut *tx).await.unwrap();
    let plan = execute(&mut tx, &explain, *read, viewer, &[]).await;
    assert_eq!(check_rows(&plan[0]["Plan"]), 1);
    let result = execute(&mut tx, sql, *read, viewer, &[]).await;
    assert_eq!(result["securityState"], "Checked");
    assert_eq!(result["securityValidForMs"], 0);
    sqlx::query("ROLLBACK TO SAVEPOINT extra_platforms")
        .execute(&mut *tx)
        .await
        .unwrap();

    // With all policies disabled, workloads are needed only to find missing Platforms.
    sqlx::query(r#"UPDATE platforms SET workloadpolicy='{"mode":"Disabled"}'"#)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO actorroles(actorid,roleid) SELECT $1,id FROM roles WHERE name='Viewer'",
    )
    .bind(viewer.actor_id.value())
    .execute(&mut *tx)
    .await
    .unwrap();
    // Both tags select the same workloads. Only one includes the Platform.
    let platform_tag: String = sqlx::query_scalar(
        "SELECT t.name FROM tags t JOIN resourcetags r ON r.tagid=t.id WHERE r.resourcetype='Platform' AND t.name LIKE 'fixture-%'",
    ).fetch_one(&mut *tx).await.unwrap();
    let workload_tag: String =
        sqlx::query_scalar("SELECT name FROM tags WHERE name LIKE 'fixture-%' AND name<>$1")
            .bind(&platform_tag)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    for (scope, actor, tags) in [
        ("admin", admin, vec![]),
        ("global reader", viewer, vec![]),
        ("all platforms tagged", admin, vec![platform_tag.as_str()]),
    ] {
        let plan = execute(&mut tx, &explain, *read, actor, &tags).await;
        assert_eq!(reservation_probes(&plan[0]["Plan"]), 0, "{scope}");
        assert_eq!(check_rows(&plan[0]["Plan"]), 0, "{scope}");
        let result = execute(&mut tx, sql, *read, actor, &tags).await;
        assert_eq!(result["securityState"], "Disabled", "{scope}");
        assert!(result["securityValidForMs"].is_null());
        assert_eq!(
            result["canConfigureSecurity"],
            actor.is_administrator(),
            "{scope}"
        );
    }
    let from_platform = execute(&mut tx, sql, *read, admin, &[&platform_tag]).await;
    assert!(from_platform["securityPlatformId"].is_string());
    // The workload-only tag starts with one Deployment and two Stacks.
    // Cross the bulk join threshold without tagging their Platform.
    for (first, last, owners) in [(12, 40, 32), (41, 41, 33)] {
        let added = sqlx::query("INSERT INTO resourcetags(resourcetype,resourceid,tagid,createdbyactorid)
            SELECT 'Deployment',d.id,t.id,d.createdbyactorid FROM deployments d CROSS JOIN tags t
            WHERE t.name=$1 AND d.name IN (SELECT 'app-'||n FROM generate_series($2::int,$3::int) n)")
            .bind(&workload_tag).bind(first).bind(last)
            .execute(&mut *tx).await.unwrap();
        assert_eq!(added.rows_affected(), (last - first + 1) as u64);
        let plan = execute(&mut tx, &explain, *read, admin, &[&workload_tag]).await;
        assert_eq!(check_rows(&plan[0]["Plan"]), 0, "{owners} tagged workloads");
        let result = execute(&mut tx, sql, *read, admin, &[&workload_tag]).await;
        assert_eq!(result["securityState"], "Disabled");
        assert_eq!(result["canConfigureSecurity"], true);
        assert_eq!(
            result["securityPlatformId"],
            from_platform["securityPlatformId"]
        );
    }

    // The same 33 owners must still surface findings when checks are enabled.
    sqlx::raw_sql(r#"UPDATE platforms SET status='Online',workloadpolicy='{"mode":"Evaluate"}';
        UPDATE workloadsecuritychecks c SET outcome='Complete',revision=p.policyrevision,
            acknowledged=c.generation,completedat=now(),observedat=now(),validuntil=now()+interval '30 min',
            findings=ARRAY['Missing limit']
        FROM platforms p WHERE c.platformid=p.id AND c.id=(SELECT id FROM deployments WHERE name='zz-last')"#)
        .execute(&mut *tx).await.unwrap();
    let enabled = execute(&mut tx, sql, *read, admin, &[&workload_tag]).await;
    assert_eq!(enabled["security"], 1);
    assert!(
        enabled["rows"][0]["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason["code"] == "Policy findings"
                && reason["findings"] == json!(["Missing limit"]))
    );
    tx.rollback().await.unwrap();
}

fn reservation_probes(plan: &Value) -> u64 {
    plan_total(plan, "stackswarmnamespacereservations", |_| 1.0)
}

fn check_rows(plan: &Value) -> u64 {
    plan_total(plan, "workloadsecuritychecks", |node| {
        node["Actual Rows"].as_f64().unwrap()
            + node["Rows Removed by Filter"].as_f64().unwrap_or(0.0)
    })
}

fn plan_total(plan: &Value, relation: &str, per_loop: fn(&Value) -> f64) -> u64 {
    if plan["Relation Name"] == relation || plan["CTE Name"] == relation {
        return (plan["Actual Loops"].as_f64().unwrap() * per_loop(plan)).round() as u64;
    }
    plan["Plans"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|child| plan_total(child, relation, per_loop))
        .sum()
}

async fn execute(
    conn: &mut PgConnection,
    sql: &str,
    read: FleetRead,
    actor: &ActorPrincipal,
    tags: &[&str],
) -> Value {
    let mut q = sqlx::query_scalar::<_, Value>(sqlx::AssertSqlSafe(sql))
        .bind(actor.actor_id.value())
        .bind(actor.is_administrator())
        .bind(tags);
    if read == FleetRead::Attention {
        q = q.bind("All");
    }
    if read != FleetRead::Summary {
        q = q
            .bind(if read == FleetRead::Attention {
                5_i64
            } else {
                25
            })
            .bind(0_i64);
    }
    if read == FleetRead::Attention {
        q = q
            .bind(citadel_primitives::ResourceType::Platform as i32)
            .bind(citadel_primitives::SpecificPermission::ManagePlatformSecurity as i32)
            .bind(citadel_contracts::EDGE_AGENT_PROTOCOL_VERSION)
            .bind(Vec::<Uuid>::new())
            .bind(Vec::<chrono::DateTime<chrono::Utc>>::new())
            .bind(Vec::<Uuid>::new())
            .bind(Vec::<Uuid>::new())
            .bind(Vec::<Uuid>::new());
    }
    q.fetch_one(conn).await.unwrap()
}
