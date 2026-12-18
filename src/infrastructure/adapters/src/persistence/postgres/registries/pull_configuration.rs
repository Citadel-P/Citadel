use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub(crate) struct PullConfiguration {
    pub name: String,
    pub host: String,
    pub configuration: Value,
    pub status: String,
    pub credential_id: Option<Uuid>,
    pub association_version: i64,
    pub material_revision: i64,
}
impl PullConfiguration {
    pub fn revision(&self) -> String {
        format!("{}:{}", self.association_version, self.material_revision)
    }
}
/// Capture all effective registry revisions for one digest scan without loading secrets.
pub(crate) async fn scan_revisions(
    pool: &PgPool,
    ids: &[Uuid],
) -> Result<std::collections::BTreeMap<Uuid, String>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (Uuid, i64, i64)>(
        "SELECT r.id, r.associationversion, COALESCE(c.materialrevision, 0)
         FROM registries r LEFT JOIN credentials c ON r.credentialid = c.id
         WHERE r.id = ANY($1) AND r.status <> 'Disabled'",
    )
    .bind(ids)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, association, material)| (id, format!("{association}:{material}")))
        .collect())
}

pub(crate) async fn load(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<PullConfiguration>, sqlx::Error> {
    let row=sqlx::query("SELECT r.name,r.registryhost,r.configuration,r.status,r.credentialid,r.associationversion,coalesce(c.materialrevision,0) materialrevision FROM registries r LEFT JOIN credentials c ON r.credentialid=c.id WHERE r.id=$1")
        .bind(id).fetch_optional(pool).await?;
    row.map(|r| {
        Ok(PullConfiguration {
            name: r.try_get("name")?,
            host: r.try_get("registryhost")?,
            configuration: r.try_get("configuration")?,
            status: r.try_get("status")?,
            credential_id: r.try_get("credentialid")?,
            association_version: r.try_get("associationversion")?,
            material_revision: r.try_get("materialrevision")?,
        })
    })
    .transpose()
}

/// Bind a live Apply claim to its Registry, including the association of a
/// published Build. Material-only rotations leave this identity unchanged.
/// Recovery claims have no dispatch authority and never reconstruct a login.
pub(crate) async fn claim_association(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    registry: Option<Uuid>,
    build: Option<(Uuid, Option<Uuid>)>,
) -> Result<Option<(Uuid, i64)>, sqlx::Error> {
    let registry = if let Some((project, run)) = build {
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT (registrysnapshot->>'id')::uuid FROM buildruns
             WHERE buildprojectid=$1 AND status='Succeeded'
               AND registrysnapshot <> 'null'::jsonb AND ($2::uuid IS NULL OR id=$2)
             ORDER BY completedat DESC NULLS LAST,id DESC LIMIT 1",
        )
        .bind(project)
        .bind(run)
        .fetch_optional(&mut **tx)
        .await?
        .flatten()
    } else {
        registry
    };
    let Some(id) = registry else { return Ok(None) };
    sqlx::query_as(
        "SELECT id,associationversion FROM registries WHERE id=$1 AND status<>'Disabled' FOR SHARE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
}
