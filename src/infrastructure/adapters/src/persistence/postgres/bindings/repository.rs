use super::*;
use citadel_bindings::{BindingMutation, SecretUseScope};
#[derive(Clone)]
pub struct PostgresBindingRepository {
    pub(crate) pool: PgPool,
}
impl PostgresBindingRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
impl BindingRepository for PostgresBindingRepository {
    fn global_usage(
        &self,
        actor: citadel_primitives::ActorId,
        consumer: Option<Uuid>,
    ) -> BoxFuture<'_, Result<Vec<citadel_bindings::BindingUse>, BindingError>> {
        Box::pin(async move {
            let _guard =
                super::super::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                    .read_fence()
                    .await;
            let rows = sqlx::query(concat!(
                include_str!("../enabled_actor_scope.sql"),
                ", consumer_scope AS (SELECT $2::uuid AS owner_id, false AS admin)",
                include_str!("consumers.sql"),
                include_str!("usage.sql")
            ))
            .bind(actor.value())
            .bind(consumer)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?;
            rows.into_iter()
                .map(|row| {
                    Ok(citadel_bindings::BindingUse {
                        binding_id: row.try_get("bindingid").map_err(storage)?,
                        secret_id: row.try_get("secretid").map_err(storage)?,
                        resource_type: row.try_get("kind").map_err(storage)?,
                        resource_id: row.try_get("id").map_err(storage)?,
                        name: row.try_get("name").map_err(storage)?,
                    })
                })
                .collect()
        })
    }

    fn replace_internal_secret<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        id: Uuid,
        expected: &'a str,
        protected_value: &'a str,
    ) -> BoxFuture<'a, Result<(), BindingError>> {
        Box::pin(async move {
            let _guard =
                super::super::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                    .read_fence()
                    .await;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            super::super::credentials::check_grant(
                &mut tx,
                actor,
                citadel_primitives::ResourceType::Binding,
                Uuid::nil(),
                2,
                0,
            )
            .await
            .map_err(|_| BindingError::NotFound)?;
            let row = sqlx::query("SELECT concat_ws('/',d.id,d.xmin) AS source_version
                FROM secretdefinitions d JOIN secretusegrants g ON g.secretid=d.id AND g.scope='Global'
                WHERE d.id=$1 AND d.providertype='InternalEncrypted' FOR UPDATE OF d,g")
                .bind(id).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(BindingError::NotFound)?;
            if source_revision(&row) != expected {
                return Err(BindingError::Conflict(
                    "The saved secret changed. Review it before replacing the value.".into(),
                ));
            }
            ensure_replaceable(&mut tx, id).await?;
            exactly_one(sqlx::query("UPDATE internalsecretvalues SET encryptedvalue=$2, updatedat=clock_timestamp() WHERE secretid=$1")
                .bind(id).bind(protected_value).execute(&mut *tx).await.map_err(storage)?.rows_affected())?;
            exactly_one(
                sqlx::query("UPDATE secretdefinitions SET updatedat=clock_timestamp() WHERE id=$1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?
                    .rows_affected(),
            )?;
            tx.commit().await.map_err(storage)
        })
    }

    fn get_bindings<'a>(
        &'a self,
        scope: ResourceBindingScope,
        resource_id: Option<Uuid>,
    ) -> BoxFuture<'a, Result<ResourceBindings, BindingError>> {
        Box::pin(async move {
            ensure_binding_scope_exists(&self.pool, scope, resource_id).await?;
            load_bindings(&self.pool, scope, resource_id).await
        })
    }

    fn change_binding(
        &self,
        change: BindingChange,
    ) -> BoxFuture<'_, Result<BindingMutation<ResourceBindings>, BindingError>> {
        Box::pin(super::changes::apply(&self.pool, change))
    }

    fn unassigned_secrets(
        &self,
        actor: citadel_primitives::ActorId,
    ) -> BoxFuture<'_, Result<Vec<SecretDefinition>, BindingError>> {
        Box::pin(async move {
            let rows = sqlx::query(concat!(
                include_str!("secret_sources.sql"),
                "WHERE EXISTS(SELECT FROM actorroles WHERE actorid=$1 AND roleid=$2)
                AND NOT EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id)
                AND NOT EXISTS(SELECT FROM resourcebindings b WHERE b.secretid=d.id)
                ORDER BY d.name,d.id"
            ))
            .bind(actor.value())
            .bind(citadel_identity::ADMIN_ROLE_ID)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?;
            rows.into_iter().map(map_secret_definition).collect()
        })
    }

    fn secret_definition(
        &self,
        id: Uuid,
        scope: SecretUseScope,
    ) -> BoxFuture<'_, Result<SecretDefinition, BindingError>> {
        Box::pin(get_secret_definition(&self.pool, id, scope))
    }

    fn list_secret_definitions<'a>(
        &'a self,
        scope: citadel_bindings::SecretUseScope,
    ) -> BoxFuture<'a, Result<Vec<SecretDefinition>, BindingError>> {
        Box::pin(async move {
            let (scope, resource) = super::access::database_parts(scope)?;
            let rows = sqlx::query(concat!(
                include_str!("secret_sources.sql"),
                "WHERE EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id AND
                    ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
                      OR (g.scope=$1 AND g.resourceid=$2)))
                ORDER BY d.name,d.id"
            ))
            .bind(scope)
            .bind(resource)
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?;
            rows.into_iter().map(map_secret_definition).collect()
        })
    }

    fn create_internal_secret<'a>(
        &'a self,
        name: &'a str,
        protected_value: &'a str,
        scope: citadel_bindings::SecretUseScope,
    ) -> BoxFuture<'a, Result<SecretDefinition, BindingError>> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let now = Utc::now();
            let _guard =
                super::super::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                    .read_fence()
                    .await;
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            sqlx::query("INSERT INTO secretdefinitions (id,name,providertype,createdat,updatedat) VALUES ($1,$2,'InternalEncrypted',$3,$3)")
                .bind(id).bind(name).bind(now).execute(&mut *transaction).await.map_err(database_error)?;
            sqlx::query("INSERT INTO internalsecretvalues (secretid,encryptedvalue,createdat,updatedat) VALUES ($1,$2,$3,$3)")
                .bind(id).bind(protected_value).bind(now).execute(&mut *transaction).await.map_err(storage)?;
            super::access::grant(&mut transaction, id, scope).await?;
            let definition = get_secret_definition(&mut *transaction, id, scope).await?;
            transaction.commit().await.map_err(storage)?;
            Ok(definition)
        })
    }

    fn create_external_secret<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        input: &'a ExternalSecretInput,
    ) -> BoxFuture<'a, Result<SecretDefinition, BindingError>> {
        Box::pin(async move {
            let id = Uuid::now_v7();
            let now = Utc::now();
            let _guard =
                super::super::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                    .read_fence()
                    .await;
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let input = input.normalized()?;
            super::changes::check_method(
                &input.reference,
                super::changes::authorize_source(
                    &mut transaction,
                    actor,
                    input.reference.credential_id(),
                )
                .await?,
            )?;
            sqlx::query("INSERT INTO secretdefinitions
                (id,name,providertype,credentialid,externalpath,externalkey,externalversion,createdat,updatedat)
                VALUES($1,$2,$8,$3,$4,$5,$6,$7,$7)")
                .bind(id).bind(input.name.trim()).bind(input.reference.credential_id()).bind(input.reference.path())
                .bind(input.reference.key()).bind(input.reference.version()).bind(now).bind(input.reference.provider_type())
                .execute(&mut *transaction).await.map_err(database_error)?;
            super::super::credentials::usage_event(
                &mut transaction,
                actor,
                None,
                Some(input.reference.credential_id()),
            )
            .await
            .map_err(storage)?;
            super::access::grant(
                &mut transaction,
                id,
                citadel_bindings::SecretUseScope::Global,
            )
            .await?;
            let definition =
                get_secret_definition(&mut *transaction, id, SecretUseScope::Global).await?;
            transaction.commit().await.map_err(storage)?;
            Ok(definition)
        })
    }

    fn update_external_secret<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        id: Uuid,
        input: &'a ExternalSecretPatch,
    ) -> BoxFuture<'a, Result<BindingMutation<SecretDefinition>, BindingError>> {
        Box::pin(async move {
            let _guard =
                super::super::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                    .read_fence()
                    .await;
            let mut transaction = self.pool.begin().await.map_err(storage)?;
            let credential: Option<Uuid> = sqlx::query_scalar(
                "SELECT d.credentialid FROM secretdefinitions d JOIN secretusegrants g ON g.secretid=d.id
                 WHERE d.id=$1 AND g.scope='Global' FOR UPDATE OF d,g",
            )
            .bind(id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(storage)?
            .ok_or(BindingError::NotFound)?;
            let credential = credential.ok_or_else(|| {
                BindingError::Validation(
                    "Only external Secrets can be updated with this operation.".into(),
                )
            })?;
            let next = input
                .reference
                .as_ref()
                .map_or(credential, |r| r.credential_id());
            let mut method = None;
            let mut ids = vec![credential, next];
            ids.sort_unstable();
            ids.dedup();
            for id in ids {
                let authorized =
                    super::changes::authorize_source(&mut transaction, actor, id).await?;
                if id == next {
                    method = Some(authorized);
                }
            }
            let current =
                get_secret_definition(&mut *transaction, id, SecretUseScope::Global).await?;
            if !input.confirm_impact || input.expected != current.revision {
                return Err(BindingError::Conflict(
                    "Review the current reference and confirm the impact on every consumer.".into(),
                ));
            }
            let merged = input.replacement(&current)?;
            super::changes::check_method(&merged.reference, method.ok_or(BindingError::NotFound)?)?;
            if current.reference()? != merged.reference {
                ensure_replaceable(&mut transaction, id).await?;
            }
            let affected = sqlx::query(
                r#"UPDATE secretdefinitions SET
                name=$2, credentialid=$3, externalpath=$4, externalkey=$5,
                externalversion=$6, updatedat=$7,providertype=$8
                WHERE id=$1 AND credentialid IS NOT NULL"#,
            )
            .bind(id)
            .bind(merged.name.trim())
            .bind(merged.reference.credential_id())
            .bind(merged.reference.path())
            .bind(merged.reference.key())
            .bind(merged.reference.version())
            .bind(Utc::now())
            .bind(merged.reference.provider_type())
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?
            .rows_affected();
            exactly_one(affected)?;
            super::super::credentials::usage_event(
                &mut transaction,
                actor,
                current.credential_id,
                Some(merged.reference.credential_id()),
            )
            .await
            .map_err(storage)?;
            let value =
                get_secret_definition(&mut *transaction, id, SecretUseScope::Global).await?;
            transaction.commit().await.map_err(storage)?;
            Ok(BindingMutation {
                value,
                credential_usage_changed: current.credential_id
                    != Some(merged.reference.credential_id())
                    || current.name != merged.name.trim(),
            })
        })
    }

    fn delete_secret_definition<'a>(
        &'a self,
        actor: citadel_primitives::ActorId,
        id: Uuid,
    ) -> BoxFuture<'a, Result<BindingMutation<()>, BindingError>> {
        Box::pin(async move {
            let _guard =
                super::super::identity::authorization_cache::AuthorizationCache::attach(&self.pool)
                    .read_fence()
                    .await;
            let mut tx = self.pool.begin().await.map_err(storage)?;
            super::super::credentials::check_grant(
                &mut tx,
                actor,
                citadel_primitives::ResourceType::Binding,
                Uuid::nil(),
                2,
                0,
            )
            .await
            .map_err(|_| BindingError::NotFound)?;
            sqlx::query(
                "SELECT id FROM secretdefinitions d WHERE d.id=$1 AND
                (EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id AND g.scope='Global')
                 OR (NOT EXISTS(SELECT FROM secretusegrants g WHERE g.secretid=d.id)
                    AND EXISTS(SELECT FROM actorroles WHERE actorid=$2 AND roleid=$3))) FOR UPDATE",
            )
            .bind(id)
            .bind(actor.value())
            .bind(citadel_identity::ADMIN_ROLE_ID)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .ok_or(BindingError::NotFound)?;
            let Some(credential) = super::lifecycle::remove_unused(&mut tx, &[id], true)
                .await?
                .pop()
            else {
                return Err(BindingError::Conflict("The secret is still in use.".into()));
            };
            super::super::credentials::usage_event(&mut tx, actor, credential, None)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            Ok(BindingMutation {
                value: (),
                credential_usage_changed: credential.is_some(),
            })
        })
    }
}
