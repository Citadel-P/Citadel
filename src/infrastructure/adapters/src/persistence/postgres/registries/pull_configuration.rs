use citadel_platforms::image_updates::ImageUpdateRegistry;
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
/// Only public scope data and revisions cross a scan boundary.
pub(crate) async fn scan_scopes(
    pool: &PgPool,
    ids: &[Uuid],
) -> Result<std::collections::BTreeMap<Uuid, ImageUpdateRegistry>, sqlx::Error> {
    let rows = sqlx::query_as::<_,(Uuid,String,Option<String>,i64,i64)>(
        "SELECT r.id,r.registryhost,r.configuration->>'nameSpace',r.associationversion,COALESCE(c.materialrevision,0)
         FROM registries r LEFT JOIN credentials c ON r.credentialid=c.id
         WHERE r.id=ANY($1) AND r.status <> 'Disabled'"
    ).bind(ids).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|(id, host, namespace, association, material)| {
            (
                id,
                ImageUpdateRegistry {
                    id,
                    host,
                    namespace,
                    revision: format!("{association}:{material}"),
                },
            )
        })
        .collect())
}

// PostgreSQL's generic plan for ANY($1) can scan the entire credentials table
// even for a single ID. Use an equality lookup for individual workload fences.
pub(crate) async fn load_scope(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<ImageUpdateRegistry>, sqlx::Error> {
    let row = sqlx::query_as::<_, (String,Option<String>,i64,i64)>(
        "SELECT r.registryhost, r.configuration->>'nameSpace', r.associationversion, COALESCE(c.materialrevision, 0)
         FROM registries r LEFT JOIN credentials c ON r.credentialid = c.id
         WHERE r.id = $1 AND r.status <> 'Disabled'",
    ).bind(id).fetch_optional(pool).await?;
    Ok(row.map(
        |(host, namespace, association, material)| ImageUpdateRegistry {
            id,
            host,
            namespace,
            revision: format!("{association}:{material}"),
        },
    ))
}

pub(crate) async fn current_revision(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    let row = sqlx::query_as::<_, (i64, i64)>(
        "SELECT r.associationversion, COALESCE(c.materialrevision, 0)
         FROM registries r LEFT JOIN credentials c ON r.credentialid = c.id
         WHERE r.id = $1 AND r.status <> 'Disabled'",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(association, material)| format!("{association}:{material}")))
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

/// Keep both parts of the observed revision stable until the check or
/// automatic Apply commits. A missing credential is not an anonymous login.
pub(crate) async fn lock_observation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    registry: Option<Uuid>,
    observed: &citadel_primitives::auto_update::ImageDigestObservation,
) -> Result<Option<(Uuid, i64)>, sqlx::Error> {
    lock_revision(tx, registry, &observed.revision, observed.checked_at).await
}

pub(crate) async fn lock_revision(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    registry: Option<Uuid>,
    expected: &str,
    checked_at: chrono::DateTime<chrono::Utc>,
) -> Result<Option<(Uuid, i64)>, sqlx::Error> {
    let Some(id) = registry else { return Ok(None) };
    let revision = sqlx::query_as::<_, (i64, Option<i64>)>(
        "WITH locked AS (
            SELECT associationversion, credentialid FROM registries
            WHERE id=$1 AND status <> 'Disabled' FOR SHARE
         )
         SELECT associationversion, CASE WHEN credentialid IS NULL THEN 0 ELSE
             (SELECT materialrevision FROM credentials WHERE id=locked.credentialid FOR SHARE)
         END FROM locked",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(match revision {
        Some((association, Some(material)))
            if expected == format!("{association}:{material}")
                && chrono::Utc::now() - checked_at
                    <= citadel_primitives::auto_update::ImageDigestObservation::TTL =>
        {
            Some((id, association))
        }
        _ => None,
    })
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

/// Keep the selected destination stable through the adoption transaction.
/// The caller has already checked Registry read permission.
pub(crate) async fn adoption_scope(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<Option<(String, Option<String>)>, sqlx::Error> {
    sqlx::query_as("SELECT registryhost,configuration->>'nameSpace' FROM registries WHERE id=$1 AND status <> 'Disabled' FOR SHARE")
        .bind(id).fetch_optional(&mut **tx).await
}
