use super::super::{identity::authorization_cache::AuthorizationCache, tags};
use super::access::{authorize, event};
use CredentialError as Error;
use citadel_credentials::*;
use citadel_primitives::{ActorId, PatchField, SpecificPermission};
use citadel_tags::TaggableResourceType;
use futures_util::future::BoxFuture;
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

const CATALOG: &str = concat!(
    include_str!("../enabled_actor_scope.sql"),
    ", consumer_scope AS (SELECT NULL::uuid AS owner_id, $2::boolean AS admin)",
    include_str!("../bindings/consumers.sql"),
    include_str!("catalog.sql")
);
pub struct PostgresCredentialRepository {
    pub(super) pool: PgPool,
}
impl PostgresCredentialRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
pub(super) fn storage(e: sqlx::Error) -> Error {
    match e.as_database_error().and_then(|d| d.code()).as_deref() {
        Some("23505") => Error::Conflict("Credential name already in use.".into()),
        Some("23503" | "23001") => Error::Conflict("Credential is still referenced.".into()),
        _ => Error::Storage,
    }
}
// The standalone tag editor takes the credential lock before editing links,
// in the same order as metadata edits and deletion.
pub(in crate::persistence::postgres) async fn record_tag_edit(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
) -> Result<(), Error> {
    authorize(
        tx,
        actor,
        id,
        citadel_primitives::PermissionLevel::Write as i32,
        0,
    )
    .await?;
    let name = sqlx::query_scalar(
        "UPDATE credentials SET rowversion=rowversion+1,updatedat=now() WHERE id=$1 RETURNING name",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?
    .ok_or(Error::NotFound)?;
    event(tx, actor, id, name, "Updated").await
}

async fn set_tags(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    ids: &[Uuid],
) -> Result<(), Error> {
    tags::validate_tag_ids(tx, ids)
        .await
        .map_err(|_| Error::Validation("Invalid tags.".into()))?;
    tags::replace_resource_tags_tx(tx, actor, TaggableResourceType::Credential, id, ids)
        .await
        .map_err(|_| Error::Storage)
}
impl CredentialRepository for PostgresCredentialRepository {
    fn list(
        &self,
        actor: ActorId,
        admin: bool,
        id: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<Credential>, Error>> {
        Box::pin(async move {
            let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
            let sql = format!(
                "{CATALOG}
                 SELECT resource.*,coalesce(total,0) visible_uses, usage_revision, {}
                 FROM visible resource LEFT JOIN (
                    SELECT credentialid, count(*) total,
                        sha256(convert_to(jsonb_agg(jsonb_build_array(kind,id,name,secret_names)
                            ORDER BY kind,id) FILTER (WHERE cardinality(secret_names)>0 OR kind IN ('Stack','Deployment','SwarmService'))::text,'UTF8')) usage_revision
                    FROM uses GROUP BY credentialid
                 ) counts ON credentialid=resource.id ORDER BY lower(resource.name),resource.id",
                tags::TAG_SUMMARIES.replace("$1", "'Credential'")
            );
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(actor.value())
                .bind(admin)
                .bind(id)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|r| {
                    let method: String = r.get("method");
                    Ok(Credential {
                        id: r.get("id"),
                        name: r.get("name"),
                        description: r.get("description"),
                        scope: Scope {
                            project: r.get("providerproject"),
                            environment: r.get("providerenvironment"),
                            config: r.get("providerconfig"),
                            mount_path: r.get("mountpath"),
                            method: serde_json::from_value(method.into())
                                .map_err(|_| Error::Storage)?,
                            destination: r.get("destination"),
                        },
                        created_by_actor_id: ActorId::new(r.get("createdbyactorid")),
                        created_at: r.get("createdat"),
                        updated_at: r.get("updatedat"),
                        row_version: r.get("rowversion"),
                        material_revision: r.get("materialrevision"),
                        visible_uses: r.get("visible_uses"),
                        usage_revision: r.get("usage_revision"),
                        tags: serde_json::from_value(r.get("tags")).map_err(|_| Error::Storage)?,
                    })
                })
                .collect()
        })
    }
    fn usage(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
    ) -> BoxFuture<'_, Result<Vec<CredentialUse>, Error>> {
        Box::pin(async move {
            let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
            let sql = format!(
                "{CATALOG} SELECT id,name,kind,can_write,supports_read_check,secret_names FROM uses ORDER BY kind,lower(name),id"
            );
            Ok(sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(actor.value())
                .bind(admin)
                .bind(id)
                .fetch_all(&self.pool)
                .await
                .map_err(storage)?
                .into_iter()
                .map(|r| CredentialUse {
                    id: r.get("id"),
                    name: r.get("name"),
                    resource_type: r.get("kind"),
                    can_write: r.get("can_write"),
                    supports_read_check: r.get("supports_read_check"),
                    secret_names: r.get("secret_names"),
                })
                .collect())
        })
    }
    fn material(&self, id: Uuid) -> BoxFuture<'_, Result<SealedCredential, Error>> {
        Box::pin(async move {
            let row=sqlx::query("SELECT method,destination,mountpath,materialrevision,protectedconfiguration,providerproject,providerenvironment,providerconfig FROM credentials WHERE id=$1").bind(id).fetch_optional(&self.pool).await.map_err(storage)?.ok_or(Error::NotFound)?;
            let method: String = row.get("method");
            let revision = row.get("materialrevision");
            let envelope = row.get("protectedconfiguration");
            let mut scope = Scope {
                project: row.get("providerproject"),
                environment: row.get("providerenvironment"),
                config: row.get("providerconfig"),
                mount_path: row.get("mountpath"),
                method: serde_json::from_value(method.into()).map_err(|_| Error::Storage)?,
                destination: row.get("destination"),
            };
            scope.normalize()?;
            Ok(SealedCredential {
                scope,
                revision,
                envelope,
            })
        })
    }
    fn create(
        &self,
        actor: ActorId,
        id: Uuid,
        name: String,
        description: Option<String>,
        sealed: SealedCredential,
        ids: Vec<Uuid>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            authorize(&mut tx, actor, id, 2, 0).await?;
            sqlx::query("INSERT INTO credentials(id,name,description,usage,method,destination,protectedconfiguration,createdbyactorid,mountpath,providerproject,providerenvironment,providerconfig) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
              .bind(id).bind(&name).bind(description).bind(sealed.scope.method.usage()).bind(sealed.scope.method.name()).bind(sealed.scope.destination).bind(sealed.envelope).bind(actor.value()).bind(sealed.scope.mount_path).bind(sealed.scope.project).bind(sealed.scope.environment).bind(sealed.scope.config).execute(&mut *tx).await.map_err(storage)?;
            set_tags(&mut tx, actor, id, &ids).await?;
            event(&mut tx, actor, id, name, "Created").await?;
            tx.commit().await.map_err(storage)
        })
    }
    fn update(
        &self,
        actor: ActorId,
        id: Uuid,
        patch: UpdateCredential,
        replacement: Option<SealedCredential>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let _guard = AuthorizationCache::attach(&self.pool).read_fence().await;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            let rotate = replacement.is_some();
            authorize(
                &mut tx,
                actor,
                id,
                2,
                if rotate {
                    SpecificPermission::ManageCredentials as i32
                } else {
                    0
                },
            )
            .await?;
            if let Some(sealed) = &replacement
                && sealed.scope.method == Method::VaultKvV2
            {
                guard_vault_redirect(&mut tx, id, patch.row_version, &sealed.scope).await?;
            }
            let name=sqlx::query_scalar("UPDATE credentials SET name=coalesce($3,name),description=CASE WHEN $4 THEN description ELSE $5 END,protectedconfiguration=coalesce($6,protectedconfiguration),materialrevision=coalesce($7,materialrevision),destination=coalesce($8,destination),mountpath=coalesce($9,mountpath),rowversion=rowversion+1,updatedat=now() WHERE id=$1 AND rowversion=$2 RETURNING name")
                .bind(id).bind(patch.row_version).bind(patch.name).bind(matches!(patch.description,PatchField::Missing)).bind(patch.description.merge_optional(None))
                .bind(replacement.as_ref().map(|v|&v.envelope)).bind(replacement.as_ref().map(|v|v.revision)).bind(replacement.as_ref().map(|v|&v.scope.destination)).bind(replacement.as_ref().and_then(|v|v.scope.mount_path.as_ref())).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or_else(||Error::Conflict("Credential changed. Reload and retry.".into()))?;
            if let Some(ids) = patch.tag_ids {
                set_tags(&mut tx, actor, id, &ids).await?
            }
            event(
                &mut tx,
                actor,
                id,
                name,
                if rotate { "Replaced" } else { "Updated" },
            )
            .await?;
            tx.commit().await.map_err(storage)
        })
    }
    fn begin_test(
        &self,
        actor: ActorId,
        id: Uuid,
        method: Method,
        target: Uuid,
    ) -> BoxFuture<'_, Result<CredentialTest, Error>> {
        Box::pin(self.test_snapshot(actor, id, method, target, None))
    }
    fn record_test(&self, test: CredentialTest, success: bool) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            self.test_snapshot(
                test.actor,
                test.credential_id,
                test.method,
                test.target_id,
                Some((test, success)),
            )
            .await?;
            Ok(())
        })
    }
    fn delete<'a>(&'a self, actor: ActorId, ids: &'a [Uuid]) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.delete_credentials(actor, ids))
    }
}

async fn guard_vault_redirect(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    row_version: i64,
    scope: &Scope,
) -> Result<(), Error> {
    let redirect = sqlx::query(
        "SELECT id FROM credentials WHERE id=$1 AND rowversion=$2
         AND (destination,mountpath) IS DISTINCT FROM ($3::text,$4::text) FOR UPDATE",
    )
    .bind(id)
    .bind(row_version)
    .bind(&scope.destination)
    .bind(&scope.mount_path)
    .fetch_optional(&mut **tx)
    .await
    .map_err(storage)?;
    if redirect.is_some() {
        // A backup attachment may have committed while we waited for the credential lock.
        let used: bool = sqlx::query_scalar(concat!(
            "SELECT EXISTS(SELECT FROM secretdefinitions d JOIN (",
            include_str!("../bindings/backup_secret_ids.sql"),
            ") refs ON refs.secretid=d.id WHERE d.credentialid=$1)",
        ))
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
        if used {
            return Err(Error::Validation(
                "A backup repository uses this credential. Keep its endpoint and mount unchanged. You can still rotate the token.".into(),
            ));
        }
    }
    Ok(())
}
