use citadel_platforms::{
    RuntimeCapabilityError, RuntimeErrorKind,
    management::{DirectPolicies, DirectPolicy, DirectPolicyStore, DirectResult, DirectTarget},
};
use futures_util::future::BoxFuture;
use sqlx::PgPool;

pub struct PostgresDirectPolicies(pub PgPool);

fn storage(error: sqlx::Error) -> RuntimeCapabilityError {
    tracing::error!(%error,"Direct Agent policy storage failed");
    RuntimeCapabilityError::new(
        RuntimeErrorKind::Unavailable,
        "Could not persist or read Direct Agent policies.",
        false,
    )
}

impl DirectPolicyStore for PostgresDirectPolicies {
    fn load(&self) -> BoxFuture<'_, DirectResult<DirectPolicies>> {
        Box::pin(async move {
            type Row = (String, uuid::Uuid, String, Option<String>, bool, i64);
            let rows = sqlx::query_as::<_, Row>(
                "SELECT targetkind, targetid, policy, publickey, managedbyfile, revision FROM directagentenrollments",
            ).fetch_all(&self.0).await.map_err(storage)?;
            Ok(rows
                .into_iter()
                .map(|(kind, id, mode, public_key, file, revision)| {
                    (
                        DirectTarget {
                            id,
                            pool: kind == "BuildAgentPool",
                        },
                        DirectPolicy {
                            public_key,
                            revoked: mode == "Revoked",
                            file,
                            revision,
                        },
                    )
                })
                .collect())
        })
    }
    fn save(&self, target: DirectTarget, policy: DirectPolicy) -> BoxFuture<'_, DirectResult<i64>> {
        Box::pin(async move {
            if target.pool && !policy.file {
                let spec = crate::persistence::postgres::builds::execution_target::registered_pool(
                    &self.0, target.id,
                )
                .await
                .map_err(|_| {
                    RuntimeCapabilityError::new(
                        RuntimeErrorKind::Unavailable,
                        "Could not read Build Pool.",
                        false,
                    )
                })?;
                if !matches!(
                    spec.as_ref()
                        .and_then(|spec| citadel_builds::pool_target(spec).ok()),
                    Some(citadel_builds::BuildPoolTarget::Inbound(_))
                ) {
                    return Err(RuntimeCapabilityError::new(
                        RuntimeErrorKind::InvalidRequest,
                        "Direct Agent setup requires an inbound Build Pool.",
                        false,
                    ));
                }
            }
            let revision = sqlx::query_scalar::<_, i64>(
                r#"
                WITH changed AS (
                    UPDATE directagentenrollments
                    SET policy=$3, publickey=$4, revision=revision+1, changedat=now()
                    WHERE targetkind=$1 AND targetid=$2 AND revision=$6 AND managedbyfile=$5
                    RETURNING revision
                ), created AS (
                    INSERT INTO directagentenrollments (targetkind,targetid,policy,publickey,managedbyfile,revision)
                    SELECT $1,$2,$3,$4,$5,1 WHERE $6=0
                    ON CONFLICT DO NOTHING RETURNING revision
                )
                SELECT revision FROM changed UNION ALL SELECT revision FROM created"#,
            )
            .bind(target.kind())
            .bind(target.id)
            .bind(policy.mode())
            .bind(policy.public_key)
            .bind(policy.file)
            .bind(policy.revision)
            .fetch_optional(&self.0)
            .await
            .map_err(storage)?;
            revision.ok_or_else(|| {
                RuntimeCapabilityError::new(
                    RuntimeErrorKind::Conflict,
                    "Direct policy changed. Refresh the setup before retrying.",
                    false,
                )
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires a fresh disposable CITADEL_TEST_DATABASE_URL"]
    async fn policy_revision_and_revocation_survive_restart() {
        let url = std::env::var("CITADEL_TEST_DATABASE_URL").unwrap();
        citadel_database::MigrationRunner::migrate(&url)
            .await
            .unwrap();
        let store = PostgresDirectPolicies(PgPool::connect(&url).await.unwrap());
        let target = DirectTarget {
            id: uuid::Uuid::now_v7(),
            pool: false,
        };
        let pool = DirectTarget {
            pool: true,
            ..target
        };
        let initial = DirectPolicy {
            public_key: Some("example".into()),
            ..Default::default()
        };
        assert_eq!(store.save(target, initial.clone()).await.unwrap(), 1);
        assert!(store.save(target, initial.clone()).await.is_err());
        assert!(store.save(pool, initial.clone()).await.is_err());
        assert_eq!(
            store
                .save(
                    pool,
                    DirectPolicy {
                        file: true,
                        ..initial
                    }
                )
                .await
                .unwrap(),
            1
        );
        let revoke = DirectPolicy {
            revoked: true,
            revision: 1,
            ..Default::default()
        };
        let (first, second) = tokio::join!(
            store.save(target, revoke.clone()),
            store.save(target, revoke.clone())
        );
        assert_ne!(first.is_ok(), second.is_ok());
        assert!(store.save(pool, revoke).await.is_err());
        store.0.close().await;
        let reload = PostgresDirectPolicies(PgPool::connect(&url).await.unwrap())
            .load()
            .await
            .unwrap();
        assert_eq!(reload[&target].revision, 2);
        assert_eq!(reload[&target].mode(), "Revoked");
        assert_eq!(reload[&pool].mode(), "Bound");
    }
}
