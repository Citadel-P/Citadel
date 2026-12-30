use super::postgres::*;
use std::{ffi::OsString, path::Path};

// Additional backup/recovery regression: database URL components must reach
// libpq decoded exactly once, without putting credentials in process arguments.
#[test]
fn postgres_tools_decode_url_components_without_treating_plus_as_space() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    let url = "postgres://citadel%40ops:p%40ss%3Aword%2F%25%2B+@database:5432/citadel%20backup?sslmode=require";
    for (arguments, environment) in [
        pg_dump_request(url, Path::new("citadel.dump")).unwrap(),
        pg_restore_request(url, Path::new("citadel.dump")).unwrap(),
    ] {
        for (key, expected) in [
            ("PGUSER", "citadel@ops"),
            ("PGPASSWORD", "p@ss:word/%++"),
            ("PGDATABASE", "citadel backup"),
        ] {
            let value = environment.iter().find(|(name, _)| name == key).unwrap();
            assert_eq!(value.1, OsString::from(expected), "{key}");
        }
        assert!(
            !arguments
                .iter()
                .any(|a| a.to_string_lossy().contains("p@ss"))
        );
    }
    assert_eq!(postgres_database_name(url).unwrap(), "citadel backup");
}

#[test]
fn postgres_tools_reject_ambiguous_destinations_before_spawning() {
    for url in [
        "postgres://user:pass%00word@db/data",
        "postgres://us%00er:pass@db/data",
        "postgres://user:pass@db/da%00ta",
        "postgres://user:pass@db/data?host=elsewhere",
        "postgres://user:pass@db/data?port=1234",
        "postgres://user:pass@db/data?dbname=other",
    ] {
        assert!(pg_dump_request(url, Path::new("dump")).is_err());
        assert!(pg_restore_request(url, Path::new("dump")).is_err());
    }
}

#[test]
fn restore_database_name_cannot_override_libpq_connection_parameters() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    let (arguments, _) = pg_restore_request(
        "postgres://user:pass@database/db%27%20host%3Dother%20%5Cname",
        Path::new("dump"),
    )
    .unwrap();
    let index = arguments.iter().position(|arg| arg == "--dbname").unwrap();
    assert_eq!(
        arguments[index + 1],
        OsString::from("dbname='db\\' host=other \\\\name'")
    );
}

#[test]
fn postgres_tools_share_verified_tls_options_without_exposing_paths_in_arguments() {
    let url = "postgres://user:pass@db/data?sslmode=verify-full&sslrootcert=%2Ftls%2Fprivate%20ca.crt&sslcert=/tls/client.crt&sslkey=/tls/client%2Bkey";
    for (args, env) in [
        pg_dump_request(url, Path::new("dump")).unwrap(),
        pg_restore_request(url, Path::new("dump")).unwrap(),
    ] {
        for (name, value) in [
            ("PGSSLMODE", "verify-full"),
            ("PGGSSENCMODE", "disable"),
            ("PGSSLROOTCERT", "/tls/private ca.crt"),
            ("PGSSLCERT", "/tls/client.crt"),
            ("PGSSLKEY", "/tls/client+key"),
        ] {
            assert!(env.iter().any(|(k, v)| k == name && v == value));
        }
        assert!(
            !args
                .iter()
                .any(|arg| arg.to_string_lossy().contains("/tls/"))
        );
    }
}

#[test]
fn postgres_tools_select_native_roots_only_for_explicit_full_verification() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    for (query, expected) in [
        ("", None),
        ("?sslmode=disable", None),
        ("?sslmode=verify-full", Some("system")),
        ("?ssl-mode=verify-full&ssl-ca=/ca.pem", Some("/ca.pem")),
    ] {
        let url = format!("postgres://user:pass@db/data{query}");
        let (_, env) = pg_dump_request(&url, Path::new("dump")).unwrap();
        let root = env.iter().find(|(k, _)| k == "PGSSLROOTCERT");
        assert_eq!(root.and_then(|(_, v)| v.to_str()), expected);
        if query.is_empty() {
            assert!(
                !env.iter()
                    .any(|(k, _)| k == "PGSSLMODE" || k == "PGGSSENCMODE")
            );
        }
    }
}

#[test]
fn postgres_tools_reject_ambiguous_tls_settings_before_spawning() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    for query in [
        "sslmode=verify-ca",
        "sslmode=verify-full&ssl-mode=disable",
        "sslrootcert=/a&ssl-ca=/b",
        "sslmode=require&sslrootcert=/ca.pem",
        "sslmode=prefer&sslrootcert=/ca.pem",
        "sslmode=disable&sslrootcert=/ca.pem",
        "sslrootcert=/ca.pem",
        "sslcert=/client.crt&sslkey=/client.key",
        "sslmode=invalid",
        "sslmode=",
        "sslcert=/client.crt",
        "sslkey=/client.key",
        "sslrootcert=/ca%00.pem",
        "sslmode=verify-full&sslrootcert=relative.pem",
        "ssl_mode=verify-full",
    ] {
        let url = format!("postgres://user:fixture-secret@db/data?{query}");
        for result in [
            pg_dump_request(&url, Path::new("dump")),
            pg_restore_request(&url, Path::new("dump")),
        ] {
            assert!(!result.unwrap_err().to_string().contains("fixture-secret"));
        }
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL 19 server accepting plaintext and requiring mTLS for TLS"]
async fn postgres_tls_keeps_unconfigured_core_connections_working() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    use crate::persistence::postgres::{
        connection::connect_pool, job_lease::CoreJobLease, notifications::PostgresNotifications,
    };
    let mut url =
        url::Url::parse(&std::env::var("CITADEL_POSTGRES_TLS_DATABASE_URL").unwrap()).unwrap();
    assert_eq!(url.host_str(), Some("localhost"));
    assert!(
        postgres_database_name(url.as_str())
            .unwrap()
            .starts_with("citadel_tls_test_")
    );
    url.set_query(None);
    citadel_database::admit_database(url.as_str())
        .await
        .unwrap();
    citadel_database::MigrationRunner::migrate(url.as_str())
        .await
        .unwrap();
    let mut lease = CoreJobLease::acquire(url.as_str()).await.unwrap();
    lease.verify().await.unwrap();
    let pool = connect_pool(url.as_str(), 1, std::time::Duration::from_secs(5))
        .await
        .unwrap();
    let _listener = PostgresNotifications::connect(&pool, "citadel_plain_test")
        .await
        .unwrap();
    let plain: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_ssl s JOIN pg_stat_activity a USING(pid)
         WHERE a.datname=current_database() AND NOT s.ssl
         AND (pid=pg_backend_pid() OR a.application_name='citadel_plain_test')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(plain, 2);

    // The same server refuses TLS without a client certificate. No plaintext retry.
    url.set_query(Some("sslmode=require"));
    assert!(
        citadel_database::admit_database(url.as_str())
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL 19 mTLS fixture per test/README.md"]
async fn postgres_tls_verifies_server_and_client_for_core_and_tools() {
    if citadel_database::test_support::rerun_without_pg_tls() {
        return;
    }
    use crate::persistence::postgres::{
        connection::connect_pool, job_lease::CoreJobLease, notifications::PostgresNotifications,
    };
    use citadel_execution::ProcessRequest;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    let url =
        url::Url::parse(&std::env::var("CITADEL_POSTGRES_TLS_DATABASE_URL").unwrap()).unwrap();
    assert_eq!(url.host_str(), Some("localhost"));
    // Validate the effective destination before opening any migration connection.
    assert!(
        postgres_database_name(url.as_str())
            .unwrap()
            .starts_with("citadel_tls_test_")
    );
    assert!(
        url.query_pairs()
            .any(|(k, v)| k == "sslmode" && v == "verify-full")
    );
    let pool = connect_pool(url.as_str(), 2, Duration::from_secs(5))
        .await
        .unwrap();
    // pg_stat_ssl reports the TLS version, but not the negotiated group.
    // A fresh direct connection to a single-group fixture proves interoperability.
    if let Ok(group) = std::env::var("CITADEL_TEST_POSTGRES_TLS_GROUP") {
        assert!(matches!(group.as_str(), "X25519MLKEM768" | "X25519"));
        let (groups, version): (String, String) = sqlx::query_as(
            "SELECT current_setting('ssl_groups'), version FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(groups, group);
        assert_eq!(version, "TLSv1.3");
    }
    let mut lease = CoreJobLease::acquire(url.as_str()).await.unwrap();
    lease.verify().await.unwrap();
    let _listener = PostgresNotifications::connect(&pool, "citadel_tls_test")
        .await
        .unwrap();
    let verified: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_ssl s JOIN pg_stat_activity a USING(pid)
         WHERE a.datname=current_database() AND s.ssl AND s.client_dn IS NOT NULL
         AND (pid=pg_backend_pid() OR a.application_name='citadel_tls_test')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(verified, 2);

    let staging = tempfile::tempdir().unwrap();
    let dump = staging.path().join("test.dump");
    let run = async |tool: &str, (args, env): (Vec<OsString>, Vec<(OsString, OsString)>)| {
        let mut request = ProcessRequest::new(std::env::var_os(tool).unwrap()).args(args);
        for (key, value) in env {
            request = request.env(key, value);
        }
        citadel_processes::run(request, &CancellationToken::new())
            .await
            .unwrap()
            .succeeded()
    };
    for scenario in [
        "valid",
        "verify-ca",
        "hostname",
        "untrusted",
        "untrusted-ca-only",
        "missing-client",
    ] {
        let mut candidate = url.clone();
        if matches!(scenario, "verify-ca" | "hostname") {
            // Same trusted chain, but the certificate identifies only localhost.
            candidate.set_host(Some("127.0.0.1")).unwrap();
        }
        let ca_only = matches!(scenario, "verify-ca" | "untrusted-ca-only");
        let untrusted = matches!(scenario, "untrusted" | "untrusted-ca-only");
        candidate
            .query_pairs_mut()
            .clear()
            .extend_pairs(url.query_pairs().filter(|(k, _)| {
                !(ca_only && k == "sslmode"
                    || untrusted && k == "sslrootcert"
                    || scenario == "missing-client" && matches!(k.as_ref(), "sslcert" | "sslkey"))
            }));
        if ca_only {
            candidate
                .query_pairs_mut()
                .append_pair("sslmode", "verify-ca");
        }
        if scenario == "untrusted-ca-only" {
            // Missing CA is a configuration error. Supply the fixture's client
            // leaf instead to exercise actual rejection of an untrusted server.
            let (_, leaf) = url.query_pairs().find(|(k, _)| k == "sslcert").unwrap();
            candidate
                .query_pairs_mut()
                .append_pair("sslrootcert", &leaf);
        }
        let expected = matches!(scenario, "valid" | "verify-ca");
        let uri = candidate.as_str();
        if !expected {
            assert!(
                connect_pool(uri, 1, Duration::from_secs(5)).await.is_err(),
                "{scenario}"
            );
            let lazy = sqlx::PgPool::connect_lazy(uri).unwrap();
            assert!(
                PostgresNotifications::connect(&lazy, "citadel_tls_test")
                    .await
                    .is_err(),
                "{scenario}"
            );
        }
        assert_eq!(
            citadel_database::admit_database(uri).await.is_ok(),
            expected,
            "{scenario}"
        );
        assert_eq!(
            citadel_database::MigrationRunner::migrate(uri)
                .await
                .is_ok(),
            expected,
            "{scenario}"
        );
        let output = if expected {
            dump.clone()
        } else {
            staging.path().join(scenario)
        };
        assert_eq!(
            run("CITADEL_PG_DUMP", pg_dump_request(uri, &output).unwrap()).await,
            expected,
            "{scenario}"
        );
        // Exercise the real restore connection without replacing any objects.
        let (mut args, env) = pg_restore_request(uri, &dump).unwrap();
        args.insert(0, "--schema=citadel_tls_empty".into());
        assert_eq!(
            run("CITADEL_PG_RESTORE", (args, env)).await,
            expected,
            "{scenario}"
        );
    }
}
