use citadel_credentials::{CreateCredential, CredentialService, Material, Scope};
use std::sync::Arc;
use uuid::Uuid;

pub async fn age_credential(
    pool: &sqlx::PgPool,
    admin: &citadel_identity::ActorPrincipal,
    platform: Uuid,
    protector: Arc<dyn citadel_credentials::CredentialProtector>,
    root: &std::path::Path,
) -> (CredentialService, citadel_credentials::Credential) {
    assert_eq!(
        std::path::PathBuf::from(std::env::var_os("CITADEL_DATA_ROOT").unwrap()),
        root.join("data")
    );
    let credentials = CredentialService::new(
        Arc::new(
            citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository::new(
                pool.clone(),
            ),
        ),
        protector,
    );
    let credential = credentials
        .create(
            admin.actor_id,
            true,
            CreateCredential {
                name: format!("age-{platform}"),
                description: None,
                tag_ids: vec![],
                scope: Scope {
                    project: None,
                    environment: None,
                    config: None,
                    mount_path: None,
                    method: citadel_credentials::Method::SopsAge,
                    destination: String::new(),
                },
                material: Material {
                    username: None,
                    secret: std::fs::read_to_string(root.join("sample.key")).unwrap(),
                },
            },
        )
        .await
        .unwrap();
    (credentials, credential)
}
