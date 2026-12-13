//! Use the same winning rows for link validation and resolution. A checked link
//! cannot be redirected by a second lookup by name during provider I/O.
use citadel_primitives::file_binding::FileBinding;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Row, postgres::PgRow};
use uuid::Uuid;

pub(crate) const REVIEW: &str = "A file binding is missing or has changed. Open Variable references in the affected file and confirm the new source or unlink it.";

pub(crate) fn source(row: &PgRow) -> Result<Option<FileBinding>, sqlx::Error> {
    // Check eligibility after choosing the winner. A revoked workload secret
    // still shadows the global binding, but cannot be offered as a file link.
    if !row.try_get::<bool, _>("allowed")? {
        return Ok(None);
    }
    let binding_id: Uuid = row.try_get("id")?;
    let kind: String = row.try_get("kind")?;
    let secret_ref = match kind.as_str() {
        "Variable" => None,
        "Secret"
            if row.try_get::<Option<&str>, _>("secretdeliverymode")?
                == Some("EnvironmentVariable") =>
        {
            let Some(secret) = row.try_get::<Option<Uuid>, _>("secretid")? else {
                return Ok(None);
            };
            // Bind the reference to this alias and Secret, without publishing
            // the Secret ID through resource lookup or hashing any secret bytes.
            let digest = Sha256::new()
                .chain_update(binding_id.as_bytes())
                .chain_update(secret.as_bytes())
                .finalize();
            Some(Uuid::from_slice(&digest[..16]).expect("digest prefix"))
        }
        _ => return Ok(None),
    };
    Ok(Some(FileBinding {
        destinations: vec![],
        name: row.try_get("name")?,
        binding_id,
        scope: row.try_get("scope")?,
        kind,
        secret_ref,
    }))
}

/// Discovery requests the full catalog without values. Save and Apply only
/// need the names referenced by the workload.
pub(crate) async fn winning_rows<'e>(
    db: impl sqlx::Executor<'e, Database = sqlx::Postgres>,
    scope: &str,
    id: Option<Uuid>,
    keys: Option<&[String]>,
    read_values: bool,
) -> Result<Vec<PgRow>, sqlx::Error> {
    sqlx::query(
        r#"SELECT DISTINCT ON (lower(b.name)) b.id,b.name,b.kind,b.scope,
              CASE WHEN $4 THEN b.value END AS value,b.secretid,b.secretdeliverymode,b.targetpath,
              b.secretid IS NULL OR EXISTS (
                  SELECT 1 FROM secretusegrants g WHERE g.secretid=b.secretid
                    AND ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
                         OR (g.scope=$1 AND g.resourceid=$2))
              ) AS allowed
           FROM resourcebindings b
           WHERE ((b.scope='Global' AND b.resourceid IS NULL) OR (b.scope=$1 AND b.resourceid=$2))
             AND ($3::text[] IS NULL OR lower(b.name)=ANY($3))
           ORDER BY lower(b.name), (b.scope='Global'), b.createdat DESC, b.id DESC"#,
    )
    .bind(scope)
    .bind(id)
    .bind(keys)
    .bind(read_values)
    .fetch_all(db)
    .await
}

pub(crate) async fn effective<'e>(
    db: impl sqlx::Executor<'e, Database = sqlx::Postgres>,
    scope: &str,
    id: Uuid,
    names: &[String],
    links: &[FileBinding],
    read_values: bool,
) -> Result<Option<Vec<PgRow>>, sqlx::Error> {
    let keys = names
        .iter()
        .chain(links.iter().map(|l| &l.name))
        .map(|n| n.to_ascii_lowercase())
        .collect::<Vec<_>>();
    if keys.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let rows = winning_rows(db, scope, Some(id), Some(&keys), read_values).await?;
    if !links.is_empty() {
        let mut sources = std::collections::BTreeMap::new();
        let selected = links
            .iter()
            .map(|l| l.name.to_ascii_lowercase())
            .collect::<std::collections::BTreeSet<_>>();
        for row in &rows {
            if !selected.contains(&row.try_get::<&str, _>("name")?.to_ascii_lowercase()) {
                continue;
            }
            let Some(s) = source(row)? else {
                return Ok(None);
            };
            sources.insert(s.name.to_ascii_lowercase(), s);
        }
        for link in links {
            let Some(s) = sources.get(&link.name.to_ascii_lowercase()) else {
                return Ok(None);
            };
            if s.binding_id != link.binding_id
                || s.scope != link.scope
                || s.kind != link.kind
                || s.secret_ref != link.secret_ref
            {
                return Ok(None);
            }
        }
    }
    Ok(Some(rows))
}

pub(crate) async fn validate(
    db: &mut PgConnection,
    scope: &str,
    id: Uuid,
    links: &[FileBinding],
) -> Result<(), String> {
    effective(db, scope, id, &[], links, false)
        .await
        .map_err(|_| "Could not check file bindings.")?
        .ok_or(REVIEW)?;
    Ok(())
}
