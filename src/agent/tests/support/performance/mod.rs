//! Opt-in Linux probes. The mixed fleet runs each role in a separate process.
mod crypto;
mod fixture;
mod measure;
mod workload;

const RENEWALS: u64 = 100;
const RENEWAL_STEP_SECS: u64 = 571;

#[tokio::test]
#[ignore = "isolated mixed fleet, requires OpenSSL and a disposable database for Edge"]
async fn mixed_fleet() {
    use std::time::Duration;
    assert_eq!(std::env::var("CITADEL_TEST_HYBRID_TLS").as_deref(), Ok("1"));
    super::test_tls::install_provider();
    let role = std::env::var("CITADEL_TEST_FLEET_ROLE");
    let mut budget = 120 + idle_seconds();
    // The parent advances the same Tokio clock that drives this timeout.
    if role.is_err()
        && matches!(
            std::env::var("CITADEL_TEST_FLEET_MODE").as_deref(),
            Ok("renewal" | "inventory-renewal")
        )
    {
        budget += RENEWALS * RENEWAL_STEP_SECS;
    }
    tokio::time::timeout(Duration::from_secs(budget), async {
        match role.as_deref() {
            Ok("agent") => fixture::agents().await,
            Ok("io") => fixture::io().await,
            Err(_) => measure::run().await,
            _ => panic!("invalid fleet role"),
        }
    })
    .await
    .expect("fleet timed out");
}

fn idle_seconds() -> u64 {
    let Some(value) = std::env::var_os("CITADEL_TEST_IDLE_SECONDS") else {
        return 0;
    };
    let seconds: u64 = value.to_str().unwrap().parse().unwrap();
    assert!((10..=7200).contains(&seconds) && seconds.is_multiple_of(10));
    seconds
}
