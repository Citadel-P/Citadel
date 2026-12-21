//! Public interoperability vector from the offline issuer. The disposable
//! signing key was destroyed after issuing this synthetic NonProduction license.
use chrono::{TimeZone, Utc};
use citadel_adapters::security::licensing::verifier::HybridLicenseVerifier;
use citadel_licensing::{CitadelInstanceIdentity, LicenseStatus, LicenseVerifier};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    instance_id: Uuid,
    public_key: String,
    license: String,
}

#[test]
fn offline_issuer_output_requires_explicit_fixture_trust() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/license-issuer.json")).unwrap();
    let now = Utc.with_ymd_and_hms(2026, 12, 22, 0, 0, 0).unwrap();
    let identity = CitadelInstanceIdentity {
        instance_id: fixture.instance_id,
        created_at: now,
    };
    let verifier = HybridLicenseVerifier::from_public_keys([(
        "citadel-web-fixture",
        fixture.public_key.as_str(),
    )])
    .unwrap();
    assert_eq!(
        verifier.verify(&fixture.license, &identity, now).status,
        LicenseStatus::Valid
    );
    assert_eq!(
        HybridLicenseVerifier::default()
            .verify(&fixture.license, &identity, now)
            .status,
        LicenseStatus::UnknownSigningKey
    );
}
