use super::{
    PostgresCredentialRepository,
    access::{authorize, event},
    repository::storage,
};
use citadel_credentials::CredentialError as Error;
use citadel_primitives::ActorId;
use uuid::Uuid;

impl PostgresCredentialRepository {
    pub(super) async fn delete_credentials(
        &self,
        actor: ActorId,
        ids: &[Uuid],
    ) -> Result<(), Error> {
        use super::super::identity::authorization_cache::{Impact, Mutation};
        let mut mutation = Mutation::enter(&self.pool).await;
        let impact = Impact::Resources(
            citadel_primitives::ResourceType::Credential as i32,
            ids.to_vec(),
        );
        let mut tx = self.pool.begin().await.map_err(storage)?;
        mutation.capture(&mut tx, &impact).await.map_err(storage)?;
        for id in ids
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
        {
            authorize(&mut tx, actor, id, 4, 0).await?;
            let (name, sops): (String, bool) =
                sqlx::query_as("SELECT name, usage='Sops' FROM credentials WHERE id=$1 FOR UPDATE")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?
                    .ok_or(Error::NotFound)?;
            // Association writers hold FOR SHARE on this credential. Check
            // after taking the write lock so a concurrent attach cannot race us.
            if sops && sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (
                SELECT FROM stacks s JOIN stackreleases r ON r.stackid=s.id
                WHERE (r.id=s.currentstackreleaseid OR r.status='Applying' OR s.controlstate='Processing')
                    AND r.spec #>> '{Sops,CredentialId}'=$1::uuid::text
            )",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)? {
                return Err(Error::Conflict(
                    "Disconnect this credential from its Stacks before deleting it.".into(),
                ));
            }
            sqlx::query("DELETE FROM credentials WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            super::super::tags::links::remove_for_deleted_resource(
                &mut tx,
                citadel_tags::TaggableResourceType::Credential,
                id,
            )
            .await
            .map_err(storage)?;
            sqlx::query("DELETE FROM resourceaccesses WHERE resourcetype=5 AND resourceid=$1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            event(&mut tx, actor, id, name, "Deleted").await?;
        }
        mutation.commit(tx, impact).await.map_err(storage)
    }
}
