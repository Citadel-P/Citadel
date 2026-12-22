use citadel_adapters::persistence::postgres::credentials::PostgresCredentialRepository;
use citadel_adapters::security::identity::crypto::AesGcmSecretProtector;
use citadel_credentials::{CreateCredential, CredentialService, Material, Method, Scope};
use citadel_primitives::ActorId;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;
pub async fn admin(pool: &PgPool) -> ActorId {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO actors(id,isenabled,type) VALUES($1,true,'User')")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO actorroles(actorid,roleid) SELECT $1,id FROM roles WHERE name='Admin'",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    ActorId::new(id)
}
pub fn scope(address: String, mount: &str) -> Scope {
    Scope {
        method: Method::VaultKvV2,
        destination: address,
        project: None,
        environment: None,
        config: None,
        mount_path: Some(mount.into()),
    }
}
pub fn material(token: &str) -> Material {
    Material {
        username: None,
        secret: token.into(),
    }
}
pub async fn vault(
    pool: &PgPool,
    protector: Arc<AesGcmSecretProtector>,
    address: String,
    mount: &str,
    token: &str,
) -> (ActorId, CredentialService, Uuid) {
    let actor = admin(pool).await;
    let service = CredentialService::new(
        Arc::new(PostgresCredentialRepository::new(pool.clone())),
        protector,
    );
    let credential = service
        .create(
            actor,
            true,
            CreateCredential {
                name: format!("vault-{}", Uuid::now_v7()),
                description: None,
                tag_ids: vec![],
                scope: scope(address, mount),
                material: material(token),
            },
        )
        .await
        .unwrap();
    (actor, service, credential.id)
}
